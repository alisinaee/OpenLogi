//! Non-macOS compile stub returning [`PlatformError::UnsupportedPlatform`].

use openlogi_workspaces_core::model::{CatalogWindow, DisplayIdentity, DisplaySpaces};

use crate::platform::{PlatformError, WorkspacePlatform};

/// No-op platform backend for platforms without a native workspace driver yet.
#[derive(Clone, Copy, Debug, Default)]
pub struct StubWorkspacePlatform;

impl WorkspacePlatform for StubWorkspacePlatform {
    fn live_displays(&self) -> Result<Vec<DisplayIdentity>, PlatformError> {
        Err(PlatformError::UnsupportedPlatform)
    }

    fn display_spaces(&self) -> Result<Vec<DisplaySpaces>, PlatformError> {
        Err(PlatformError::UnsupportedPlatform)
    }

    fn window_catalog(&self) -> Result<Vec<CatalogWindow>, PlatformError> {
        Err(PlatformError::UnsupportedPlatform)
    }
}
