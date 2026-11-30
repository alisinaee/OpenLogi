//! Background loop that runs the Workspaces controllers against the live config.
//!
//! Only Space Guard is wired. Auto Profile (`AutoProfileConfig`) and Pin Watcher
//! (`PinRule`) have no persisted home in `openlogi_core::workspaces::WorkspaceSettings`,
//! so there is no setting for the loop to read and they stay unwired.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use openlogi_core::config::Config;
use openlogi_workspaces::platform::WorkspacePlatform;
use openlogi_workspaces::space_guard::SpaceGuardController;
use openlogi_workspaces_core::spaces::SpaceDrift;
use tokio::sync::oneshot;

/// Period between background checks. The config is re-read on every tick.
const TICK: Duration = Duration::from_secs(2);

/// Handle to the background loop. Dropping it closes the stop channel, and the
/// loop exits at its next wake-up.
pub(crate) struct Services {
    _stop: oneshot::Sender<()>,
}

impl Services {
    /// Spawn the loop on the current tokio runtime.
    pub(crate) fn spawn(platform: Arc<dyn WorkspacePlatform>) -> Self {
        let (stop, mut stopped) = oneshot::channel::<()>();
        let space_guard = Arc::new(Mutex::new(SpaceGuardLoop::new(platform)));
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(TICK);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    _ = &mut stopped => break,
                    _ = ticker.tick() => {}
                }
                let guard = Arc::clone(&space_guard);
                // Config reads and Space queries are blocking; keep them off the executor.
                if let Err(err) = tokio::task::spawn_blocking(move || {
                    guard.lock().unwrap_or_else(PoisonError::into_inner).tick();
                })
                .await
                {
                    tracing::warn!(?err, "workspace services tick did not complete");
                }
            }
        });
        Self { _stop: stop }
    }
}

/// What one Space Guard tick should do, decided without touching the platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GuardStep {
    /// Watching is off; nothing to do.
    Idle,
    /// Watching just turned on (or the last baseline attempt failed).
    Baseline,
    /// A baseline exists; compare live order against it.
    Check,
}

/// Pure state for Space Guard: baseline bookkeeping, drift de-duplication and
/// failure de-duplication, so each transition is logged once rather than every tick.
#[derive(Debug, Default, PartialEq, Eq)]
struct GuardTracker {
    baselined: bool,
    last_drift: Vec<SpaceDrift>,
    failing: bool,
}

impl GuardTracker {
    /// Choose the step for this tick. Turning watching off forgets the baseline,
    /// so turning it back on records a fresh one.
    fn next_step(&mut self, watch_enabled: bool) -> GuardStep {
        if !watch_enabled {
            self.baselined = false;
            self.last_drift.clear();
            return GuardStep::Idle;
        }
        if self.baselined {
            GuardStep::Check
        } else {
            GuardStep::Baseline
        }
    }

    /// A baseline was recorded; subsequent ticks check against it.
    fn baseline_recorded(&mut self) {
        self.baselined = true;
        self.last_drift.clear();
    }

    /// Whether `drifts` differs from the last reported set. Stores the new set when it does.
    fn drift_changed(&mut self, drifts: &[SpaceDrift]) -> bool {
        if self.last_drift == drifts {
            return false;
        }
        self.last_drift = drifts.to_vec();
        true
    }

    /// Record a failed tick. Returns `true` only for the first failure in a run of failures.
    fn note_failure(&mut self) -> bool {
        let first = !self.failing;
        self.failing = true;
        first
    }

    /// Record a successful tick, ending any run of failures.
    fn note_success(&mut self) {
        self.failing = false;
    }
}

/// Space Guard controller plus its transition state, driven by [`Services`].
struct SpaceGuardLoop {
    controller: SpaceGuardController,
    tracker: GuardTracker,
}

impl SpaceGuardLoop {
    fn new(platform: Arc<dyn WorkspacePlatform>) -> Self {
        Self {
            controller: SpaceGuardController::new(platform),
            tracker: GuardTracker::default(),
        }
    }

    /// One blocking tick: re-read the config, then baseline or check.
    fn tick(&mut self) {
        let settings = match Config::load_or_default() {
            Ok(config) => config.app_settings.workspaces.space_guard,
            Err(err) => {
                tracing::warn!(?err, "space guard: could not read the config");
                return;
            }
        };
        match self.tracker.next_step(settings.watch_enabled) {
            GuardStep::Idle => {}
            GuardStep::Baseline => match self.controller.record_baseline() {
                Ok(_) => {
                    self.tracker.baseline_recorded();
                    self.tracker.note_success();
                    tracing::info!("space guard baseline recorded");
                }
                Err(err) => self.report_failure(&err),
            },
            GuardStep::Check => match self.controller.check_now() {
                Ok(drifts) => {
                    self.tracker.note_success();
                    self.report_drift(&drifts, settings.auto_fix);
                }
                Err(err) => self.report_failure(&err),
            },
        }
    }

    fn report_failure(&mut self, err: &openlogi_workspaces_core::wire::WorkspaceError) {
        if self.tracker.note_failure() {
            tracing::warn!(?err, "space guard could not read Space order");
        }
    }

    fn report_drift(&mut self, drifts: &[SpaceDrift], auto_fix: bool) {
        if !self.tracker.drift_changed(drifts) {
            return;
        }
        if drifts.is_empty() {
            tracing::info!("space order matches the baseline again");
            return;
        }
        tracing::warn!(?drifts, "space order drifted from the baseline");
        if auto_fix {
            tracing::warn!("space guard auto-fix not implemented; drift left in place");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drift(display: &str) -> SpaceDrift {
        SpaceDrift {
            display_identifier: display.to_owned(),
            expected: vec!["a".to_owned(), "b".to_owned()],
            observed: vec!["b".to_owned(), "a".to_owned()],
        }
    }

    #[test]
    fn disabled_is_idle_and_forgets_the_baseline() {
        let mut t = GuardTracker::default();
        assert_eq!(t.next_step(false), GuardStep::Idle);
        t.baseline_recorded();
        assert_eq!(t.next_step(true), GuardStep::Check);
        assert_eq!(t.next_step(false), GuardStep::Idle);
        // Re-enabling must baseline again, not compare against the old order.
        assert_eq!(t.next_step(true), GuardStep::Baseline);
    }

    #[test]
    fn failed_baseline_is_retried_on_the_next_tick() {
        let mut t = GuardTracker::default();
        assert_eq!(t.next_step(true), GuardStep::Baseline);
        // No baseline_recorded() call: the platform read failed.
        assert_eq!(t.next_step(true), GuardStep::Baseline);
        t.baseline_recorded();
        assert_eq!(t.next_step(true), GuardStep::Check);
    }

    #[test]
    fn drift_is_reported_only_when_the_set_changes() {
        let mut t = GuardTracker::default();
        let none: Vec<SpaceDrift> = Vec::new();
        let one = [drift("Main")];
        let two = [drift("Main"), drift("D2")];
        assert!(!t.drift_changed(&none), "clean to clean is silent");
        assert!(t.drift_changed(&one), "new drift is reported");
        assert!(!t.drift_changed(&one), "same drift is silent");
        assert!(
            t.drift_changed(&two),
            "a second display drifting is reported"
        );
        assert!(t.drift_changed(&none), "recovery is reported");
        assert!(!t.drift_changed(&none), "steady recovery is silent");
    }

    #[test]
    fn failures_log_once_per_run() {
        let mut t = GuardTracker::default();
        assert!(t.note_failure(), "first failure logs");
        assert!(!t.note_failure(), "repeats stay quiet");
        t.note_success();
        assert!(t.note_failure(), "a failure after success logs again");
    }
}
