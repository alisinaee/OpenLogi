//! What the app switcher shows, and where it shows it.
//!
//! The button runtime decides when a switcher opens and how its pointer moves;
//! this module answers the questions that need the rest of the agent: what the
//! canvas holds right now (the layout, the windows the OS lists, and the usage
//! history), and how to show or take down the one on screen.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use openlogi_core::binding::{Action, ActionRingEntry};
use openlogi_core::brand::is_openlogi_foreground_id;
use openlogi_core::switcher_layout::{
    AppStatus, CanvasView, CardSize, CellSize, ClipboardSectionMode, RowFilter, RowKind, StartOn,
    SwitcherLayout, SwitcherPage, SwitcherSources, TileContent, ViewEntry, Visibility, Widget,
    shared_size,
};
use openlogi_core::switcher_rows::{
    Activation, AppUsage, MAX_ROW_LEN, SwitcherRow, SwitcherRowRules, SwitcherWindow,
};

use crate::live::{Shown, start_sampler};
use crate::observable::ObservableState;

/// How long a page turn reuses the windows and icons read for the canvas on show.
const SOURCES_REUSE: Duration = Duration::from_secs(3);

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
    /// Whether the dedicated Workspaces page is shown in the overlay.
    pub workspaces_switcher_page: bool,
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
            app_statuses: std::collections::BTreeMap::new(),
            window_scale: openlogi_core::switcher_layout::DEFAULT_WINDOW_SCALE,
            clipboard_page: None,
            workspaces_page: None,
            displays: Vec::new(),
            page_scroll: openlogi_core::switcher_layout::PageScrollSettings::default(),
            size_presets: Vec::new(),
            app_pinned_setups: std::collections::BTreeMap::new(),
            clipboard_full_height: false,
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
    /// Post the canvas of `showing` again with the latest readings, when that
    /// showing is still the one on show and a reading changed. The check and
    /// the post happen under the `shown_canvas` lock, so a sampler of an older
    /// showing can never post into a newer one.
    fn repost(&self, showing: u64) {
        self.repost_if(Some(showing));
    }

    fn repost_if(&self, expected_showing: Option<u64>) {
        let language = self
            .observable
            .read_switcher(|inputs| inputs.language.clone());
        let mut shown = self
            .observable
            .shown_canvas()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(on_show) = shown
            .as_mut()
            .filter(|on_show| expected_showing.is_none_or(|id| on_show.showing == id))
        else {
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

    /// The sources of the showing in progress. A page turned while the canvas is
    /// `on_show` reuses what was read moments ago, so turning pages is quick and
    /// every page shows the same windows; anything older is read again.
    fn session_sources(&self, on_show: bool) -> SwitcherSources {
        let mut last = self
            .observable
            .switcher_sources()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if on_show
            && let Some((taken, sources)) = last.as_ref()
            && taken.elapsed() < SOURCES_REUSE
        {
            // The history is in memory and changes under the open switcher
            // (pin, delete), so it is never reused.
            let mut sources = sources.clone();
            sources.clipboard = self.observable.clipboard().switcher_row_data();
            sources.workspaces = self.observable.workspaces().switcher_row_data();
            return sources;
        }
        let sources = self.sources(&[]);
        *last = Some((Instant::now(), sources.clone()));
        sources
    }

    /// What the switcher's views are filled from, read now: the open windows,
    /// the app rows and the icon file of each app they name. Icons are drawn
    /// for the apps of the rows, the layout's list tiles and `extra_icon_ids`,
    /// within a short budget; an icon not ready yet is left out.
    #[must_use]
    pub fn sources(&self, extra_icon_ids: &[String]) -> SwitcherSources {
        let (windows, mut icons) = openlogi_inject::open_windows();
        let mut app_statuses = openlogi_inject::app_statuses();
        // An app with a window is running; so is one the system lists.
        let running: Vec<String> = windows
            .iter()
            .map(|w| w.app.id.clone())
            .chain(app_statuses.keys().cloned())
            .collect();
        let (windows, rows, listed, frontmost) = self
            .observable
            .read_switcher(|inputs| resolve_sources_rows(inputs, windows, &running));
        let names = openlogi_inject::app_names(&listed);
        let clipboard = self.observable.clipboard().switcher_row_data();
        let clip_apps: Vec<String> = clipboard
            .items
            .iter()
            .filter_map(|item| item.source_app_id.clone())
            .collect();
        let workspaces = self.observable.workspaces().switcher_row_data();
        let ws_apps = workspaces
            .profiles
            .iter()
            .flat_map(|p| p.windows.iter())
            .filter_map(|w| w.bundle_id.clone());
        let wanted = rows
            .pinned
            .iter()
            .chain(&rows.recent)
            .chain(&rows.most_used)
            .map(|app| app.app.id.clone())
            .chain(listed)
            .chain(clip_apps)
            .chain(ws_apps)
            .chain(extra_icon_ids.iter().cloned());
        let missing = missing_icons(wanted, &icons);
        icons.extend(openlogi_inject::app_icons(&missing));
        if let Some(id) = &frontmost
            && let Some(status) = app_statuses.get_mut(id)
        {
            *status = AppStatus::Active;
        }
        SwitcherSources {
            windows,
            rows,
            icons,
            frontmost,
            badges: openlogi_inject::dock_badges(),
            readings: self.observable.live().readings(),
            app_statuses,
            names,
            clipboard,
            workspaces,
        }
    }
}

/// Whether `id` is OpenLogi itself or a macOS background/system helper that
/// must never appear in Recent or Most used rows.
pub(crate) fn is_excluded_switcher_app(id: &str) -> bool {
    is_openlogi_foreground_id(id)
        || id.starts_with("org.openlogi.")
        || matches!(
            id,
            "com.apple.loginwindow"
                | "com.apple.SecurityAgent"
                | "com.apple.UserNotificationCenter"
                | "com.apple.dock"
                | "com.apple.LocalAuthentication.UIAgent"
                | "com.apple.accessibility.universalAccessAuthWarn"
                | "com.apple.coreservices.uiagent"
                | "com.apple.coreservices.UASharedPasteboardProgressUI"
                | "com.apple.STMFramework.UIHelper"
        )
}

fn resolve_sources_rows(
    inputs: &SwitcherInputs,
    windows: Vec<SwitcherWindow>,
    running: &[String],
) -> (
    Vec<SwitcherWindow>,
    openlogi_core::switcher_rows::SwitcherRows,
    Vec<String>,
    Option<String>,
) {
    // Each page's SwitcherLayout row `enabled` flag owns row visibility, so
    // legacy `app_switcher_rules.*.enabled = false` must not blank out rows.
    let mut rules = inputs.rules.clone();
    rules.windows.enabled = true;
    rules.pinned.enabled = true;
    rules.recent.enabled = true;
    rules.most_used.enabled = true;

    let windows = admitted_windows(windows, &rules);
    let mut rows = inputs
        .usage
        .rows(&rules, &inputs.pinned, running, inputs.frontmost.as_deref());
    rows.recent
        .retain(|app| !is_excluded_switcher_app(&app.app.id));
    rows.most_used
        .retain(|app| !is_excluded_switcher_app(&app.app.id));

    let listed: Vec<String> = std::iter::once(&inputs.layout)
        .chain(inputs.pages.iter().map(|page| &page.layout))
        .flat_map(|layout| layout.rows.iter())
        .flat_map(|row| row.tiles.iter())
        .filter_map(|tile| match &tile.content {
            TileContent::App(id) => Some(id.clone()),
            TileContent::Slot | TileContent::Action(_) | TileContent::Widget(_) => None,
        })
        .collect();

    // Resolve display names for closed `List` apps via `usage` (and a fallback
    // from the bundle ID / path when unseen) so `app_entry()` finds them in
    // `rows.pinned` instead of falling back to the raw bundle ID.
    let missing_listed: Vec<String> = listed
        .iter()
        .filter(|id| {
            !rows.pinned.iter().any(|app| app.app.id == **id)
                && !rows.recent.iter().any(|app| app.app.id == **id)
                && !rows.most_used.iter().any(|app| app.app.id == **id)
                && !windows.iter().any(|w| w.app.id == **id)
        })
        .cloned()
        .collect::<BTreeSet<String>>()
        .into_iter()
        .collect();
    if !missing_listed.is_empty() {
        let unrestricted = SwitcherRowRules::default();
        for chunk in missing_listed.chunks(MAX_ROW_LEN) {
            rows.pinned.extend(
                inputs
                    .usage
                    .rows(&unrestricted, chunk, running, None)
                    .pinned,
            );
        }
    }
    for app in &mut rows.pinned {
        if app.app.display_name == app.app.id {
            app.app.display_name = fallback_app_name(&app.app.id);
        }
    }

    (windows, rows, listed, inputs.frontmost.clone())
}

fn fallback_app_name(id: &str) -> String {
    if id.contains(['/', '\\']) || id.to_ascii_lowercase().ends_with(".exe") {
        let name = id
            .rsplit(['/', '\\'])
            .find(|part| !part.is_empty())
            .unwrap_or(id);
        return std::path::Path::new(name).file_stem().map_or_else(
            || name.to_owned(),
            |stem| stem.to_string_lossy().into_owned(),
        );
    }
    id.rsplit('.')
        .find(|part| !part.is_empty())
        .unwrap_or(id)
        .to_owned()
}

/// The view the user switched one overlay Clipboard section to, kept with the
/// saved view it replaced. It applies only while the saved layout still holds
/// that view, so changing the row in the designer takes over again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ClipboardViewChoice {
    saved: (ClipboardSectionMode, bool),
    chosen: (ClipboardSectionMode, bool),
}

/// Overlay-local full-height toggle state for the dedicated Clipboard page,
/// paired with the saved setting it replaced so changing Settings takes over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ClipboardFullHeightChoice {
    saved: bool,
    chosen: bool,
}

/// Show each Clipboard section of `layout`, page `page`, as `views` chose.
fn apply_clipboard_views(
    layout: &mut SwitcherLayout,
    page: u8,
    views: &BTreeMap<(u8, u16), ClipboardViewChoice>,
) {
    for row in &mut layout.rows {
        let Some(choice) = views.get(&(page, row.id)) else {
            continue;
        };
        if row.kind == RowKind::Clipboard
            && (row.clipboard_mode, row.clipboard_pinned_only) == choice.saved
        {
            (row.clipboard_mode, row.clipboard_pinned_only) = choice.chosen;
        }
    }
}

impl ObservableSwitcher {
    /// Show the Clipboard section `row` of page `page` as `mode`, only pinned
    /// items when `pinned_only`, and redraw the open switcher.
    pub fn set_clipboard_view(
        &self,
        page: u8,
        row: u16,
        mode: ClipboardSectionMode,
        pinned_only: bool,
    ) {
        if Some(page) == self.clipboard_page_index() {
            let first = self
                .observable
                .read_switcher(|inputs| inputs.layout.clone());
            let clipboard = self.observable.clipboard();
            let (pinned, recent) = (clipboard.pinned_count(), clipboard.recently_used_count());
            let saved = SwitcherLayout::clipboard_page(&first, pinned, recent)
                .rows
                .into_iter()
                .find(|r| r.id == row)
                .map(|r| (r.clipboard_mode, r.clipboard_pinned_only));
            if let Some(saved) = saved {
                self.choose_clipboard_view(page, row, saved, (mode, pinned_only));
            }
            return;
        }
        let saved = self.observable.read_switcher(|inputs| {
            let layout = match usize::from(page) {
                0 => Some(&inputs.layout),
                n => inputs.pages.get(n - 1).map(|page| &page.layout),
            }?;
            layout
                .rows
                .iter()
                .find(|r| r.id == row && r.kind == RowKind::Clipboard)
                .map(|r| (r.clipboard_mode, r.clipboard_pinned_only))
        });
        let Some(saved) = saved else {
            return;
        };
        self.choose_clipboard_view(page, row, saved, (mode, pinned_only));
    }

    /// The view of page `page`, drawn at the size every page shares. With
    /// `keep_shown_size`, a card already on show never shrinks; without it
    /// the card takes its own size again, as after the user changed how a
    /// section lays out.
    fn snapshot_sized(&self, page: u8, keep_shown_size: bool) -> CanvasView {
        // The clipboard page, sized by how many items are pinned and used.
        let clipboard_page = self.has_clipboard_page().then(|| {
            let clipboard = self.observable.clipboard();
            (clipboard.pinned_count(), clipboard.recently_used_count())
        });
        let (layouts, names, page, appearance, workspaces_page) =
            self.observable.read_switcher(|inputs| {
                let workspaces_page = inputs.workspaces_switcher_page;
                let layouts: Vec<SwitcherLayout> = std::iter::once(inputs.layout.clone())
                    .chain(inputs.pages.iter().map(|page| {
                        let mut layout = page.layout.clone();
                        layout.adopt_shared(&inputs.layout);
                        layout
                    }))
                    .collect();
                let mut names: Vec<String> = std::iter::once(String::new())
                    .chain(inputs.pages.iter().map(|page| page.name.clone()))
                    .collect();
                let mut layouts = layouts;
                if let Some((pinned, recent)) = clipboard_page {
                    layouts.push(SwitcherLayout::clipboard_page(
                        &inputs.layout,
                        pinned,
                        recent,
                    ));
                    names.push(String::new());
                }
                if workspaces_page {
                    layouts.push(SwitcherLayout::workspaces_page(&inputs.layout));
                    names.push("Workspaces".to_owned());
                }
                let page = usize::from(page).min(layouts.len() - 1);
                (
                    layouts,
                    names,
                    page,
                    inputs.appearance.clone(),
                    workspaces_page,
                )
            });
        let on_show = self
            .observable
            .shown_canvas()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(|shown| CardSize {
                w: shown.view.w,
                h: shown.view.h,
            });
        let sources = self.session_sources(on_show.is_some());
        let views = self
            .observable
            .clipboard_views()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        // The geometry takes the density from the appearance, which the stored
        // layouts do not hold.
        let layouts: Vec<SwitcherLayout> = layouts
            .into_iter()
            .enumerate()
            .map(|(index, mut layout)| {
                layout.density = appearance.density;
                let page = u8::try_from(index).unwrap_or(u8::MAX);
                apply_clipboard_views(&mut layout, page, &views);
                layout.for_overlay(&sources)
            })
            .collect();
        // Every page is drawn at one size, so the card does not change when the
        // user moves between pages. A card already on show never shrinks either,
        // even when a window closed or the app in front changed since it opened.
        // The clipboard & workspaces pages have no size of their own: they fill
        // the card the user's pages make, rather than growing it.
        let synthetic_count = usize::from(clipboard_page.is_some()) + usize::from(workspaces_page);
        let own = layouts.len() - synthetic_count;
        let size = shared_size(&layouts[..own], RowFilter::Enabled, names.len());
        let size = if keep_shown_size {
            size.max(on_show.unwrap_or_default())
        } else {
            size
        };
        let mut view =
            layouts[page].view_page(&sources, &names, u8::try_from(page).unwrap_or_default());
        let ws_idx = workspaces_page
            .then(|| u8::try_from(names.len() - 1).ok())
            .flatten();
        let clip_idx = clipboard_page.and_then(|_| {
            let offset = 1 + usize::from(workspaces_page);
            u8::try_from(names.len() - offset).ok()
        });
        view.clipboard_page = clip_idx;
        view.workspaces_page = ws_idx;
        view.clipboard_full_height = self.effective_clipboard_full_height();
        if view.clipboard_page == Some(view.page) {
            view.finish_clipboard_page(size);
        } else if view.workspaces_page == Some(view.page) {
            view.finish_workspaces_page(size);
        } else {
            view.expand_to(size);
        }
        view.appearance = appearance;
        view
    }

    fn choose_clipboard_view(
        &self,
        page: u8,
        row: u16,
        saved: (ClipboardSectionMode, bool),
        chosen: (ClipboardSectionMode, bool),
    ) {
        {
            let mut views = self
                .observable
                .clipboard_views()
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if chosen == saved {
                views.remove(&(page, row));
            } else {
                views.insert((page, row), ClipboardViewChoice { saved, chosen });
            }
        }
        // A section switched between list and grid changes height, so the
        // card follows it instead of keeping the height it was shown at.
        self.relayout_pinned_if_open();
    }

    fn effective_clipboard_full_height(&self) -> bool {
        let saved = self
            .observable
            .clipboard()
            .settings()
            .switcher_page_full_height;
        let guard = self
            .observable
            .clipboard_full_height()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match *guard {
            Some(choice) if choice.saved == saved => choice.chosen,
            _ => saved,
        }
    }

    /// Toggle full-screen-height expansion on the dedicated Clipboard page and
    /// redraw the open click-mode switcher.
    pub fn toggle_clipboard_full_height(&self) {
        let saved = self
            .observable
            .clipboard()
            .settings()
            .switcher_page_full_height;
        let current = self.effective_clipboard_full_height();
        let next = !current;
        {
            let mut guard = self
                .observable
                .clipboard_full_height()
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if next == saved {
                *guard = None;
            } else {
                *guard = Some(ClipboardFullHeightChoice {
                    saved,
                    chosen: next,
                });
            }
        }
        self.relayout_pinned_if_open();
    }

    /// Redraw the open click-mode canvas at its own size, which may be
    /// smaller than the one on show. Does nothing when none is open.
    fn relayout_pinned_if_open(&self) {
        let mut pinned = self
            .observable
            .pinned_canvas()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(page) = pinned.as_ref().map(|view| view.page) else {
            return;
        };
        let mut view = self.snapshot_sized(page, false);
        view.interactive = true;
        *pinned = Some(view.clone());
        drop(pinned);
        self.show(&view);
    }

    /// Whether the switcher ends with the page that shows only the clipboard.
    fn has_clipboard_page(&self) -> bool {
        let settings = self.observable.clipboard().settings();
        settings.enabled && settings.switcher_page
    }

    /// The index of the clipboard-only page, when the switcher has one.
    #[must_use]
    pub fn clipboard_page_index(&self) -> Option<u8> {
        self.has_clipboard_page()
            .then(|| {
                let pages = self.observable.read_switcher(|inputs| inputs.pages.len());
                u8::try_from(pages + 1).ok()
            })
            .flatten()
    }

    /// Show more of the Clipboard section on page `from`: the clipboard page,
    /// or the full panel when there is none or `from` is that page.
    #[must_use]
    pub fn show_more_clipboard(&self, from: u8) -> bool {
        match self.clipboard_page_index() {
            Some(page) if page != from => {
                self.pin_page(page);
                true
            }
            _ => false,
        }
    }
}

impl SwitcherPort for ObservableSwitcher {
    fn snapshot(&self) -> CanvasView {
        self.snapshot_page(0)
    }

    fn snapshot_page(&self, page: u8) -> CanvasView {
        self.snapshot_sized(page, true)
    }

    fn show(&self, view: &CanvasView) {
        let language = self
            .observable
            .read_switcher(|inputs| inputs.language.clone());
        let mut view = view.clone();
        view.set_readings(&self.observable.live().readings());
        let started = {
            let mut shown = self
                .observable
                .shown_canvas()
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            // A canvas already on show keeps its showing, and with it the one
            // sampler that lives as long as the showing does.
            let (showing, first) = match shown.as_ref() {
                Some(on_show) => (on_show.showing, false),
                None => (self.observable.next_showing(), true),
            };
            *shown = Some(Shown {
                view: view.clone(),
                showing,
            });
            first.then_some(showing)
        };
        self.observable.notices().post_app_canvas(view, language);
        if let Some(showing) = started {
            let me = Self::new(Arc::clone(&self.observable));
            start_sampler(&self.observable, showing, move |showing| {
                me.repost(showing);
            });
        }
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
        // A second tap while the canvas is open closes it; if `shown_canvas`
        // was already closed or expired, open a fresh pinned canvas instead.
        if pinned.take().is_some() {
            let is_shown = self
                .observable
                .shown_canvas()
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_some();
            if is_shown {
                drop(pinned);
                self.hide();
                return;
            }
        }
        let mut view = self.snapshot();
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

    fn pick(&self, row: u16, slot: u16) -> Option<SwitcherTarget> {
        let mut pinned = self
            .observable
            .pinned_canvas()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let tile = pinned
            .as_ref()?
            .rows
            .iter()
            .find(|candidate| candidate.id == row)?
            .tiles
            .get(usize::from(slot))?;
        let target = match &tile.entry {
            ViewEntry::Widget(view) if view.widget.stays_open() => {
                return Some(SwitcherTarget::Widget(view.widget.clone()));
            }
            ViewEntry::Widget(view) if view.widget.is_clickable() => {
                SwitcherTarget::Widget(view.widget.clone())
            }
            ViewEntry::Widget(_) => return None,
            entry => SwitcherTarget::of(entry)?,
        };
        pinned.take();
        drop(pinned);
        self.hide();
        Some(target)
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

impl ObservableSwitcher {
    /// Re-render the open click-mode switcher canvas in place (e.g. after pinning
    /// a clipboard item from the Clipboard section).
    pub fn refresh_pinned_if_open(&self) {
        let page = {
            let pinned = self
                .observable
                .pinned_canvas()
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let Some(view) = pinned.as_ref() else {
                return;
            };
            view.page
        };
        self.pin_page(page);
    }

    /// Close the click-mode switcher if open and return the non-OpenLogi
    /// foreground app it was opened over (for safe paste verification).
    #[must_use]
    pub fn close_pinned_for_paste(&self) -> (bool, Option<openlogi_core::app::ForegroundApp>) {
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
        let target = self.observable.read(|s| {
            s.foreground
                .current
                .clone()
                .filter(|app| !is_excluded_switcher_app(&app.id))
                .or_else(|| s.foreground.recent.first().cloned())
        });
        (was_open, target)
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
fn activate_widget(observable: &Arc<ObservableState>, widget: &Widget) {
    match widget {
        Widget::NowPlaying => {
            refresh_after(observable, widget, crate::live::media::toggle_play_pause);
        }
        Widget::Script(script) if !script.on_choose.is_empty() => {
            openlogi_inject::execute(&Action::RunShellCommand(script.on_choose.clone()));
        }
        Widget::KeyboardLayout => {
            openlogi_inject::select_next_input_source();
            crate::live::refresh_keyboard_layout(observable);
            ObservableSwitcher::new(Arc::clone(observable)).repost_if(None);
        }
        Widget::NetworkSwitch(target) => {
            let target = target.clone();
            refresh_after(observable, widget, move || {
                crate::live::network::toggle(&target);
            });
        }
        Widget::KeepAwake => {
            refresh_after(observable, widget, crate::live::control::toggle_keep_awake);
        }
        Widget::Volume => refresh_after(observable, widget, crate::live::control::toggle_mute),
        Widget::Clipboard => {
            if !observable.clipboard().panel_state().0 {
                _ = observable
                    .clipboard()
                    .toggle_panel(openlogi_hook::frontmost_application());
            }
        }
        Widget::Workspace => {
            let _ = openlogi_core::brand::DeeplinkCommand::OpenWorkspaces.to_url();
        }
        Widget::PersianCalendar
        | Widget::Connections
        | Widget::DataUsage
        | Widget::AiUsage(_)
        | Widget::Script(_)
        | Widget::Clock(_)
        | Widget::Cpu
        | Widget::Memory
        | Widget::Storage
        | Widget::Network
        | Widget::DeviceBattery => {}
    }
}

/// Run `change` off the input thread, then have `widget` measured again.
fn refresh_after(
    observable: &Arc<ObservableState>,
    widget: &Widget,
    change: impl FnOnce() + Send + 'static,
) {
    let observable = Arc::clone(observable);
    let widget = widget.clone();
    let spawned = std::thread::Builder::new()
        .name("openlogi-switcher-toggle".into())
        .spawn(move || {
            change();
            observable.live().forget(&widget);
            observable.live().forget(&Widget::Connections);
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "could not run the switcher toggle");
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use openlogi_core::app::ForegroundApp;
    use openlogi_core::binding::{Action, ActionRingEntry, RingAction};
    use openlogi_core::brand::{AGENT_ID, APP_ID};
    use openlogi_core::switcher_layout::{
        CanvasView, Presentation, SwitcherLayout, SwitcherSources, ViewEntry, Widget, WidgetView,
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
        let mut view: CanvasView = SwitcherLayout::default_layout().view(&sources);
        view.interactive = true;
        *observable
            .pinned_canvas()
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(view.clone());
        *observable
            .shown_canvas()
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Shown { view, showing: 1 });
    }

    #[test]
    fn a_page_takes_the_switcher_wide_settings_of_the_first() {
        let observable = observable();
        observable.set_switcher_inputs(SwitcherInputs {
            pages: vec![SwitcherPage {
                name: "Two".to_owned(),
                layout: SwitcherLayout {
                    presentation: Presentation::FullScreen,
                    ..SwitcherLayout::default_layout()
                },
            }],
            ..SwitcherInputs::default()
        });
        let port = ObservableSwitcher::new(observable);
        assert_eq!(port.snapshot_page(1).presentation, Presentation::Card);
    }

    #[test]
    fn a_clipboard_section_switched_to_grid_shrinks_the_open_card() {
        let observable = observable();
        let mut layout = SwitcherLayout::default_layout();
        let id = layout.add_row(RowKind::Clipboard).expect("room");
        layout.set_clipboard_rows(id, 8).expect("clipboard row");
        observable.set_switcher_inputs(SwitcherInputs {
            layout,
            ..SwitcherInputs::default()
        });
        let port = ObservableSwitcher::new(Arc::clone(&observable));
        port.pin();
        let list_h = port.snapshot_page(0).h;
        port.set_clipboard_view(0, id, ClipboardSectionMode::Grid, false);
        let grid = observable
            .pinned_canvas()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .expect("still open");
        assert!(
            grid.h < list_h,
            "grid {} must be shorter than list {list_h}",
            grid.h
        );
        let section = grid
            .rows
            .iter()
            .find(|row| row.id == id)
            .expect("clipboard section");
        assert_eq!(
            grid.h - (section.body.y + section.body.h),
            section.body.x,
            "the card ends one padding below the section, no empty band"
        );
    }

    #[test]
    fn a_page_turn_never_shrinks_the_card_on_show() {
        let observable = observable();
        let mut view = SwitcherLayout::default_layout().view(&SwitcherSources::default());
        (view.w, view.h) = (9000, 8000);
        *observable
            .shown_canvas()
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Shown { view, showing: 1 });
        let turned = ObservableSwitcher::new(observable).snapshot_page(0);
        assert_eq!((turned.w, turned.h), (9000, 8000));
    }

    #[test]
    fn every_page_is_snapshot_at_the_same_size() {
        let observable = observable();
        let wide = SwitcherLayout {
            columns: 14,
            ..SwitcherLayout::default_layout()
        };
        observable.set_switcher_inputs(SwitcherInputs {
            layout: SwitcherLayout::default_layout(),
            pages: vec![SwitcherPage {
                name: "Two".to_owned(),
                layout: wide,
            }],
            ..SwitcherInputs::default()
        });
        let port = ObservableSwitcher::new(observable);
        let first = port.snapshot_page(0);
        let second = port.snapshot_page(1);
        assert_eq!((first.w, first.h), (second.w, second.h));
        assert_eq!(first.tabs, second.tabs);
        assert_eq!(second.page, 1);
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
        let rules = SwitcherRowRules {
            never_show: vec!["drop.b".to_owned()],
            ..Default::default()
        };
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

    #[test]
    fn legacy_disabled_rules_do_not_blank_rows() {
        let mut usage = AppUsage::default();
        usage.record(&ForegroundApp {
            id: "com.apple.Safari".to_owned(),
            display_name: "Safari".to_owned(),
        });
        let mut rules = SwitcherRowRules::default();
        rules.windows.enabled = false;
        rules.pinned.enabled = false;
        rules.recent.enabled = false;
        rules.most_used.enabled = false;
        let inputs = SwitcherInputs {
            rules,
            usage,
            pinned: vec!["com.apple.Safari".to_owned()],
            ..SwitcherInputs::default()
        };
        let windows = vec![SwitcherWindow {
            id: 1,
            pid: 1,
            app: ForegroundApp {
                id: "com.apple.Terminal".to_owned(),
                display_name: "Terminal".to_owned(),
            },
            title: String::new(),
        }];
        let (kept_windows, rows, _, _) =
            resolve_sources_rows(&inputs, windows, &["com.apple.Terminal".to_owned()]);
        assert_eq!(kept_windows.len(), 1);
        assert_eq!(rows.pinned.len(), 1);
        assert_eq!(rows.recent.len(), 1);
        assert_eq!(rows.most_used.len(), 1);
    }

    #[test]
    fn excluded_switcher_apps_are_filtered_from_rows() {
        let mut usage = AppUsage::default();
        for (id, name) in [
            ("org.openlogi.openlogi-dev", "OpenLogi Dev"),
            ("com.apple.loginwindow", "loginwindow"),
            ("com.apple.dock", "Dock"),
            ("com.apple.Safari", "Safari"),
        ] {
            usage.record(&ForegroundApp {
                id: id.to_owned(),
                display_name: name.to_owned(),
            });
        }
        let inputs = SwitcherInputs {
            usage,
            ..SwitcherInputs::default()
        };
        let (_, rows, _, _) = resolve_sources_rows(&inputs, Vec::new(), &[]);
        assert_eq!(
            rows.recent
                .iter()
                .map(|app| app.app.id.as_str())
                .collect::<Vec<_>>(),
            vec!["com.apple.Safari"]
        );
        assert_eq!(
            rows.most_used
                .iter()
                .map(|app| app.app.id.as_str())
                .collect::<Vec<_>>(),
            vec!["com.apple.Safari"]
        );
    }

    #[test]
    fn closed_listed_apps_resolve_display_name_from_usage_or_fallback() {
        use openlogi_core::switcher_layout::{Row, RowKind, Tile};

        let mut usage = AppUsage::default();
        usage.record(&ForegroundApp {
            id: "com.apple.systempreferences".to_owned(),
            display_name: "System Settings".to_owned(),
        });
        let mut layout = SwitcherLayout::default_layout();
        layout.rows = vec![Row {
            id: 2,
            kind: RowKind::List,
            name: "Pinned".to_owned(),
            enabled: true,
            height: 1,
            fill: false,
            block: Vec::new(),
            tiles: vec![
                Tile {
                    col: 0,
                    line: 0,
                    w: 1,
                    h: 1,
                    content: TileContent::App("com.apple.systempreferences".to_owned()),
                    locked: false,
                    tint: None,
                },
                Tile {
                    col: 1,
                    line: 0,
                    w: 1,
                    h: 1,
                    content: TileContent::App("com.apple.Calculator".to_owned()),
                    locked: false,
                    tint: None,
                },
            ],
            when: Vec::new(),
            locked: false,
            windows: openlogi_core::switcher_layout::WindowsMode::PerApp,
            align: openlogi_core::switcher_layout::RowAlign::Centre,
            clipboard_rows: openlogi_core::switcher_layout::DEFAULT_CLIPBOARD_ROWS,
            clipboard_mode: openlogi_core::switcher_layout::ClipboardSectionMode::List,
            clipboard_pinned_only: false,
            clipboard_show_contents: true,
        }];
        let inputs = SwitcherInputs {
            layout: layout.clone(),
            usage,
            ..SwitcherInputs::default()
        };
        let (windows, rows, _, _) = resolve_sources_rows(&inputs, Vec::new(), &[]);
        let sources = SwitcherSources {
            windows,
            rows,
            ..SwitcherSources::default()
        };
        let view = layout.view(&sources);
        let tiles = &view.rows[0].tiles;
        match &tiles[0].entry {
            ViewEntry::App(app) => assert_eq!(app.app.display_name, "System Settings"),
            other => panic!("expected app tile, got {other:?}"),
        }
        match &tiles[1].entry {
            ViewEntry::App(app) => assert_eq!(app.app.display_name, "Calculator"),
            other => panic!("expected app tile, got {other:?}"),
        }
    }

    #[test]
    fn pin_reopens_when_shown_canvas_is_already_gone() {
        let observable = observable();
        pinned_with_one_window(&observable);
        // Simulate the overlay/notice expiring or closing out from under pinned_canvas.
        *observable
            .shown_canvas()
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        let port = ObservableSwitcher::new(Arc::clone(&observable));
        port.pin();
        assert!(
            observable
                .pinned_canvas()
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_some(),
            "stale pinned_canvas without shown_canvas opens a fresh canvas instead of closing"
        );
        assert!(
            observable
                .shown_canvas()
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_some()
        );
    }

    #[test]
    fn pick_keeps_pinned_canvas_open_for_read_only_and_live_widgets() {
        use openlogi_core::switcher_layout::{RowKind, ScriptWidget, ViewRow, ViewTile};

        let observable = observable();
        let make_widget_tile = |widget: Widget| ViewTile {
            rect: openlogi_core::switcher_layout::Rect::default(),
            entry: ViewEntry::Widget(WidgetView {
                widget,
                reading: openlogi_core::switcher_layout::Reading::default(),
            }),
            tint: None,
        };
        let mut view = SwitcherLayout::default_layout().view(&SwitcherSources::default());
        view.interactive = true;
        view.rows = vec![ViewRow {
            id: 10,
            kind: RowKind::List,
            name: "Widgets".to_owned(),
            title: None,
            body: openlogi_core::switcher_layout::Rect::default(),
            tiles: vec![
                make_widget_tile(Widget::Cpu),
                make_widget_tile(Widget::NowPlaying),
                make_widget_tile(Widget::KeyboardLayout),
                make_widget_tile(Widget::Script(ScriptWidget {
                    command: "echo hi".to_owned(),
                    every_s: 10,
                    title: "ReadOnly".to_owned(),
                    on_choose: String::new(),
                })),
                make_widget_tile(Widget::Script(ScriptWidget {
                    command: "echo hi".to_owned(),
                    every_s: 10,
                    title: "Action".to_owned(),
                    on_choose: "open .".to_owned(),
                })),
            ],
            clipboard: None,
            workspaces: None,
        }];
        *observable
            .pinned_canvas()
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(view.clone());
        *observable
            .shown_canvas()
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Shown { view, showing: 1 });
        let port = ObservableSwitcher::new(Arc::clone(&observable));

        // Read-only widgets return None and leave pinned_canvas open.
        assert_eq!(port.pick(10, 0), None);
        assert_eq!(port.pick(10, 3), None);
        assert!(observable.pinned_canvas().lock().unwrap().is_some());

        // Interactive live widgets return their target and leave pinned_canvas open.
        assert_eq!(
            port.pick(10, 1),
            Some(SwitcherTarget::Widget(Widget::NowPlaying))
        );
        assert_eq!(
            port.pick(10, 2),
            Some(SwitcherTarget::Widget(Widget::KeyboardLayout))
        );
        assert!(observable.pinned_canvas().lock().unwrap().is_some());

        // Script with on_choose closes pinned_canvas and returns its target.
        assert!(matches!(
            port.pick(10, 4),
            Some(SwitcherTarget::Widget(Widget::Script(_)))
        ));
        assert!(observable.pinned_canvas().lock().unwrap().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn interactive_canvas_notice_survives_past_hold_limit() {
        let observable = observable();
        let mut view = SwitcherLayout::default_layout().view(&SwitcherSources::default());
        view.interactive = true;
        observable.notices().post_app_canvas(view, None);
        tokio::time::advance(
            openlogi_core::binding::APP_SWITCHER_HOLD_LIMIT + std::time::Duration::from_secs(5),
        )
        .await;
        let observed = observable.notices().observe(0).await;
        assert_eq!(observed.notices.len(), 1);
    }

    #[test]
    fn page_switch_view_build_latency_under_budget() {
        let state = observable();
        state.set_switcher_inputs(SwitcherInputs {
            pages: vec![SwitcherPage {
                name: "Work".to_owned(),
                layout: SwitcherLayout::default_layout(),
            }],
            ..SwitcherInputs::default()
        });
        let port = ObservableSwitcher::new(Arc::clone(&state));
        // Warm once, then measure 20 page flips alternating pages 0 and 1.
        let _ = port.snapshot_page(0);
        let mut samples_us = Vec::with_capacity(20);
        for i in 0..20_u8 {
            let page = i % 2;
            let t0 = std::time::Instant::now();
            let view = port.snapshot_page(page);
            let us = t0.elapsed().as_micros();
            assert_eq!(view.page, page);
            samples_us.push(us);
        }
        samples_us.sort_unstable();
        let p95_us = samples_us[18];
        eprintln!(
            "page_switch_view_build p95 = {}.{:03} ms ({p95_us} us)",
            p95_us / 1000,
            p95_us % 1000
        );
        assert!(
            p95_us < 32_000,
            "page_switch view build p95 ({p95_us} us) exceeded 32 ms budget"
        );
    }

    #[test]
    fn toggle_clipboard_full_height_toggles_and_resets_when_saved_setting_changes() {
        let state = observable();
        let mut settings = openlogi_core::clipboard::ClipboardSettings {
            enabled: true,
            switcher_page: true,
            switcher_page_full_height: false,
            ..Default::default()
        };
        state.clipboard().apply_settings(settings.clone());

        let port = ObservableSwitcher::new(Arc::clone(&state));
        assert!(!port.snapshot_page(0).clipboard_full_height);

        port.toggle_clipboard_full_height();
        assert!(port.snapshot_page(0).clipboard_full_height);

        // Changing the saved setting clears the stale overlay override.
        settings.switcher_page_full_height = true;
        state.clipboard().apply_settings(settings.clone());
        assert!(port.snapshot_page(0).clipboard_full_height);

        port.toggle_clipboard_full_height();
        assert!(!port.snapshot_page(0).clipboard_full_height);
    }
}
