use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use openlogi_core::app::ForegroundApp;
use openlogi_core::binding::{ButtonId, StepPx};
use openlogi_core::switcher_layout::{
    CanvasView, ClipboardRowData, SwitcherLayout, SwitcherSources,
};
use openlogi_core::switcher_rows::{SwitcherRows, SwitcherWindow};

use super::*;

/// The default canvas with `ids` as its windows, in the Windows section.
fn window_view(ids: &[u32]) -> CanvasView {
    window_page_view(ids, &[], 0)
}

/// Like [`window_view`], on page `page` of a switcher named `pages`.
fn window_page_view(ids: &[u32], pages: &[String], page: u8) -> CanvasView {
    let windows: Vec<SwitcherWindow> = ids
        .iter()
        .map(|&id| SwitcherWindow {
            id,
            pid: 1,
            // One app per window: the Windows row lists one tile per app by default.
            app: ForegroundApp::unnamed(format!("app.{id}")),
            title: String::new(),
        })
        .collect();
    let sources = SwitcherSources {
        windows,
        rows: SwitcherRows::default(),
        icons: BTreeMap::new(),
        frontmost: None,
        badges: BTreeMap::new(),
        readings: BTreeMap::new(),
        app_statuses: BTreeMap::new(),
        names: BTreeMap::new(),
        clipboard: ClipboardRowData::default(),
        workspaces: openlogi_core::switcher_layout::WorkspaceRowData::default(),
    };
    SwitcherLayout::default_layout().view_page(&sources, pages, page)
}

/// A port that records what the hold shows and takes down, and lists two
/// windows when a switcher opens.
#[derive(Default)]
struct RecordingPort {
    shown: Mutex<Vec<CanvasView>>,
    hidden: AtomicUsize,
    activated: Mutex<Vec<SwitcherTarget>>,
    /// Whether the switcher has a second page, whose only window is 3.
    paged: bool,
}

impl SwitcherPort for RecordingPort {
    fn snapshot(&self) -> CanvasView {
        self.snapshot_page(0)
    }

    fn snapshot_page(&self, page: u8) -> CanvasView {
        if !self.paged {
            return window_view(&[1, 2]);
        }
        let names = vec![String::new(), "B".to_owned()];
        let ids: &[u32] = if page == 0 { &[1, 2] } else { &[3] };
        window_page_view(ids, &names, page)
    }

    fn show(&self, view: &CanvasView) {
        self.shown
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(view.clone());
    }

    fn hide(&self) {
        self.hidden.fetch_add(1, Ordering::SeqCst);
    }

    fn activate(&self, target: &SwitcherTarget) {
        self.activated
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(target.clone());
    }

    fn pin(&self) {}

    fn pin_page(&self, _page: u8) {}

    fn pick(&self, _row: u16, _slot: u16) -> Option<SwitcherTarget> {
        None
    }

    fn close_pinned(&self) {}
}

fn recorder() -> Arc<RecordingPort> {
    Arc::new(RecordingPort::default())
}

/// A runner that does nothing; these tests cover windows and apps.
fn no_actions() -> ActionRunner {
    Arc::new(|_: &Action| {})
}

fn press(id: u64) -> PressToken {
    PressToken::hook_for_test(id, ButtonId::DpiToggle)
}

fn overlay(port: &Arc<RecordingPort>) -> Overlay {
    Overlay::new(
        Arc::clone(port) as Arc<dyn SwitcherPort>,
        no_actions(),
        StepPx::DEFAULT,
    )
}

fn shown(port: &RecordingPort) -> usize {
    port.shown
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .len()
}

fn hidden(port: &RecordingPort) -> usize {
    port.hidden.load(Ordering::SeqCst)
}

fn activated(port: &RecordingPort) -> Vec<SwitcherTarget> {
    port.activated
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// The travel that moves the pointer from the first window cell onto the second.
const TO_SECOND: i16 = 15;

#[test]
fn travel_draws_the_canvas_and_release_takes_it_down() {
    let port = recorder();
    let mut switchers = HeldAppSwitchers::new(port.clone(), no_actions());
    let token = press(1);
    switchers.start(&token, StepPx::DEFAULT);

    switchers.motion(&token, 1, 0);
    assert_eq!(
        shown(&port),
        1,
        "the first travel opens and shows the canvas"
    );
    switchers.motion(&token, TO_SECOND, 0);
    assert_eq!(shown(&port), 2, "moving onto another cell shows it again");
    assert_eq!(hidden(&port), 0, "held while pressed");

    switchers.release(&token);
    assert_eq!(hidden(&port), 1, "release takes the canvas down");
    assert_eq!(
        activated(&port),
        [SwitcherTarget::Window { pid: 1, id: 2 }],
        "the window the pointer was on comes forward, and nothing else"
    );
    // The press is over: late travel and a second end are inert.
    switchers.motion(&token, -70, 0);
    switchers.release(&token);
    assert_eq!(shown(&port), 2);
    assert_eq!(hidden(&port), 1);
}

#[test]
fn a_cancelled_press_activates_nothing() {
    let port = recorder();
    let mut switchers = HeldAppSwitchers::new(port.clone(), no_actions());
    let token = press(1);
    switchers.start(&token, StepPx::DEFAULT);
    switchers.motion(&token, TO_SECOND, 70);
    switchers.dismiss(&token);
    assert_eq!(hidden(&port), 1, "a cancel takes the canvas down");
    assert!(activated(&port).is_empty(), "a cancel is not a choice");
}

#[test]
fn travel_before_the_hold_is_replayed_when_it_opens() {
    let port = recorder();
    let mut switchers = HeldAppSwitchers::new(port.clone(), no_actions());
    let token = press(1);
    // A quick flick sent before the hold opened still moves the pointer.
    switchers.motion(&token, TO_SECOND, 0);
    switchers.start(&token, StepPx::DEFAULT);
    switchers.release(&token);
    assert_eq!(
        activated(&port),
        [SwitcherTarget::Window { pid: 1, id: 2 }],
        "the early travel moved the pointer onto the second window"
    );
}

#[test]
fn travel_of_one_press_is_not_leaked_into_another() {
    let port = recorder();
    let mut switchers = HeldAppSwitchers::new(port.clone(), no_actions());
    let first = press(1);
    switchers.motion(&first, TO_SECOND, 0);
    let second = press(2);
    switchers.start(&second, StepPx::DEFAULT);
    switchers.motion(&second, 1, 0);
    switchers.release(&second);
    assert_eq!(
        activated(&port),
        [SwitcherTarget::Window { pid: 1, id: 1 }],
        "the second press starts on the first window; the first press's travel is gone"
    );
}

#[test]
fn restarting_a_press_replaces_the_hold_without_activating_it() {
    let port = recorder();
    let mut switchers = HeldAppSwitchers::new(port.clone(), no_actions());
    let token = press(1);
    switchers.start(&token, StepPx::DEFAULT);
    switchers.motion(&token, 0, 70);
    switchers.start(&token, StepPx::DEFAULT);
    assert_eq!(hidden(&port), 1, "the replaced hold takes its canvas down");
    assert!(activated(&port).is_empty());
}

#[test]
fn travel_restarts_the_watchdog_so_a_moving_user_keeps_the_canvas() {
    let port = recorder();
    let hold = ActiveHold::start(overlay(&port), Duration::from_millis(60));
    for _ in 0..6 {
        thread::sleep(Duration::from_millis(25));
        hold.motion(0, 40);
    }
    assert_eq!(hidden(&port), 0, "motion keeps the watchdog from firing");
    drop(hold);
}

#[test]
fn a_resting_hold_takes_its_canvas_down_at_the_limit() {
    let port = recorder();
    let hold = ActiveHold::start(overlay(&port), Duration::from_millis(40));
    hold.motion(0, 70);
    thread::sleep(Duration::from_millis(150));
    assert_eq!(hidden(&port), 1, "the watchdog took the canvas down");
    assert!(
        activated(&port).is_empty(),
        "a timeout is not a choice, so nothing is activated"
    );
    drop(hold);
    assert_eq!(
        hidden(&port),
        1,
        "a retired watchdog does not take it down again"
    );
}

#[test]
fn ending_before_the_limit_retires_the_watchdog_without_a_second_end() {
    let port = recorder();
    let hold = ActiveHold::start(overlay(&port), Duration::from_millis(40));
    hold.motion(-70, 0);
    drop(hold);
    assert_eq!(hidden(&port), 1);
    thread::sleep(Duration::from_millis(120));
    assert_eq!(
        hidden(&port),
        1,
        "a retired watchdog must not take the canvas down again"
    );
    assert!(
        activated(&port).is_empty(),
        "a dropped hold activates nothing"
    );
}

#[test]
fn one_hold_reaches_a_tile_on_the_second_page() {
    let port = Arc::new(RecordingPort {
        paged: true,
        ..RecordingPort::default()
    });
    let mut switchers = HeldAppSwitchers::new(port.clone(), no_actions());
    let token = press(1);
    switchers.start(&token, StepPx::DEFAULT);

    // Across to the second tab's column, then up onto the tab itself.
    switchers.motion(&token, 110, 0);
    switchers.motion(&token, 0, -40);
    let page = |port: &RecordingPort| {
        port.shown
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .last()
            .map(|view| (view.page, view.tab_cursor, view.cursor))
    };
    assert_eq!(
        page(&port),
        Some((1, Some(1), None)),
        "the pointer on the second tab continues the hold on page 2"
    );
    assert_eq!(hidden(&port), 0, "the hold was never closed on the way");

    // Down onto the centered window of page 2, and release.
    switchers.motion(&token, -50, 30);
    assert_eq!(page(&port).map(|(page, _, _)| page), Some(1));
    switchers.release(&token);
    assert_eq!(
        activated(&port),
        [SwitcherTarget::Window { pid: 1, id: 3 }],
        "the window of page 2 comes forward"
    );
}

#[test]
fn releasing_on_a_tab_activates_nothing() {
    let port = Arc::new(RecordingPort {
        paged: true,
        ..RecordingPort::default()
    });
    let mut switchers = HeldAppSwitchers::new(port.clone(), no_actions());
    let token = press(1);
    switchers.start(&token, StepPx::DEFAULT);
    switchers.motion(&token, 0, -40);
    switchers.release(&token);
    assert!(activated(&port).is_empty());
    assert_eq!(hidden(&port), 1);
}
