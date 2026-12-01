//! Pure Virtual Workspaces planner (`HideApp` / `CornerPark` / `Mixed` mode),
//! crash-recovery `HiddenWindowRecord`, and 3-finger trackpad `SwipeRecognizer`.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::model::{Point, Rect};
use crate::restore::LiveWindow;

/// How windows belonging to inactive virtual workspaces are hidden.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum HideMethod {
    /// Hide entire applications when all their windows leave the active workspace.
    HideApp,
    /// Move inactive windows to an off-screen corner parking coordinate.
    CornerPark,
    /// Hide whole apps when all their windows leave; corner-park split apps.
    #[default]
    Mixed,
}

/// Crash-recovery journal entry persisted atomically BEFORE parking a window.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HiddenWindowRecord {
    /// Window server `CGWindowID`.
    pub window_id: u32,
    /// Owning process ID.
    pub pid: i32,
    /// Optional owning bundle ID.
    pub bundle_id: Option<String>,
    /// Original global top-left frame before parking.
    pub original_frame: Rect,
    /// 1-based virtual workspace index that owns this window.
    pub workspace_index: u32,
}

/// Deterministic plan emitted by [`plan_virtual_switch`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VirtualSwitchPlan {
    /// Bundle IDs of apps to hide wholesale.
    pub hide_apps: Vec<String>,
    /// Individual windows to corner-park (with original frames for recovery).
    pub park_windows: Vec<HiddenWindowRecord>,
    /// Previously parked windows to restore to their original frames.
    pub restore_windows: Vec<HiddenWindowRecord>,
    /// Target parking origin point.
    pub park_point: Point,
}

/// Plan a switch from `from_ws` to `to_ws` given per-window workspace assignments.
#[must_use]
pub fn plan_virtual_switch(
    from_ws: u32,
    to_ws: u32,
    method: HideMethod,
    assignments: &BTreeMap<u32, u32>,
    live_windows: &[LiveWindow],
    hidden_records: &[HiddenWindowRecord],
    park_point: Point,
) -> VirtualSwitchPlan {
    let mut plan = VirtualSwitchPlan {
        park_point,
        ..VirtualSwitchPlan::default()
    };
    if from_ws == to_ws {
        return plan;
    }

    // Group leaving windows by bundle_id to decide HideApp vs CornerPark in Mixed mode.
    let mut leaving: Vec<&LiveWindow> = Vec::new();
    let mut staying_bundles: BTreeSet<String> = BTreeSet::new();
    for win in live_windows {
        let ws = assignments.get(&win.window_id).copied().unwrap_or(from_ws);
        if ws == to_ws {
            if let Some(bid) = win.app.bundle_id.as_deref() {
                staying_bundles.insert(bid.to_ascii_lowercase());
            }
        } else if ws == from_ws {
            leaving.push(win);
        }
    }

    let mut hidden_bundles: BTreeSet<String> = BTreeSet::new();
    for win in leaving {
        let bid_lower = win.app.bundle_id.as_deref().map(str::to_ascii_lowercase);
        let can_hide_app = matches!(method, HideMethod::HideApp | HideMethod::Mixed)
            && bid_lower
                .as_deref()
                .is_some_and(|b| !staying_bundles.contains(b));

        if can_hide_app
            && let Some(bid) = win.app.bundle_id.clone()
            && hidden_bundles.insert(bid.to_ascii_lowercase())
        {
            plan.hide_apps.push(bid);
        } else if !matches!(method, HideMethod::HideApp) {
            plan.park_windows.push(HiddenWindowRecord {
                window_id: win.window_id,
                pid: win.pid,
                bundle_id: win.app.bundle_id.clone(),
                original_frame: win.frame,
                workspace_index: from_ws,
            });
        }
    }

    for rec in hidden_records {
        if rec.workspace_index == to_ws {
            plan.restore_windows.push(rec.clone());
        }
    }

    plan
}

/// Horizontal trackpad swipe direction recognized by [`SwipeRecognizer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SwipeDirection {
    /// Swiped left (previous/next depending on natural scrolling).
    Left,
    /// Swiped right.
    Right,
}

/// One aggregated multitouch delta sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwipeFrame {
    /// Active touching fingers (`3+` required for workspace switch).
    pub finger_count: u8,
    /// Average horizontal delta in normalized trackpad units.
    pub avg_dx: f64,
    /// Average vertical delta in normalized trackpad units.
    pub avg_dy: f64,
}

/// Stateful 3+ finger horizontal swipe recognizer that rejects 2-finger scrolling
/// and vertical/diagonal trajectories.
#[derive(Clone, Debug)]
pub struct SwipeRecognizer {
    min_fingers: u8,
    threshold: f64,
    accum_x: f64,
    accum_y: f64,
    armed: bool,
}

impl SwipeRecognizer {
    /// Create a recognizer requiring `min_fingers` (at least 3) and horizontal `threshold`.
    #[must_use]
    pub const fn new(min_fingers: u8, threshold: f64) -> Self {
        Self {
            min_fingers: if min_fingers < 3 { 3 } else { min_fingers },
            threshold,
            accum_x: 0.0,
            accum_y: 0.0,
            armed: true,
        }
    }

    /// Feed a multitouch frame; returns `Some(SwipeDirection)` once per gesture.
    pub fn ingest(&mut self, frame: SwipeFrame, natural: bool) -> Option<SwipeDirection> {
        if frame.finger_count < self.min_fingers {
            self.accum_x = 0.0;
            self.accum_y = 0.0;
            self.armed = true;
            return None;
        }
        if !self.armed {
            return None;
        }
        self.accum_x += frame.avg_dx;
        self.accum_y += frame.avg_dy;

        // Reject vertical / diagonal scroll trajectories.
        if self.accum_y.abs() > self.accum_x.abs() * 0.8 && self.accum_y.abs() > 0.02 {
            self.armed = false;
            return None;
        }

        if self.accum_x.abs() >= self.threshold {
            self.armed = false;
            let raw_right = self.accum_x > 0.0;
            let effective_right = if natural { !raw_right } else { raw_right };
            return Some(if effective_right {
                SwipeDirection::Right
            } else {
                SwipeDirection::Left
            });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AppRef;

    fn win(wid: u32, bid: &str) -> LiveWindow {
        LiveWindow {
            window_id: wid,
            pid: 100,
            app: AppRef::new(Some(bid), bid),
            title: None,
            document_path: None,
            index_in_app: 0,
            frame: Rect::new(100.0, 100.0, 800.0, 600.0),
            space_ids: vec![1],
            display_uuid: Some("MAIN".to_owned()),
            is_minimized: false,
            is_full_screen: false,
            is_on_screen: true,
            is_app_hidden: false,
            is_strip_thumbnail: false,
            is_in_stage_strip: false,
            stage: None,
            server_bounds: None,
        }
    }

    #[test]
    fn mixed_mode_hides_whole_app_and_parks_split_app() {
        let windows = vec![
            win(1, "com.apple.Safari"),
            win(2, "com.apple.Terminal"),
            win(3, "com.apple.Terminal"),
        ];
        // Safari only on WS 1 -> HideApp; Terminal split across WS 1 and WS 2 -> CornerPark wid 2.
        let mut assign = BTreeMap::new();
        assign.insert(1, 1);
        assign.insert(2, 1);
        assign.insert(3, 2);
        let plan = plan_virtual_switch(
            1,
            2,
            HideMethod::Mixed,
            &assign,
            &windows,
            &[],
            Point::new(1439.0, 899.0),
        );
        assert_eq!(plan.hide_apps, vec!["com.apple.Safari"]);
        assert_eq!(plan.park_windows.len(), 1);
        assert_eq!(plan.park_windows[0].window_id, 2);
    }

    #[test]
    fn swipe_recognizer_rejects_two_finger_and_vertical_and_flips_natural() {
        let mut rec = SwipeRecognizer::new(3, 0.25);
        // 2-finger swipe ignored.
        assert_eq!(
            rec.ingest(
                SwipeFrame {
                    finger_count: 2,
                    avg_dx: 0.5,
                    avg_dy: 0.0
                },
                false
            ),
            None
        );
        // 3-finger vertical scroll ignored.
        assert_eq!(
            rec.ingest(
                SwipeFrame {
                    finger_count: 3,
                    avg_dx: 0.02,
                    avg_dy: 0.3
                },
                false
            ),
            None
        );
        // Lift fingers to re-arm, then 3-finger right swipe with natural=true -> Left.
        let _ = rec.ingest(
            SwipeFrame {
                finger_count: 0,
                avg_dx: 0.0,
                avg_dy: 0.0,
            },
            true,
        );
        assert_eq!(
            rec.ingest(
                SwipeFrame {
                    finger_count: 3,
                    avg_dx: 0.3,
                    avg_dy: 0.0
                },
                true
            ),
            Some(SwipeDirection::Left)
        );
    }
}
