//! Non-macOS compile stub returning [`PlatformError::UnsupportedPlatform`].

use openlogi_workspaces_core::model::{
    AppRef, CatalogWindow, DisplayIdentity, DisplaySpaces, Rect,
};
use openlogi_workspaces_core::restore::LiveWindow;
use openlogi_workspaces_core::wire::SkyLightHealth;

use crate::platform::{PlatformError, StepActionOutcome, WorkspacePlatform};

/// No-op platform backend for platforms without a native workspace driver yet.
#[derive(Clone, Copy, Debug, Default)]
pub struct StubWorkspacePlatform;

impl WorkspacePlatform for StubWorkspacePlatform {
    fn accessibility_granted(&self) -> bool {
        false
    }

    fn skylight_health(&self) -> SkyLightHealth {
        SkyLightHealth::default()
    }

    fn live_stage_manager(&self) -> Option<bool> {
        None
    }

    fn live_displays(&self) -> Result<Vec<DisplayIdentity>, PlatformError> {
        Err(PlatformError::UnsupportedPlatform)
    }

    fn display_spaces(&self) -> Result<Vec<DisplaySpaces>, PlatformError> {
        Err(PlatformError::UnsupportedPlatform)
    }

    fn window_catalog(&self) -> Result<Vec<CatalogWindow>, PlatformError> {
        Err(PlatformError::UnsupportedPlatform)
    }

    fn live_windows(&self) -> Result<Vec<LiveWindow>, PlatformError> {
        Err(PlatformError::UnsupportedPlatform)
    }

    fn launch_app(&self, _app: &AppRef, _min_windows: u32) -> StepActionOutcome {
        StepActionOutcome::Failed("workspaces are not supported on this platform".into())
    }

    fn hide_app(&self, _app: &AppRef) -> StepActionOutcome {
        StepActionOutcome::Failed("workspaces are not supported on this platform".into())
    }

    fn quit_app(&self, _app: &AppRef) -> StepActionOutcome {
        StepActionOutcome::Failed("workspaces are not supported on this platform".into())
    }

    fn move_window_to_space(&self, _window_id: u32, _target_space_id: u64) -> StepActionOutcome {
        StepActionOutcome::Failed("workspaces are not supported on this platform".into())
    }

    fn place_window(
        &self,
        _pid: i32,
        _window_id: u32,
        _target_frame: Rect,
        _unminimize: bool,
    ) -> StepActionOutcome {
        StepActionOutcome::Failed("workspaces are not supported on this platform".into())
    }

    fn set_full_screen(&self, _pid: i32, _window_id: u32, _full_screen: bool) -> StepActionOutcome {
        StepActionOutcome::Failed("workspaces are not supported on this platform".into())
    }

    fn raise_window(&self, _pid: i32, _window_id: u32) -> StepActionOutcome {
        StepActionOutcome::Failed("workspaces are not supported on this platform".into())
    }

    fn read_window_frame(&self, _pid: i32, _window_id: u32) -> Option<Rect> {
        None
    }
}
