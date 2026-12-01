//! Platform abstraction traits for deterministic testing and cross-OS compilation.

use openlogi_workspaces_core::model::{
    AppRef, CatalogWindow, DisplayIdentity, DisplaySpaces, Point, Rect,
};
use openlogi_workspaces_core::profile::WindowResizeLimits;
use openlogi_workspaces_core::restore::LiveWindow;
use openlogi_workspaces_core::shortcut::Location;
use openlogi_workspaces_core::wire::SkyLightHealth;
use thiserror::Error;

/// Largest number of Desktops one restore run may create via Mission Control.
///
/// The engine caps each step to this value; a backend refuses anything above it.
pub const MAX_ADDED_DESKTOPS_PER_RUN: u8 = 8;

/// Failure returned by host workspace operations.
#[derive(Debug, Error)]
pub enum PlatformError {
    /// This host OS does not implement workspace window management yet.
    #[error("workspaces are not supported on this platform")]
    UnsupportedPlatform,
    /// Accessibility permission is required to inspect or move windows.
    #[error("accessibility permission is required")]
    PermissionDenied,
    /// A platform API call failed.
    #[error("{0}")]
    Failed(String),
}

/// Outcome of one atomic OS mutation performed during restore.
#[derive(Clone, Debug, PartialEq)]
pub enum StepActionOutcome {
    /// Mutation succeeded (carrying the observed read-back frame when applicable).
    Ok {
        /// Optional human-readable remark.
        detail: Option<String>,
        /// Observed frame read back from the window after moving/resizing.
        frame: Option<Rect>,
    },
    /// Mutation was intentionally skipped (e.g. window sits in another Stage Manager stage).
    Skipped(String),
    /// Mutation failed or timed out.
    Failed(String),
}

impl StepActionOutcome {
    /// Convenience constructor for a plain success.
    #[must_use]
    pub const fn ok() -> Self {
        Self::Ok {
            detail: None,
            frame: None,
        }
    }

    /// Convenience constructor for a frame-move success.
    #[must_use]
    pub const fn ok_frame(frame: Rect) -> Self {
        Self::Ok {
            detail: None,
            frame: Some(frame),
        }
    }
}

/// Host abstraction over display, Space, window inspection, and restore mutations.
pub trait WorkspacePlatform: Send + Sync {
    /// Whether Accessibility permission is currently granted to the agent.
    fn accessibility_granted(&self) -> bool;
    /// Probe current SkyLight bridge health (degrades gracefully off macOS).
    fn skylight_health(&self) -> SkyLightHealth;
    /// Whether Stage Manager is currently enabled (`None` off macOS or unknown).
    fn live_stage_manager(&self) -> Option<bool>;
    /// Enumerate currently connected displays in global top-left coordinates.
    fn live_displays(&self) -> Result<Vec<DisplayIdentity>, PlatformError>;
    /// Enumerate live Spaces per display in Mission Control order.
    fn display_spaces(&self) -> Result<Vec<DisplaySpaces>, PlatformError>;
    /// Read the window server catalog (never reads `kCGWindowName`).
    fn window_catalog(&self) -> Result<Vec<CatalogWindow>, PlatformError>;
    /// Scan all live windows (combining window catalog + AX titles/documents/frames).
    fn live_windows(&self) -> Result<Vec<LiveWindow>, PlatformError>;
    /// Launch `app` and wait up to a bounded timeout for `min_windows` to appear.
    fn launch_app(&self, app: &AppRef, min_windows: u32) -> StepActionOutcome;
    /// Hide a running application outside the profile.
    fn hide_app(&self, app: &AppRef) -> StepActionOutcome;
    /// Quit a running application outside the profile.
    fn quit_app(&self, app: &AppRef) -> StepActionOutcome;
    /// Move `window_id` onto `target_space_id` and verify via read-back.
    fn move_window_to_space(&self, window_id: u32, target_space_id: u64) -> StepActionOutcome;
    /// Move and resize `window_id` (optionally unminimizing first) to `target_frame`.
    fn place_window(
        &self,
        pid: i32,
        window_id: u32,
        target_frame: Rect,
        unminimize: bool,
    ) -> StepActionOutcome;
    /// Toggle native full-screen mode on `window_id`.
    fn set_full_screen(&self, pid: i32, window_id: u32, full_screen: bool) -> StepActionOutcome;
    /// Raise `window_id` in stacking order.
    fn raise_window(&self, pid: i32, window_id: u32) -> StepActionOutcome;
    /// Re-read the current frame of `window_id` for the Electron settle pass.
    fn read_window_frame(&self, pid: i32, window_id: u32) -> Option<Rect>;
    /// Create `count` Desktops on the display whose identifier is `display_identifier`,
    /// verifying the Desktop count grew after each one. `count` must not exceed
    /// [`MAX_ADDED_DESKTOPS_PER_RUN`]. Platforms without Mission Control support keep
    /// this default, which reports the operation as unavailable.
    fn add_desktops(&self, _display_identifier: &str, _count: u8) -> StepActionOutcome {
        StepActionOutcome::Failed("not supported on this platform".into())
    }
    /// Per-display Stage Manager state and strip inset geometry.
    fn stage_geometry(
        &self,
        _displays: &[DisplayIdentity],
    ) -> Vec<openlogi_workspaces_core::stage_manager::StageGeometry> {
        Vec::new()
    }
    /// Activate a Stage Manager strip window's process and place the window.
    fn activate_and_place_window(
        &self,
        pid: i32,
        window_id: u32,
        target_frame: Rect,
        unminimize: bool,
    ) -> StepActionOutcome {
        self.place_window(pid, window_id, target_frame, unminimize)
    }
    /// Current screen pointer coordinates in global top-left display points.
    fn pointer_location(&self) -> Option<Point> {
        None
    }
    /// Hit-test the external window `(pid, window_id)` at screen point `(x, y)`.
    fn window_at_position(&self, _x: f64, _y: f64) -> Option<(i32, u32)> {
        None
    }
    /// Read Accessibility min/max resize limits (`AXMinimumSize` / `AXMaximumSize`) for `(pid, window_id)`.
    fn read_resize_limits(&self, _pid: i32, _window_id: u32) -> Option<WindowResizeLimits> {
        None
    }
    /// Open a folder, file, or URL via an optional handler application (`None` uses default handler).
    fn open_location(&self, _app: Option<&AppRef>, _location: &Location) -> StepActionOutcome {
        StepActionOutcome::Failed("not supported on this platform".into())
    }
}
