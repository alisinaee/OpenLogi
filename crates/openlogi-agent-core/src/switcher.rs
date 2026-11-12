//! What the app switcher shows, and where it shows it.
//!
//! The button runtime decides when a switcher opens and how its pointer moves;
//! this module answers the questions that need the rest of the agent: what the
//! canvas holds right now (the layout, the windows the OS lists, and the usage
//! history), and how to show or take down the one on screen.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, PoisonError};

use openlogi_core::binding::{Action, ActionRingEntry};
use openlogi_core::switcher_layout::{
    CanvasView, CellSize, Header, StartOn, SwitcherLayout, SwitcherPage, SwitcherSources, TileContent,
    ViewEntry, Visibility, Widget, common_frame, page_display_name,
};
use openlogi_core::brand::is_openlogi_foreground_id;
use openlogi_core::switcher_rows::{Activation, AppUsage, SwitcherRow, SwitcherRowRules, SwitcherWindow};

use crate::live::{Shown, start_sampler};
use crate::observable::ObservableState;

/// The settings and history the canvas is built from, as the orchestrator last
/// set them.
#[derive(Clone, Debug, Default)]
pub struct SwitcherInputs {
    /// The layout in force, already resolved from the stored layout and the
    /// legacy Pinned list and row switches.
    pub layout: SwitcherLayout,
    /// How the card looks, from the settings.
    pub appearance: openlogi_core::switcher_layout::Appearance,
    /// The pages after the first, which `layout` is.
    pub pages: Vec<SwitcherPage>,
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

    /// Like [`snapshot`](Self::snapshot) for the page at index `page`, the
    /// first page being 0. A page that does not exist gives the first.
    fn snapshot_page(&self, page: u8) -> CanvasView;

    /// The canvas a click-mode switcher shows on page `page`: like
    /// [`snapshot_page`](Self::snapshot_page), with the band that holds its
    /// Close button. Ports without a click mode show the plain page.
    fn snapshot_pinned_page(&self, page: u8) -> CanvasView {
        self.snapshot_page(page)
    }

    /// Show `view` as the open switcher, replacing the one on show.
    fn show(&self, view: &CanvasView);

    /// The switcher closed: take it down.
    fn hide(&self);

    /// Bring the window or app the pointer was on to the front, or start it.
    /// Actions are run by the caller, not the port.
    fn activate(&self, target: &SwitcherTarget);

    /// Open a click-mode switcher: show the canvas and keep it open until a
    /// tile is clicked or it is closed. Called while one is open, it closes it.
    fn pin(&self);

    /// Show page `page` on the open click-mode canvas, keeping it open. Does
    /// nothing when no pinned canvas is open.
    fn pin_page(&self, page: u8);

    /// The tile at `slot` of row `row` was clicked on the pinned canvas. Takes
    /// the canvas down and returns what the tile does, or `None` when no
    /// pinned canvas holds that tile.
    fn pick(&self, row: u16, slot: u16) -> Option<SwitcherTarget>;

    /// Close the pinned canvas without choosing a tile, if one is open.
    fn close_pinned(&self);

    /// Open a click-mode switcher on page `page` without a mouse button: the
    /// same canvas `pin` shows, kept open. Called while one is open, it moves
    /// that canvas to `page` instead of closing it.
    fn preview(&self, page: u8);

    /// Where the pointer starts when a switcher opens. The first tile unless
    /// the layout says otherwise.
    fn start_on(&self) -> StartOn {
        StartOn::First
    }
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
    /// A live tile was chosen: what that does depends on the widget.
    Widget(Widget),
}

impl SwitcherTarget {
    /// The target of the tile's entry, or `None` for a slot with nothing in it.
    #[must_use]
    pub fn of(entry: &ViewEntry) -> Option<Self> {
        match entry {
            ViewEntry::Window(window) => Some(Self::Window {
                pid: window.pid,
                id: window.id,
            }),
            ViewEntry::App(app) => Some(Self::App {
                id: app.app.id.clone(),
                activation: app.activation(),
            }),
            ViewEntry::Action(entry) => Some(Self::Action(entry.clone())),
            ViewEntry::Widget(view) => Some(Self::Widget(view.widget.clone())),
            ViewEntry::EmptySlot => None,
        }
    }

    /// The action this target runs, when it is one.
    #[must_use]
    pub fn action(&self) -> Option<&Action> {
        match self {
            Self::Action(entry) => Some(entry.action()),
            Self::Window { .. } | Self::App { .. } | Self::Widget(_) => None,
        }
    }
}

/// A port that lists nothing and draws nothing. A runtime without an overlay
/// host uses it, and the hold then behaves as it did before the overlay.
#[derive(Debug, Default)]
pub struct NoSwitcherOverlay;

impl SwitcherPort for NoSwitcherOverlay {
    fn snapshot(&self) -> CanvasView {
        self.snapshot_page(0)
    }

    fn snapshot_page(&self, _page: u8) -> CanvasView {
        CanvasView {
            w: 0,
            h: 0,
            cell: CellSize::default(),
            labels: Visibility::Shown,
            rows: Vec::new(),
            icons: std::collections::BTreeMap::new(),
            cursor: None,
            interactive: false,
            presentation: openlogi_core::switcher_layout::Presentation::Card,
            badges: std::collections::BTreeMap::new(),
            pages: Vec::new(),
            page: 0,
            tabs: Vec::new(),
            tab_cursor: None,
            full_scale: openlogi_core::switcher_layout::FullScale::Natural,
            appearance: openlogi_core::switcher_layout::Appearance::default(),
            tab_strip: openlogi_core::switcher_layout::Rect::default(),
            tab_scroll: 0,
        }
    }

    fn show(&self, _view: &CanvasView) {}

    fn hide(&self) {}

    fn activate(&self, _target: &SwitcherTarget) {}

    fn pin(&self) {}

    fn pin_page(&self, _page: u8) {}

    fn pick(&self, _row: u16, _slot: u16) -> Option<SwitcherTarget> {
        None
    }

    fn close_pinned(&self) {}

    fn preview(&self, _page: u8) {}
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

impl ObservableSwitcher {
    /// The canvas of page `page` with `header` decided, in the common frame of
    /// every page of the switcher.
    fn page_view(&self, page: u8, header: Header) -> CanvasView {
        let (layouts, names, page, appearance) = self.observable.read_switcher(|inputs| {
            // A page that does not exist is the first.
            let page = usize::from(page).min(inputs.pages.len());
            let layouts: Vec<SwitcherLayout> = std::iter::once(inputs.layout.clone())
                .chain(inputs.pages.iter().map(|page| page.layout.clone()))
                .collect();
            // The first tab's title is the overlay's, in its language; the agent
            // has no catalog, so a template name reads in English here.
            let names: Vec<String> = std::iter::once(String::new())
                .chain(inputs.pages.iter().enumerate().map(|(index, page)| {
                    page_display_name(index + 1, &page.name, "", |number| {
                        format!("Page {number}")
                    })
                }))
                .collect();
            (
                layouts,
                names,
                u8::try_from(page).unwrap_or_default(),
                inputs.appearance.clone(),
            )
        });
        // Every page is drawn in the same frame, so the window keeps one size
        // while the pages change. The geometry takes the density from the
        // appearance, which the stored layout does not hold.
        let sources = self.sources(&[]);
        let mut views: Vec<CanvasView> = layouts
            .into_iter()
            .enumerate()
            .map(|(index, mut layout)| {
                layout.density = appearance.density;
                let index = u8::try_from(index).unwrap_or(u8::MAX);
                layout.view_page_with_header(&sources, &names, index, header)
            })
            .collect();
        let (w, h) = common_frame(&views);
        let mut view = views.swap_remove(usize::from(page));
        view.fit_into(w, h);
        view.appearance = appearance;
        view
    }
}

impl ObservableSwitcher {
    /// Post the canvas of `showing` again with the latest readings, when that
    /// showing is still the one on show and a reading changed. The check and
    /// the post happen under the `shown_canvas` lock, so a sampler of an older
    /// showing can never post into a newer one.
    fn repost(&self, showing: u64) {
        let language = self
            .observable
            .read_switcher(|inputs| inputs.language.clone());
        let mut shown = self
            .observable
            .shown_canvas()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(on_show) = shown.as_mut().filter(|on_show| on_show.showing == showing) else {
            return;
        };
        if on_show
            .view
            .set_readings(&self.observable.live().readings())
        {
            self.observable
                .notices()
                .post_app_canvas(on_show.view.clone(), language);
        }
    }

    /// What the switcher's views are filled from, read now: the open windows,
    /// the app rows and the icon file of each app they name. Icons are drawn
    /// for the apps of the rows, the layout's list tiles and `extra_icon_ids`,
    /// within a short budget; an icon not ready yet is left out.
    #[must_use]
    pub fn sources(&self, extra_icon_ids: &[String]) -> SwitcherSources {
        let (windows, mut icons) = openlogi_inject::open_windows();
        // An app with a window is running; the rows only ever ask that.
        let running: Vec<String> = windows.iter().map(|w| w.app.id.clone()).collect();
        let (windows, rows, listed, frontmost) = self.observable.read_switcher(|inputs| {
            let windows = admitted_windows(windows, &inputs.rules);
            let rows = inputs.usage.rows(
                &inputs.rules,
                &inputs.pinned,
                &running,
                inputs.frontmost.as_deref(),
            );
            let listed: Vec<String> = std::iter::once(&inputs.layout)
                .chain(inputs.pages.iter().map(|page| &page.layout))
                .flat_map(|layout| layout.rows.iter())
                .flat_map(|row| row.tiles.iter())
                .filter_map(|tile| match &tile.content {
                    TileContent::App(id) => Some(id.clone()),
                    TileContent::Slot | TileContent::Action(_) | TileContent::Widget(_) => None,
                })
                .collect();
            (windows, rows, listed, inputs.frontmost.clone())
        });
        let wanted = rows
            .pinned
            .iter()
            .chain(&rows.recent)
            .chain(&rows.most_used)
            .map(|app| app.app.id.clone())
            .chain(listed)
            .chain(extra_icon_ids.iter().cloned());
        let missing = missing_icons(wanted, &icons);
        icons.extend(openlogi_inject::app_icons(&missing));
        SwitcherSources {
            windows,
            rows,
            icons,
            frontmost,
            badges: openlogi_inject::dock_badges(),
            readings: self.observable.live().readings(),
        }
    }
}

impl SwitcherPort for ObservableSwitcher {
    fn snapshot(&self) -> CanvasView {
        self.snapshot_page(0)
    }

    fn snapshot_page(&self, page: u8) -> CanvasView {
        self.page_view(page, Header::None)
    }

    fn snapshot_pinned_page(&self, page: u8) -> CanvasView {
        self.page_view(page, Header::Band)
    }

    fn show(&self, view: &CanvasView) {
        let language = self
            .observable
            .read_switcher(|inputs| inputs.language.clone());
        let mut view = view.clone();
        view.set_readings(&self.observable.live().readings());
        let has_widgets = !view.widgets().is_empty();
        let started = {
            let mut shown = self
                .observable
                .shown_canvas()
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            // A canvas already on show keeps its showing; only a first canvas,
            // or the first one with widgets, starts a sampler.
            let (showing, sampled) = match shown.as_ref() {
                Some(on_show) => (on_show.showing, !on_show.view.widgets().is_empty()),
                None => (self.observable.next_showing(), false),
            };
            *shown = Some(Shown {
                view: view.clone(),
                showing,
            });
            (has_widgets && !sampled).then_some(showing)
        };
        if let Some(showing) = started {
            let me = Self::new(Arc::clone(&self.observable));
            start_sampler(&self.observable, showing, move |showing| {
                me.repost(showing);
            });
        }
        self.observable.notices().post_app_canvas(view, language);
    }

    fn hide(&self) {
        *self
            .observable
            .shown_canvas()
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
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
            SwitcherTarget::Widget(widget) => activate_widget(&self.observable, widget),
        }
    }

    fn pin(&self) {
        let mut pinned = self
            .observable
            .pinned_canvas()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // A second tap while the canvas is open closes it.
        if pinned.take().is_some() {
            drop(pinned);
            self.hide();
            return;
        }
        let mut view = self.snapshot_pinned_page(0);
        view.interactive = true;
        *pinned = Some(view.clone());
        drop(pinned);
        self.show(&view);
    }

    fn pin_page(&self, page: u8) {
        let mut pinned = self
            .observable
            .pinned_canvas()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if pinned.is_none() {
            return;
        }
        let mut view = self.snapshot_page(page);
        view.interactive = true;
        *pinned = Some(view.clone());
        drop(pinned);
        self.show(&view);
    }

    fn preview(&self, page: u8) {
        let mut pinned = self
            .observable
            .pinned_canvas()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut view = self.snapshot_pinned_page(page);
        view.interactive = true;
        *pinned = Some(view.clone());
        drop(pinned);
        self.show(&view);
    }

    fn pick(&self, row: u16, slot: u16) -> Option<SwitcherTarget> {
        let view = self
            .observable
            .pinned_canvas()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()?;
        self.hide();
        let tile = view
            .rows
            .iter()
            .find(|candidate| candidate.id == row)?
            .tiles
            .get(usize::from(slot))?;
        SwitcherTarget::of(&tile.entry)
    }

    fn start_on(&self) -> StartOn {
        self.observable.read_switcher(|inputs| inputs.layout.start)
    }

    fn close_pinned(&self) {
        let was_open = self
            .observable
            .pinned_canvas()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .is_some();
        if was_open {
            self.hide();
        }
    }
}

/// The windows a switcher offers under `rules`, in the order the OS listed them.
fn admitted_windows(
    mut windows: Vec<SwitcherWindow>,
    rules: &SwitcherRowRules,
) -> Vec<SwitcherWindow> {
    windows.retain(|window| {
        !is_openlogi_foreground_id(&window.app.id)
            && rules.admits(SwitcherRow::Windows, &window.app.id)
    });
    windows
}

/// The apps in `wanted` whose icon is not in `have` yet, each once, sorted.
fn missing_icons(
    wanted: impl IntoIterator<Item = String>,
    have: &BTreeMap<String, String>,
) -> Vec<String> {
    wanted
        .into_iter()
        .filter(|id| !have.contains_key(id))
        .collect::<BTreeSet<String>>()
        .into_iter()
        .collect()
}

/// What choosing a widget tile does.
fn activate_widget(observable: &ObservableState, widget: &Widget) {
    match widget {
        Widget::NowPlaying => openlogi_inject::execute(&Action::PlayPause),
        Widget::Script(script) if !script.on_choose.is_empty() => {
            openlogi_inject::execute(&Action::RunShellCommand(script.on_choose.clone()));
        }
        Widget::KeyboardLayout => {
            openlogi_inject::select_next_input_source();
            // Measure the new name on the next sampler pass.
            observable.live().forget(widget);
        }
        Widget::Script(_)
        | Widget::Clock(_)
        | Widget::Cpu
        | Widget::Memory
        | Widget::Storage
        | Widget::Network
        | Widget::DeviceBattery => {}
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use openlogi_core::app::ForegroundApp;
    use openlogi_core::binding::{Action, ActionRingEntry, RingAction};
    use openlogi_core::brand::{AGENT_ID, APP_ID};
    use openlogi_core::switcher_layout::{
        CanvasView, SwitcherLayout, SwitcherSources, ViewEntry, Widget, WidgetView,
    };
    use openlogi_core::switcher_rows::{RowApp, SwitcherWindow};

    use super::*;
    use crate::observable::ObservableState;

    fn observable() -> Arc<ObservableState> {
        Arc::new(ObservableState::new("test".to_owned()))
    }

    fn app_entry(id: &str, open: bool) -> ViewEntry {
        ViewEntry::App(RowApp {
            app: ForegroundApp::unnamed(id.to_owned()),
            open,
        })
    }

    #[test]
    fn a_window_targets_its_process_and_window() {
        let entry = ViewEntry::Window(SwitcherWindow {
            id: 9,
            pid: 42,
            app: ForegroundApp::unnamed("a.app".to_owned()),
            title: String::new(),
        });
        assert_eq!(
            SwitcherTarget::of(&entry),
            Some(SwitcherTarget::Window { pid: 42, id: 9 })
        );
    }

    #[test]
    fn a_running_app_focuses_and_a_closed_one_launches() {
        assert_eq!(
            SwitcherTarget::of(&app_entry("a.app", true)),
            Some(SwitcherTarget::App {
                id: "a.app".to_owned(),
                activation: Activation::Focus,
            })
        );
        assert_eq!(
            SwitcherTarget::of(&app_entry("a.app", false)),
            Some(SwitcherTarget::App {
                id: "a.app".to_owned(),
                activation: Activation::Launch,
            })
        );
    }

    #[test]
    fn an_action_tile_targets_its_action() {
        let entry = ActionRingEntry::new(RingAction::new(Action::Paste).expect("ring action"));
        let target = SwitcherTarget::of(&ViewEntry::Action(entry)).expect("an action has a target");
        assert_eq!(target.action(), Some(&Action::Paste));
    }

    #[test]
    fn a_widget_tile_targets_its_widget() {
        let entry = ViewEntry::Widget(WidgetView {
            widget: Widget::Cpu,
            reading: openlogi_core::switcher_layout::Reading::default(),
        });
        assert_eq!(
            SwitcherTarget::of(&entry),
            Some(SwitcherTarget::Widget(Widget::Cpu))
        );
    }

    #[test]
    fn an_empty_slot_has_no_target() {
        assert_eq!(SwitcherTarget::of(&ViewEntry::EmptySlot), None);
    }

    #[test]
    fn pick_without_a_pinned_canvas_is_none() {
        let port = ObservableSwitcher::new(observable());
        assert_eq!(port.pick(1, 0), None);
    }

    /// A pinned canvas with one window tile in row 1 (the windows row).
    fn pinned_with_one_window(observable: &ObservableState) {
        let sources = SwitcherSources {
            windows: vec![SwitcherWindow {
                id: 9,
                pid: 42,
                app: ForegroundApp::unnamed("a.app".to_owned()),
                title: String::new(),
            }],
            ..SwitcherSources::default()
        };
        let view: CanvasView = SwitcherLayout::default_layout().view(&sources);
        *observable
            .pinned_canvas()
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(view);
    }

    #[test]
    fn pick_of_an_unknown_row_is_none() {
        let observable = observable();
        pinned_with_one_window(&observable);
        let port = ObservableSwitcher::new(observable);
        assert_eq!(port.pick(999, 0), None);
    }

    #[test]
    fn pick_of_an_out_of_range_slot_is_none() {
        let observable = observable();
        pinned_with_one_window(&observable);
        let port = ObservableSwitcher::new(observable);
        assert_eq!(port.pick(1, 99), None);
    }

    #[test]
    fn pick_of_a_real_tile_returns_its_target_once() {
        let observable = observable();
        pinned_with_one_window(&observable);
        let port = ObservableSwitcher::new(observable);
        assert_eq!(
            port.pick(1, 0),
            Some(SwitcherTarget::Window { pid: 42, id: 9 })
        );
        assert_eq!(port.pick(1, 0), None, "the canvas is gone after a pick");
    }

    #[test]
    fn a_second_pin_closes_the_pinned_canvas() {
        let observable = observable();
        pinned_with_one_window(&observable);
        let port = ObservableSwitcher::new(Arc::clone(&observable));
        port.pin();
        assert!(
            observable
                .pinned_canvas()
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_none(),
            "a second tap takes the canvas down"
        );
    }

    #[test]
    fn preview_opens_the_pinned_canvas_and_does_not_toggle_it_closed() {
        let observable = observable();
        let port = ObservableSwitcher::new(Arc::clone(&observable));
        port.preview(0);
        let open = |observable: &ObservableState| {
            observable
                .pinned_canvas()
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        };
        assert!(
            open(&observable).is_some_and(|view| view.interactive),
            "a preview leaves an interactive canvas open"
        );
        port.preview(0);
        assert!(
            open(&observable).is_some(),
            "a second preview keeps the canvas open, unlike a second pin"
        );
    }

    #[test]
    fn rules_drop_windows_of_excluded_apps_and_keep_order() {
        let windows = vec![
            SwitcherWindow {
                id: 1,
                pid: 1,
                app: ForegroundApp::unnamed("keep.a".to_owned()),
                title: String::new(),
            },
            SwitcherWindow {
                id: 2,
                pid: 1,
                app: ForegroundApp::unnamed("drop.b".to_owned()),
                title: String::new(),
            },
            SwitcherWindow {
                id: 3,
                pid: 1,
                app: ForegroundApp::unnamed("keep.a".to_owned()),
                title: String::new(),
            },
        ];
        let mut rules = SwitcherRowRules::default();
        rules.never_show = vec!["drop.b".to_owned()];
        let kept: Vec<u32> = admitted_windows(windows, &rules)
            .iter()
            .map(|window| window.id)
            .collect();
        assert_eq!(kept, vec![1, 3]);
    }

    #[test]
    fn missing_icons_are_the_unseen_apps_once_and_sorted() {
        let have = BTreeMap::from([("b.app".to_owned(), "b.png".to_owned())]);
        let wanted = ["c.app", "a.app", "b.app", "a.app"]
            .iter()
            .map(|id| (*id).to_owned());
        assert_eq!(missing_icons(wanted, &have), vec!["a.app", "c.app"]);
    }

    #[test]
    fn openlogi_own_windows_are_never_offered() {
        let window = |id: u32, app: &str| SwitcherWindow {
            id,
            pid: 1,
            app: ForegroundApp::unnamed(app.to_owned()),
            title: String::new(),
        };
        let windows = vec![
            window(1, APP_ID),
            window(2, AGENT_ID),
            window(3, "com.apple.Safari"),
        ];
        let kept: Vec<u32> = admitted_windows(windows, &SwitcherRowRules::default())
            .iter()
            .map(|window| window.id)
            .collect();
        assert_eq!(kept, vec![3]);
    }
}
