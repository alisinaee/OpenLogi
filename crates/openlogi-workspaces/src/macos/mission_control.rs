//! Adds Desktops by driving Mission Control through the Dock's Accessibility tree.
//!
//! There is no public API for creating a Space. The approach mirrors Hammerspoon's
//! `hs.spaces` (MIT): open Mission Control, `AXPress` the "+" button on the target
//! display's Spaces bar, close Mission Control, and confirm through SkyLight that the
//! Desktop count grew. Every exit path after Mission Control opens closes it again.

use std::process::Command;
use std::time::{Duration, Instant};

use core_graphics::display::CGDisplay;
use core_graphics::event::{CGEvent, CGEventTapLocation, CGKeyCode};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use objc2_app_kit::NSRunningApplication;
use objc2_application_services::{AXError, AXUIElement};
use objc2_core_foundation::{CFRetained, CFString};
use objc2_foundation::NSString;
use openlogi_inject::macos_platform::{attr_i64, attr_string, children};
use openlogi_workspaces_core::model::SpaceKind;

use super::{ax, displays, skylight, stage_manager};
use crate::platform::{MAX_ADDED_DESKTOPS_PER_RUN, StepActionOutcome};

const DOCK_BUNDLE_ID: &str = "com.apple.dock";
const LAUNCHER_BUNDLE_ID: &str = "com.apple.exposelauncher";
const KEY_ESCAPE: CGKeyCode = 53;

const OPEN_TIMEOUT: Duration = Duration::from_secs(3);
const CLOSE_TIMEOUT: Duration = Duration::from_millis(1500);
const VERIFY_TIMEOUT: Duration = Duration::from_secs(3);
const POLL_STEP: Duration = Duration::from_millis(50);
const SETTLE: Duration = Duration::from_millis(200);

/// Add `count` Desktops to the display identified by `display_identifier`.
///
/// Refuses, without touching Mission Control, when Accessibility is missing, Stage
/// Manager is on, the display's active Space is a full-screen Space, the display is
/// unknown, or `count` exceeds [`MAX_ADDED_DESKTOPS_PER_RUN`]. Stops at the first
/// Desktop that does not appear and reports how many were added.
#[must_use]
pub fn add_desktops(display_identifier: &str, count: u8) -> StepActionOutcome {
    if count > MAX_ADDED_DESKTOPS_PER_RUN {
        return StepActionOutcome::Failed(format!(
            "refusing to add {count} Desktops; the limit is {MAX_ADDED_DESKTOPS_PER_RUN} per run"
        ));
    }
    if count == 0 {
        return StepActionOutcome::ok();
    }
    if !ax::accessibility_granted() {
        return StepActionOutcome::Failed("accessibility permission is required".into());
    }
    if stage_manager::is_enabled() == Some(true) {
        return StepActionOutcome::Failed(
            "Stage Manager is on; turn it off before adding Desktops".into(),
        );
    }
    if let Err(reason) = refuse_if_fullscreen_active(display_identifier) {
        return StepActionOutcome::Failed(reason);
    }

    let mut added = 0_u8;
    for _ in 0..count {
        if let Err(reason) = add_one(display_identifier) {
            return StepActionOutcome::Failed(format!(
                "added {added} of {count} Desktop(s): {reason}"
            ));
        }
        added += 1;
    }
    StepActionOutcome::Ok {
        detail: Some(format!("added {added} Desktop(s)")),
        frame: None,
    }
}

/// Refuse when the display's active Space is a full-screen Space: Mission Control's
/// "+" button then adds nothing a restore can plan against.
fn refuse_if_fullscreen_active(display_identifier: &str) -> Result<(), String> {
    let spaces = skylight::read_display_spaces().map_err(|e| e.to_string())?;
    let display = find_display(&spaces, display_identifier)?;
    let active = display
        .spaces
        .iter()
        .find(|s| s.id == display.current_space_id);
    if active.is_some_and(|s| s.kind != SpaceKind::Desktop) {
        return Err(
            "a full-screen app is active on this display; leave full screen before adding Desktops"
                .into(),
        );
    }
    Ok(())
}

/// Add one Desktop, closing Mission Control whatever happens in between.
fn add_one(display_identifier: &str) -> Result<(), String> {
    let display_id =
        display_id_for_uuid(display_identifier).ok_or("display is not among the live displays")?;
    let before = desktop_count(display_identifier)?;

    let opened = open_mission_control();
    let pressed = match opened {
        Ok(()) => press_add_button(display_id),
        Err(reason) => Err(reason),
    };
    let closed = close_mission_control();
    pressed?;
    if !closed {
        return Err("Mission Control did not close".into());
    }

    let expected = before + 1;
    let deadline = Instant::now() + VERIFY_TIMEOUT;
    loop {
        let now = desktop_count(display_identifier)?;
        if now == expected {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "expected {expected} Desktops after pressing \"+\", found {now}"
            ));
        }
        std::thread::sleep(POLL_STEP);
    }
}

fn find_display<'a>(
    spaces: &'a [openlogi_workspaces_core::model::DisplaySpaces],
    display_identifier: &str,
) -> Result<&'a openlogi_workspaces_core::model::DisplaySpaces, String> {
    spaces
        .iter()
        .find(|d| d.display_identifier == display_identifier)
        .ok_or_else(|| format!("no Space list for display {display_identifier}"))
}

fn desktop_count(display_identifier: &str) -> Result<usize, String> {
    let spaces = skylight::read_display_spaces().map_err(|e| e.to_string())?;
    let display = find_display(&spaces, display_identifier)?;
    Ok(display
        .spaces
        .iter()
        .filter(|s| s.kind == SpaceKind::Desktop)
        .count())
}

fn display_id_for_uuid(uuid: &str) -> Option<u32> {
    CGDisplay::active_displays()
        .ok()?
        .into_iter()
        .find(|id| displays::display_uuid(*id).as_deref() == Some(uuid))
}

fn dock_element() -> Option<CFRetained<AXUIElement>> {
    let ns_id = NSString::from_str(DOCK_BUNDLE_ID);
    let running = NSRunningApplication::runningApplicationsWithBundleIdentifier(&ns_id);
    let pid = running.iter().next()?.processIdentifier();
    Some(ax::application_element(pid))
}

fn mission_control_group(dock: &AXUIElement) -> Option<CFRetained<AXUIElement>> {
    child_with_id(dock, "mc")
}

fn mission_control_open() -> bool {
    dock_element()
        .as_deref()
        .and_then(mission_control_group)
        .is_some()
}

/// Start Mission Control through its launcher app and wait for the Dock's "mc" group.
fn open_mission_control() -> Result<(), String> {
    if mission_control_open() {
        return Ok(());
    }
    launch_toggle()?;
    let deadline = Instant::now() + OPEN_TIMEOUT;
    while !mission_control_open() {
        if Instant::now() >= deadline {
            return Err("Mission Control did not open (no Dock \"mc\" group)".into());
        }
        std::thread::sleep(POLL_STEP);
    }
    std::thread::sleep(SETTLE / 2);
    Ok(())
}

/// Close Mission Control: Escape, then the launcher (it toggles), then Escape again.
/// Returns `false` when Mission Control is still open after every attempt.
fn close_mission_control() -> bool {
    if !mission_control_open() {
        return true;
    }
    let attempts: [fn() -> Result<(), String>; 3] =
        [press_escape_pair, launch_toggle, press_escape_pair];
    for attempt in attempts {
        let _ = attempt();
        let deadline = Instant::now() + CLOSE_TIMEOUT;
        while Instant::now() < deadline {
            if !mission_control_open() {
                std::thread::sleep(SETTLE);
                return true;
            }
            std::thread::sleep(POLL_STEP);
        }
    }
    false
}

fn launch_toggle() -> Result<(), String> {
    let status = Command::new("/usr/bin/open")
        .args(["-b", LAUNCHER_BUNDLE_ID])
        .status()
        .map_err(|e| format!("could not run open: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("open -b {LAUNCHER_BUNDLE_ID} exited {status}"))
    }
}

fn press_escape_pair() -> Result<(), String> {
    let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState)
        .map_err(|()| "could not create an event source".to_owned())?;
    for key_down in [true, false] {
        let event = CGEvent::new_keyboard_event(source.clone(), KEY_ESCAPE, key_down)
            .map_err(|()| "could not create an Escape event".to_owned())?;
        event.post(CGEventTapLocation::HID);
    }
    Ok(())
}

/// `AXPress` the "+" button on the Spaces bar of the Mission Control display group
/// whose `AXDisplayID` is `display_id`.
fn press_add_button(display_id: u32) -> Result<(), String> {
    let dock = dock_element().ok_or("the Dock is not running")?;
    let mc = mission_control_group(&dock).ok_or("Mission Control is not open")?;
    let group = descendants_with_id(&mc, "mc.display", 3)
        .into_iter()
        .find(|g| {
            attr_i64(g, &CFString::from_static_str("AXDisplayID"))
                .and_then(|v| u32::try_from(v).ok())
                == Some(display_id)
        })
        .ok_or("no Mission Control display group matches this display")?;
    let add = descendant_with_id(&group, "mc.spaces.add", 6)
        .ok_or("display group has no \"mc.spaces.add\" button")?;
    // SAFETY: `add` is a live AX element retained for this call; AXPress takes no arguments.
    let error = unsafe { add.perform_action(&CFString::from_static_str("AXPress")) };
    if error == AXError::Success {
        Ok(())
    } else {
        Err(format!("AXPress on \"mc.spaces.add\" failed ({error:?})"))
    }
}

fn identifier(el: &AXUIElement) -> Option<String> {
    attr_string(el, &CFString::from_static_str("AXIdentifier"))
}

fn child_with_id(root: &AXUIElement, id: &str) -> Option<CFRetained<AXUIElement>> {
    children(root).find(|c| identifier(c).as_deref() == Some(id))
}

fn descendant_with_id(root: &AXUIElement, id: &str, depth: u8) -> Option<CFRetained<AXUIElement>> {
    descendants_with_id(root, id, depth).into_iter().next()
}

fn descendants_with_id(root: &AXUIElement, id: &str, depth: u8) -> Vec<CFRetained<AXUIElement>> {
    let mut out = Vec::new();
    for child in children(root) {
        if identifier(&child).as_deref() == Some(id) {
            out.push(child.clone());
        }
        if depth > 0 {
            out.extend(descendants_with_id(&child, id, depth - 1));
        }
    }
    out
}
