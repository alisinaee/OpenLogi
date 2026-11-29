//! Pure Spaces management models: 4-method `SpaceMover` fallback order,
//! Mission Control safety refusals, Space order drift detection (ignoring
//! full-screen Spaces), and `PinMatcher` with 10-second manual quiet period.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::model::{DisplaySpaces, SpaceKind};
use crate::restore::LiveWindow;

/// Hard cap on how many missing macOS Desktops a single restore may create.
pub const MAX_DESKTOPS_PER_RESTORE: u32 = 8;
/// Quiet period (10 seconds) after a user manually moves a window during which
/// `PinWatcher` will not fight the user's drag.
pub const MANUAL_QUIET_PERIOD_MS: i64 = 10_000;

/// Ordered private-SPI methods attempted by `SpaceMover` on macOS 14.5–26+.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MoveMethod {
    /// Exported `SLSPerformAsynchronousBridgedWindowManagementOperation`.
    BridgedExported,
    /// Unexported C++ symbol or ObjC `-[… performWithWMBridgeDelegate]` on arm64e.
    BridgedScanned,
    /// `SLSSpaceSetCompatID` + `SLSSetWindowListWorkspace` (`0x79616265`).
    CompatId,
    /// Legacy `SLSMoveWindowsToManagedSpace`.
    Legacy,
}

impl MoveMethod {
    /// Canonical fallback order tried until `SLSCopySpacesForWindows` read-back confirms.
    pub const FALLBACK_ORDER: [Self; 4] = [
        Self::BridgedExported,
        Self::BridgedScanned,
        Self::CompatId,
        Self::Legacy,
    ];
}

/// Diagnostic record of one `SpaceMover` method attempt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MethodAttempt {
    /// Method tried.
    pub method: MoveMethod,
    /// Whether read-back verified the window landed on the target Space.
    pub succeeded: bool,
    /// Optional error or diagnostic remark.
    pub detail: Option<String>,
}

/// Complete outcome of moving one window across Spaces.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveOutcome {
    /// Window ID moved.
    pub window_id: u32,
    /// Target Space ID.
    pub target_space_id: u64,
    /// Whether `SLSCopySpacesForWindows` read-back verified the move.
    pub verified: bool,
    /// Whether AppKit was initialized when the move was attempted.
    pub app_kit_ready: bool,
    /// Ordered attempts made.
    pub attempts: Vec<MethodAttempt>,
}

/// Reason Mission Control AX refuses to delete a Space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MissionControlRefusal {
    /// Target Space is the only Desktop remaining on its display.
    LastDesktopOnDisplay,
    /// Target Space is a native full-screen Space (cannot be deleted as a Desktop).
    FullScreenSpace,
    /// Target Desktop still hosts live windows.
    HasBlockingWindows(usize),
}

/// Check whether removing `target_space_id` from `display_spaces` must be refused.
#[must_use]
pub fn mission_control_remove_refusal(
    display_spaces: &DisplaySpaces,
    target_space_id: u64,
    live_windows: &[LiveWindow],
) -> Option<MissionControlRefusal> {
    let target = display_spaces
        .spaces
        .iter()
        .find(|s| s.id == target_space_id)?;
    if target.kind != SpaceKind::Desktop {
        return Some(MissionControlRefusal::FullScreenSpace);
    }
    let desktop_count = display_spaces
        .spaces
        .iter()
        .filter(|s| s.kind == SpaceKind::Desktop)
        .count();
    if desktop_count <= 1 {
        return Some(MissionControlRefusal::LastDesktopOnDisplay);
    }
    let blocking = live_windows
        .iter()
        .filter(|w| w.space_ids.contains(&target_space_id))
        .count();
    if blocking > 0 {
        return Some(MissionControlRefusal::HasBlockingWindows(blocking));
    }
    None
}

/// Recorded Desktop UUID order for one display (used by Space Guard).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceOrderBaseline {
    /// Display identifier (`"Main"` or UUID).
    pub display_identifier: String,
    /// Ordered Desktop Space UUIDs (full-screen Spaces excluded).
    pub desktop_uuids: Vec<String>,
}

/// Detected Space order drift on one display.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceDrift {
    /// Display identifier that drifted.
    pub display_identifier: String,
    /// Expected Desktop UUID order.
    pub expected: Vec<String>,
    /// Currently observed Desktop UUID order.
    pub observed: Vec<String>,
}

/// Extract ordered Desktop UUIDs for each display, ignoring `SpaceKind::Fullscreen`.
#[must_use]
pub fn capture_space_order_baselines(live_spaces: &[DisplaySpaces]) -> Vec<SpaceOrderBaseline> {
    live_spaces
        .iter()
        .map(|ds| SpaceOrderBaseline {
            display_identifier: ds.display_identifier.clone(),
            desktop_uuids: ds
                .spaces
                .iter()
                .filter(|s| s.kind == SpaceKind::Desktop)
                .map(|s| s.uuid.clone())
                .collect(),
        })
        .collect()
}

/// Compare `baselines` against `live_spaces`, ignoring full-screen Spaces so
/// entering full-screen never triggers a false-positive drift alert.
#[must_use]
pub fn detect_space_order_drift(
    baselines: &[SpaceOrderBaseline],
    live_spaces: &[DisplaySpaces],
) -> Vec<SpaceDrift> {
    let mut drifts = Vec::new();
    for base in baselines {
        let Some(live) = live_spaces.iter().find(|d| {
            d.display_identifier
                .eq_ignore_ascii_case(&base.display_identifier)
        }) else {
            continue;
        };
        let observed: Vec<String> = live
            .spaces
            .iter()
            .filter(|s| s.kind == SpaceKind::Desktop)
            .map(|s| s.uuid.clone())
            .collect();
        if observed.len() == base.desktop_uuids.len() && observed != base.desktop_uuids {
            drifts.push(SpaceDrift {
                display_identifier: base.display_identifier.clone(),
                expected: base.desktop_uuids.clone(),
                observed,
            });
        }
    }
    drifts
}

/// Target Space for a [`PinRule`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PinTarget {
    /// Pin to 1-based Desktop `number` on `display_uuid` (or main display when `None`).
    Desktop {
        /// Optional display UUID.
        display_uuid: Option<String>,
        /// 1-based Desktop number.
        number: u32,
    },
    /// Assign to all Desktops.
    AllDesktops,
}

/// Automatic Space-pinning rule evaluated when a new window appears.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinRule {
    /// Stable rule UUID.
    pub id: Uuid,
    /// Target bundle ID (case-insensitive).
    pub bundle_id: String,
    /// Optional case-insensitive title substring filter.
    pub title_contains: Option<String>,
    /// Target Desktop placement.
    pub target: PinTarget,
    /// Whether this rule is active.
    pub enabled: bool,
}

/// Mutable per-session state preventing `PinWatcher` from fighting manual drags.
#[derive(Clone, Debug, Default)]
pub struct PinHistory {
    /// Windows already auto-pinned once in this session.
    pub already_moved: HashSet<u32>,
    /// Timestamp (ms) of the last manual user move per window ID.
    pub manual_move_times_ms: HashMap<u32, i64>,
}

/// Decision produced by [`decide_pin`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinDecision {
    /// Move the window onto the resolved `target_space_id`.
    MoveToSpace(u64),
    /// Do not move the window.
    Skip(&'static str),
}

/// Decide whether `window` should be auto-pinned to a Desktop Space.
#[must_use]
pub fn decide_pin(
    window: &LiveWindow,
    rules: &[PinRule],
    live_spaces: &[DisplaySpaces],
    history: &PinHistory,
    now_ms: i64,
) -> PinDecision {
    if history.already_moved.contains(&window.window_id) {
        return PinDecision::Skip("already pinned once");
    }
    if let Some(&last_manual) = history.manual_move_times_ms.get(&window.window_id)
        && now_ms.saturating_sub(last_manual) < MANUAL_QUIET_PERIOD_MS
    {
        return PinDecision::Skip("within manual quiet period");
    }
    let Some(bid) = window.app.bundle_id.as_deref() else {
        return PinDecision::Skip("missing bundle id");
    };
    for rule in rules {
        if !rule.enabled || !rule.bundle_id.eq_ignore_ascii_case(bid) {
            continue;
        }
        if let Some(sub) = rule.title_contains.as_deref()
            && !sub.is_empty()
        {
            let matched = window
                .title
                .as_deref()
                .is_some_and(|t| t.to_ascii_lowercase().contains(&sub.to_ascii_lowercase()));
            if !matched {
                continue;
            }
        }
        if let PinTarget::Desktop {
            display_uuid,
            number,
        } = &rule.target
            && let Some(target_space_id) =
                resolve_desktop_space(live_spaces, display_uuid.as_deref(), *number)
        {
            if window.space_ids.contains(&target_space_id) {
                return PinDecision::Skip("already on target desktop");
            }
            return PinDecision::MoveToSpace(target_space_id);
        }
    }
    PinDecision::Skip("no matching rule")
}

fn resolve_desktop_space(
    live_spaces: &[DisplaySpaces],
    display_uuid: Option<&str>,
    number: u32,
) -> Option<u64> {
    let ds = if let Some(uuid) = display_uuid {
        live_spaces
            .iter()
            .find(|d| d.display_identifier.eq_ignore_ascii_case(uuid))
            .or_else(|| live_spaces.first())?
    } else {
        live_spaces.first()?
    };
    let mut idx = 0_u32;
    for sp in &ds.spaces {
        if sp.kind == SpaceKind::Desktop {
            idx += 1;
            if idx == number {
                return Some(sp.id);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AppRef, Rect, SpaceInfo};

    fn sample_spaces() -> DisplaySpaces {
        DisplaySpaces {
            display_identifier: "MAIN".to_owned(),
            display_name: None,
            current_space_id: 10,
            spaces: vec![
                SpaceInfo {
                    id: 10,
                    uuid: "U1".to_owned(),
                    kind: SpaceKind::Desktop,
                    index: 0,
                    is_current: true,
                    full_screen_owner_pid: None,
                    full_screen_window_ids: Vec::new(),
                    owner_app_names: Vec::new(),
                },
                SpaceInfo {
                    id: 20,
                    uuid: "U2".to_owned(),
                    kind: SpaceKind::Desktop,
                    index: 1,
                    is_current: false,
                    full_screen_owner_pid: None,
                    full_screen_window_ids: Vec::new(),
                    owner_app_names: Vec::new(),
                },
                SpaceInfo {
                    id: 30,
                    uuid: "FS1".to_owned(),
                    kind: SpaceKind::Fullscreen,
                    index: 2,
                    is_current: false,
                    full_screen_owner_pid: Some(1),
                    full_screen_window_ids: vec![99],
                    owner_app_names: vec!["Safari".to_owned()],
                },
            ],
        }
    }

    #[test]
    fn mission_control_refuses_fullscreen_and_blocking_windows() {
        let ds = sample_spaces();
        assert_eq!(
            mission_control_remove_refusal(&ds, 30, &[]),
            Some(MissionControlRefusal::FullScreenSpace)
        );
        let win = LiveWindow {
            window_id: 1,
            pid: 10,
            app: AppRef::new(Some("com.apple.Safari"), "Safari"),
            title: None,
            document_path: None,
            index_in_app: 0,
            frame: Rect::new(0.0, 0.0, 800.0, 600.0),
            space_ids: vec![20],
            display_uuid: Some("MAIN".to_owned()),
            is_minimized: false,
            is_full_screen: false,
        };
        assert_eq!(
            mission_control_remove_refusal(&ds, 20, &[win]),
            Some(MissionControlRefusal::HasBlockingWindows(1))
        );
        assert_eq!(mission_control_remove_refusal(&ds, 20, &[]), None);
    }

    #[test]
    fn space_order_drift_ignores_fullscreen_spaces() {
        let ds = sample_spaces();
        let baselines = capture_space_order_baselines(std::slice::from_ref(&ds));
        // Same desktop order even with fullscreen space present -> no drift.
        assert!(detect_space_order_drift(&baselines, std::slice::from_ref(&ds)).is_empty());

        // Swap U1 and U2 -> drift detected.
        let mut swapped = ds;
        swapped.spaces.swap(0, 1);
        let drifts = detect_space_order_drift(&baselines, &[swapped]);
        assert_eq!(drifts.len(), 1);
        assert_eq!(drifts[0].observed, vec!["U2", "U1"]);
    }

    #[test]
    fn pin_matcher_enforces_manual_quiet_period_and_pins_once() {
        let ds = sample_spaces();
        let rule = PinRule {
            id: Uuid::nil(),
            bundle_id: "com.apple.Safari".to_owned(),
            title_contains: None,
            target: PinTarget::Desktop {
                display_uuid: None,
                number: 2,
            },
            enabled: true,
        };
        let win = LiveWindow {
            window_id: 55,
            pid: 10,
            app: AppRef::new(Some("com.apple.Safari"), "Safari"),
            title: Some("Docs".to_owned()),
            document_path: None,
            index_in_app: 0,
            frame: Rect::new(0.0, 0.0, 800.0, 600.0),
            space_ids: vec![10],
            display_uuid: Some("MAIN".to_owned()),
            is_minimized: false,
            is_full_screen: false,
        };
        let mut hist = PinHistory::default();
        hist.manual_move_times_ms.insert(55, 5_000);
        // Within 10s quiet period -> skip.
        assert_eq!(
            decide_pin(
                &win,
                std::slice::from_ref(&rule),
                std::slice::from_ref(&ds),
                &hist,
                10_000
            ),
            PinDecision::Skip("within manual quiet period")
        );
        // Past 10s quiet period -> move to space 20.
        assert_eq!(
            decide_pin(
                &win,
                std::slice::from_ref(&rule),
                std::slice::from_ref(&ds),
                &hist,
                20_000
            ),
            PinDecision::MoveToSpace(20)
        );
        // Already moved once -> skip.
        hist.already_moved.insert(55);
        assert_eq!(
            decide_pin(&win, &[rule], &[ds], &hist, 30_000),
            PinDecision::Skip("already pinned once")
        );
    }
}
