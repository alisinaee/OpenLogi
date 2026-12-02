//! Accessibility (`AXUIElement`) window scanning, double-pass `WindowMover`,
//! remote AX lookup (`_AXUIElementCreateWithRemoteToken`), and full-screen / raise helpers.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use objc2_application_services::{AXError, AXIsProcessTrusted, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{CFBoolean, CFData, CFRetained, CFString, CFType, CGPoint, CGSize};
use objc2_core_graphics::CGEvent;
use openlogi_inject::macos_platform::{
    app_services_symbol, attr_bool, attr_string, ax_window_id, copy_attr, elements,
};
use openlogi_workspaces_core::model::{Point, Rect, Size};
use openlogi_workspaces_core::profile::WindowResizeLimits;

use crate::platform::StepActionOutcome;

/// Metadata read for one live `AXUIElement` window.
#[derive(Clone, Debug)]
pub struct AxWindowInfo {
    /// Backing `CGWindowID`, if resolved via `_AXUIElementGetWindow`.
    pub window_id: Option<u32>,
    /// Window title (`AXTitle`).
    pub title: String,
    /// `AXRole`.
    pub role: Option<String>,
    /// `AXSubrole`.
    pub subrole: Option<String>,
    /// `AXDocument` URL/path.
    pub document_path: Option<String>,
    /// Current `AXPosition` + `AXSize`.
    pub frame: Option<Rect>,
    /// `AXMinimized`.
    pub is_minimized: bool,
    /// `AXFullScreen`.
    pub is_full_screen: bool,
}

type CreateWithRemoteTokenFn = unsafe extern "C" fn(*const CFData) -> *mut AXUIElement;

static CREATE_WITH_REMOTE_TOKEN: LazyLock<Option<CreateWithRemoteTokenFn>> = LazyLock::new(|| {
    let sym = app_services_symbol(c"_AXUIElementCreateWithRemoteToken")?;
    // SAFETY: `_AXUIElementCreateWithRemoteToken` has the `AXUIElementRef(CFDataRef)` C ABI.
    Some(unsafe { std::mem::transmute::<*mut c_void, CreateWithRemoteTokenFn>(sym) })
});

/// Per-application AX messaging timeout, matching Swift `AXElement.defaultMessagingTimeout`.
const MESSAGING_TIMEOUT_SECS: f32 = 1.0;

/// How long `AXFullScreen` is polled back after a set, and the step between reads.
const FULL_SCREEN_POLL_TIMEOUT: Duration = Duration::from_millis(1500);
const FULL_SCREEN_POLL_STEP: Duration = Duration::from_millis(100);

/// Create the application element for `pid` with a bounded messaging timeout, so one
/// hung app cannot block a restore for the system default.
#[must_use]
pub fn application_element(pid: i32) -> CFRetained<AXUIElement> {
    // SAFETY: `new_application` returns a retained `AXUIElement` for `pid`.
    let app_el = unsafe { AXUIElement::new_application(pid) };
    // SAFETY: `app_el` is a live element; the call only sets its messaging timeout and
    // leaves the element unchanged if it is rejected.
    let _ = unsafe { app_el.set_messaging_timeout(MESSAGING_TIMEOUT_SECS) };
    app_el
}

/// Whether `app_el` answers with `kAXErrorCannotComplete` (hung or timed-out app).
fn app_is_unresponsive(app_el: &AXUIElement) -> bool {
    let mut value: *const CFType = std::ptr::null();
    // SAFETY: `app_el` is a live element, the attribute name is a live `CFString`, and
    // `value` is a writable out-pointer that AX only initializes on success.
    let err = unsafe {
        app_el.copy_attribute_value(
            &CFString::from_static_str("AXRole"),
            NonNull::from(&mut value),
        )
    };
    if let Some(ptr) = NonNull::new(value.cast_mut()) {
        // SAFETY: a successful Copy-rule read hands ownership of `ptr` to this caller.
        drop(unsafe { CFRetained::from_raw(ptr) });
    }
    err == AXError::CannotComplete
}

/// Whether Accessibility trust is currently granted to this process.
#[must_use]
pub fn accessibility_granted() -> bool {
    // SAFETY: `AXIsProcessTrusted` is a pure read-only TCC status query.
    unsafe { AXIsProcessTrusted() }
}

/// Scan all AX windows owned by `pid`.
#[must_use]
pub fn scan_app_windows(pid: i32) -> Vec<AxWindowInfo> {
    let app_el = application_element(pid);
    elements(&app_el, "AXWindows")
        .map(|win| read_ax_window_info(&win))
        .collect()
}

fn read_ax_window_info(win: &AXUIElement) -> AxWindowInfo {
    AxWindowInfo {
        window_id: ax_window_id(win),
        title: attr_string(win, &CFString::from_static_str("AXTitle")).unwrap_or_default(),
        role: attr_string(win, &CFString::from_static_str("AXRole")),
        subrole: attr_string(win, &CFString::from_static_str("AXSubrole")),
        document_path: attr_string(win, &CFString::from_static_str("AXDocument")),
        frame: read_element_frame(win),
        is_minimized: attr_bool(win, &CFString::from_static_str("AXMinimized")).unwrap_or(false),
        is_full_screen: attr_bool(win, &CFString::from_static_str("AXFullScreen")).unwrap_or(false),
    }
}

/// Find the `AXUIElement` matching `(pid, window_id)`, falling back to a remote
/// token probe for off-space windows when `AXWindows` doesn't list it.
#[must_use]
pub fn find_window_element(pid: i32, window_id: u32) -> Option<CFRetained<AXUIElement>> {
    let app_el = application_element(pid);
    for win in elements(&app_el, "AXWindows") {
        if ax_window_id(&win) == Some(window_id) {
            return Some(win);
        }
    }
    remote_window_element(pid, window_id)
}

/// Probe an off-space window via `_AXUIElementCreateWithRemoteToken` (20-byte token:
/// `pid: i32`, `0: i32`, `0x636f_636f: i32` ("coco"), `element_id: u64`).
fn remote_window_element(pid: i32, window_id: u32) -> Option<CFRetained<AXUIElement>> {
    let create_fn = (*CREATE_WITH_REMOTE_TOKEN)?;
    let mut token = [0_u8; 20];
    token[0..4].copy_from_slice(&pid.to_ne_bytes());
    token[4..8].copy_from_slice(&0_i32.to_ne_bytes());
    token[8..12].copy_from_slice(&0x636f_636f_i32.to_ne_bytes());
    let app_el = application_element(pid);

    for element_id in 0_u64..128 {
        token[12..20].copy_from_slice(&element_id.to_ne_bytes());
        let data = CFData::from_bytes(&token);
        // SAFETY: `data` is a live 20-byte CFData; `create_fn` returns a Create-rule AXUIElementRef or null.
        let raw = unsafe { create_fn(std::ptr::from_ref(&*data)) };
        let Some(ptr) = NonNull::new(raw) else {
            // A null token element is normal for ids that are not on screen, but a hung
            // app fails every probe with kAXErrorCannotComplete: stop instead of spending
            // the rest of the 128 timed-out calls.
            if app_is_unresponsive(&app_el) {
                break;
            }
            continue;
        };
        // SAFETY: Create-rule ownership adopted into `CFRetained`.
        let el = unsafe { CFRetained::from_raw(ptr) };
        if ax_window_id(&el) == Some(window_id) {
            return Some(el);
        }
    }
    None
}

/// Read the current global top-left frame of `(pid, window_id)`.
#[must_use]
pub fn read_window_frame(pid: i32, window_id: u32) -> Option<Rect> {
    let win = find_window_element(pid, window_id)?;
    read_element_frame(&win)
}

/// Read current pointer coordinates in global top-left display points.
#[must_use]
pub fn pointer_location() -> Option<Point> {
    let event = CGEvent::new(None)?;
    let loc = CGEvent::location(Some(&event));
    Some(Point::new(loc.x, loc.y))
}

/// Hit-test the top-most Accessibility window `(pid, window_id)` at screen point `(x, y)`.
#[must_use]
pub fn window_at_position(x: f64, y: f64) -> Option<(i32, u32)> {
    // SAFETY: `new_system_wide` creates a retained system-wide `AXUIElement`.
    let system = unsafe { AXUIElement::new_system_wide() };
    let mut raw: *const AXUIElement = std::ptr::null();
    #[expect(
        clippy::cast_possible_truncation,
        reason = "AXUIElementCopyElementAtPosition takes C float coordinates"
    )]
    // SAFETY: `system` is live and `raw` is a writable out-pointer initialized on AXError::Success.
    let err =
        unsafe { system.copy_element_at_position(x as f32, y as f32, NonNull::from(&mut raw)) };
    let ptr = NonNull::new(raw.cast_mut())?;
    // SAFETY: Copy-rule ownership adopted into `CFRetained`.
    let hit = unsafe { CFRetained::from_raw(ptr) };
    if err != AXError::Success {
        return None;
    }

    let win_el = if ax_window_id(&hit).is_some() {
        hit
    } else {
        copy_attr(&hit, &CFString::from_static_str("AXWindow"))?
            .downcast::<AXUIElement>()
            .ok()?
    };
    let window_id = ax_window_id(&win_el)?;
    let mut pid: i32 = 0;
    // SAFETY: `win_el` is a live `AXUIElement` and `&mut pid` is valid.
    let pid_err = unsafe { win_el.pid(NonNull::from(&mut pid)) };
    (pid_err == AXError::Success && pid > 0).then_some((pid, window_id))
}

/// Read `AXMinimumSize` and `AXMaximumSize` for `(pid, window_id)` if the app exposes them.
#[must_use]
pub fn read_resize_limits(pid: i32, window_id: u32) -> Option<WindowResizeLimits> {
    let win = find_window_element(pid, window_id)?;
    let min_size = read_ax_size(&win, "AXMinimumSize");
    let max_size = read_ax_size(&win, "AXMaximumSize");
    (min_size.is_some() || max_size.is_some()).then_some(WindowResizeLimits {
        min_size,
        max_size,
        ..Default::default()
    })
}

fn read_ax_size(win: &AXUIElement, attr: &'static str) -> Option<Size> {
    let size_val = copy_attr(win, &CFString::from_static_str(attr))?
        .downcast::<AXValue>()
        .ok()?;
    let mut size = CGSize::ZERO;
    // SAFETY: `size` is a live `CGSize` matching `AXValueType::CGSize`.
    let got = unsafe {
        size_val.value(
            AXValueType::CGSize,
            NonNull::from(&mut size).cast::<c_void>(),
        )
    };
    (got && size.width > 0.0 && size.height > 0.0).then_some(Size::new(size.width, size.height))
}

fn read_element_frame(win: &AXUIElement) -> Option<Rect> {
    let pos_val = copy_attr(win, &CFString::from_static_str("AXPosition"))?
        .downcast::<AXValue>()
        .ok()?;
    let size_val = copy_attr(win, &CFString::from_static_str("AXSize"))?
        .downcast::<AXValue>()
        .ok()?;

    let mut point = CGPoint::ZERO;
    let mut size = CGSize::ZERO;
    // SAFETY: `point` and `size` match `AXValueType::CGPoint` and `AXValueType::CGSize`.
    let got_pos = unsafe {
        pos_val.value(
            AXValueType::CGPoint,
            NonNull::from(&mut point).cast::<c_void>(),
        )
    };
    // SAFETY: `size` is a live `CGSize` matching `AXValueType::CGSize`.
    let got_size = unsafe {
        size_val.value(
            AXValueType::CGSize,
            NonNull::from(&mut size).cast::<c_void>(),
        )
    };
    (got_pos && got_size).then_some(Rect::new(point.x, point.y, size.width, size.height))
}

/// Move and resize a window using the double-pass strategy (size → position → size)
/// with temporary `AXEnhancedUserInterface` suspension for Electron/browser apps.
#[must_use]
pub fn place_window(
    pid: i32,
    window_id: u32,
    target_frame: Rect,
    unminimize: bool,
) -> StepActionOutcome {
    let Some(win) = find_window_element(pid, window_id) else {
        return StepActionOutcome::Skipped(format!(
            "window {window_id} not accessible via AX (possibly in another Stage Manager stage)"
        ));
    };

    let app_el = application_element(pid);
    let eui_attr = CFString::from_static_str("AXEnhancedUserInterface");
    let was_eui = attr_bool(&app_el, &eui_attr).unwrap_or(false);
    if was_eui {
        let _ = set_bool_attr(&app_el, &eui_attr, false);
    }

    if unminimize {
        let _ = set_bool_attr(&win, &CFString::from_static_str("AXMinimized"), false);
    }

    // Pass 1: size, then position, then size again so cross-display bounds clamping
    // does not leave the window stuck at the old display's dimensions.
    let _ = set_size(&win, target_frame.width, target_frame.height);
    let pos_err = set_position(&win, target_frame.x, target_frame.y);
    let size_err = set_size(&win, target_frame.width, target_frame.height);

    if was_eui {
        let _ = set_bool_attr(&app_el, &eui_attr, true);
    }

    if pos_err != AXError::Success && size_err != AXError::Success {
        return StepActionOutcome::Failed(format!(
            "AX placement failed (pos={pos_err:?}, size={size_err:?})"
        ));
    }

    // A failed read-back means the placement is unverified, not that it landed
    // on `target_frame`; report success without a frame rather than inventing one.
    match read_element_frame(&win) {
        Some(observed) => StepActionOutcome::ok_frame(observed),
        None => StepActionOutcome::ok(),
    }
}

/// Toggle native full-screen mode on `(pid, window_id)`.
#[must_use]
pub fn set_full_screen(pid: i32, window_id: u32, full_screen: bool) -> StepActionOutcome {
    let Some(win) = find_window_element(pid, window_id) else {
        return StepActionOutcome::Skipped(format!("window {window_id} not accessible via AX"));
    };
    let err = set_bool_attr(
        &win,
        &CFString::from_static_str("AXFullScreen"),
        full_screen,
    );
    if err != AXError::Success {
        return StepActionOutcome::Failed(format!("AXFullScreen set failed ({err:?})"));
    }
    // The set can be accepted and then ignored (e.g. the app refuses the transition),
    // so confirm the state actually reads back as requested.
    if confirm_full_screen(&win, full_screen) {
        StepActionOutcome::ok()
    } else {
        StepActionOutcome::Failed(format!(
            "AXFullScreen did not read back as {full_screen} within {} ms",
            FULL_SCREEN_POLL_TIMEOUT.as_millis()
        ))
    }
}

/// Poll `AXFullScreen` until it reads `want` or the poll timeout elapses.
fn confirm_full_screen(win: &AXUIElement, want: bool) -> bool {
    let deadline = Instant::now() + FULL_SCREEN_POLL_TIMEOUT;
    loop {
        if attr_bool(win, &CFString::from_static_str("AXFullScreen")) == Some(want) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(FULL_SCREEN_POLL_STEP);
    }
}

/// Timeout after activating a strip-stage application before giving up on AX placement
/// (calibrated to Phase 0 Q5 max `76 ms` with scheduling slack).
const STAGE_ACTIVATE_TIMEOUT: Duration = Duration::from_millis(250);
const STAGE_ACTIVATE_POLL: Duration = Duration::from_millis(20);

/// Raise `(pid, window_id)` via `AXRaise`. Under Stage Manager, strip-window raise
/// failures are reported as `Skipped` rather than fatal errors.
#[must_use]
pub fn raise_window(pid: i32, window_id: u32) -> StepActionOutcome {
    let Some(win) = find_window_element(pid, window_id) else {
        return StepActionOutcome::Skipped(format!("window {window_id} not accessible via AX"));
    };
    // SAFETY: `win` and the static `CFString` are live valid objects.
    let err = unsafe { win.perform_action(&CFString::from_static_str("AXRaise")) };
    if err == AXError::Success {
        return StepActionOutcome::ok();
    }
    if super::stage_manager::is_enabled() == Some(true)
        && matches!(
            err,
            AXError::ActionUnsupported
                | AXError::CannotComplete
                | AXError::AttributeUnsupported
                | AXError::Failure
        )
    {
        return StepActionOutcome::Skipped(format!(
            "AXRaise skipped under Stage Manager ({err:?})"
        ));
    }
    StepActionOutcome::Failed(format!("AXRaise failed ({err:?})"))
}

/// Activate `pid` (promoting a Stage Manager strip stage out of the strip) and place `window_id`
/// within `STAGE_ACTIVATE_TIMEOUT`. Returns `Skipped` if still unreachable after the budget.
#[must_use]
pub fn activate_and_place_window(
    pid: i32,
    window_id: u32,
    target_frame: Rect,
    unminimize: bool,
) -> StepActionOutcome {
    if !super::app_launcher::activate_pid(pid) {
        return StepActionOutcome::Skipped(format!(
            "could not activate pid {pid} for strip window {window_id}"
        ));
    }
    let deadline = Instant::now() + STAGE_ACTIVATE_TIMEOUT;
    loop {
        let outcome = place_window(pid, window_id, target_frame, unminimize);
        if matches!(outcome, StepActionOutcome::Ok { .. }) {
            return outcome;
        }
        if Instant::now() >= deadline {
            return StepActionOutcome::Skipped(format!(
                "window {window_id} stayed unreachable within {} ms after Stage Manager activation",
                STAGE_ACTIVATE_TIMEOUT.as_millis()
            ));
        }
        std::thread::sleep(STAGE_ACTIVATE_POLL);
    }
}

fn set_position(win: &AXUIElement, x: f64, y: f64) -> AXError {
    let pt = CGPoint::new(x, y);
    // SAFETY: `pt` is a live `CGPoint` matching `AXValueType::CGPoint`.
    let Some(val) = (unsafe { AXValue::new(AXValueType::CGPoint, NonNull::from(&pt).cast()) })
    else {
        return AXError::Failure;
    };
    let cf: &CFType = &val;
    // SAFETY: `win`, attribute name, and `cf` are valid live objects.
    unsafe { win.set_attribute_value(&CFString::from_static_str("AXPosition"), cf) }
}

fn set_size(win: &AXUIElement, w: f64, h: f64) -> AXError {
    let sz = CGSize::new(w, h);
    // SAFETY: `sz` is a live `CGSize` matching `AXValueType::CGSize`.
    let Some(val) = (unsafe { AXValue::new(AXValueType::CGSize, NonNull::from(&sz).cast()) })
    else {
        return AXError::Failure;
    };
    let cf: &CFType = &val;
    // SAFETY: `win`, attribute name, and `cf` are valid live objects.
    unsafe { win.set_attribute_value(&CFString::from_static_str("AXSize"), cf) }
}

fn set_bool_attr(el: &AXUIElement, attr: &CFString, value: bool) -> AXError {
    let b = CFBoolean::new(value);
    let cf: &CFType = b;
    // SAFETY: `el`, `attr`, and `cf` are valid live objects.
    unsafe { el.set_attribute_value(attr, cf) }
}
