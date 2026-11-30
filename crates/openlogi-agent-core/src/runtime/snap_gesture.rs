//! Option-drag snap wiring: left-button edges from the OS hook drive
//! [`SnapRuntime`] on a worker thread, so the tap callback only forwards edges.
//!
//! The callback side ([`observe_left_button`], [`observe_moved`],
//! [`observe_interrupted`]) never blocks: it reads a thread-local flag and
//! `try_send`s into a bounded queue. Every platform call (window catalog, display
//! list, cursor and modifier reads, placement) runs on the worker. The events are
//! observed only, never swallowed or altered.

use std::cell::Cell;
use std::sync::{Arc, mpsc};
use std::thread;

use openlogi_core::config::{Config, KeyModifiers};
use openlogi_core::workspaces::{SnapModifier, SnapSettings};
use openlogi_workspaces::platform::WorkspacePlatform;
use openlogi_workspaces::snap::SnapRuntime;
use openlogi_workspaces_core::model::{CatalogWindow, DisplayIdentity, Point, Rect};
use tracing::{debug, warn};

/// Edges buffered between the tap callback and the worker before drops begin.
const EDGE_QUEUE_DEPTH: usize = 256;

/// A left-button gesture edge forwarded from the tap callback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SnapEdge {
    /// The left button went down.
    Down,
    /// The pointer moved while the left button was held.
    Dragged,
    /// The left button went up.
    Up,
    /// The OS interrupted capture; any open gesture must end without snapping.
    Interrupted,
}

/// Non-blocking handle the tap callback uses to forward edges.
#[derive(Clone)]
pub(crate) struct SnapEdgeSender(mpsc::SyncSender<SnapEdge>);

impl SnapEdgeSender {
    /// Queue `edge` for the worker. Drops it when the queue is full so the
    /// callback never waits on the worker.
    fn send(&self, edge: SnapEdge) {
        if self.0.try_send(edge).is_err() {
            debug!(?edge, "snap edge queue full or closed; edge dropped");
        }
    }
}

thread_local! {
    /// Whether the left button is down, as the tap callback last saw it.
    static LEFT_DOWN: Cell<bool> = const { Cell::new(false) };
}

/// Forward a left-button press or release seen by the tap callback.
pub(crate) fn observe_left_button(sender: &SnapEdgeSender, pressed: bool) {
    LEFT_DOWN.with(|held| held.set(pressed));
    sender.send(if pressed {
        SnapEdge::Down
    } else {
        SnapEdge::Up
    });
}

/// Forward pointer motion, but only while the left button is held.
pub(crate) fn observe_moved(sender: &SnapEdgeSender) {
    if LEFT_DOWN.with(Cell::get) {
        sender.send(SnapEdge::Dragged);
    }
}

/// Forward a capture interruption; a button-up the tap missed must not leave a gesture open.
pub(crate) fn observe_interrupted(sender: &SnapEdgeSender) {
    if LEFT_DOWN.with(|held| held.replace(false)) {
        sender.send(SnapEdge::Interrupted);
    }
}

/// Start the snap worker thread and return the sender the tap callback uses.
/// The worker exits when every sender is dropped.
pub(crate) fn spawn(snap: Arc<SnapRuntime>) -> SnapEdgeSender {
    let (tx, rx) = mpsc::sync_channel(EDGE_QUEUE_DEPTH);
    let spawned = thread::Builder::new()
        .name("openlogi-snap".into())
        .spawn(move || {
            let platform = openlogi_workspaces::host_platform();
            let mut tracker = SnapTracker::default();
            while let Ok(edge) = rx.recv() {
                handle_edge(edge, &snap, platform.as_ref(), &mut tracker);
            }
        });
    if let Err(err) = spawned {
        warn!(error = %err, "could not start the snap worker; Option-drag snap is off");
    }
    SnapEdgeSender(tx)
}

fn handle_edge(
    edge: SnapEdge,
    snap: &SnapRuntime,
    platform: &dyn WorkspacePlatform,
    tracker: &mut SnapTracker,
) {
    match edge {
        SnapEdge::Down => on_down(snap, platform, tracker),
        SnapEdge::Dragged => {
            if let Some(point) = cursor() {
                tracker.drag(snap, point, held_now());
            }
        }
        SnapEdge::Up => {
            // Snap only when the press dragged the window itself. An Option-drag
            // inside a window (a file in Finder, a selection) must leave it alone.
            let Some(target) = tracker.target() else {
                return;
            };
            let dragged_window = platform
                .read_window_frame(target.pid, target.window_id)
                .is_some_and(|now| window_moved(target.start_frame, now));
            if !dragged_window {
                tracker.cancel(snap);
            } else if let Some(rect) = tracker.finish(snap) {
                debug!(?rect, "snap placed window");
            }
        }
        SnapEdge::Interrupted => tracker.cancel(snap),
    }
}

/// Begin a gesture when snap is enabled and its modifier is held at the press.
fn on_down(snap: &SnapRuntime, platform: &dyn WorkspacePlatform, tracker: &mut SnapTracker) {
    // A press that starts a new gesture ends the previous one without snapping.
    tracker.cancel(snap);
    let held = held_now();
    // Reading the config is file I/O, so do it only while some modifier is held.
    if held.is_empty() {
        return;
    }
    let Some(settings) = load_snap_settings() else {
        return;
    };
    if !armed(settings, held) {
        return;
    }
    snap.set_minimum_drag_distance_px(f64::from(settings.minimum_drag_distance_px));
    snap.set_gap_px(settings.gap_px);
    let Some(point) = cursor() else { return };
    let Ok(catalog) = platform.window_catalog() else {
        return;
    };
    let Some((pid, window_id, start_frame)) = window_at(&catalog, point) else {
        return;
    };
    let Ok(displays) = platform.live_displays() else {
        return;
    };
    if displays.is_empty() {
        return;
    }
    tracker.begin(
        snap,
        point,
        Target {
            pid,
            window_id,
            start_frame,
            modifier: settings.modifier,
            displays,
        },
    );
}

fn load_snap_settings() -> Option<SnapSettings> {
    match Config::load_or_default() {
        Ok(config) => Some(config.app_settings.workspaces.snap),
        Err(err) => {
            warn!(?err, "snap: could not read the config");
            None
        }
    }
}

fn cursor() -> Option<Point> {
    openlogi_hook::cursor_position().map(|p| Point::new(p.x, p.y))
}

fn held_now() -> KeyModifiers {
    openlogi_hook::held_modifiers()
}

/// Whether the configured snap modifier is held.
pub(crate) fn snap_modifier_held(modifier: SnapModifier, held: KeyModifiers) -> bool {
    match modifier {
        SnapModifier::Option => held.option,
        SnapModifier::Control => held.control,
        SnapModifier::Command => held.command,
        SnapModifier::Shift => held.shift,
    }
}

/// Whether a press with `held` modifiers should start a snap gesture.
pub(crate) fn armed(settings: SnapSettings, held: KeyModifiers) -> bool {
    settings.enabled && snap_modifier_held(settings.modifier, held)
}

/// The front-most on-screen window containing `point`. The catalog is in
/// front-to-back order, as the window server lists it.
pub(crate) fn window_at(catalog: &[CatalogWindow], point: Point) -> Option<(i32, u32, Rect)> {
    catalog
        .iter()
        .find(|w| w.on_screen && w.frame.contains_point(point))
        .map(|w| (w.pid, w.window_id, w.frame))
}

/// Origin travel (in points) above which a drag counts as moving the window.
const WINDOW_MOVE_THRESHOLD_PT: f64 = 4.0;

/// Whether the window's origin moved between the press and the release.
pub(crate) fn window_moved(start: Rect, now: Rect) -> bool {
    (now.x - start.x).abs() > WINDOW_MOVE_THRESHOLD_PT
        || (now.y - start.y).abs() > WINDOW_MOVE_THRESHOLD_PT
}

/// The display holding `point`, falling back to the main display, then the first.
fn display_for_point(displays: &[DisplayIdentity], point: Point) -> Option<&DisplayIdentity> {
    displays
        .iter()
        .find(|d| d.frame.contains_point(point))
        .or_else(|| displays.iter().find(|d| d.is_main))
        .or_else(|| displays.first())
}

/// What a press resolved to: the window under the pointer and the displays to
/// lay out against, captured once so drag frames never re-query the OS.
pub(crate) struct Target {
    pub(crate) pid: i32,
    pub(crate) window_id: u32,
    /// The window's frame at the press, to tell a window drag from a content drag.
    pub(crate) start_frame: Rect,
    pub(crate) modifier: SnapModifier,
    pub(crate) displays: Vec<DisplayIdentity>,
}

struct Tracked {
    gesture_id: u64,
    last_point: Point,
    target: Target,
}

/// The open gesture, if any. Only the worker thread touches it.
#[derive(Default)]
pub(crate) struct SnapTracker {
    active: Option<Tracked>,
}

impl SnapTracker {
    /// Open a gesture for `target`, pressed at `point`.
    pub(crate) fn begin(&mut self, snap: &SnapRuntime, point: Point, target: Target) {
        let gesture_id = snap.on_mouse_down(point, true);
        self.active = Some(Tracked {
            gesture_id,
            last_point: point,
            target,
        });
    }

    /// Feed a pointer position. `held` is the modifier state at this moment;
    /// releasing the modifier mid-drag clears the highlighted zone.
    pub(crate) fn drag(&mut self, snap: &SnapRuntime, point: Point, held: KeyModifiers) {
        let Some(tracked) = self.active.as_mut() else {
            return;
        };
        tracked.last_point = point;
        let modifier_held = snap_modifier_held(tracked.target.modifier, held);
        let Some(display) = display_for_point(&tracked.target.displays, point) else {
            return;
        };
        snap.on_mouse_dragged(tracked.gesture_id, point, modifier_held, display);
    }

    /// The open gesture's target, if any.
    pub(crate) fn target(&self) -> Option<&Target> {
        self.active.as_ref().map(|t| &t.target)
    }

    /// Close the gesture on release. Returns the placed frame when a zone was
    /// highlighted and the modifier was held at the last drag.
    pub(crate) fn finish(&mut self, snap: &SnapRuntime) -> Option<Rect> {
        let tracked = self.active.take()?;
        snap.on_mouse_up(
            tracked.gesture_id,
            tracked.target.pid,
            tracked.target.window_id,
        )
    }

    /// Close the gesture without snapping. The zone is cleared before the
    /// release, so the release cannot place the window.
    pub(crate) fn cancel(&mut self, snap: &SnapRuntime) {
        let Some(tracked) = self.active.take() else {
            return;
        };
        if let Some(display) = display_for_point(&tracked.target.displays, tracked.last_point) {
            snap.on_mouse_dragged(tracked.gesture_id, tracked.last_point, false, display);
        }
        let _ = snap.on_mouse_up(
            tracked.gesture_id,
            tracked.target.pid,
            tracked.target.window_id,
        );
    }

    /// Whether a gesture is open.
    #[cfg(test)]
    fn is_active(&self) -> bool {
        self.active.is_some()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use openlogi_workspaces::platform::{PlatformError, StepActionOutcome, WorkspacePlatform};
    use openlogi_workspaces_core::model::{AppRef, DisplaySpaces};
    use openlogi_workspaces_core::restore::LiveWindow;
    use openlogi_workspaces_core::wire::SkyLightHealth;

    use super::*;

    /// Records placements; every other capability reports nothing.
    #[derive(Default)]
    struct RecordingPlatform {
        placed: Mutex<Vec<(i32, u32, Rect)>>,
    }

    impl WorkspacePlatform for RecordingPlatform {
        fn accessibility_granted(&self) -> bool {
            true
        }
        fn skylight_health(&self) -> SkyLightHealth {
            SkyLightHealth::default()
        }
        fn live_stage_manager(&self) -> Option<bool> {
            None
        }
        fn live_displays(&self) -> Result<Vec<DisplayIdentity>, PlatformError> {
            Ok(vec![display()])
        }
        fn display_spaces(&self) -> Result<Vec<DisplaySpaces>, PlatformError> {
            Ok(Vec::new())
        }
        fn window_catalog(&self) -> Result<Vec<CatalogWindow>, PlatformError> {
            Ok(Vec::new())
        }
        fn live_windows(&self) -> Result<Vec<LiveWindow>, PlatformError> {
            Ok(Vec::new())
        }
        fn launch_app(&self, _: &AppRef, _: u32) -> StepActionOutcome {
            StepActionOutcome::Skipped("test".into())
        }
        fn hide_app(&self, _: &AppRef) -> StepActionOutcome {
            StepActionOutcome::Skipped("test".into())
        }
        fn quit_app(&self, _: &AppRef) -> StepActionOutcome {
            StepActionOutcome::Skipped("test".into())
        }
        fn move_window_to_space(&self, _: u32, _: u64) -> StepActionOutcome {
            StepActionOutcome::Skipped("test".into())
        }
        fn place_window(&self, pid: i32, wid: u32, frame: Rect, _: bool) -> StepActionOutcome {
            self.placed
                .lock()
                .expect("placed lock")
                .push((pid, wid, frame));
            StepActionOutcome::Ok {
                detail: None,
                frame: Some(frame),
            }
        }
        fn set_full_screen(&self, _: i32, _: u32, _: bool) -> StepActionOutcome {
            StepActionOutcome::Skipped("test".into())
        }
        fn raise_window(&self, _: i32, _: u32) -> StepActionOutcome {
            StepActionOutcome::Skipped("test".into())
        }
        fn read_window_frame(&self, _: i32, _: u32) -> Option<Rect> {
            None
        }
    }

    fn display() -> DisplayIdentity {
        let frame = Rect::new(0.0, 0.0, 1000.0, 800.0);
        DisplayIdentity {
            uuid: "test-display".into(),
            name: "Test".into(),
            vendor_id: 0,
            model_id: 0,
            serial: 0,
            frame,
            visible_frame: frame,
            is_main: true,
            is_built_in: false,
            scale: 1.0,
        }
    }

    fn target(modifier: SnapModifier) -> Target {
        Target {
            pid: 42,
            window_id: 7,
            start_frame: Rect::new(0.0, 0.0, 400.0, 300.0),
            modifier,
            displays: vec![display()],
        }
    }

    fn with_option() -> KeyModifiers {
        KeyModifiers {
            option: true,
            ..KeyModifiers::default()
        }
    }

    fn snap_with(platform: &Arc<RecordingPlatform>) -> SnapRuntime {
        SnapRuntime::new(Arc::clone(platform) as Arc<dyn WorkspacePlatform>)
    }

    #[test]
    fn down_drag_past_threshold_then_up_places_the_window() {
        let platform = Arc::new(RecordingPlatform::default());
        let snap = snap_with(&platform);
        let mut tracker = SnapTracker::default();
        tracker.begin(
            &snap,
            Point::new(600.0, 300.0),
            target(SnapModifier::Option),
        );
        tracker.drag(&snap, Point::new(100.0, 300.0), with_option());
        let placed = tracker.finish(&snap);
        assert!(placed.is_some(), "a highlighted zone must snap on release");
        let calls = platform.placed.lock().expect("lock").clone();
        assert_eq!(calls.len(), 1);
        assert_eq!((calls[0].0, calls[0].1), (42, 7));
        assert!(calls[0].2.max_x() <= 500.0 + 1.0, "left zone stays left");
        assert!(!tracker.is_active());
    }

    #[test]
    fn down_then_up_without_drag_does_not_place() {
        let platform = Arc::new(RecordingPlatform::default());
        let snap = snap_with(&platform);
        let mut tracker = SnapTracker::default();
        tracker.begin(
            &snap,
            Point::new(600.0, 300.0),
            target(SnapModifier::Option),
        );
        assert_eq!(tracker.finish(&snap), None);
        assert!(platform.placed.lock().expect("lock").is_empty());
    }

    #[test]
    fn releasing_the_modifier_mid_drag_cancels_the_snap() {
        let platform = Arc::new(RecordingPlatform::default());
        let snap = snap_with(&platform);
        let mut tracker = SnapTracker::default();
        tracker.begin(
            &snap,
            Point::new(600.0, 300.0),
            target(SnapModifier::Option),
        );
        tracker.drag(&snap, Point::new(100.0, 300.0), with_option());
        tracker.drag(&snap, Point::new(100.0, 300.0), KeyModifiers::default());
        assert_eq!(tracker.finish(&snap), None);
        assert!(platform.placed.lock().expect("lock").is_empty());
    }

    #[test]
    fn interrupted_gesture_never_snaps() {
        let platform = Arc::new(RecordingPlatform::default());
        let snap = snap_with(&platform);
        let mut tracker = SnapTracker::default();
        tracker.begin(
            &snap,
            Point::new(600.0, 300.0),
            target(SnapModifier::Option),
        );
        tracker.drag(&snap, Point::new(100.0, 300.0), with_option());
        tracker.cancel(&snap);
        assert!(!tracker.is_active());
        assert!(platform.placed.lock().expect("lock").is_empty());
    }

    #[test]
    fn a_new_press_closes_the_previous_gesture_without_snapping() {
        let platform = Arc::new(RecordingPlatform::default());
        let snap = snap_with(&platform);
        let mut tracker = SnapTracker::default();
        tracker.begin(
            &snap,
            Point::new(600.0, 300.0),
            target(SnapModifier::Option),
        );
        tracker.drag(&snap, Point::new(100.0, 300.0), with_option());
        tracker.cancel(&snap);
        tracker.begin(
            &snap,
            Point::new(600.0, 300.0),
            target(SnapModifier::Option),
        );
        assert_eq!(tracker.finish(&snap), None);
        assert!(platform.placed.lock().expect("lock").is_empty());
    }

    #[test]
    fn drag_without_an_open_gesture_is_ignored() {
        let platform = Arc::new(RecordingPlatform::default());
        let snap = snap_with(&platform);
        let mut tracker = SnapTracker::default();
        tracker.drag(&snap, Point::new(100.0, 300.0), with_option());
        assert_eq!(tracker.finish(&snap), None);
    }

    #[test]
    fn gate_needs_enabled_and_the_configured_modifier() {
        let mut settings = SnapSettings::default();
        assert!(armed(settings, with_option()));
        assert!(!armed(settings, KeyModifiers::default()));
        assert!(!armed(
            settings,
            KeyModifiers {
                control: true,
                ..KeyModifiers::default()
            }
        ));
        settings.modifier = SnapModifier::Shift;
        assert!(!armed(settings, with_option()));
        assert!(armed(
            settings,
            KeyModifiers {
                shift: true,
                ..KeyModifiers::default()
            }
        ));
        settings.enabled = false;
        assert!(!armed(
            settings,
            KeyModifiers {
                shift: true,
                ..KeyModifiers::default()
            }
        ));
    }

    #[test]
    fn window_at_picks_the_front_most_on_screen_window_under_the_point() {
        let window = |wid, pid, frame, on_screen| CatalogWindow {
            window_id: wid,
            pid,
            bundle_id: None,
            app_name: String::new(),
            frame,
            layer: 0,
            on_screen,
            space_ids: Vec::new(),
        };
        let back = Rect::new(0.0, 0.0, 800.0, 600.0);
        let front = Rect::new(100.0, 100.0, 300.0, 300.0);
        let hidden = Rect::new(150.0, 150.0, 100.0, 100.0);
        // Front-to-back order: the hidden window is topmost but not on screen.
        let catalog = [
            window(3, 30, hidden, false),
            window(2, 20, front, true),
            window(1, 10, back, true),
        ];
        assert_eq!(
            window_at(&catalog, Point::new(200.0, 200.0)),
            Some((20, 2, front))
        );
        assert_eq!(
            window_at(&catalog, Point::new(700.0, 500.0)),
            Some((10, 1, back))
        );
        assert_eq!(window_at(&catalog, Point::new(900.0, 900.0)), None);
    }

    #[test]
    fn only_a_moved_window_counts_as_a_window_drag() {
        let start = Rect::new(100.0, 100.0, 400.0, 300.0);
        // Content drag: the window stayed put (sub-threshold jitter included).
        assert!(!window_moved(start, start));
        assert!(!window_moved(start, Rect::new(103.0, 98.0, 400.0, 300.0)));
        // Title-bar drag: the origin travelled.
        assert!(window_moved(start, Rect::new(160.0, 100.0, 400.0, 300.0)));
        assert!(window_moved(start, Rect::new(100.0, 40.0, 400.0, 300.0)));
    }
}
