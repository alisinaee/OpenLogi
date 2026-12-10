//! Sans-I/O page scroll threshold and gesture state machine for the App Switcher.
//!
//! Pure data and transitions (`wasm32-unknown-unknown`-portable, no `Instant`).

use serde::{Deserialize, Serialize};

/// Minimum allowed page-turn scroll threshold in pixels.
pub const MIN_PAGE_SCROLL_THRESHOLD_PX: u16 = 20;
/// Default page-turn scroll threshold in pixels (Medium = 3 wheel notches).
pub const DEFAULT_PAGE_SCROLL_THRESHOLD_PX: u16 = 120;
/// Maximum allowed page-turn scroll threshold in pixels.
pub const MAX_PAGE_SCROLL_THRESHOLD_PX: u16 = 400;
/// Pixel equivalent of one discrete mouse-wheel line notch.
pub const WHEEL_LINE_PX: f32 = 40.0;
/// Maximum rubber-band excursion in logical points at the first/last page.
pub const MAX_EDGE_BOUNCE_PX: f32 = 28.0;
/// Quiet duration in ms before an un-ended sub-threshold drag springs back.
pub const IDLE_SPRING_BACK_MS: u64 = 140;
/// Quiet duration in ms before absorbed post-commit momentum expires.
pub const MOMENTUM_ABSORB_MS: u64 = 220;

const fn default_true() -> bool {
    true
}

const fn default_threshold_px() -> u16 {
    DEFAULT_PAGE_SCROLL_THRESHOLD_PX
}

/// Visual transition used when switching between App Switcher pages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageAnimation {
    /// Side-by-side macOS Spaces-style horizontal slide.
    #[default]
    Slide,
    /// Crossfade transition (also used when Reduce Motion is enabled).
    Fade,
    /// Instant switch with no transition animation.
    None,
}

/// User configuration for App Switcher scroll-to-page switching.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageScrollSettings {
    /// Whether scrolling turns pages in the App Switcher. Off by default:
    /// the wheel scrolls a page's contents, and the tabs turn pages.
    #[serde(default)]
    pub enabled: bool,
    /// Accumulated scroll pixels required to commit a page turn (`20..=400`).
    #[serde(default = "default_threshold_px")]
    pub threshold_px: u16,
    /// Absorb remaining gesture momentum after one page turn until gesture end.
    #[serde(default = "default_true")]
    pub one_page_per_gesture: bool,
    /// Match macOS natural scroll direction.
    #[serde(default = "default_true")]
    pub natural_direction: bool,
    /// Animation style when changing pages.
    #[serde(default)]
    pub animation: PageAnimation,
}

impl Default for PageScrollSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold_px: DEFAULT_PAGE_SCROLL_THRESHOLD_PX,
            one_page_per_gesture: true,
            natural_direction: true,
            animation: PageAnimation::Slide,
        }
    }
}

impl PageScrollSettings {
    /// Clamp `threshold_px` into `MIN_PAGE_SCROLL_THRESHOLD_PX..=MAX_PAGE_SCROLL_THRESHOLD_PX`.
    #[must_use]
    pub const fn clamped_threshold_px(&self) -> u16 {
        let t = self.threshold_px;
        if t < MIN_PAGE_SCROLL_THRESHOLD_PX {
            MIN_PAGE_SCROLL_THRESHOLD_PX
        } else if t > MAX_PAGE_SCROLL_THRESHOLD_PX {
            MAX_PAGE_SCROLL_THRESHOLD_PX
        } else {
            t
        }
    }
}

/// Unit of a scroll event's delta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollUnit {
    /// Logical or device pixels (trackpad smooth scroll).
    Pixels,
    /// Discrete wheel notches / lines (`1.0` line = [`WHEEL_LINE_PX`]).
    Lines,
}

/// Lifecycle phase of a scroll / trackpad gesture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollPhase {
    /// Gesture started (`TouchPhase::Started`).
    Began,
    /// Active finger movement (`TouchPhase::Moved`).
    Moved,
    /// Fingers lifted (`TouchPhase::Ended`).
    Ended,
    /// Post-release OS momentum coasting.
    Momentum,
    /// Discrete mouse wheel notch with no gesture phase.
    Discrete,
}

/// One scroll input fed into [`PageScrollState`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollInput {
    /// Horizontal delta.
    pub dx: f32,
    /// Vertical delta.
    pub dy: f32,
    /// Unit of `dx` and `dy`.
    pub unit: ScrollUnit,
    /// Gesture phase.
    pub phase: ScrollPhase,
    /// Monotonic caller timestamp in milliseconds.
    pub now_ms: u64,
}

/// Output produced by [`PageScrollState::feed`] or [`PageScrollState::tick_idle`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PageScrollStep {
    /// Normalized drag progress in `-1.0..=1.0` (negative = pulling toward next page).
    pub visual_offset_frac: f32,
    /// Boundary rubber-band offset in logical points (`-MAX_EDGE_BOUNCE_PX..=MAX_EDGE_BOUNCE_PX`).
    pub edge_bounce_px: f32,
    /// Page delta to commit (`Some(1)` next, `Some(-1)` previous, `None` no commit).
    pub commit_delta: Option<i8>,
    /// Whether an active sub-threshold pull is currently in progress.
    pub is_dragging: bool,
}

/// Stateful sans-I/O accumulator for scroll-to-page switching.
#[derive(Clone, Debug)]
pub struct PageScrollState {
    settings: PageScrollSettings,
    accum_px: f32,
    committed_this_gesture: bool,
    last_event_ms: Option<u64>,
    is_dragging: bool,
}

impl Default for PageScrollState {
    fn default() -> Self {
        Self::new(PageScrollSettings::default())
    }
}

impl PageScrollState {
    /// Construct a new pager state machine with `settings`.
    #[must_use]
    pub const fn new(settings: PageScrollSettings) -> Self {
        Self {
            settings,
            accum_px: 0.0,
            committed_this_gesture: false,
            last_event_ms: None,
            is_dragging: false,
        }
    }

    /// Update the active settings without resetting an in-progress gesture unless disabled.
    pub const fn set_settings(&mut self, settings: PageScrollSettings) {
        self.settings = settings;
        if !self.settings.enabled {
            self.reset();
        }
    }

    /// Current settings.
    #[must_use]
    pub const fn settings(&self) -> PageScrollSettings {
        self.settings
    }

    /// Clear accumulated scroll state.
    pub const fn reset(&mut self) {
        self.accum_px = 0.0;
        self.committed_this_gesture = false;
        self.last_event_ms = None;
        self.is_dragging = false;
    }

    /// Feed one scroll event and return visual feedback + optional page commit.
    #[must_use]
    pub fn feed(&mut self, input: ScrollInput, current_page: u8, page_count: u8) -> PageScrollStep {
        if !self.settings.enabled || page_count < 2 {
            self.reset();
            return PageScrollStep::default();
        }

        match input.phase {
            ScrollPhase::Began => {
                self.accum_px = 0.0;
                self.committed_this_gesture = false;
                self.is_dragging = false;
                self.last_event_ms = Some(input.now_ms);
                if input.dx == 0.0 && input.dy == 0.0 {
                    return PageScrollStep::default();
                }
            }
            ScrollPhase::Ended => {
                // Keep the commit latch: macOS delivers the flick's momentum
                // *after* the fingers lift (GPUI reports it as `Moved`), and it
                // must not turn a second page. `Began` or a quiet gap of
                // `MOMENTUM_ABSORB_MS` releases it.
                self.accum_px = 0.0;
                self.is_dragging = false;
                self.last_event_ms = Some(input.now_ms);
                return PageScrollStep::default();
            }
            ScrollPhase::Moved | ScrollPhase::Momentum | ScrollPhase::Discrete => {}
        }

        if self.committed_this_gesture
            && self
                .last_event_ms
                .is_some_and(|last| input.now_ms.saturating_sub(last) >= MOMENTUM_ABSORB_MS)
        {
            self.committed_this_gesture = false;
            self.accum_px = 0.0;
        }
        if !self.committed_this_gesture
            && self.is_dragging
            && self
                .last_event_ms
                .is_some_and(|last| input.now_ms.saturating_sub(last) >= IDLE_SPRING_BACK_MS)
        {
            self.accum_px = 0.0;
            self.is_dragging = false;
        }
        self.last_event_ms = Some(input.now_ms);

        if self.committed_this_gesture
            && (self.settings.one_page_per_gesture || input.phase == ScrollPhase::Momentum)
        {
            return PageScrollStep::default();
        }

        let raw = if input.dx.abs() > input.dy.abs() * 1.4 {
            input.dx
        } else {
            input.dy
        };
        let px = match input.unit {
            ScrollUnit::Pixels => raw,
            ScrollUnit::Lines => raw * WHEEL_LINE_PX,
        };
        let signed = if self.settings.natural_direction {
            px
        } else {
            -px
        };
        if signed == 0.0 {
            return self.current_step(current_page, page_count);
        }

        self.accum_px += signed;
        let thresh = f32::from(self.settings.clamped_threshold_px());

        // Rubber-band without committing when pulling past the first or last page.
        let pulling_before_first = current_page == 0 && self.accum_px > 0.0;
        let pulling_past_last = current_page.saturating_add(1) >= page_count && self.accum_px < 0.0;
        if pulling_before_first || pulling_past_last {
            self.is_dragging = true;
            let frac = (self.accum_px / thresh).clamp(-1.0, 1.0);
            return PageScrollStep {
                visual_offset_frac: 0.0,
                edge_bounce_px: frac * MAX_EDGE_BOUNCE_PX,
                commit_delta: None,
                is_dragging: true,
            };
        }

        if self.accum_px.abs() >= thresh {
            let delta = if self.accum_px < 0.0 { 1 } else { -1 };
            self.accum_px = 0.0;
            self.is_dragging = false;
            self.committed_this_gesture = self.settings.one_page_per_gesture;
            return PageScrollStep {
                visual_offset_frac: 0.0,
                edge_bounce_px: 0.0,
                commit_delta: Some(delta),
                is_dragging: false,
            };
        }

        self.is_dragging = true;
        PageScrollStep {
            visual_offset_frac: (self.accum_px / thresh).clamp(-1.0, 1.0),
            edge_bounce_px: 0.0,
            commit_delta: None,
            is_dragging: true,
        }
    }

    fn current_step(&self, current_page: u8, page_count: u8) -> PageScrollStep {
        if !self.is_dragging {
            return PageScrollStep::default();
        }
        let thresh = f32::from(self.settings.clamped_threshold_px());
        let pulling_before_first = current_page == 0 && self.accum_px > 0.0;
        let pulling_past_last = current_page.saturating_add(1) >= page_count && self.accum_px < 0.0;
        if pulling_before_first || pulling_past_last {
            let frac = (self.accum_px / thresh).clamp(-1.0, 1.0);
            PageScrollStep {
                visual_offset_frac: 0.0,
                edge_bounce_px: frac * MAX_EDGE_BOUNCE_PX,
                commit_delta: None,
                is_dragging: true,
            }
        } else {
            PageScrollStep {
                visual_offset_frac: (self.accum_px / thresh).clamp(-1.0, 1.0),
                edge_bounce_px: 0.0,
                commit_delta: None,
                is_dragging: true,
            }
        }
    }

    /// Expire an idle drag after [`IDLE_SPRING_BACK_MS`] or momentum absorption after [`MOMENTUM_ABSORB_MS`].
    pub const fn tick_idle(&mut self, now_ms: u64) -> Option<PageScrollStep> {
        let Some(last) = self.last_event_ms else {
            return None;
        };
        let elapsed = now_ms.saturating_sub(last);
        if self.committed_this_gesture && elapsed >= MOMENTUM_ABSORB_MS {
            self.committed_this_gesture = false;
        }
        if (self.is_dragging || self.accum_px != 0.0) && elapsed >= IDLE_SPRING_BACK_MS {
            self.accum_px = 0.0;
            self.is_dragging = false;
            return Some(PageScrollStep {
                visual_offset_frac: 0.0,
                edge_bounce_px: 0.0,
                commit_delta: None,
                is_dragging: false,
            });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pager with scroll paging switched on; the default has it off.
    fn enabled() -> PageScrollState {
        PageScrollState::new(PageScrollSettings {
            enabled: true,
            ..PageScrollSettings::default()
        })
    }

    fn px_input(dx: f32, dy: f32, phase: ScrollPhase, now_ms: u64) -> ScrollInput {
        ScrollInput {
            dx,
            dy,
            unit: ScrollUnit::Pixels,
            phase,
            now_ms,
        }
    }

    #[test]
    fn sub_threshold_scroll_never_commits_and_reports_pull() {
        let mut state = enabled();
        let step = state.feed(px_input(0.0, -60.0, ScrollPhase::Moved, 10), 0, 3);
        assert_eq!(step.commit_delta, None);
        assert!(step.is_dragging);
        assert!((step.visual_offset_frac - (-0.5)).abs() < 0.01);
        assert_eq!(step.edge_bounce_px, 0.0);
    }

    #[test]
    fn crossing_threshold_commits_exactly_once_and_absorbs_momentum() {
        let mut state = enabled();
        let s1 = state.feed(px_input(0.0, -70.0, ScrollPhase::Moved, 10), 0, 3);
        assert_eq!(s1.commit_delta, None);

        let s2 = state.feed(px_input(0.0, -60.0, ScrollPhase::Moved, 20), 0, 3);
        assert_eq!(s2.commit_delta, Some(1));

        // Subsequent moved and momentum events in the same gesture are absorbed.
        let s3 = state.feed(px_input(0.0, -200.0, ScrollPhase::Moved, 30), 1, 3);
        assert_eq!(s3.commit_delta, None);
        let s4 = state.feed(px_input(0.0, -300.0, ScrollPhase::Momentum, 50), 1, 3);
        assert_eq!(s4.commit_delta, None);

        // Lifting the fingers does not release the latch: the flick's momentum
        // arrives afterwards as plain `Moved` events and must stay absorbed.
        let _ = state.feed(px_input(0.0, 0.0, ScrollPhase::Ended, 60), 1, 3);
        let s5 = state.feed(px_input(0.0, -130.0, ScrollPhase::Moved, 80), 1, 3);
        assert_eq!(
            s5.commit_delta, None,
            "post-release momentum turned a second page"
        );
        let s6 = state.feed(px_input(0.0, -130.0, ScrollPhase::Moved, 150), 1, 3);
        assert_eq!(s6.commit_delta, None);

        // A new gesture (`Began`) turns the next page at once.
        let _ = state.feed(px_input(0.0, 0.0, ScrollPhase::Began, 170), 1, 3);
        let s7 = state.feed(px_input(0.0, -130.0, ScrollPhase::Moved, 180), 1, 3);
        assert_eq!(s7.commit_delta, Some(1));
    }

    #[test]
    fn momentum_after_release_expires_after_a_quiet_gap() {
        let mut state = enabled();
        let s1 = state.feed(px_input(0.0, -130.0, ScrollPhase::Moved, 10), 0, 3);
        assert_eq!(s1.commit_delta, Some(1));
        let _ = state.feed(px_input(0.0, 0.0, ScrollPhase::Ended, 20), 1, 3);
        let s2 = state.feed(
            px_input(0.0, -130.0, ScrollPhase::Moved, 20 + MOMENTUM_ABSORB_MS),
            1,
            3,
        );
        assert_eq!(s2.commit_delta, Some(1));
    }

    #[test]
    fn quiet_gap_expires_momentum_absorption() {
        let mut state = enabled();
        let s1 = state.feed(px_input(0.0, -130.0, ScrollPhase::Moved, 100), 0, 3);
        assert_eq!(s1.commit_delta, Some(1));
        let s2 = state.feed(px_input(0.0, -150.0, ScrollPhase::Momentum, 200), 1, 3);
        assert_eq!(s2.commit_delta, None);

        let s3 = state.feed(px_input(0.0, -130.0, ScrollPhase::Moved, 450), 1, 3);
        assert_eq!(s3.commit_delta, Some(1));
    }

    #[test]
    fn reversing_direction_subtracts_accumulator() {
        let mut state = enabled();
        let _ = state.feed(px_input(0.0, -90.0, ScrollPhase::Moved, 10), 1, 3);
        let s2 = state.feed(px_input(0.0, 60.0, ScrollPhase::Moved, 20), 1, 3);
        assert_eq!(s2.commit_delta, None);
        assert!((s2.visual_offset_frac - (-0.25)).abs() < 0.01);
    }

    #[test]
    fn horizontal_swipe_wins_when_dominant() {
        let mut state = enabled();
        let step = state.feed(px_input(-130.0, -50.0, ScrollPhase::Moved, 10), 0, 3);
        assert_eq!(step.commit_delta, Some(1));
    }

    #[test]
    fn wheel_lines_count_40px_per_notch() {
        let mut state = enabled();
        let line = ScrollInput {
            dx: 0.0,
            dy: -1.0,
            unit: ScrollUnit::Lines,
            phase: ScrollPhase::Moved,
            now_ms: 10,
        };
        assert_eq!(state.feed(line, 0, 3).commit_delta, None);
        assert_eq!(
            state
                .feed(ScrollInput { now_ms: 20, ..line }, 0, 3)
                .commit_delta,
            None
        );
        assert_eq!(
            state
                .feed(ScrollInput { now_ms: 30, ..line }, 0, 3)
                .commit_delta,
            Some(1)
        );
    }

    #[test]
    fn rubber_band_clamps_at_first_and_last_page_without_commit() {
        let mut state = enabled();
        // Trying to go before page 0 rubber-bands right (positive) and never commits.
        let at_first = state.feed(px_input(0.0, 200.0, ScrollPhase::Moved, 10), 0, 3);
        assert_eq!(at_first.commit_delta, None);
        assert_eq!(at_first.visual_offset_frac, 0.0);
        assert!(at_first.edge_bounce_px > 0.0 && at_first.edge_bounce_px <= MAX_EDGE_BOUNCE_PX);

        // Trying to go past last page rubber-bands left (negative) and never commits.
        state.reset();
        let at_last = state.feed(px_input(0.0, -200.0, ScrollPhase::Moved, 20), 2, 3);
        assert_eq!(at_last.commit_delta, None);
        assert_eq!(at_last.visual_offset_frac, 0.0);
        assert!(at_last.edge_bounce_px < 0.0 && at_last.edge_bounce_px >= -MAX_EDGE_BOUNCE_PX);
    }

    #[test]
    fn idle_spring_back_clears_pull_after_140ms() {
        let mut state = enabled();
        let s1 = state.feed(px_input(0.0, -50.0, ScrollPhase::Moved, 100), 0, 3);
        assert!(s1.is_dragging);
        assert_eq!(state.tick_idle(200), None);
        let reset = state.tick_idle(250).expect("must spring back after 140ms");
        assert!(!reset.is_dragging);
        assert_eq!(reset.visual_offset_frac, 0.0);
        assert_eq!(reset.edge_bounce_px, 0.0);
    }

    #[test]
    fn disabled_pager_never_pages_or_drags() {
        let mut state = PageScrollState::new(PageScrollSettings {
            enabled: false,
            ..PageScrollSettings::default()
        });
        let step = state.feed(px_input(0.0, -300.0, ScrollPhase::Moved, 10), 0, 3);
        assert_eq!(step, PageScrollStep::default());
    }

    #[test]
    fn began_phase_with_non_zero_delta_accumulates_and_commits() {
        let mut state = enabled();
        let pull = state.feed(px_input(0.0, -60.0, ScrollPhase::Began, 10), 0, 3);
        assert!(pull.is_dragging);
        assert_eq!(pull.commit_delta, None);
        let commit = state.feed(px_input(0.0, -70.0, ScrollPhase::Moved, 20), 0, 3);
        assert_eq!(commit.commit_delta, Some(1));
    }
}
