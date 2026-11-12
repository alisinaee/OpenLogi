//! The layout filled from live sources: what the overlay and the designer draw,
//! and the pointer that selects a tile.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{
    Appearance, CellSize, FullScale, Header, Metrics, Presentation, Reading, Rect, Row, RowFilter,
    RowKind, StartOn, SwitcherLayout, TileContent, TileLook, Visibility, WhenEmpty, Widget,
    WidgetView, WindowsMode, logical_px, tab_layout,
};
use crate::app::ForegroundApp;
use crate::binding::ActionRingEntry;
use crate::switcher_rows::{RowApp, SwitcherRows, SwitcherWindow};

/// Mouse counts that carry the pointer across one tile. The gain is per tile, so
/// the same hand travel moves the selection the same number of tiles whatever the
/// cell size, the overlay's fit, or the mouse's resolution.
pub const COUNTS_PER_TILE: f32 = 24.0;

/// Everything the agent knows that a switcher view is filled from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitcherSources {
    /// The open windows, in z-order.
    pub windows: Vec<SwitcherWindow>,
    /// The apps of the Recent and Most used rows and the Pinned list.
    pub rows: SwitcherRows,
    /// Rendered icon file per app id.
    pub icons: BTreeMap<String, String>,
    /// Id of the app in front when the view was sampled, when known.
    pub frontmost: Option<String>,
    /// The Dock's badge label per app display name.
    pub badges: BTreeMap<String, String>,
    /// The latest reading per widget the agent has sampled.
    pub readings: BTreeMap<Widget, Reading>,
}

impl SwitcherSources {
    /// Fixed sample data, for tests, the gallery and the designer when the
    /// agent is not reachable.
    #[must_use]
    pub fn sample() -> Self {
        let app = |id: &str, name: &str| ForegroundApp {
            id: id.to_owned(),
            display_name: name.to_owned(),
        };
        let row_app = |id: &str, name: &str, open: bool| RowApp {
            app: app(id, name),
            open,
        };
        Self {
            windows: vec![
                SwitcherWindow {
                    id: 1,
                    pid: 101,
                    app: app("com.apple.Safari", "Safari"),
                    title: "Start Page".to_owned(),
                },
                SwitcherWindow {
                    id: 2,
                    pid: 102,
                    app: app("com.apple.Terminal", "Terminal"),
                    title: "zsh".to_owned(),
                },
            ],
            rows: SwitcherRows {
                pinned: vec![row_app("com.apple.Calculator", "Calculator", false)],
                recent: vec![
                    row_app("com.apple.Notes", "Notes", false),
                    row_app("com.apple.Mail", "Mail", false),
                ],
                most_used: vec![row_app("com.apple.Finder", "Finder", true)],
            },
            icons: BTreeMap::new(),
            frontmost: None,
            badges: BTreeMap::new(),
            readings: BTreeMap::new(),
        }
    }
}

/// What one tile shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewEntry {
    /// An open window.
    Window(SwitcherWindow),
    /// An app, running or not.
    App(RowApp),
    /// An action the Actions Ring accepts.
    Action(ActionRingEntry),
    /// An automatic row's slot with nothing to fill it. Only the designer sees it.
    EmptySlot,
    /// A live tile and what it shows now.
    Widget(WidgetView),
}

/// One tile of a row in the view, with its rectangle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewTile {
    /// The tile's rectangle, in the overlay's pixels.
    pub rect: Rect,
    /// What the tile shows.
    pub entry: ViewEntry,
    /// The tile's own colour and style over the switcher's look. Appended last.
    /// Not skipped on serialize: the canvas rides bincode, see [`TileLook`].
    #[serde(default)]
    pub look: TileLook,
}

/// One row in the view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewRow {
    /// The row's id.
    pub id: u16,
    /// What the row is.
    pub kind: RowKind,
    /// The list title. Empty for automatic rows.
    pub name: String,
    /// The title band, when titles are shown.
    pub title: Option<Rect>,
    /// The row's cell area.
    pub body: Rect,
    /// The tiles that show something.
    pub tiles: Vec<ViewTile>,
}

/// Everything the overlay draws. Built from a layout by [`SwitcherLayout::view`],
/// which is the only place this is decided.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasView {
    /// The overlay's width in logical px.
    pub w: u32,
    /// The overlay's height in logical px.
    pub h: u32,
    /// The cell size the rectangles were laid out with.
    pub cell: CellSize,
    /// Whether tile labels are drawn.
    pub labels: Visibility,
    /// The rows, top to bottom.
    pub rows: Vec<ViewRow>,
    /// Rendered icon file per app id.
    pub icons: BTreeMap<String, String>,
    /// The selected tile, as `(row id, index into that row's tiles)`.
    pub cursor: Option<(u16, u16)>,
    /// Whether the canvas stays open for clicks: its tiles take a click and it
    /// shows a Close button. A canvas opened by a hold is not interactive.
    pub interactive: bool,
    /// How the overlay sits on the screen.
    pub presentation: Presentation,
    /// The Dock's badge label per app display name.
    pub badges: BTreeMap<String, String>,
    /// The page names, first page first. Empty with a single page. The first
    /// page has no name of its own, so its entry is empty and the reader
    /// supplies the text.
    pub pages: Vec<String>,
    /// The page this view shows, an index into `pages`.
    pub page: u8,
    /// One tab rectangle per page, in strip coordinates (see [`TabStrip`]).
    /// Empty with a single page.
    pub tabs: Vec<Rect>,
    /// The selected page tab, when the pointer is on one. Then `cursor` is `None`.
    pub tab_cursor: Option<u8>,
    /// How a full-screen card is scaled. Read by the overlay only.
    pub full_scale: FullScale,
    /// How the card looks: colours, material, corners, tiles and density.
    pub appearance: Appearance,
    /// The part of the canvas the tab strip shows, in canvas px. Empty with a
    /// single page. Appended last: the wire format is append-only.
    #[serde(default)]
    pub tab_strip: Rect,
    /// How far the tabs are scrolled left inside [`tab_strip`](Self::tab_strip),
    /// in strip px. Appended last: the wire format is append-only.
    #[serde(default)]
    pub tab_scroll: u32,
}

/// What the pointer is on: a tile of a row or a page tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// A tile, as `(row id, index into that row's tiles)`.
    Tile(u16, u16),
    /// The tab of the page at this index.
    Tab(u8),
}

/// The frame every page of one showing is drawn in: the largest width and the
/// largest height over `views`. An empty list has no frame.
#[must_use]
pub fn common_frame(views: &[CanvasView]) -> (u32, u32) {
    views
        .iter()
        .fold((0, 0), |(w, h), view| (w.max(view.w), h.max(view.h)))
}

impl CanvasView {
    /// The part of page tab `index` the tab strip shows, in canvas px, or `None`
    /// when the tab is scrolled out of the strip. This is the tab's click target:
    /// a clipped part outside the strip is not a target.
    #[must_use]
    pub fn tab_hit(&self, index: usize) -> Option<Rect> {
        let tab = self.tabs.get(index)?;
        let strip = self.tab_strip;
        let left = i64::from(strip.x) + i64::from(tab.x) - i64::from(self.tab_scroll);
        let right = left + i64::from(tab.w);
        let lo = left.max(i64::from(strip.x));
        let hi = right.min(i64::from(strip.x) + i64::from(strip.w));
        if hi <= lo {
            return None;
        }
        Some(Rect {
            x: u32::try_from(lo).ok()?,
            y: strip.y + tab.y,
            w: u32::try_from(hi - lo).ok()?,
            h: tab.h,
        })
    }

    /// The page tab under the point `(x, y)` in canvas px, counting only the
    /// visible part of each tab. `None` when the point is on no visible tab.
    #[must_use]
    pub fn tab_at(&self, x: u32, y: u32) -> Option<u8> {
        (0..self.tabs.len()).find_map(|index| {
            let rect = self.tab_hit(index)?;
            let inside = x >= rect.x && x < rect.x + rect.w && y >= rect.y && y < rect.y + rect.h;
            inside.then(|| u8::try_from(index).ok()).flatten()
        })
    }

    /// Whether the tab strip is scrolled past its left edge and whether tabs
    /// continue past its right edge: the two soft fades that mark a clipped side.
    #[must_use]
    pub fn tab_fades(&self) -> (bool, bool) {
        let left = self.tab_scroll > 0;
        let content_end = self.tabs.last().map_or(0, |tab| tab.x + tab.w);
        (left, content_end > self.tab_scroll + self.tab_strip.w)
    }

    /// Draw this view in a `w`×`h` frame: rows and tiles move right by half the
    /// frame's extra width, so they stay centred, and the view takes the frame's
    /// size. Rows keep their place from the top. The tab strip does not move with
    /// them: it is laid out again for the frame's width, starting at the same
    /// left padding, so every page of one showing has the same tab rectangles and
    /// the same Close button.
    pub fn fit_into(&mut self, w: u32, h: u32) {
        let shift = w.saturating_sub(self.w) / 2;
        let move_right = |rect: &mut Rect| rect.x += shift;
        for row in &mut self.rows {
            if let Some(title) = row.title.as_mut() {
                move_right(title);
            }
            move_right(&mut row.body);
            for tile in &mut row.tiles {
                move_right(&mut tile.rect);
            }
        }
        if !self.tabs.is_empty() {
            // The strip's left edge is the padding it was laid out with.
            let pad = self.tab_strip.x;
            let strip = tab_layout(
                &self.pages,
                w.saturating_sub(pad * 2),
                pad,
                usize::from(self.page),
            );
            self.tabs = strip.tabs;
            self.tab_strip = strip.visible;
            self.tab_scroll = strip.scroll;
        }
        self.w = w;
        self.h = h;
    }

    /// The target nearest the point `(x, y)`: a tile or a page tab. `None` only
    /// when the view holds neither.
    #[must_use]
    pub fn nearest_pick(&self, x: u32, y: u32) -> Option<Pick> {
        let tile = self.nearest_tile(x, y).map(|(row, index)| {
            let rect = self
                .rows
                .iter()
                .find(|candidate| candidate.id == row)
                .and_then(|candidate| candidate.tiles.get(usize::from(index)))
                .map_or_else(Rect::default, |tile| tile.rect);
            (distance_sq(rect, x, y), Pick::Tile(row, index))
        });
        let tab = (0..self.tabs.len())
            .filter_map(|index| {
                let rect = self.tab_hit(index)?;
                Some((
                    distance_sq(rect, x, y),
                    Pick::Tab(u8::try_from(index).ok()?),
                ))
            })
            .min_by_key(|(distance, _)| *distance);
        match (tile, tab) {
            (Some(tile), Some(tab)) => Some(if tab.0 < tile.0 { tab.1 } else { tile.1 }),
            (Some((_, pick)), None) | (None, Some((_, pick))) => Some(pick),
            (None, None) => None,
        }
    }

    /// Put the selection on `pick`.
    fn set_pick(&mut self, pick: Option<Pick>) {
        let (cursor, tab_cursor) = match pick {
            Some(Pick::Tile(row, index)) => (Some((row, index)), None),
            Some(Pick::Tab(index)) => (None, Some(index)),
            None => (None, None),
        };
        self.cursor = cursor;
        self.tab_cursor = tab_cursor;
    }

    /// Whether no row holds a tile to draw.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.iter().all(|row| row.tiles.is_empty())
    }

    /// The tile nearest the point `(x, y)`, as `(row id, index into its tiles)`.
    /// A point inside a tile is that tile; a point in a gap or the padding is the
    /// tile closest to it. `None` only when the view holds no tile.
    #[must_use]
    pub fn nearest_tile(&self, x: u32, y: u32) -> Option<(u16, u16)> {
        self.rows
            .iter()
            .flat_map(|row| {
                row.tiles
                    .iter()
                    .enumerate()
                    .map(move |(index, tile)| (row.id, index, tile.rect))
            })
            .min_by_key(|(_, _, rect)| distance_sq(*rect, x, y))
            .and_then(|(id, index, _)| Some((id, u16::try_from(index).ok()?)))
    }

    /// The tile under the point `(x, y)`, as `(row id, index into its tiles)`.
    /// Gaps and empty space give `None`.
    #[must_use]
    pub fn tile_at(&self, x: u32, y: u32) -> Option<(u16, u16)> {
        self.rows.iter().find_map(|row| {
            let index = row.tiles.iter().position(|tile| tile.rect.contains(x, y))?;
            Some((row.id, u16::try_from(index).ok()?))
        })
    }

    /// The distinct widgets on show, in order of first appearance.
    #[must_use]
    pub fn widgets(&self) -> Vec<Widget> {
        let mut out: Vec<Widget> = Vec::new();
        for tile in self.rows.iter().flat_map(|row| &row.tiles) {
            if let ViewEntry::Widget(view) = &tile.entry
                && !out.contains(&view.widget)
            {
                out.push(view.widget.clone());
            }
        }
        out
    }

    /// Patch every widget tile with its reading from `readings`. A widget with
    /// no entry keeps what it shows. Returns whether anything changed.
    pub fn set_readings(&mut self, readings: &BTreeMap<Widget, Reading>) -> bool {
        let mut changed = false;
        for tile in self.rows.iter_mut().flat_map(|row| &mut row.tiles) {
            if let ViewEntry::Widget(view) = &mut tile.entry
                && let Some(reading) = readings.get(&view.widget)
                && view.reading != *reading
            {
                view.reading.clone_from(reading);
                changed = true;
            }
        }
        changed
    }

    /// The entry at `cursor`, if there is one.
    #[must_use]
    pub fn entry_at(&self, cursor: (u16, u16)) -> Option<&ViewEntry> {
        let row = self.rows.iter().find(|row| row.id == cursor.0)?;
        row.tiles.get(usize::from(cursor.1)).map(|tile| &tile.entry)
    }
}

/// Which tiles a view includes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewScope {
    /// What the overlay draws: enabled rows, only filled tiles.
    Overlay,
    /// What the designer draws: every row, with empty slots marked.
    Designer,
}

impl ViewScope {
    /// The rows this scope lays out.
    const fn rows(self) -> RowFilter {
        match self {
            Self::Overlay => RowFilter::Enabled,
            Self::Designer => RowFilter::All,
        }
    }
}

impl SwitcherLayout {
    /// The overlay's view: enabled rows, each tile filled from `sources`.
    #[must_use]
    pub fn view(&self, sources: &SwitcherSources) -> CanvasView {
        self.view_page(sources, &[], 0)
    }

    /// The overlay's view of page `page` of a switcher whose pages are named
    /// `pages` (the first name is empty). With fewer than two names it is the
    /// plain single-page view.
    #[must_use]
    pub fn view_page(&self, sources: &SwitcherSources, pages: &[String], page: u8) -> CanvasView {
        self.view_page_with_header(sources, pages, page, Header::None)
    }

    /// [`view_page`](Self::view_page) with the top band decided by `header`. A
    /// click-mode canvas asks for [`Header::Band`] so its Close button has room.
    #[must_use]
    pub fn view_page_with_header(
        &self,
        sources: &SwitcherSources,
        pages: &[String],
        page: u8,
        header: Header,
    ) -> CanvasView {
        self.for_context(sources.frontmost.as_deref())
            .without_empty_rows(sources)
            .build(sources, ViewScope::Overlay, pages, page, header)
    }

    /// This layout without the list rows that have nothing to show and are set
    /// to [`WhenEmpty::Hide`]: the overlay leaves them out, so they take no space.
    fn without_empty_rows(&self, sources: &SwitcherSources) -> Self {
        let mut layout = self.clone();
        layout.rows.retain(|row| {
            row.when_empty == WhenEmpty::Keep
                || !row.enabled
                || self
                    .entries_for(row, sources, ViewScope::Overlay)
                    .iter()
                    .any(Option::is_some)
        });
        layout
    }

    /// This layout without the context rows that do not apply: rows tied to
    /// apps are kept only while `frontmost` is one of them. With `None`, every
    /// context row is dropped. Row ids are unchanged.
    #[must_use]
    pub fn for_context(&self, frontmost: Option<&str>) -> Self {
        let mut layout = self.clone();
        layout.rows.retain(|row| {
            row.when.is_empty() || frontmost.is_some_and(|app| row.when.iter().any(|id| id == app))
        });
        layout
    }

    /// The designer's view: every row, with unfilled slots marked as such.
    #[must_use]
    pub fn view_for_designer(&self, sources: &SwitcherSources) -> CanvasView {
        self.view_for_designer_page(sources, &[], 0)
    }

    /// The designer's view of page `page` of a switcher whose pages are named `pages`.
    #[must_use]
    pub fn view_for_designer_page(
        &self,
        sources: &SwitcherSources,
        pages: &[String],
        page: u8,
    ) -> CanvasView {
        self.build(sources, ViewScope::Designer, pages, page, Header::None)
    }

    fn build(
        &self,
        sources: &SwitcherSources,
        scope: ViewScope,
        pages: &[String],
        page: u8,
        header: Header,
    ) -> CanvasView {
        let geometry = self.geometry_with(scope.rows(), pages.len(), header);
        let laid_out = self
            .rows
            .iter()
            .filter(|row| match scope {
                ViewScope::Overlay => row.enabled,
                ViewScope::Designer => true,
            })
            .zip(geometry.rows.iter());
        let rows = laid_out
            .map(|(row, rows)| {
                let effective = self.effective_tiles(row);
                let entries = self.entries_for(row, sources, scope);
                let tiles = entries
                    .into_iter()
                    .zip(rows.tiles.iter())
                    .zip(effective.iter())
                    .filter_map(|((entry, rect), tile)| {
                        entry.map(|entry| ViewTile {
                            rect: *rect,
                            entry,
                            look: tile.look,
                        })
                    })
                    .collect();
                debug_assert_eq!(effective.len(), rows.tiles.len());
                ViewRow {
                    id: row.id,
                    kind: row.kind,
                    name: row.name.clone(),
                    title: rows.title,
                    body: rows.body,
                    tiles,
                }
            })
            .collect();
        let metrics = Metrics::of(self.density);
        let strip = tab_layout(
            pages,
            geometry.w.saturating_sub(metrics.pad * 2),
            metrics.pad,
            usize::from(page),
        );
        CanvasView {
            w: geometry.w,
            h: geometry.h,
            cell: self.cell,
            labels: self.labels,
            rows,
            icons: sources.icons.clone(),
            cursor: None,
            interactive: false,
            presentation: self.presentation,
            badges: sources.badges.clone(),
            pages: if pages.len() > 1 {
                pages.to_vec()
            } else {
                Vec::new()
            },
            page,
            tabs: strip.tabs,
            tab_cursor: None,
            full_scale: self.full_scale,
            appearance: Appearance::default(),
            tab_strip: strip.visible,
            tab_scroll: strip.scroll,
        }
    }

    /// One optional entry per effective tile of `row`, in effective-tile order.
    fn entries_for(
        &self,
        row: &Row,
        sources: &SwitcherSources,
        scope: ViewScope,
    ) -> Vec<Option<ViewEntry>> {
        let effective = self.effective_tiles(row);
        let allowed = |id: &str| {
            !self.never_show.iter().any(|banned| banned == id)
                && !row.block.iter().any(|banned| banned == id)
        };
        if row.kind == RowKind::List {
            return effective
                .iter()
                .map(|tile| match &tile.content {
                    TileContent::App(id) if self.never_show.iter().all(|banned| banned != id) => {
                        Some(ViewEntry::App(app_entry(id, sources)))
                    }
                    TileContent::Action(entry) => Some(ViewEntry::Action(entry.clone())),
                    TileContent::Widget(widget) => Some(ViewEntry::Widget(WidgetView {
                        widget: widget.clone(),
                        reading: sources.readings.get(widget).cloned().unwrap_or_default(),
                    })),
                    // The designer keeps a banned app's tile in place, so tile
                    // indices stay aligned with the stage's geometry.
                    TileContent::App(_) if scope == ViewScope::Designer => {
                        Some(ViewEntry::EmptySlot)
                    }
                    TileContent::App(_) | TileContent::Slot => None,
                })
                .collect();
        }
        let mut entries: Vec<ViewEntry> = match row.kind {
            RowKind::Windows => {
                let mut seen = std::collections::BTreeSet::new();
                sources
                    .windows
                    .iter()
                    .filter(|window| allowed(&window.app.id))
                    // Windows are listed front-most first, so the first one of an
                    // app is its front-most window.
                    .filter(|window| match row.windows {
                        WindowsMode::PerWindow => true,
                        WindowsMode::PerApp => seen.insert(window.app.id.as_str()),
                    })
                    .cloned()
                    .map(ViewEntry::Window)
                    .collect()
            }
            RowKind::Recent => sources
                .rows
                .recent
                .iter()
                .filter(|app| allowed(&app.app.id))
                .cloned()
                .map(ViewEntry::App)
                .collect(),
            RowKind::MostUsed => sources
                .rows
                .most_used
                .iter()
                .filter(|app| allowed(&app.app.id))
                .cloned()
                .map(ViewEntry::App)
                .collect(),
            RowKind::List => Vec::new(),
        };
        let mut slots: Vec<usize> = (0..effective.len())
            .filter(|&index| effective[index].content == TileContent::Slot)
            .collect();
        slots.sort_by_key(|&index| (effective[index].line, effective[index].col));
        let mut out = vec![None; effective.len()];
        entries.reverse();
        for index in slots {
            out[index] = match entries.pop() {
                Some(entry) => Some(entry),
                None if scope == ViewScope::Designer => Some(ViewEntry::EmptySlot),
                None => None,
            };
        }
        out
    }
}

/// The entry for an app named in a list. Running state comes from the open
/// windows and the app rows; an app nothing knows is shown as not running,
/// named by its id.
fn app_entry(id: &str, sources: &SwitcherSources) -> RowApp {
    let open = sources.windows.iter().any(|window| window.app.id == id);
    let known = sources
        .rows
        .pinned
        .iter()
        .chain(&sources.rows.recent)
        .chain(&sources.rows.most_used)
        .find(|app| app.app.id == id)
        .cloned();
    match known {
        Some(app) => RowApp {
            open: app.open || open,
            ..app
        },
        None => RowApp {
            app: sources
                .windows
                .iter()
                .find(|window| window.app.id == id)
                .map_or_else(|| ForegroundApp::unnamed(id.to_owned()), |w| w.app.clone()),
            open,
        },
    }
}

/// Pointer selection over a view. Moving the pointer selects the tile under it;
/// over a gap the last selection stays.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasSelection {
    view: CanvasView,
    /// The pointer in layout px. Fractions are kept, so slow movement still adds up.
    pointer: (f32, f32),
}

impl CanvasSelection {
    /// Start a selection with the pointer on the centre of the tab of page
    /// `tab`, and select that tab. Without such a tab it opens as [`open`](Self::open) does.
    #[must_use]
    pub fn open_on_tab(mut view: CanvasView, tab: u8) -> Self {
        let Some(rect) = view.tab_hit(usize::from(tab)) else {
            return Self::open(view);
        };
        let pointer = (
            logical_px(rect.x) + logical_px(rect.w) / 2.0,
            logical_px(rect.y) + logical_px(rect.h) / 2.0,
        );
        view.set_pick(Some(Pick::Tab(tab)));
        Self { view, pointer }
    }

    /// Start a selection with the pointer on the centre of the first tile, and
    /// select that tile.
    #[must_use]
    pub fn open(view: CanvasView) -> Self {
        Self::open_from(view, StartOn::First)
    }

    /// Start a selection with the pointer where `start` says: on the first tile,
    /// or on the second tile of the `Windows` row. Falls back to the first tile
    /// when the row has no second tile.
    #[must_use]
    pub fn open_from(mut view: CanvasView, start: StartOn) -> Self {
        let centre = |tile: &ViewTile| {
            (
                logical_px(tile.rect.x) + logical_px(tile.rect.w) / 2.0,
                logical_px(tile.rect.y) + logical_px(tile.rect.h) / 2.0,
            )
        };
        let previous = view
            .rows
            .iter()
            .find(|row| row.kind == RowKind::Windows)
            .and_then(|row| row.tiles.get(1))
            .map(centre);
        let first = view
            .rows
            .iter()
            .flat_map(|row| row.tiles.iter())
            .next()
            .map(centre);
        let start_at = match start {
            StartOn::Previous => previous.or(first),
            StartOn::First => first,
        };
        let pointer =
            start_at.unwrap_or_else(|| (logical_px(view.w) / 2.0, logical_px(view.h) / 2.0));
        let pick = view.nearest_pick(to_px(pointer.0), to_px(pointer.1));
        view.set_pick(pick);
        Self { view, pointer }
    }

    /// Move the pointer by `dx`, `dy` mouse counts. The pointer always selects the
    /// tile it is nearest to, so gaps and edges never leave a stale selection.
    /// Returns whether the selection changed.
    pub fn motion(&mut self, dx: i16, dy: i16) -> bool {
        let pitch = logical_px(self.view.cell.px() + self.view.cell.gap());
        let gain = pitch / COUNTS_PER_TILE;
        let x = (self.pointer.0 + f32::from(dx) * gain).clamp(0.0, last_px(self.view.w));
        let y = (self.pointer.1 + f32::from(dy) * gain).clamp(0.0, last_px(self.view.h));
        self.pointer = (x, y);
        let next = self.view.nearest_pick(to_px(x), to_px(y));
        let changed = next != self.picked();
        self.view.set_pick(next);
        changed
    }

    /// What the pointer is on now.
    fn picked(&self) -> Option<Pick> {
        match (self.view.cursor, self.view.tab_cursor) {
            (Some((row, index)), _) => Some(Pick::Tile(row, index)),
            (None, Some(tab)) => Some(Pick::Tab(tab)),
            (None, None) => None,
        }
    }

    /// The page tab the pointer is on, if it is on one.
    #[must_use]
    pub const fn selected_tab(&self) -> Option<u8> {
        self.view.tab_cursor
    }

    /// What the overlay draws now.
    #[must_use]
    pub const fn view(&self) -> &CanvasView {
        &self.view
    }

    /// The entry a release activates, if a tile is selected.
    #[must_use]
    pub fn selection(&self) -> Option<&ViewEntry> {
        self.view
            .cursor
            .and_then(|cursor| self.view.entry_at(cursor))
    }
}

/// The overlay's scale on a display whose usable area is `usable_w × usable_h`
/// logical px:
/// at most the layout's own size, and at most [`MAX_USABLE_SHARE`](super::MAX_USABLE_SHARE)
/// of the usable area on each axis. This is the one rule behind the designer's
/// warning and the overlay.
#[must_use]
pub fn fit(w: u32, h: u32, usable_w: f32, usable_h: f32) -> Fit {
    let share = super::MAX_USABLE_SHARE;
    let by_w = share * usable_w / super::logical_px(w.max(1));
    let by_h = share * usable_h / super::logical_px(h.max(1));
    let scale = by_w.min(by_h).min(1.0);
    Fit {
        scale,
        capped: scale < 1.0,
    }
}

/// Like [`fit`], but the scale may rise above 1.0: the card grows until it fills
/// [`MAX_USABLE_SHARE`](super::MAX_USABLE_SHARE) of the usable area on its
/// tighter axis. This is the full-screen presentation's scale.
#[must_use]
pub fn fit_fill(w: u32, h: u32, usable_w: f32, usable_h: f32) -> Fit {
    let share = super::MAX_USABLE_SHARE;
    let by_w = share * usable_w / super::logical_px(w.max(1));
    let by_h = share * usable_h / super::logical_px(h.max(1));
    Fit {
        scale: by_w.min(by_h),
        capped: true,
    }
}

/// The size the overlay opens at, and how much it was scaled to fit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    /// Scale applied to the canvas, `0 < scale`; at most 1 unless made by [`fit_fill`].
    pub scale: f32,
    /// Whether the cap, not the layout's own size, limited the scale.
    pub capped: bool,
}

/// `value` as a pixel index, rounded. The value is clamped to the canvas first.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "rounded and clamped into u32 range first"
)]
fn to_px(value: f32) -> u32 {
    value.round().clamp(0.0, 1.0e9) as u32
}

/// The last pixel index of a canvas of `size` px, as a float.
fn last_px(size: u32) -> f32 {
    logical_px(size.saturating_sub(1))
}

/// The squared distance from the point `(x, y)` to the nearest pixel of `rect`; zero inside it.
fn distance_sq(rect: Rect, x: u32, y: u32) -> u64 {
    let axis = |at: u32, start: u32, size: u32| {
        let end = start + size;
        if at < start {
            u64::from(start - at)
        } else if at >= end {
            u64::from(at + 1 - end)
        } else {
            0
        }
    };
    let (dx, dy) = (axis(x, rect.x, rect.w), axis(y, rect.y, rect.h));
    dx * dx + dy * dy
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::ForegroundApp;
    use crate::switcher_rows::SwitcherWindow;

    fn window(id: u32, app_id: &str) -> SwitcherWindow {
        SwitcherWindow {
            id,
            pid: 1,
            app: ForegroundApp::unnamed(app_id.to_owned()),
            title: String::new(),
        }
    }

    fn sources(windows: &[(u32, &str)]) -> SwitcherSources {
        SwitcherSources {
            windows: windows.iter().map(|&(id, app)| window(id, app)).collect(),
            ..SwitcherSources::default()
        }
    }

    /// The windows-row entries of `view`, as window ids.
    fn window_ids(view: &CanvasView) -> Vec<u32> {
        view.rows
            .iter()
            .find(|row| row.kind == RowKind::Windows)
            .map(|row| {
                row.tiles
                    .iter()
                    .filter_map(|tile| match &tile.entry {
                        ViewEntry::Window(window) => Some(window.id),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn windows_row_shows_one_tile_per_window_in_order() {
        let layout = SwitcherLayout::default_layout();
        let view = layout.view(&sources(&[(7, "a.app"), (3, "b.app")]));
        assert_eq!(window_ids(&view), vec![7, 3]);
    }

    #[test]
    fn never_show_removes_an_app_from_every_row() {
        let mut layout = SwitcherLayout::default_layout();
        layout.never_show = vec!["a.app".to_owned()];
        let view = layout.view(&sources(&[(7, "a.app"), (3, "b.app")]));
        assert_eq!(window_ids(&view), vec![3]);
    }

    #[test]
    fn block_removes_an_app_from_an_automatic_row_only() {
        let mut layout = SwitcherLayout::default_layout();
        let windows_row = layout
            .rows
            .iter_mut()
            .find(|row| row.kind == RowKind::Windows)
            .expect("default layout has a windows row");
        windows_row.block = vec!["a.app".to_owned()];
        let view = layout.view(&sources(&[(7, "a.app"), (3, "b.app")]));
        assert_eq!(window_ids(&view), vec![3]);
    }

    #[test]
    fn a_row_tied_to_an_app_shows_only_while_that_app_is_in_front() {
        let mut layout = SwitcherLayout::default_layout();
        let row = layout
            .rows
            .iter_mut()
            .find(|row| row.kind == RowKind::List)
            .expect("default layout has a list row");
        row.when = vec!["com.example.edit".to_owned()];
        // Kept on screen when empty, so only the app-in-front rule decides.
        row.when_empty = WhenEmpty::Keep;
        let mut src = sources(&[]);
        src.frontmost = Some("com.example.other".to_owned());
        let hidden = layout.view(&src);
        assert!(hidden.rows.iter().all(|row| row.kind != RowKind::List));

        src.frontmost = Some("com.example.edit".to_owned());
        let shown = layout.view(&src);
        assert!(shown.rows.iter().any(|row| row.kind == RowKind::List));
    }

    #[test]
    fn a_widget_tile_copies_its_reading_from_the_sources() {
        let mut layout = SwitcherLayout::default_layout();
        layout
            .place_first_free(2, TileContent::Widget(Widget::Cpu))
            .expect("the pinned row has room");
        let mut src = sources(&[]);
        src.readings.insert(
            Widget::Cpu,
            Reading {
                primary: "37%".to_owned(),
                ..Reading::default()
            },
        );
        let view = layout.view(&src);
        let entry = view
            .rows
            .iter()
            .flat_map(|row| row.tiles.iter())
            .find_map(|tile| match &tile.entry {
                ViewEntry::Widget(widget) => Some(widget.reading.primary.clone()),
                _ => None,
            });
        assert_eq!(entry.as_deref(), Some("37%"));
    }

    #[test]
    fn badges_are_copied_into_the_view() {
        let layout = SwitcherLayout::default_layout();
        let mut src = sources(&[]);
        src.badges.insert("Mail".to_owned(), "3".to_owned());
        assert_eq!(
            layout.view(&src).badges.get("Mail").map(String::as_str),
            Some("3")
        );
    }

    #[test]
    fn set_readings_reports_whether_anything_changed() {
        let mut layout = SwitcherLayout::default_layout();
        layout
            .place_first_free(2, TileContent::Widget(Widget::Cpu))
            .expect("the pinned row has room");
        let mut view = layout.view(&sources(&[]));
        let reading = Reading {
            primary: "12%".to_owned(),
            ..Reading::default()
        };
        let readings = BTreeMap::from([(Widget::Cpu, reading)]);
        assert!(view.set_readings(&readings), "a new reading is a change");
        assert!(!view.set_readings(&readings), "the same reading is not");
    }

    #[test]
    fn per_app_lists_an_app_once_at_its_front_most_window() {
        let layout = SwitcherLayout::default_layout();
        let src = sources(&[(7, "a.app"), (3, "b.app"), (9, "a.app")]);
        assert_eq!(window_ids(&layout.view(&src)), vec![7, 3]);
    }

    #[test]
    fn per_window_lists_every_window() {
        let mut layout = SwitcherLayout::default_layout();
        for row in &mut layout.rows {
            if row.kind == RowKind::Windows {
                row.windows = WindowsMode::PerWindow;
            }
        }
        let src = sources(&[(7, "a.app"), (3, "b.app"), (9, "a.app")]);
        assert_eq!(window_ids(&layout.view(&src)), vec![7, 3, 9]);
    }

    #[test]
    fn previous_start_points_at_the_second_window_tile() {
        let layout = SwitcherLayout::default_layout();
        let view = layout.view(&sources(&[(7, "a.app"), (3, "b.app"), (9, "c.app")]));
        let selection = CanvasSelection::open_from(view, StartOn::Previous);
        assert!(matches!(
            selection.selection(),
            Some(ViewEntry::Window(window)) if window.id == 3
        ));
    }

    #[test]
    fn first_start_and_a_single_window_use_the_first_tile() {
        let layout = SwitcherLayout::default_layout();
        let two = layout.view(&sources(&[(7, "a.app"), (3, "b.app")]));
        let first = CanvasSelection::open_from(two.clone(), StartOn::First);
        assert!(matches!(
            first.selection(),
            Some(ViewEntry::Window(window)) if window.id == 7
        ));
        let one = layout.view(&sources(&[(7, "a.app")]));
        let previous = CanvasSelection::open_from(one, StartOn::Previous);
        assert!(matches!(
            previous.selection(),
            Some(ViewEntry::Window(window)) if window.id == 7
        ));
    }
}

#[cfg(test)]
mod frame_tests {
    use super::super::{CLOSE_INSET, CLOSE_SIZE};
    use super::*;

    /// The default layout drawn with `columns` columns and no live sources.
    fn view_with_columns(columns: u8) -> CanvasView {
        let mut layout = SwitcherLayout::default_layout();
        layout.columns = columns;
        layout.view(&SwitcherSources::default())
    }

    #[test]
    fn the_common_frame_is_the_largest_width_and_height() {
        let narrow = view_with_columns(3);
        let wide = view_with_columns(6);
        assert!(wide.w > narrow.w, "the test needs two widths");
        assert_eq!(
            common_frame(&[narrow.clone(), wide.clone()]),
            (wide.w.max(narrow.w), wide.h.max(narrow.h))
        );
        assert_eq!(common_frame(&[]), (0, 0));
    }

    #[test]
    fn a_narrow_page_fitted_into_the_frame_stays_inside_it_and_centred() {
        let narrow = view_with_columns(3);
        let wide = view_with_columns(6);
        let (w, h) = common_frame(&[narrow.clone(), wide.clone()]);
        let mut fitted = narrow.clone();
        fitted.fit_into(w, h);

        assert_eq!((fitted.w, fitted.h), (w, h));
        let shift = (w - narrow.w) / 2;
        for (before, after) in narrow.rows.iter().zip(&fitted.rows) {
            assert_eq!(after.body.x, before.body.x + shift);
            assert_eq!(after.body.y, before.body.y, "rows keep their height");
            for (tile_before, tile_after) in before.tiles.iter().zip(&after.tiles) {
                assert_eq!(tile_after.rect.x, tile_before.rect.x + shift);
                assert_eq!(tile_after.rect.y, tile_before.rect.y);
                assert!(tile_after.rect.x + tile_after.rect.w <= w);
            }
        }
    }

    #[test]
    fn fitting_a_view_into_its_own_size_changes_nothing() {
        let view = view_with_columns(4);
        let mut same = view.clone();
        same.fit_into(view.w, view.h);
        assert_eq!(same, view);
    }

    /// One page per name, each laid out with `columns` columns, so the pages of
    /// one showing have different natural widths and the same tab names.
    fn pages_of_showing(names: &[String], columns: &[u8]) -> Vec<CanvasView> {
        columns
            .iter()
            .enumerate()
            .map(|(index, &columns)| {
                let mut layout = SwitcherLayout::default_layout();
                layout.columns = columns;
                let page = u8::try_from(index).unwrap_or(0);
                layout.view_page_with_header(&SwitcherSources::default(), names, page, Header::Band)
            })
            .collect()
    }

    #[test]
    fn every_page_of_a_showing_keeps_its_tabs_and_close_button_while_rows_centre() {
        let names: Vec<String> = std::iter::once(String::new())
            .chain((1..4).map(|page| format!("Page {page} with a long name")))
            .collect();
        let mut pages = pages_of_showing(&names, &[2, 6, 4]);
        let natural: Vec<(u32, Vec<Rect>)> = pages
            .iter()
            .map(|view| (view.w, view.rows.iter().map(|row| row.body).collect()))
            .collect();
        let widths: Vec<u32> = pages.iter().map(|view| view.w).collect();
        assert!(
            widths.iter().max() != widths.iter().min(),
            "the test needs pages of different natural widths"
        );
        let (frame_w, frame_h) = common_frame(&pages);
        for view in &mut pages {
            view.fit_into(frame_w, frame_h);
        }
        let first = &pages[0];
        let close_x = frame_w - CLOSE_INSET - CLOSE_SIZE;
        for (index, view) in pages.iter().enumerate() {
            assert_eq!(view.w, frame_w);
            assert_eq!(view.tabs, first.tabs, "page {index}: tab rects moved");
            assert_eq!(view.tab_strip, first.tab_strip, "page {index}: strip moved");
            assert_eq!(
                view.w - CLOSE_INSET - CLOSE_SIZE,
                close_x,
                "page {index}: Close moved"
            );
            let (natural_w, bodies) = &natural[index];
            let shift = (frame_w - natural_w) / 2;
            for (row, body) in view.rows.iter().zip(bodies) {
                assert_eq!(row.body.x, body.x + shift, "page {index}: row not centred");
            }
            for i in 0..view.tabs.len() {
                let Some(hit) = view.tab_hit(i) else {
                    continue;
                };
                let picked = view.tab_at(hit.x + hit.w / 2, hit.y + hit.h / 2);
                assert_eq!(
                    picked,
                    u8::try_from(i).ok(),
                    "page {index}: pick misses tab {i}"
                );
            }
        }
    }
}

#[cfg(test)]
mod tab_tests {
    use super::super::{TAB_GAP, TAB_H, TAB_NAMED_MIN_W, TAB_TRAILING, TabStrip};
    use super::*;

    fn names(count: usize, len: usize) -> Vec<String> {
        (0..count)
            .map(|page| {
                if page == 0 {
                    String::new()
                } else {
                    format!("{page}{}", "W".repeat(len))
                }
            })
            .collect()
    }

    #[test]
    fn six_long_names_scroll_and_stay_clear_of_the_close_button() {
        let names = names(6, 31);
        let (body_w, pad) = (480, 10);
        for selected in 0..names.len() {
            let strip = tab_layout(&names, body_w, pad, selected);
            assert_eq!(strip.tabs.len(), names.len());
            if selected + 1 == names.len() {
                assert!(
                    strip.scroll > 0,
                    "the last of six long names scrolls the strip"
                );
            }
            assert_eq!(strip.visible.x, pad);
            assert_eq!(strip.visible.w, body_w - TAB_TRAILING);
            for tab in &strip.tabs {
                assert!(
                    tab.w >= TAB_NAMED_MIN_W,
                    "tab {tab:?} narrower than the floor"
                );
            }
        }
    }

    #[test]
    fn a_short_name_gets_its_own_width_within_the_clamp() {
        // The first tab is the empty name, shown as "Page 1" (six characters).
        let names = [String::new(), "Hi".to_owned()];
        let strip = tab_layout(&names, 600, 10, 0);
        assert_eq!(strip.tabs[0].w, 6 * 13 / 2 + 20);
        assert_eq!(
            strip.tabs[1].w, TAB_NAMED_MIN_W,
            "a short name is clamped up to the minimum"
        );
        assert_eq!(strip.tabs[1].x, strip.tabs[0].x + strip.tabs[0].w + TAB_GAP);
        assert_eq!(strip.scroll, 0, "tabs that fit do not scroll");
        assert_eq!(
            tab_layout(&names[..1], 600, 10, 0),
            TabStrip::default(),
            "one page has no tabs"
        );
    }

    #[test]
    fn the_selected_tab_is_scrolled_fully_into_view() {
        let names = names(6, 20);
        for selected in 0..names.len() {
            let strip = tab_layout(&names, 300, 10, selected);
            let tab = strip.tabs[selected];
            assert!(
                tab.x >= strip.scroll,
                "tab {selected} is scrolled off the left"
            );
            assert!(
                tab.x + tab.w <= strip.scroll + strip.visible.w,
                "tab {selected} runs past the strip"
            );
        }
    }

    #[test]
    fn a_clipped_tab_has_no_target_past_the_strip() {
        let names = names(6, 20);
        let mut view = empty_tab_view(&names, 300, 10, 5);
        view.tab_strip = Rect {
            x: 10,
            y: 10,
            w: 200,
            h: TAB_H,
        };
        for index in 0..view.tabs.len() {
            if let Some(hit) = view.tab_hit(index) {
                assert!(
                    hit.x >= view.tab_strip.x
                        && hit.x + hit.w <= view.tab_strip.x + view.tab_strip.w
                );
            }
        }
        assert_eq!(
            view.tab_hit(0),
            None,
            "the first tab is scrolled out of view"
        );
        assert_eq!(
            view.tab_at(9, 12),
            None,
            "a point left of the strip is no target"
        );
        let shown = view.tab_hit(5).expect("the selected tab is visible");
        assert_eq!(view.tab_at(shown.x + shown.w / 2, shown.y + 1), Some(5));
    }

    /// A view carrying only the tab fields of a strip laid out over `names`.
    fn empty_tab_view(names: &[String], body_w: u32, pad: u32, selected: usize) -> CanvasView {
        let strip = tab_layout(names, body_w, pad, selected);
        let mut view =
            SwitcherLayout::default_layout().view_page(&SwitcherSources::default(), &[], 0);
        view.tabs = strip.tabs;
        view.tab_strip = strip.visible;
        view.tab_scroll = strip.scroll;
        view
    }
}

#[cfg(test)]
mod empty_row_tests {
    use super::*;

    /// The default layout plus one list row with no tiles, set to `when_empty`.
    fn with_empty_list(when_empty: WhenEmpty) -> SwitcherLayout {
        let mut layout = SwitcherLayout::default_layout();
        let mut row = Row::list(900, "Empty".to_owned());
        row.when_empty = when_empty;
        layout.rows.push(row);
        layout
    }

    fn shows_row(view: &CanvasView, id: u16) -> bool {
        view.rows.iter().any(|row| row.id == id)
    }

    #[test]
    fn an_empty_row_set_to_hide_takes_no_space_in_the_overlay() {
        let layout = with_empty_list(WhenEmpty::Hide);
        let view = layout.view(&SwitcherSources::default());
        assert!(!shows_row(&view, 900));
        let without = {
            let mut bare = layout.clone();
            bare.rows.retain(|row| row.id != 900);
            bare.view(&SwitcherSources::default())
        };
        assert_eq!(view.h, without.h, "a hidden empty row does not add height");
    }

    #[test]
    fn an_empty_row_set_to_keep_stays_in_the_overlay() {
        let layout = with_empty_list(WhenEmpty::Keep);
        let view = layout.view(&SwitcherSources::default());
        assert!(shows_row(&view, 900));
    }

    #[test]
    fn the_designer_always_shows_an_empty_row() {
        let layout = with_empty_list(WhenEmpty::Hide);
        let view = layout.view_for_designer(&SwitcherSources::default());
        assert!(shows_row(&view, 900));
    }

    #[test]
    fn a_view_tile_carries_its_own_look() {
        let mut layout = SwitcherLayout::default_layout();
        let app = TileContent::App("com.example.look".to_owned());
        layout.place(2, (0, 0), (2, 1), app).expect("fits");
        let look = TileLook {
            tint: None,
            style: Some(super::super::TileStyle::Outlined),
        };
        layout.set_tile_look(2, 0, look).expect("the tile exists");
        let view = layout.view(&SwitcherSources::default());
        let tile = view
            .rows
            .iter()
            .find(|row| row.id == 2)
            .and_then(|row| row.tiles.first())
            .expect("the placed tile shows");
        assert_eq!(tile.look, look);
    }
}
