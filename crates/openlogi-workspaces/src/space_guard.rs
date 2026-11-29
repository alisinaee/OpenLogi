//! Runtime Space Guard controller tracking Desktop UUID baselines and drift.

use std::sync::{Arc, Mutex, PoisonError};

use openlogi_workspaces_core::spaces::{
    SpaceDrift, SpaceOrderBaseline, capture_space_order_baselines, detect_space_order_drift,
};
use openlogi_workspaces_core::wire::WorkspaceError;

use crate::platform::WorkspacePlatform;

/// Monitors live Space order against saved baselines.
pub struct SpaceGuardController {
    platform: Arc<dyn WorkspacePlatform>,
    baselines: Mutex<Vec<SpaceOrderBaseline>>,
}

impl SpaceGuardController {
    /// Construct a Space Guard controller backed by `platform`.
    #[must_use]
    pub fn new(platform: Arc<dyn WorkspacePlatform>) -> Self {
        Self {
            platform,
            baselines: Mutex::new(Vec::new()),
        }
    }

    /// Record the current live Desktop order as the baseline.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if reading Spaces fails.
    pub fn record_baseline(&self) -> Result<Vec<SpaceOrderBaseline>, WorkspaceError> {
        let live = self
            .platform
            .display_spaces()
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
        let base = capture_space_order_baselines(&live);
        self.baselines
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone_from(&base);
        Ok(base)
    }

    /// Check live Space order against recorded baselines.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if reading Spaces fails.
    pub fn check_now(&self) -> Result<Vec<SpaceDrift>, WorkspaceError> {
        let live = self
            .platform
            .display_spaces()
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
        let base = self
            .baselines
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        Ok(detect_space_order_drift(&base, &live))
    }
}
