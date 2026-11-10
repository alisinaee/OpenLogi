//! Left + right mouse chord: the two primary buttons pressed together.
//!
//! The first button always passes through, so a click is never delayed or
//! replayed. Only the second button is swallowed, and only when the chord
//! fires. This state machine takes the press time explicitly, so tests drive
//! it without a clock.

use std::time::Instant;

use openlogi_core::binding::{ButtonId, CHORD_WINDOW};

/// What the callback does with a primary-button edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChordStep {
    /// Not part of a chord: the native event goes through.
    PassThrough,
    /// The second button completes a chord. The caller queues the action and,
    /// only if it was accepted, calls [`ChordTracker::swallow`] for this button.
    Complete(ButtonId),
}

/// Which primary button is down and since when, and which second button is
/// swallowed until its release.
#[derive(Debug, Default)]
pub(crate) struct ChordTracker {
    first: Option<(ButtonId, Instant)>,
    swallowed: Option<ButtonId>,
}

impl ChordTracker {
    /// Records a primary-button press at `now`. `chord_bound` says a left+right
    /// chord applies to this source.
    pub(crate) fn press(&mut self, id: ButtonId, now: Instant, chord_bound: bool) -> ChordStep {
        let first = self.first.take();
        if let Some((other, since)) = first
            && chord_bound
            && other != id
            && now.saturating_duration_since(since) <= CHORD_WINDOW
        {
            return ChordStep::Complete(id);
        }
        self.first = Some((id, now));
        ChordStep::PassThrough
    }

    /// Marks `id`'s press as swallowed, so its release is swallowed too.
    pub(crate) fn swallow(&mut self, id: ButtonId) {
        self.swallowed = Some(id);
    }

    /// Records a release. Returns `true` when the release is of a swallowed
    /// press, so the caller must swallow it too.
    pub(crate) fn release(&mut self, id: ButtonId) -> bool {
        if self.swallowed == Some(id) {
            self.swallowed = None;
            return true;
        }
        if self.first.is_some_and(|(held, _)| held == id) {
            self.first = None;
        }
        false
    }

    /// Forgets all state, after the OS hook was interrupted.
    pub(crate) fn cancel(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const LEFT: ButtonId = ButtonId::LeftClick;
    const RIGHT: ButtonId = ButtonId::RightClick;

    #[test]
    fn left_then_right_inside_the_window_completes_once() {
        let mut chord = ChordTracker::default();
        let t0 = Instant::now();
        assert_eq!(chord.press(LEFT, t0, true), ChordStep::PassThrough);
        let step = chord.press(RIGHT, t0 + Duration::from_millis(40), true);
        assert_eq!(step, ChordStep::Complete(RIGHT));
        chord.swallow(RIGHT);
        assert!(
            chord.release(RIGHT),
            "the second press's release is swallowed"
        );
        assert!(
            !chord.release(LEFT),
            "the first button's release passes through"
        );
    }

    #[test]
    fn right_then_left_is_the_mirror_image() {
        let mut chord = ChordTracker::default();
        let t0 = Instant::now();
        assert_eq!(chord.press(RIGHT, t0, true), ChordStep::PassThrough);
        assert_eq!(
            chord.press(LEFT, t0 + Duration::from_millis(10), true),
            ChordStep::Complete(LEFT)
        );
        chord.swallow(LEFT);
        assert!(chord.release(LEFT));
        assert!(!chord.release(RIGHT));
    }

    #[test]
    fn outside_the_window_nothing_fires_and_nothing_is_swallowed() {
        let mut chord = ChordTracker::default();
        let t0 = Instant::now();
        assert_eq!(chord.press(LEFT, t0, true), ChordStep::PassThrough);
        let late = t0 + CHORD_WINDOW + Duration::from_millis(1);
        assert_eq!(chord.press(RIGHT, late, true), ChordStep::PassThrough);
        assert!(!chord.release(RIGHT));
    }

    #[test]
    fn no_chord_bound_means_nothing_is_swallowed() {
        let mut chord = ChordTracker::default();
        let t0 = Instant::now();
        assert_eq!(chord.press(LEFT, t0, false), ChordStep::PassThrough);
        assert_eq!(
            chord.press(RIGHT, t0 + Duration::from_millis(5), false),
            ChordStep::PassThrough
        );
        assert!(!chord.release(RIGHT));
    }

    #[test]
    fn a_long_held_first_button_is_a_drag_not_a_chord() {
        let mut chord = ChordTracker::default();
        let t0 = Instant::now();
        assert_eq!(chord.press(LEFT, t0, true), ChordStep::PassThrough);
        let two_seconds = t0 + Duration::from_secs(2);
        assert_eq!(
            chord.press(RIGHT, two_seconds, true),
            ChordStep::PassThrough
        );
    }

    #[test]
    fn a_repeated_button_is_not_a_chord() {
        let mut chord = ChordTracker::default();
        let t0 = Instant::now();
        assert_eq!(chord.press(LEFT, t0, true), ChordStep::PassThrough);
        assert_eq!(
            chord.press(LEFT, t0 + Duration::from_millis(5), true),
            ChordStep::PassThrough
        );
    }

    #[test]
    fn an_interrupt_clears_a_pending_first_button() {
        let mut chord = ChordTracker::default();
        let t0 = Instant::now();
        assert_eq!(chord.press(LEFT, t0, true), ChordStep::PassThrough);
        chord.cancel();
        assert_eq!(
            chord.press(RIGHT, t0 + Duration::from_millis(5), true),
            ChordStep::PassThrough,
            "a cancelled first press cannot complete a chord"
        );
    }
}
