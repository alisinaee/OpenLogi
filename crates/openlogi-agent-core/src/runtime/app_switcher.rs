//! The hold half of the app switcher button.
//!
//! A tap is an ordinary short action. A hold past the binding's threshold
//! opens the switcher's rows, which the agent's own overlay draws, and the
//! selection follows the mouse sideways. The native switcher is never touched
//! during a hold: no modifier is held and no chord is typed. Releasing the
//! press takes the rows down and activates the entry the cursor was on, if
//! any. A hold that never moved draws nothing and activates nothing.
//!
//! The rows are owned by [`ActiveHold`] and taken down exactly once, by
//! whichever comes first: the press ending, or the safety limit, so a release
//! that never arrives cannot leave them on screen.

use std::collections::HashMap;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use openlogi_core::binding::{APP_SWITCHER_HOLD_LIMIT, Action, StepPx};
use openlogi_core::switcher_layout::CanvasSelection;

/// Runs the action a switcher cell holds, as a button binding would. The
/// runtime passes the executor here, so the switcher never reaches it.
pub(super) type ActionRunner = Arc<dyn Fn(&Action) + Send + Sync>;
use tracing::{debug, warn};

use super::PressToken;
use crate::switcher::{SwitcherPort, SwitcherTarget};

/// The rows a hold draws once the mouse has moved: the port that shows them,
/// the step the travel counts in, and the selection, opened on the first
/// travel so a hold that never moves never reads the windows.
struct Overlay {
    port: Arc<dyn SwitcherPort>,
    run: ActionRunner,
    step: StepPx,
    selection: Option<CanvasSelection>,
}

impl Overlay {
    fn new(port: Arc<dyn SwitcherPort>, run: ActionRunner, step: StepPx) -> Self {
        Self {
            port,
            run,
            step,
            selection: None,
        }
    }

    /// Account for one mouse report, and show the canvas when it opened or the
    /// selected cell moved.
    fn motion(&mut self, dx: i16, dy: i16) {
        let Self {
            port,
            step,
            selection,
            ..
        } = self;
        let opened = selection.is_none();
        let selection = selection
            .get_or_insert_with(|| CanvasSelection::open_from(port.snapshot(), port.start_on()));
        let moved = selection.motion_with_step(dx, dy, *step);
        // The pointer reached the tab of another page: the hold goes on there,
        // with the pointer on that same tab.
        if let Some(tab) = selection.selected_tab()
            && tab != selection.view().page
        {
            *selection = CanvasSelection::open_on_tab(port.snapshot_page(tab), tab);
            port.show(selection.view());
            return;
        }
        if opened || moved {
            port.show(selection.view());
        }
    }

    /// The entry the pointer is on, if the canvas is open and it is on one.
    fn target(&self) -> Option<SwitcherTarget> {
        self.selection
            .as_ref()?
            .selection()
            .and_then(SwitcherTarget::of)
    }

    /// The press was released: take the canvas down, then run the entry the
    /// pointer was on: bring a window or app to the front, or run an action.
    fn release(self) {
        let target = self.target();
        if self.selection.is_some() {
            self.port.hide();
        }
        match target {
            Some(SwitcherTarget::Action(entry)) => (self.run)(entry.action()),
            Some(target) => self.port.activate(&target),
            None => {}
        }
    }

    /// The press was cancelled or timed out: take the rows down and activate
    /// nothing, since the user never chose an entry.
    fn dismiss(self) {
        if self.selection.is_some() {
            self.port.hide();
        }
    }
}

/// How the rows in a slot are taken down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ending {
    /// The user released the press on an entry: activate it.
    Release,
    /// The press was cancelled or the watchdog fired: activate nothing.
    Dismiss,
}

/// End the rows in `slot` once. Returns whether there were rows to end.
fn end_rows(slot: &Mutex<Option<Overlay>>, ending: Ending) -> bool {
    let overlay = lock(slot).take();
    let Some(overlay) = overlay else {
        return false;
    };
    match ending {
        Ending::Release => overlay.release(),
        Ending::Dismiss => overlay.dismiss(),
    }
    true
}

/// One open switcher: the rows, and the watchdog that ends them when the press
/// never does. Dropping it ends the rows and retires the watchdog.
pub(super) struct ActiveHold {
    rows: Arc<Mutex<Option<Overlay>>>,
    /// Each message restarts the watchdog's limit; dropping the sender retires
    /// the watchdog, which then exits without ending anything.
    kick: mpsc::Sender<()>,
}

impl ActiveHold {
    fn start(overlay: Overlay, limit: Duration) -> Self {
        let rows = Arc::new(Mutex::new(Some(overlay)));
        let (kick, kicked) = mpsc::channel::<()>();
        let watched = Arc::clone(&rows);
        let spawned = thread::Builder::new()
            .name("openlogi-switcher-watchdog".into())
            .spawn(move || {
                loop {
                    match kicked.recv_timeout(limit) {
                        // Travel is still arriving: the press is alive, so wait
                        // another full limit from this movement.
                        Ok(()) => {}
                        Err(RecvTimeoutError::Timeout) => {
                            if end_rows(&watched, Ending::Dismiss) {
                                warn!(?limit, "app switcher hold never ended — rows taken down");
                            }
                            return;
                        }
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
            });
        if let Err(error) = spawned {
            // The hold still ends with its press; only the backstop is gone.
            warn!(%error, "could not start the app switcher watchdog");
        }
        Self { rows, kick }
    }

    fn motion(&self, dx: i16, dy: i16) {
        // A send fails only once the watchdog has exited, which is harmless.
        let _ = self.kick.send(());
        if let Some(overlay) = lock(&self.rows).as_mut() {
            overlay.motion(dx, dy);
        }
    }

    /// The press was released: activate the entry under the cursor.
    fn release(self) {
        end_rows(&self.rows, Ending::Release);
    }

    /// The press was cancelled: take the rows down without activating.
    fn dismiss(self) {
        end_rows(&self.rows, Ending::Dismiss);
    }
}

impl Drop for ActiveHold {
    /// Whatever ends the hold without a release takes its rows down silently.
    /// `release` has already emptied the slot, so a released hold drops inertly.
    fn drop(&mut self) {
        end_rows(&self.rows, Ending::Dismiss);
    }
}

/// Fit a sum of early travel back into one mouse report. Clamped first, so
/// the conversion cannot fail.
fn clamp_travel(total: i32) -> i16 {
    total
        .clamp(i32::from(i16::MIN), i32::from(i16::MAX))
        .try_into()
        .unwrap_or_default()
}

fn lock(rows: &Mutex<Option<Overlay>>) -> std::sync::MutexGuard<'_, Option<Overlay>> {
    // The guarded state is an `Option` of plain data; a panic elsewhere
    // leaves it consistent, and the rows must still come down.
    rows.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The open switchers, one per press that started one. The press token is the
/// only key: ending or invalidating a press removes its entry and so takes its
/// rows down.
pub(super) struct HeldAppSwitchers {
    by_press: HashMap<PressToken, ActiveHold>,
    /// Travel that arrived before a press opened its hold, summed per press.
    /// It is replayed when the hold opens, so a quick flick is not lost to the
    /// hold threshold. Cleared when the press ends.
    early_travel: HashMap<PressToken, (i32, i32)>,
    /// Where the canvas of an open switcher is drawn and listed.
    port: Arc<dyn SwitcherPort>,
    /// Runs the action a released cell holds.
    run: ActionRunner,
}

impl HeldAppSwitchers {
    pub(super) fn new(port: Arc<dyn SwitcherPort>, run: ActionRunner) -> Self {
        Self {
            by_press: HashMap::new(),
            early_travel: HashMap::new(),
            port,
            run,
        }
    }

    /// Open the switcher for `press`, then replay the travel it was sent
    /// before it opened.
    pub(super) fn start(&mut self, press: &PressToken, step: StepPx) {
        let overlay = Overlay::new(Arc::clone(&self.port), Arc::clone(&self.run), step);
        // A second start for one press replaces the first; its rows come down
        // without activating, since the press it followed was never released.
        self.by_press.insert(
            press.clone(),
            ActiveHold::start(overlay, APP_SWITCHER_HOLD_LIMIT),
        );
        if let Some((dx, dy)) = self.early_travel.remove(press) {
            self.motion(press, clamp_travel(dx), clamp_travel(dy));
        }
    }

    /// Mouse travel for `press`. Before its hold opens, the travel is kept
    /// for the replay in [`Self::start`].
    pub(super) fn motion(&mut self, press: &PressToken, dx: i16, dy: i16) {
        if let Some(hold) = self.by_press.get(press) {
            hold.motion(dx, dy);
        } else {
            let total = self.early_travel.entry(press.clone()).or_default();
            total.0 = total.0.saturating_add(i32::from(dx));
            total.1 = total.1.saturating_add(i32::from(dy));
            debug!(dx, dy, "app switcher travel before its hold — kept");
        }
    }

    /// The press was released: take the rows down and activate the entry the
    /// cursor was on, if any.
    pub(super) fn release(&mut self, press: &PressToken) {
        self.early_travel.remove(press);
        if let Some(hold) = self.by_press.remove(press) {
            hold.release();
        }
    }

    /// The press was cancelled: take the rows down and activate nothing.
    pub(super) fn dismiss(&mut self, press: &PressToken) {
        self.early_travel.remove(press);
        if let Some(hold) = self.by_press.remove(press) {
            hold.dismiss();
        }
    }

    /// A click-mode tap: open the switcher and leave it open, so a tile click
    /// or its Close button ends it, and so does another tap. Releasing the
    /// press does not end it.
    pub(super) fn pin(&self) {
        self.port.pin();
    }
}

#[cfg(test)]
mod tests;
