//! Runtime `PinWatcherController` applying [`PinRule`]s to newly opened windows
//! while honoring the 10-second manual quiet period.

use std::sync::{Arc, Mutex, PoisonError};

use openlogi_workspaces_core::restore::LiveWindow;
use openlogi_workspaces_core::spaces::{PinDecision, PinHistory, PinRule, decide_pin};

use crate::platform::{StepActionOutcome, WorkspacePlatform};

/// Evaluates [`PinRule`]s on window creation and tracks manual moves.
pub struct PinWatcherController {
    platform: Arc<dyn WorkspacePlatform>,
    rules: Mutex<Vec<PinRule>>,
    history: Mutex<PinHistory>,
}

impl PinWatcherController {
    /// Construct a pin watcher over `platform`.
    #[must_use]
    pub fn new(platform: Arc<dyn WorkspacePlatform>, rules: Vec<PinRule>) -> Self {
        Self {
            platform,
            rules: Mutex::new(rules),
            history: Mutex::new(PinHistory::default()),
        }
    }

    /// Replace the active pin rules.
    pub fn set_rules(&self, rules: Vec<PinRule>) {
        *self.rules.lock().unwrap_or_else(PoisonError::into_inner) = rules;
    }

    /// Record a manual user drag on `window_id` to start the 10s quiet period.
    pub fn record_manual_move(&self, window_id: u32, now_ms: i64) {
        self.history
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .manual_move_times_ms
            .insert(window_id, now_ms);
    }

    /// Evaluate pin rules for `window` and move it if a rule matches.
    pub fn evaluate_window(&self, window: &LiveWindow, now_ms: i64) -> PinDecision {
        let live_spaces = self.platform.display_spaces().unwrap_or_default();
        let rules = self
            .rules
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let decision = {
            let hist = self.history.lock().unwrap_or_else(PoisonError::into_inner);
            decide_pin(window, &rules, &live_spaces, &hist, now_ms)
        };
        if let PinDecision::MoveToSpace(target_space_id) = decision
            && matches!(
                self.platform
                    .move_window_to_space(window.window_id, target_space_id),
                StepActionOutcome::Ok { .. }
            )
        {
            self.history
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .already_moved
                .insert(window.window_id);
        }
        decision
    }
}
