//! Background loop that runs the Workspaces controllers against the live config.
//!
//! Each 2 s tick re-reads `[app_settings.workspaces]` and drives three controllers:
//! - Space Guard: baseline and drift checks over Desktop order.
//! - Auto Profile: when the monitor set changes and stays stable, restore the
//!   mapped profile through [`WorkspaceRuntime::profile_run`]. The debounce lives here
//!   ([`MonitorChangeDebounce`]); the controller is given `delay_seconds = 0` so it
//!   applies only the mapping and cooldown rules.
//! - Pins: each live window is offered to [`PinWatcherController`], which moves it
//!   itself when a rule matches. Wake is detected as a wall-clock gap between ticks
//!   ([`WakeDetector`]); unlock is persisted but not wired yet.

use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use openlogi_core::config::Config;
use openlogi_workspaces::auto_profile::AutoProfileController;
use openlogi_workspaces::engine::WorkspaceManager;
use openlogi_workspaces::pin_watcher::PinWatcherController;
use openlogi_workspaces::platform::WorkspacePlatform;
use openlogi_workspaces::space_guard::SpaceGuardController;
use openlogi_workspaces_core::display_map::monitor_set_key;
use openlogi_workspaces_core::restore::RestoreScope;
use openlogi_workspaces_core::rules::{AutoProfileConfig, AutoProfileTrigger};
use openlogi_workspaces_core::spaces::{PinRule, SpaceDrift};
use tokio::sync::oneshot;
use uuid::Uuid;

use super::WorkspaceRuntime;

/// Period between background checks. The config is re-read on every tick.
const TICK: Duration = Duration::from_secs(2);

/// Handle to the background loop. Dropping it closes the stop channel, and the
/// loop exits at its next wake-up.
pub(crate) struct Services {
    _stop: oneshot::Sender<()>,
}

impl Services {
    /// Spawn the loop on the current tokio runtime. The loop keeps only a `Weak`
    /// reference to `runtime` and exits once the runtime is dropped.
    pub(crate) fn spawn(runtime: &Arc<WorkspaceRuntime>) -> Self {
        let (stop, mut stopped) = oneshot::channel::<()>();
        let weak: Weak<WorkspaceRuntime> = Arc::downgrade(runtime);
        let state = Arc::new(Mutex::new(ServicesState::new(
            Arc::clone(&runtime.platform),
            Arc::clone(runtime.manager()),
        )));
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(TICK);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    _ = &mut stopped => break,
                    _ = ticker.tick() => {}
                }
                let Some(runtime) = weak.upgrade() else { break };
                let shared = Arc::clone(&state);
                // Config reads, display queries and window moves are blocking.
                let to_run = tokio::task::spawn_blocking(move || {
                    shared.lock().unwrap_or_else(PoisonError::into_inner).tick()
                })
                .await;
                match to_run {
                    Ok(Some(profile_id)) => {
                        if let Err(err) = runtime
                            .profile_run(profile_id, RestoreScope::whole(), false)
                            .await
                        {
                            tracing::warn!(%profile_id, ?err, "auto profile restore failed");
                        }
                    }
                    Ok(None) => {}
                    Err(err) => tracing::warn!(?err, "workspace services tick did not complete"),
                }
            }
        });
        Self { _stop: stop }
    }
}

/// Ticks a changed monitor set must be seen on before Auto Profile fires:
/// `ceil(delay_seconds / 2)`, at least one, because each tick is two seconds.
fn stable_ticks_for(delay_seconds: u16) -> u32 {
    u32::from(delay_seconds).div_ceil(2).max(1)
}

/// Pure debounce for the monitor-set key.
///
/// The first observed key becomes the stable key without firing. A different key
/// must be observed on `required_ticks` consecutive ticks before it becomes the stable
/// key and fires once. A flicker back to the stable key resets the count.
#[derive(Debug, Default, PartialEq, Eq)]
struct MonitorChangeDebounce {
    stable: Option<String>,
    candidate: Option<String>,
    candidate_ticks: u32,
}

impl MonitorChangeDebounce {
    /// Feed one observed key. Returns `Some(key)` only on the tick that accepts a change.
    fn observe(&mut self, key: &str, required_ticks: u32) -> Option<String> {
        let Some(stable) = self.stable.as_deref() else {
            self.stable = Some(key.to_owned());
            return None;
        };
        if stable == key {
            self.candidate = None;
            self.candidate_ticks = 0;
            return None;
        }
        if self.candidate.as_deref() == Some(key) {
            self.candidate_ticks += 1;
        } else {
            self.candidate = Some(key.to_owned());
            self.candidate_ticks = 1;
        }
        if self.candidate_ticks < required_ticks.max(1) {
            return None;
        }
        self.stable = Some(key.to_owned());
        self.candidate = None;
        self.candidate_ticks = 0;
        Some(key.to_owned())
    }
}

fn auto_profile_config(settings: &AutoProfileConfig) -> AutoProfileConfig {
    AutoProfileConfig {
        // The loop debounces; the controller must not debounce a second time.
        delay_seconds: 0,
        ..settings.clone()
    }
}

fn now_ms() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
    )
    .unwrap_or(i64::MAX)
}

/// A wall-clock gap longer than this between two ticks counts as a wake from sleep.
/// Ticks are [`TICK`] apart, so anything this long means the process was suspended.
const WAKE_GAP: Duration = Duration::from_secs(30);

/// Detects wake from sleep as a wall-clock gap between consecutive ticks.
///
/// Wall-clock time is used on purpose: the monotonic clock does not advance while macOS
/// sleeps, so a suspended loop would look like a normal tick to it.
#[derive(Debug, Default, PartialEq, Eq)]
struct WakeDetector {
    last_tick: Option<SystemTime>,
}

impl WakeDetector {
    /// Record a tick at `now`. Returns `true` only for a tick that follows a gap longer
    /// than [`WAKE_GAP`]. A clock that moved backwards is not a wake; the new reading
    /// becomes the reference for the next tick.
    fn observe(&mut self, now: SystemTime) -> bool {
        let previous = self.last_tick.replace(now);
        let Some(previous) = previous else {
            return false;
        };
        match now.duration_since(previous) {
            Ok(gap) => gap > WAKE_GAP,
            Err(_) => false,
        }
    }
}

/// Everything one tick needs: the platform, the three controllers, and their transition state.
struct ServicesState {
    manager: Arc<WorkspaceManager>,
    platform: Arc<dyn WorkspacePlatform>,
    space_guard: SpaceGuardLoop,
    auto_profile: AutoProfileController,
    debounce: MonitorChangeDebounce,
    wake: WakeDetector,
    pins: PinWatcherController,
    applied_pins: Vec<PinRule>,
}

impl ServicesState {
    fn new(platform: Arc<dyn WorkspacePlatform>, manager: Arc<WorkspaceManager>) -> Self {
        Self {
            manager,
            space_guard: SpaceGuardLoop::new(Arc::clone(&platform)),
            auto_profile: AutoProfileController::new(AutoProfileConfig::default()),
            debounce: MonitorChangeDebounce::default(),
            wake: WakeDetector::default(),
            pins: PinWatcherController::new(Arc::clone(&platform), Vec::new()),
            applied_pins: Vec::new(),
            platform,
        }
    }

    /// One blocking tick. Returns a profile to restore when Auto Profile fires.
    fn tick(&mut self) -> Option<Uuid> {
        let workspaces = match Config::load_or_default() {
            Ok(config) => config.app_settings.workspaces,
            Err(err) => {
                tracing::warn!(?err, "workspace services: could not read the config");
                return None;
            }
        };
        // Restores read this flag; keep it following the persisted opt-in.
        self.manager
            .set_add_missing_desktops(workspaces.add_missing_desktops);
        self.space_guard.tick(workspaces.space_guard);
        self.pins_tick(&workspaces.pins);
        self.auto_profile_tick(&workspaces.auto_profile)
    }

    fn pins_tick(&mut self, rules: &[PinRule]) {
        if rules != self.applied_pins.as_slice() {
            self.pins.set_rules(rules.to_vec());
            self.applied_pins = rules.to_vec();
        }
        if self.applied_pins.is_empty() {
            return;
        }
        let Ok(windows) = self.platform.live_windows() else {
            return;
        };
        let now = now_ms();
        for window in &windows {
            // The controller moves the window itself when a rule matches.
            let _ = self.pins.evaluate_window(window, now);
        }
    }

    fn auto_profile_tick(&mut self, settings: &AutoProfileConfig) -> Option<Uuid> {
        // Observe the wake gap on every tick, even while disabled, so the gap is always
        // measured from the previous tick and not from the last time Auto Profile was on.
        let woke = self.wake.observe(SystemTime::now());
        // Keep the debounce tracking the live key even while disabled, so enabling
        // Auto Profile does not fire for a change that happened earlier.
        let displays = self.platform.live_displays().ok()?;
        let key = monitor_set_key(&displays);
        let changed = self
            .debounce
            .observe(&key, stable_ticks_for(settings.delay_seconds));
        self.auto_profile.set_config(auto_profile_config(settings));
        if !settings.enabled {
            return None;
        }
        // A monitor-set change wins over a wake in the same tick: it is the stronger signal.
        let trigger = if changed.is_some() && settings.on_monitor_change {
            AutoProfileTrigger::MonitorChange
        } else if woke && settings.on_wake {
            AutoProfileTrigger::Wake
        } else {
            return None;
        };
        self.auto_profile.evaluate(trigger, &displays, now_ms())
    }
}

/// Space Guard controller plus its transition state, driven by [`ServicesState`].
struct SpaceGuardLoop {
    controller: SpaceGuardController,
    tracker: GuardTracker,
    /// The auto-fix warning is logged once per process, not once per drift change.
    auto_fix_warned: bool,
}

/// Logged once when auto-fix is enabled. macOS has no public API to reorder Desktops, and
/// the SkyLight calls that move windows between Spaces do not reorder Desktops, so drift
/// is reported only.
const AUTO_FIX_UNAVAILABLE: &str = "space guard auto-fix is unavailable: macOS has no public API \
    to reorder Desktops, so drift is reported only. Reorder the Desktops in Mission Control.";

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

impl SpaceGuardLoop {
    fn new(platform: Arc<dyn WorkspacePlatform>) -> Self {
        Self {
            controller: SpaceGuardController::new(platform),
            tracker: GuardTracker::default(),
            auto_fix_warned: false,
        }
    }

    /// One Space Guard step for the given settings.
    fn tick(&mut self, settings: openlogi_core::workspaces::SpaceGuardSettings) {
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
        if auto_fix && !self.auto_fix_warned {
            self.auto_fix_warned = true;
            tracing::warn!("{AUTO_FIX_UNAVAILABLE}");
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

    #[test]
    fn first_monitor_key_is_baseline_and_never_fires() {
        let mut d = MonitorChangeDebounce::default();
        assert_eq!(d.observe("A", 1), None);
        assert_eq!(d.observe("A", 1), None);
    }

    #[test]
    fn flicker_back_to_stable_key_is_ignored() {
        let mut d = MonitorChangeDebounce::default();
        assert_eq!(d.observe("A", 2), None);
        assert_eq!(d.observe("B", 2), None);
        assert_eq!(d.observe("A", 2), None);
        assert_eq!(d.observe("B", 2), None, "count restarted after the flicker");
        assert_eq!(d.observe("A", 2), None);
    }

    #[test]
    fn stable_change_fires_once_after_required_ticks() {
        let mut d = MonitorChangeDebounce::default();
        assert_eq!(d.observe("A", 2), None);
        assert_eq!(d.observe("B", 2), None);
        assert_eq!(d.observe("B", 2), Some("B".to_owned()));
        assert_eq!(d.observe("B", 2), None, "settled change does not refire");
        assert_eq!(d.observe("A", 2), None);
        assert_eq!(d.observe("A", 2), Some("A".to_owned()));
    }

    #[test]
    fn stable_ticks_round_up_and_never_zero() {
        assert_eq!(stable_ticks_for(0), 1);
        assert_eq!(stable_ticks_for(1), 1);
        assert_eq!(stable_ticks_for(2), 1);
        assert_eq!(stable_ticks_for(3), 2);
        assert_eq!(stable_ticks_for(10), 5);
    }

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    #[test]
    fn normal_ticks_are_not_a_wake() {
        let mut w = WakeDetector::default();
        assert!(!w.observe(at(1_000)), "first tick only sets the reference");
        assert!(!w.observe(at(1_002)));
        assert!(!w.observe(at(1_004)));
        // Exactly at the threshold is still a normal tick.
        assert!(!w.observe(at(1_004 + 30)));
    }

    #[test]
    fn long_gap_fires_once() {
        let mut w = WakeDetector::default();
        assert!(!w.observe(at(1_000)));
        assert!(w.observe(at(1_000 + 3_600)), "an hour asleep is a wake");
        assert!(
            !w.observe(at(1_000 + 3_602)),
            "the following tick is normal again"
        );
    }

    #[test]
    fn clock_going_backwards_is_ignored() {
        let mut w = WakeDetector::default();
        assert!(!w.observe(at(5_000)));
        assert!(!w.observe(at(4_000)), "a backwards step is not a wake");
        assert!(!w.observe(at(4_002)), "measured from the new reference");
    }
}
