//! What the app switcher shows, and where it shows it.
//!
//! The button runtime decides when a switcher opens and how its pointer moves;
//! this module answers the questions that need the rest of the agent: what the
//! canvas holds right now (the layout, the windows the OS lists, and the usage
//! history), and how to show or take down the one on screen.

use std::sync::Arc;

use openlogi_core::binding::{Action, ActionRingEntry};
use openlogi_core::switcher_layout::{CanvasView, SwitcherLayout, ViewEntry};
use openlogi_core::switcher_rows::{Activation, AppUsage, SwitcherRowRules};

use crate::observable::ObservableState;

/// The settings and history the canvas is built from, as the orchestrator last
/// set them.
#[derive(Clone, Debug, Default)]
pub struct SwitcherInputs {
    /// The layout in force, already resolved from the stored layout and the
    /// legacy Pinned list and row switches.
    pub layout: SwitcherLayout,
    /// The row rules the Recent and Most used sections read through the layout.
    pub rules: SwitcherRowRules,
    /// The activation history behind the Recent and Most used sections.
    pub usage: AppUsage,
    /// The pinned apps, as the legacy Pinned list named them, for the rows.
    pub pinned: Vec<String>,
    /// The app in front, which the Recent section leaves out.
    pub frontmost: Option<String>,
    /// The UI locale the switcher's text is shown in.
    pub language: Option<String>,
}

/// The host of the app switcher: builds the canvas a switcher opens with, and
/// shows or hides the one on screen.
pub trait SwitcherPort: Send + Sync {
    /// The canvas a switcher opened now would show, with the pointer not yet
    /// placed.
    fn snapshot(&self) -> CanvasView;

    /// Show `view` as the open switcher, replacing the one on show.
    fn show(&self, view: &CanvasView);

    /// The switcher closed: take it down.
    fn hide(&self);

    /// Bring the window or app the pointer was on to the front, or start it.
    /// Actions are run by the caller, not the port.
    fn activate(&self, target: &SwitcherTarget);
}

/// What releasing the switcher on a cell does, owned so it outlives the view
/// it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SwitcherTarget {
    /// Bring this window to the front, with its app.
    Window {
        /// The process that owns the window.
        pid: i32,
        /// The window server's id of the window.
        id: u32,
    },
    /// Bring this app to the front when it runs, or start it.
    App {
        /// The app's bundle identifier.
        id: String,
        /// Whether the app runs now, which decides between the two.
        activation: Activation,
    },
    /// Run this action, as a button binding would.
    Action(ActionRingEntry),
}

impl SwitcherTarget {
    /// The target of the cell's entry, or `None` for an empty selection.
    #[must_use]
    pub fn of(entry: &ViewEntry) -> Self {
        match entry {
            ViewEntry::Window(window) => Self::Window {
                pid: window.pid,
                id: window.id,
            },
            ViewEntry::App(app) => Self::App {
                id: app.app.id.clone(),
                activation: app.activation(),
            },
            ViewEntry::Action(entry) => Self::Action(entry.clone()),
        }
    }

    /// The action this target runs, when it is one.
    #[must_use]
    pub fn action(&self) -> Option<&Action> {
        match self {
            Self::Action(entry) => Some(entry.action()),
            Self::Window { .. } | Self::App { .. } => None,
        }
    }
}

/// A port that lists nothing and draws nothing. A runtime without an overlay
/// host uses it, and the hold then behaves as it did before the overlay.
#[derive(Debug, Default)]
pub struct NoSwitcherOverlay;

impl SwitcherPort for NoSwitcherOverlay {
    fn snapshot(&self) -> CanvasView {
        CanvasView {
            canvas: openlogi_core::switcher_layout::Canvas { w: 0, h: 0 },
            sections: Vec::new(),
            icons: std::collections::BTreeMap::new(),
            cursor: None,
        }
    }

    fn show(&self, _view: &CanvasView) {}

    fn hide(&self) {}

    fn activate(&self, _target: &SwitcherTarget) {}
}

/// The agent's own port: the windows the OS lists, the canvas from
/// [`SwitcherInputs`], and the notice board the overlay reads.
pub struct ObservableSwitcher {
    observable: Arc<ObservableState>,
}

impl ObservableSwitcher {
    /// A port over the agent's observable state.
    #[must_use]
    pub const fn new(observable: Arc<ObservableState>) -> Self {
        Self { observable }
    }
}

impl SwitcherPort for ObservableSwitcher {
    fn snapshot(&self) -> CanvasView {
        let (mut windows, icons) = openlogi_inject::open_windows();
        // An app with a window is running; the rows only ever ask that.
        let running: Vec<String> = windows.iter().map(|w| w.app.id.clone()).collect();
        self.observable.read_switcher(|inputs| {
            windows.retain(|w| inputs.rules.admits(openlogi_core::switcher_rows::SwitcherRow::Windows, &w.app.id));
            let rows = inputs.usage.rows(
                &inputs.rules,
                &inputs.pinned,
                &running,
                inputs.frontmost.as_deref(),
            );
            inputs.layout.view(&windows, &rows, icons)
        })
    }

    fn show(&self, view: &CanvasView) {
        let language = self
            .observable
            .read_switcher(|inputs| inputs.language.clone());
        self.observable
            .notices()
            .post_app_canvas(view.clone(), language);
    }

    fn hide(&self) {
        self.observable.notices().end_app_switcher();
    }

    fn activate(&self, target: &SwitcherTarget) {
        match target {
            SwitcherTarget::Window { pid, id } => openlogi_inject::focus_window(*pid, *id),
            SwitcherTarget::App { id, activation } => {
                // A running app is brought forward; one that stopped since the
                // canvas was read is started instead.
                let running = *activation == Activation::Focus && openlogi_inject::activate_app(id);
                if !running {
                    openlogi_inject::launch_app(id);
                }
            }
            SwitcherTarget::Action(_) => {}
        }
    }
}
