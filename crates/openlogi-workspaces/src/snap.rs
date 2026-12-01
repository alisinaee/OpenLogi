//! Host runtime for Snap-on-Drag overlay publishing and frontmost window
//! snap / size-cycle / cross-display movement.

use std::sync::{Arc, Mutex, PoisonError};

use openlogi_core::workspaces::{DisplayDirection, WindowSizeDirection};
use openlogi_workspaces_core::layout::{
    LayoutPreset, SnapCommand, SnapController, SnapOverlayState, ZoneLayout,
};
use openlogi_workspaces_core::model::{DisplayIdentity, Point, Rect};
use openlogi_workspaces_core::placement::{move_frame_to_display, next_size_cycle_frame};
use openlogi_workspaces_core::wire::WorkspaceError;
use tokio::sync::watch;
use uuid::Uuid;

use crate::platform::{StepActionOutcome, WorkspacePlatform};

/// Coordinates snap-on-drag gestures and frontmost window geometry controls.
pub struct SnapRuntime {
    platform: Arc<dyn WorkspacePlatform>,
    controller: Mutex<SnapController>,
    /// The drag threshold the controller was built with, to skip rebuilding it.
    min_drag_distance_px: Mutex<f64>,
    layout: Mutex<ZoneLayout>,
    overlay_tx: watch::Sender<Option<SnapOverlayState>>,
}

impl SnapRuntime {
    /// Create a snap runtime with a default Halves layout and 12pt drag threshold.
    #[must_use]
    pub fn new(platform: Arc<dyn WorkspacePlatform>) -> Self {
        let (overlay_tx, _) = watch::channel(None);
        Self {
            platform,
            controller: Mutex::new(SnapController::new(12.0)),
            min_drag_distance_px: Mutex::new(12.0),
            layout: Mutex::new(ZoneLayout::from_preset(
                Uuid::nil(),
                LayoutPreset::Halves,
                "Halves",
                None,
                8.0,
            )),
            overlay_tx,
        }
    }

    /// Subscribe to live click-through Snap HUD updates.
    #[must_use]
    pub fn subscribe_overlay(&self) -> watch::Receiver<Option<SnapOverlayState>> {
        self.overlay_tx.subscribe()
    }

    /// Set the pointer travel (in points) before a press counts as a drag.
    ///
    /// Rebuilding the controller restarts its gesture IDs, so this must only be
    /// called between gestures: the caller ends any open gesture first.
    pub fn set_minimum_drag_distance_px(&self, px: f64) {
        let mut current = self
            .min_drag_distance_px
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if (*current - px).abs() < f64::EPSILON {
            return;
        }
        *current = px;
        *self
            .controller
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = SnapController::new(px);
    }

    /// Set the gap (in points) between adjacent zones of the active layout.
    pub fn set_gap_px(&self, gap: u16) {
        self.layout
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .gap = f64::from(gap);
    }

    /// Replace the active [`ZoneLayout`].
    pub fn set_layout(&self, layout: ZoneLayout) {
        *self.layout.lock().unwrap_or_else(PoisonError::into_inner) = layout;
    }

    /// Current active [`ZoneLayout`].
    #[must_use]
    pub fn layout(&self) -> ZoneLayout {
        self.layout
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Forward a pointer-down event and return the monotonic gesture ID.
    #[must_use]
    pub fn on_mouse_down(&self, point: Point, modifier_held: bool) -> u64 {
        self.controller
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .mouse_down(point, modifier_held)
    }

    /// Forward a pointer-dragged event and publish HUD updates.
    pub fn on_mouse_dragged(
        &self,
        gesture_id: u64,
        point: Point,
        modifier_held: bool,
        display: &DisplayIdentity,
    ) {
        let layout = self.layout();
        let cmd = self
            .controller
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .mouse_dragged(gesture_id, point, modifier_held, display, &layout);
        match cmd {
            SnapCommand::ShowOverlay(state) => {
                let _ = self.overlay_tx.send(Some(state));
            }
            SnapCommand::HideOverlay => {
                let _ = self.overlay_tx.send(None);
            }
            SnapCommand::None | SnapCommand::SnapWindow { .. } => {}
        }
    }

    /// Finish a drag gesture; snaps `(pid, window_id)` if a zone was highlighted.
    pub fn on_mouse_up(&self, gesture_id: u64, pid: i32, window_id: u32) -> Option<Rect> {
        let cmd = self
            .controller
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .mouse_up(gesture_id);
        let _ = self.overlay_tx.send(None);
        if let SnapCommand::SnapWindow { frame, .. } = cmd {
            let _ = self.platform.place_window(pid, window_id, frame, false);
            return Some(frame);
        }
        None
    }

    /// Snap the frontmost live window into `zone_index` of the active layout.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if no live window or matching zone exists.
    pub fn snap_frontmost_to_zone(&self, zone_index: u16) -> Result<Rect, WorkspaceError> {
        let displays = self
            .platform
            .live_displays()
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
        let windows = self
            .platform
            .live_windows()
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
        let front = windows
            .first()
            .ok_or_else(|| WorkspaceError::NotFound("no live window to snap".into()))?;
        let display = display_for_frame(&displays, front.frame)
            .ok_or_else(|| WorkspaceError::NotFound("no connected display".into()))?;
        let layout = self.layout();
        let target = layout
            .zone_rect(zone_index, display.visible_frame)
            .ok_or_else(|| WorkspaceError::NotFound(format!("zone {zone_index} not found")))?;
        apply_place(&*self.platform, front.pid, front.window_id, target)
    }

    /// Cycle the frontmost window's size along `direction` (`1/2 -> 2/3 -> 1/3`).
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if no live window or display exists.
    pub fn cycle_frontmost_size(
        &self,
        direction: WindowSizeDirection,
    ) -> Result<Rect, WorkspaceError> {
        let displays = self
            .platform
            .live_displays()
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
        let windows = self
            .platform
            .live_windows()
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
        let front = windows
            .first()
            .ok_or_else(|| WorkspaceError::NotFound("no live window to resize".into()))?;
        let display = display_for_frame(&displays, front.frame)
            .ok_or_else(|| WorkspaceError::NotFound("no connected display".into()))?;
        let target = next_size_cycle_frame(front.frame, display.visible_frame, direction, 8.0);
        apply_place(&*self.platform, front.pid, front.window_id, target)
    }

    /// Move the frontmost window to the next/previous display.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if fewer than 2 displays or no live window exists.
    pub fn move_frontmost_to_display(
        &self,
        direction: DisplayDirection,
    ) -> Result<Rect, WorkspaceError> {
        let displays = self
            .platform
            .live_displays()
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
        let windows = self
            .platform
            .live_windows()
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
        let front = windows
            .first()
            .ok_or_else(|| WorkspaceError::NotFound("no live window to move".into()))?;
        let (_, target) = move_frame_to_display(front.frame, &displays, direction)
            .ok_or_else(|| WorkspaceError::InvalidInput("need at least 2 displays".into()))?;
        apply_place(&*self.platform, front.pid, front.window_id, target)
    }
}

fn display_for_frame(displays: &[DisplayIdentity], frame: Rect) -> Option<&DisplayIdentity> {
    let center = Point::new(frame.mid_x(), frame.mid_y());
    displays
        .iter()
        .find(|d| d.frame.contains_point(center))
        .or_else(|| displays.iter().find(|d| d.is_main))
        .or_else(|| displays.first())
}

fn apply_place(
    platform: &dyn WorkspacePlatform,
    pid: i32,
    window_id: u32,
    target: Rect,
) -> Result<Rect, WorkspaceError> {
    match platform.place_window(pid, window_id, target, false) {
        StepActionOutcome::Ok { frame, .. } => Ok(frame.unwrap_or(target)),
        StepActionOutcome::Skipped(msg) | StepActionOutcome::Failed(msg) => {
            Err(WorkspaceError::Runtime(msg))
        }
    }
}
