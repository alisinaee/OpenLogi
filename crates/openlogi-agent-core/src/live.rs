//! The live board: the latest reading of every widget the switcher has shown,
//! and the sampler that keeps those readings fresh while a canvas is on screen.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use openlogi_core::binding::APP_SWITCHER_HOLD_LIMIT;
use openlogi_core::switcher_layout::{CanvasView, Reading, Widget};

use crate::observable::ObservableState;

mod media;
mod script;
mod system;

/// How often the sampler looks at the clock and the canvas.
const TICK: Duration = Duration::from_millis(250);

/// One stored reading and when it was taken.
#[derive(Clone, Debug)]
struct Sample {
    reading: Reading,
    taken: Instant,
}

/// The latest reading of every widget that has been on show.
#[derive(Debug, Default)]
pub struct LiveBoard {
    samples: Mutex<BTreeMap<Widget, Sample>>,
}

impl LiveBoard {
    fn samples(&self) -> std::sync::MutexGuard<'_, BTreeMap<Widget, Sample>> {
        // A panic mid-store leaves at worst one reading out of date.
        self.samples.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Every reading held now. Old readings are returned too: a stale value on
    /// the first frame is better than an empty tile.
    #[must_use]
    pub fn readings(&self) -> BTreeMap<Widget, Reading> {
        self.samples()
            .iter()
            .map(|(widget, sample)| (widget.clone(), sample.reading.clone()))
            .collect()
    }

    /// The widgets of `wanted` whose sample is older than their interval at
    /// `now`, or that were never sampled.
    #[must_use]
    pub fn due(&self, wanted: &[Widget], now: Instant) -> Vec<Widget> {
        let samples = self.samples();
        wanted
            .iter()
            .filter(|widget| {
                samples.get(*widget).is_none_or(|sample| {
                    now.saturating_duration_since(sample.taken) >= widget.interval()
                })
            })
            .cloned()
            .collect()
    }

    /// Drop the reading of `widget`, so the next sampler pass measures it
    /// again.
    pub fn forget(&self, widget: &Widget) {
        self.samples().remove(widget);
    }

    /// Store a new reading taken at `now`.
    pub fn store(&self, widget: Widget, reading: Reading, now: Instant) {
        self.samples().insert(
            widget,
            Sample {
                reading,
                taken: now,
            },
        );
    }
}

/// The canvas on screen now and the id of its showing, for the live sampler.
#[derive(Clone, Debug)]
pub(crate) struct Shown {
    /// What the overlay shows, readings included.
    pub(crate) view: CanvasView,
    /// Identity of the showing: a sampler of an older showing never reposts
    /// into a newer one.
    pub(crate) showing: u64,
}

/// Start the sampler of `showing`. It samples the widgets of the canvas on
/// show and reposts it when a reading changed, until that showing ends.
pub(crate) fn start_sampler(
    observable: &Arc<ObservableState>,
    showing: u64,
    repost: impl Fn(u64) + Send + 'static,
) {
    let observable = Arc::clone(observable);
    let spawned = std::thread::Builder::new()
        .name("openlogi-switcher-live".to_owned())
        .spawn(move || run_sampler(&observable, showing, &repost));
    if let Err(error) = spawned {
        tracing::warn!(%error, "could not start the switcher's live sampler");
    }
}

fn run_sampler(observable: &Arc<ObservableState>, showing: u64, repost: &dyn Fn(u64)) {
    let started = Instant::now();
    let mut state = system::SamplerState::new(Arc::clone(observable));
    loop {
        std::thread::sleep(TICK);
        let wanted = observable
            .shown_canvas()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .filter(|shown| shown.showing == showing)
            .map(|shown| shown.view.widgets());
        let Some(wanted) = wanted.filter(|wanted| !wanted.is_empty()) else {
            return;
        };
        if started.elapsed() >= APP_SWITCHER_HOLD_LIMIT {
            // The notice itself ended by now; do not post it again.
            observable.end_showing(showing);
            return;
        }
        let now = Instant::now();
        let due = observable.live().due(&wanted, now);
        for widget in &due {
            let reading = system::sample(widget, &mut state);
            observable.live().store(widget.clone(), reading, now);
        }
        if !due.is_empty() {
            repost(showing);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openlogi_core::switcher_layout::{ClockStyle, Freshness};

    fn fresh() -> Reading {
        Reading {
            freshness: Freshness::Fresh,
            ..Reading::default()
        }
    }

    #[test]
    fn due_covers_never_sampled_fresh_and_expired() {
        let board = LiveBoard::default();
        let t0 = Instant::now();
        let clock = Widget::Clock(ClockStyle::H24);
        let storage = Widget::Storage;
        let wanted = [clock.clone(), storage.clone()];
        // Never sampled: both due.
        assert_eq!(board.due(&wanted, t0), wanted.to_vec());
        board.store(clock.clone(), fresh(), t0);
        board.store(storage.clone(), fresh(), t0);
        // Just taken: neither due.
        assert!(board.due(&wanted, t0).is_empty());
        // Clock (1 s) is due at 1 s, storage (60 s) is not.
        let later = t0 + Duration::from_secs(1);
        assert_eq!(board.due(&wanted, later), vec![clock.clone()]);
        assert!(
            board
                .due(&wanted, t0 + Duration::from_millis(999))
                .is_empty()
        );
        // Both are due at 60 s.
        assert_eq!(
            board.due(&wanted, t0 + Duration::from_secs(60)),
            wanted.to_vec()
        );
        // A widget nobody asked for is never reported.
        assert!(board.due(&[], later).is_empty());
    }

    #[test]
    fn forget_makes_a_widget_due_again() {
        let board = LiveBoard::default();
        let t0 = Instant::now();
        board.store(Widget::KeyboardLayout, fresh(), t0);
        assert!(board.due(&[Widget::KeyboardLayout], t0).is_empty());
        board.forget(&Widget::KeyboardLayout);
        assert_eq!(board.due(&[Widget::KeyboardLayout], t0).len(), 1);
    }

    #[test]
    fn readings_keep_old_values() {
        let board = LiveBoard::default();
        let t0 = Instant::now();
        board.store(Widget::Cpu, fresh(), t0);
        assert_eq!(board.readings().len(), 1);
        assert!(board.readings().contains_key(&Widget::Cpu));
    }
}
