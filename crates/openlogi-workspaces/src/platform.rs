//! Platform abstraction traits for deterministic testing and cross-OS compilation.

use openlogi_workspaces_core::model::{CatalogWindow, DisplayIdentity, DisplaySpaces};
use thiserror::Error;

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

/// Host abstraction over display, Space, and window inspection.
pub trait WorkspacePlatform: Send + Sync {
    /// Enumerate currently connected displays in global top-left coordinates.
    fn live_displays(&self) -> Result<Vec<DisplayIdentity>, PlatformError>;
    /// Enumerate live Spaces per display in Mission Control order.
    fn display_spaces(&self) -> Result<Vec<DisplaySpaces>, PlatformError>;
    /// Read the window server catalog (without window titles).
    fn window_catalog(&self) -> Result<Vec<CatalogWindow>, PlatformError>;
}
