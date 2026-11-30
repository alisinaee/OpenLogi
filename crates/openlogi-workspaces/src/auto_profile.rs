//! Host Auto-Profile controller with burst debouncing and cooldown tracking.

use std::sync::{Mutex, PoisonError};

use openlogi_workspaces_core::display_map::monitor_set_key;
use openlogi_workspaces_core::model::DisplayIdentity;
use openlogi_workspaces_core::rules::{AutoProfileConfig, AutoProfileTrigger, decide_auto_profile};
use uuid::Uuid;

/// Stateful controller that collapses display reconfiguration bursts and tracks
/// per-session cooldown timestamps.
pub struct AutoProfileController {
    state: Mutex<ControllerState>,
}

#[derive(Default)]
struct ControllerState {
    config: AutoProfileConfig,
    last_run_ms: Option<i64>,
    pending_since_ms: Option<i64>,
}

impl AutoProfileController {
    /// Construct a controller with the given [`AutoProfileConfig`].
    #[must_use]
    pub fn new(config: AutoProfileConfig) -> Self {
        Self {
            state: Mutex::new(ControllerState {
                config,
                last_run_ms: None,
                pending_since_ms: None,
            }),
        }
    }

    /// Update the active configuration.
    pub fn set_config(&self, config: AutoProfileConfig) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .config = config;
    }

    /// Record an incoming trigger event and return the profile UUID to restore
    /// once the debounce delay has elapsed and cooldown permits.
    #[must_use]
    pub fn evaluate(
        &self,
        trigger: AutoProfileTrigger,
        live_displays: &[DisplayIdentity],
        now_ms: i64,
    ) -> Option<Uuid> {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let delay_ms = i64::from(st.config.delay_seconds) * 1000;
        if delay_ms > 0 {
            let first = *st.pending_since_ms.get_or_insert(now_ms);
            if now_ms.saturating_sub(first) < delay_ms {
                return None;
            }
        }
        let key = monitor_set_key(live_displays);
        let chosen = decide_auto_profile(&st.config, trigger, &key, st.last_run_ms, now_ms);
        if chosen.is_some() {
            st.last_run_ms = Some(now_ms);
            st.pending_since_ms = None;
        }
        chosen
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openlogi_workspaces_core::model::Rect;
    use openlogi_workspaces_core::rules::AutoProfileMapping;

    fn display(uuid: &str) -> DisplayIdentity {
        DisplayIdentity {
            uuid: uuid.to_owned(),
            name: uuid.to_owned(),
            vendor_id: 0,
            model_id: 0,
            serial: 0,
            frame: Rect::new(0.0, 0.0, 1440.0, 900.0),
            visible_frame: Rect::new(0.0, 25.0, 1440.0, 875.0),
            is_main: true,
            is_built_in: true,
            scale: 2.0,
        }
    }

    #[test]
    fn collapses_burst_until_delay_and_respects_cooldown() {
        let pid = Uuid::from_u128(99);
        let displays = vec![display("D1")];
        let ctrl = AutoProfileController::new(AutoProfileConfig {
            enabled: true,
            on_monitor_change: true,
            on_wake: false,
            on_unlock: false,
            delay_seconds: 2,
            cooldown_seconds: 10,
            mappings: vec![AutoProfileMapping {
                monitor_set_key: "D1".to_owned(),
                profile_id: pid,
            }],
        });
        assert_eq!(
            ctrl.evaluate(AutoProfileTrigger::MonitorChange, &displays, 1_000),
            None
        );
        assert_eq!(
            ctrl.evaluate(AutoProfileTrigger::MonitorChange, &displays, 2_000),
            None
        );
        assert_eq!(
            ctrl.evaluate(AutoProfileTrigger::MonitorChange, &displays, 3_000),
            Some(pid)
        );
        assert_eq!(
            ctrl.evaluate(AutoProfileTrigger::MonitorChange, &displays, 8_000),
            None
        );
    }
}
