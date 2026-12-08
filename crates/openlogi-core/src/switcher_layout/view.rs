//! The layout filled from live sources: what the overlay and the designer draw,
//! and the pointer that selects a tile.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{
    AppStatus, Appearance, CardSize, CellSize, ClipboardSectionMode, DEFAULT_WINDOW_SCALE,
    FullScale, MAX_CLIPBOARD_ROWS, Presentation, Reading, Rect, Row, RowAlign, RowFilter, RowKind,
    StartOn, SwitcherLayout, TileContent, TileTint, Visibility, Widget, WidgetView, WindowsMode,
    expand_tabs, logical_px, shift,
};
use crate::app::ForegroundApp;
use crate::binding::{ActionRingEntry, ActionRingIcon, StepPx};
use crate::clipboard::ClipSummary;
use crate::switcher_rows::{RowApp, SwitcherRows, SwitcherWindow};
use crate::workspaces::{AutoLayoutPreset, TilePinnedSetup, WindowSizePreset};

/// Mouse counts that carry the pointer across one tile. The gain is per tile, so
/// the same hand travel moves the selection the same number of tiles whatever the
/// cell size, the overlay's fit, or the mouse's resolution.
pub const COUNTS_PER_TILE: f32 = 24.0;

/// Live clipboard items and runtime state carried in [`SwitcherSources`] for
/// [`RowKind::Clipboard`] sections.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardRowData {
    /// Whether clipboard history is enabled in settings.
    pub enabled: bool,
    /// Whether clipboard capture is currently paused.
    pub paused: bool,
    /// Lightweight item summaries of the whole history, in display order.
    pub items: Vec<ClipSummary>,
    /// Total number of items currently stored.
    pub total_items: u32,
}

/// Compact display geometry carried in [`WorkspaceRowItem::displays`] for
/// rendering miniature & full visual profile previews in the Overlay.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspacePreviewDisplay {
    /// Stable display UUID (matching `DisplayIdentity::uuid`).
    pub uuid: String,
    /// User-visible monitor name (`Built-in Retina Display`, `PHL 271V8B`, etc.).
    pub name: String,
    /// Whether this is the primary display.
    pub is_main: bool,
    /// Display height-to-width ratio in thousandths (e.g. `625` for 16:10, `1777` for portrait).
    pub aspect_milli: u16,
    /// Normalized `0..=1000` origin X inside the union of all displays on the desk.
    #[serde(default)]
    pub desk_x_milli: u16,
    /// Normalized `0..=1000` origin Y inside the union of all displays on the desk.
    #[serde(default)]
    pub desk_y_milli: u16,
    /// Normalized `0..=1000` width inside the union of all displays on the desk.
    #[serde(default)]
    pub desk_w_milli: u16,
    /// Normalized `0..=1000` height inside the union of all displays on the desk.
    #[serde(default)]
    pub desk_h_milli: u16,
}

/// Compact window placement carried in [`WorkspaceRowItem::windows`] for
/// rendering per-profile visual layout previews in the Overlay.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspacePreviewWindow {
    /// Owning application name (e.g. "Code", "Arc", "Telegram").
    pub app_name: String,
    /// Optional bundle ID for icon lookup in `CanvasView::icons`.
    pub bundle_id: Option<String>,
    /// 0-based index into [`WorkspaceRowItem::displays`].
    pub display_index: u8,
    /// 1-based macOS Desktop number (`0` = Full Screen Space).
    pub desktop: u8,
    /// Normalized `0..=1000` origin X inside the display frame.
    pub x_milli: u16,
    /// Normalized `0..=1000` origin Y inside the display frame.
    pub y_milli: u16,
    /// Normalized `0..=1000` width inside the display frame.
    pub w_milli: u16,
    /// Normalized `0..=1000` height inside the display frame.
    pub h_milli: u16,
    /// 0-based Mission Control Space position on the display (for exact Space Strip ordering).
    #[serde(default)]
    pub space_position: u8,
    /// Non-`None` Stage Manager strip group (`1..`) when this window sits in the thumbnail strip.
    #[serde(default)]
    pub stage_group: Option<u32>,
}

/// Compact summary and visual preview of one saved workspace profile carried in
/// [`WorkspaceRowData`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceRowItem {
    /// Stable profile UUID.
    pub id: uuid::Uuid,
    /// User-visible profile name.
    pub name: String,
    /// Number of windows saved in this profile.
    pub window_count: u32,
    /// Whether this profile is currently the last-restored active profile.
    pub is_active: bool,
    /// Displays captured inside this profile, primary first.
    #[serde(default)]
    pub displays: Vec<WorkspacePreviewDisplay>,
    /// Normalized window geometry for rendering live profile layout previews.
    #[serde(default)]
    pub windows: Vec<WorkspacePreviewWindow>,
}

/// Connected display summary carried in [`CanvasView::displays`] and
/// [`WorkspaceRowData::displays`] for overlay right-click display actions and
/// the Workspaces switcher page.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitcherDisplayItem {
    /// Stable display UUID (matching `DisplayIdentity::uuid`).
    pub uuid: String,
    /// User-visible display name (e.g. "Built-in Retina Display").
    pub name: String,
    /// Whether this is the primary/main display.
    pub is_main: bool,
    /// How many Desktops (not full-screen Spaces) this display has, at least 1.
    pub desktops: u32,
}

/// Compact summary of one saved Launch Shortcut shown on the App Switcher
/// Workspaces page (`show_in_switcher == true`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitcherShortcutItem {
    /// Stable Launch Shortcut UUID.
    pub id: uuid::Uuid,
    /// User-visible shortcut name.
    pub name: String,
    /// Icon for toolbar and pill rendering.
    pub icon: ActionRingIcon,
    /// Optional compact hotkey badge text.
    pub hotkey_label: Option<String>,
    /// Number of items launched by this shortcut.
    pub item_count: u16,
}

/// Live workspace profiles and status carried in [`SwitcherSources`] for
/// [`RowKind::Workspaces`] sections.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceRowData {
    /// Saved workspace profiles available to restore.
    pub profiles: Vec<WorkspaceRowItem>,
    /// Active restore progress message when a profile restore is in flight.
    pub active_run_label: Option<String>,
    /// Connected displays for quick visibility on the Workspaces page.
    #[serde(default)]
    pub displays: Vec<SwitcherDisplayItem>,
    /// Saved Launch Shortcuts marked `show_in_switcher`.
    #[serde(default)]
    pub shortcuts: Vec<SwitcherShortcutItem>,
    /// Configured reusable window-size presets shown on the Workspaces page & menus.
    #[serde(default)]
    pub size_presets: Vec<WindowSizePreset>,
    /// Available Auto-layout presets for 1-click display tiling.
    #[serde(default)]
    pub auto_layouts: Vec<AutoLayoutPreset>,
    /// App-keyed pinned window setups persisted in `WorkspaceSettings`.
    #[serde(default)]
    pub app_pinned_setups: BTreeMap<String, Vec<TilePinnedSetup>>,
}

/// Resolved clipboard section payload inside [`ViewRow::clipboard`].
#[expect(
    clippy::struct_excessive_bools,
    reason = "ClipboardViewData carries independent section options and runtime state flags"
)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardViewData {
    /// List or responsive grid display mode.
    pub mode: ClipboardSectionMode,
    /// How many items the section shows at once (`1..=MAX_CLIPBOARD_ROWS`);
    /// the rest are reached by scrolling.
    pub max_items: u8,
    /// Whether only pinned items are shown.
    pub pinned_only: bool,
    /// Whether item previews/thumbnails are revealed (`false` redacts in overlay).
    pub show_contents: bool,
    /// Whether clipboard history is enabled in settings.
    pub enabled: bool,
    /// Whether clipboard capture is paused.
    pub paused: bool,
    /// Total items in clipboard history.
    pub total_items: u32,
    /// Every item the section can show, from `offset` on: the agent sends
    /// them all and the overlay scrolls by dropping the ones above.
    pub items: Vec<ClipSummary>,
    /// How many items were scrolled past: `items[0]` is item `offset + 1`.
    #[serde(default)]
    pub offset: u32,
    /// How many logical px of `items[0]`'s row are scrolled out of view
    /// above, for a scroll that moves by the pixel. Set by the overlay only.
    #[serde(skip)]
    pub shift: u32,
}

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
    /// Runtime lifecycle status per running app bundle id (Active, Open, Minimized).
    /// Apps absent from this map are [`AppStatus::Closed`].
    #[serde(default)]
    pub app_statuses: BTreeMap<String, AppStatus>,
    /// The name of each installed app a list shows, by id: what an app that is
    /// not running is called.
    #[serde(default)]
    pub names: BTreeMap<String, String>,
    /// Live clipboard items and status for [`RowKind::Clipboard`] sections.
    #[serde(default)]
    pub clipboard: ClipboardRowData,
    /// Live workspace profiles and status for [`RowKind::Workspaces`] sections.
    #[serde(default)]
    pub workspaces: WorkspaceRowData,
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
            frontmost: Some("com.apple.Safari".to_owned()),
            badges: BTreeMap::new(),
            readings: BTreeMap::new(),
            names: BTreeMap::new(),
            app_statuses: BTreeMap::from([
                ("com.apple.Safari".to_owned(), AppStatus::Active),
                ("com.apple.Terminal".to_owned(), AppStatus::Open),
                ("com.apple.Finder".to_owned(), AppStatus::Open),
                ("com.apple.Notes".to_owned(), AppStatus::Minimized),
            ]),
            clipboard: ClipboardRowData::default(),
            workspaces: WorkspaceRowData::default(),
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

impl ViewEntry {
    /// Whether choosing this entry triggers an action. Read-only status
    /// widgets and empty slots return `false`.
    #[must_use]
    pub fn is_selectable(&self) -> bool {
        match self {
            Self::Window(_) | Self::App(_) | Self::Action(_) => true,
            Self::Widget(view) => view.widget.is_selectable(),
            Self::EmptySlot => false,
        }
    }
}

/// One tile of a row in the view, with its rectangle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewTile {
    /// The tile's rectangle, in the overlay's pixels.
    pub rect: Rect,
    /// What the tile shows.
    pub entry: ViewEntry,
    /// Optional custom solid or gradient colour fill for this tile.
    pub tint: Option<TileTint>,
}

/// Whether `row` draws its shown tiles in the middle instead of on its cells.
#[must_use]
pub fn centres_shown(row: &Row) -> bool {
    row.kind.is_automatic() && row.fill && row.align == RowAlign::Centre
}

/// Move the tiles `row` shows to the middle of its `body`, when the row does that.
/// Every line of a purely automatic row is centred by itself; a row with tiles of
/// its own moves as one block, so they keep their places among each other.
pub fn centre_shown(row: &Row, body: Rect, rects: &mut [&mut Rect]) {
    if !centres_shown(row) {
        return;
    }
    let mut lines: BTreeMap<u32, (u32, u32)> = BTreeMap::new();
    let line_of = |rect: &Rect| if row.tiles.is_empty() { rect.y } else { 0 };
    for rect in rects.iter() {
        let span = lines
            .entry(line_of(rect))
            .or_insert((rect.x, rect.x + rect.w));
        *span = (span.0.min(rect.x), span.1.max(rect.x + rect.w));
    }
    for rect in rects.iter_mut() {
        let (left, right) = lines[&line_of(rect)];
        let spare = body.w.saturating_sub(right - left);
        rect.x = rect.x - left + body.x + spare / 2;
    }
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
    /// Clipboard section data when `kind == RowKind::Clipboard`.
    #[serde(default)]
    pub clipboard: Option<ClipboardViewData>,
    /// Workspace profiles section data when `kind == RowKind::Workspaces`.
    #[serde(default)]
    pub workspaces: Option<WorkspaceRowData>,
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
    /// One tab rectangle per page, in the overlay's pixels. Empty with a
    /// single page.
    pub tabs: Vec<Rect>,
    /// The selected page tab, when the pointer is on one. Then `cursor` is `None`.
    pub tab_cursor: Option<u8>,
    /// How a full-screen card is scaled. Read by the overlay only.
    pub full_scale: FullScale,
    /// How the card looks: colours, material, corners, tiles and density.
    pub appearance: Appearance,
    /// Live lifecycle state per running app id (absent = Closed).
    #[serde(default)]
    pub app_statuses: BTreeMap<String, AppStatus>,
    /// Overlay window scale in percent (`60..=150`, default `100`).
    #[serde(default = "default_view_window_scale")]
    pub window_scale: u8,
    /// The page that shows only the clipboard history, when the switcher has
    /// one. The overlay names its tab.
    #[serde(default)]
    pub clipboard_page: Option<u8>,
    /// The dedicated Workspaces page index, when enabled. The overlay names its tab.
    #[serde(default)]
    pub workspaces_page: Option<u8>,
    /// Live connected displays, used by the overlay's right-click app context
    /// menu ("Open / Full Screen on `<Display>`").
    #[serde(default)]
    pub displays: Vec<SwitcherDisplayItem>,
    /// Scroll-to-page threshold and transition settings.
    #[serde(default)]
    pub page_scroll: super::PageScrollSettings,
    /// Reusable window-size presets carried for app-tile right-click menus.
    #[serde(default)]
    pub size_presets: Vec<WindowSizePreset>,
    /// App-keyed pinned window setups shown at the top of app-tile context menus.
    #[serde(default)]
    pub app_pinned_setups: BTreeMap<String, Vec<TilePinnedSetup>>,
    /// Whether the dedicated Clipboard page expands vertically to fill the
    /// display's usable height.
    #[serde(default)]
    pub clipboard_full_height: bool,
}

const fn default_view_window_scale() -> u8 {
    DEFAULT_WINDOW_SCALE
}

/// What the pointer is on: a tile of a row or a page tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// A tile, as `(row id, index into that row's tiles)`.
    Tile(u16, u16),
    /// The tab of the page at this index.
    Tab(u8),
}

impl CanvasView {
    /// Where a click-mode card draws its Close button: at the end of the line of
    /// page tabs, level with them, or in the corner of a card without tabs.
    #[must_use]
    pub fn close_rect(&self) -> Rect {
        let (inset, y, side) = match self.tabs.first() {
            // The tabs start one padding in, so the button ends one padding in.
            Some(tab) => (tab.x, tab.y, tab.h),
            None => (super::CLOSE_INSET, super::CLOSE_INSET, super::CLOSE_SIZE),
        };
        Rect {
            x: self.w.saturating_sub(inset + side),
            y,
            w: side,
            h: side,
        }
    }

    /// Grow the card to `size`, never shrink it, with the same rules as
    /// [`Geometry::expand_to`](super::Geometry::expand_to): the rows move by
    /// half the extra width and height and the page tabs stay at the top.
    pub fn expand_to(&mut self, size: CardSize) {
        let by = size.inset_of(self.w, self.h);
        self.w = self.w.max(size.w);
        self.h = self.h.max(size.h);
        for row in &mut self.rows {
            shift(row.title.as_mut(), by);
            shift(Some(&mut row.body), by);
            for tile in &mut row.tiles {
                shift(Some(&mut tile.rect), by);
            }
        }
        expand_tabs(&mut self.tabs, self.w);
    }

    /// Finish the view of [`SwitcherLayout::clipboard_page`] for a card of
    /// `size`: the History section lists what the Pinned section above it
    /// does not, the Recently used section the unpinned items used last,
    /// newest first, every section keeps its place at the top instead of
    /// floating in the middle, and History runs down to the card's bottom
    /// edge, showing as many items as fit.
    pub fn finish_clipboard_page(&mut self, size: CardSize) {
        use super::{
            CLIPBOARD_PAGE_HISTORY_ROW, CLIPBOARD_PAGE_PINNED_ROW, CLIPBOARD_PAGE_RECENT_ROW,
            MAX_CLIPBOARD_RECENT_ITEMS,
        };
        if let Some(clip) = self
            .rows
            .iter_mut()
            .find(|row| row.id == CLIPBOARD_PAGE_RECENT_ROW)
            .and_then(|row| row.clipboard.as_mut())
        {
            clip.items
                .retain(|item| item.pin_key.is_none() && item.last_used_ms.is_some());
            clip.items
                .sort_by_key(|item| std::cmp::Reverse(item.last_used_ms));
            clip.items.truncate(MAX_CLIPBOARD_RECENT_ITEMS);
        }
        let has_pins_row = self
            .rows
            .iter()
            .any(|row| row.id == CLIPBOARD_PAGE_PINNED_ROW);
        if has_pins_row
            && let Some(clip) = self
                .rows
                .iter_mut()
                .find(|row| row.id == CLIPBOARD_PAGE_HISTORY_ROW)
                .and_then(|row| row.clipboard.as_mut())
            && !clip.pinned_only
        {
            clip.items.retain(|item| item.pin_key.is_none());
        }
        let natural: Vec<(Option<u32>, u32)> = self
            .rows
            .iter()
            .map(|row| (row.title.map(|title| title.y), row.body.y))
            .collect();
        let pad = self.tabs.first().map_or(0, |tab| tab.y);
        let least =
            super::CLIPBOARD_LIST_ROW_H + super::CLIPBOARD_LIST_GAP + super::CLIPBOARD_FOOTER_H;
        let history_y = self
            .rows
            .iter()
            .find(|row| row.id == CLIPBOARD_PAGE_HISTORY_ROW)
            .map_or(0, |row| row.body.y);
        self.expand_to(size);
        // The card's own height, not this page's: History takes what is left,
        // unless the pins leave it less than one row.
        let h = size.h.max(history_y + least + pad);
        self.h = h;
        for (row, (title_y, body_y)) in self.rows.iter_mut().zip(natural) {
            if let (Some(title), Some(y)) = (row.title.as_mut(), title_y) {
                title.y = y;
            }
            row.body.y = body_y;
            if row.id == CLIPBOARD_PAGE_HISTORY_ROW {
                // Exactly to the bottom edge, longer or shorter than laid out.
                row.body.h = h.saturating_sub(body_y + pad).max(least);
            }
        }
    }

    /// Stretch the dedicated Clipboard page vertically to `target_h` logical px
    /// (never shrinking), extending its History section down to the bottom edge.
    pub fn stretch_clipboard_height(&mut self, target_h: u32) {
        if self.clipboard_page != Some(self.page) || target_h <= self.h {
            return;
        }
        let pad = self.tabs.first().map_or(0, |tab| tab.y);
        let least =
            super::CLIPBOARD_LIST_ROW_H + super::CLIPBOARD_LIST_GAP + super::CLIPBOARD_FOOTER_H;
        self.h = target_h;
        if let Some(history) = self
            .rows
            .iter_mut()
            .find(|row| row.id == super::CLIPBOARD_PAGE_HISTORY_ROW)
        {
            history.body.h = target_h.saturating_sub(history.body.y + pad).max(least);
        }
    }

    /// Finish the view of [`SwitcherLayout::workspaces_page`] for a card of
    /// `size`: stretches the Workspaces section down to the card's bottom edge.
    pub fn finish_workspaces_page(&mut self, size: CardSize) {
        use super::WORKSPACES_PAGE_ROW;
        let natural: Vec<(Option<u32>, u32)> = self
            .rows
            .iter()
            .map(|row| (row.title.map(|title| title.y), row.body.y))
            .collect();
        let pad = self.tabs.first().map_or(0, |tab| tab.y);
        let ws_y = self
            .rows
            .iter()
            .find(|row| row.id == WORKSPACES_PAGE_ROW)
            .map_or(0, |row| row.body.y);
        self.expand_to(size);
        let h = size.h.max(ws_y + 180 + pad);
        self.h = h;
        for (row, (title_y, body_y)) in self.rows.iter_mut().zip(natural) {
            if let (Some(title), Some(y)) = (row.title.as_mut(), title_y) {
                title.y = y;
            }
            row.body.y = body_y;
            if row.id == WORKSPACES_PAGE_ROW {
                row.body.h = h.saturating_sub(body_y + pad).max(160);
            }
        }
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
        let tab = self
            .tabs
            .iter()
            .enumerate()
            .filter_map(|(index, rect)| {
                Some((
                    distance_sq(*rect, x, y),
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
        let nearest = |only_selectable: bool| {
            self.rows
                .iter()
                .flat_map(|row| {
                    row.tiles
                        .iter()
                        .enumerate()
                        .filter(move |(_, tile)| !only_selectable || tile.entry.is_selectable())
                        .map(move |(index, tile)| (row.id, index, tile.rect))
                })
                .min_by_key(|(_, _, rect)| distance_sq(*rect, x, y))
                .and_then(|(id, index, _)| Some((id, u16::try_from(index).ok()?)))
        };
        nearest(true).or_else(|| nearest(false))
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
        self.for_overlay(sources)
            .build(sources, ViewScope::Overlay, pages, page)
    }

    /// This layout without the context rows that do not apply and without rows
    /// that have no tiles to show on the overlay for `sources`.
    #[must_use]
    pub fn for_overlay(&self, sources: &SwitcherSources) -> Self {
        let mut layout = self.for_context(sources.frontmost.as_deref());
        layout.rows.retain(|row| {
            row.enabled
                && (matches!(row.kind, RowKind::Clipboard | RowKind::Workspaces)
                    || self
                        .entries_for(row, sources, ViewScope::Overlay)
                        .iter()
                        .any(Option::is_some))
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
        self.build(sources, ViewScope::Designer, pages, page)
    }

    fn build(
        &self,
        sources: &SwitcherSources,
        scope: ViewScope,
        pages: &[String],
        page: u8,
    ) -> CanvasView {
        let geometry = self.geometry_paged(scope.rows(), pages.len());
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
                let tiles = if matches!(row.kind, RowKind::Clipboard | RowKind::Workspaces) {
                    Vec::new()
                } else {
                    let effective = self.effective_tiles(row);
                    let entries = self.entries_for(row, sources, scope);
                    let mut tiles: Vec<ViewTile> = entries
                        .into_iter()
                        .zip(rows.tiles.iter())
                        .zip(effective.iter())
                        .filter_map(|((entry, rect), tile)| {
                            entry.map(|entry| ViewTile {
                                rect: *rect,
                                entry,
                                tint: tile.tint,
                            })
                        })
                        .collect();
                    if scope == ViewScope::Overlay {
                        let mut rects: Vec<&mut Rect> =
                            tiles.iter_mut().map(|tile| &mut tile.rect).collect();
                        centre_shown(row, rows.body, &mut rects);
                    }
                    debug_assert_eq!(effective.len(), rows.tiles.len());
                    tiles
                };
                let clipboard = (row.kind == RowKind::Clipboard)
                    .then(|| build_clipboard_view_data(row, sources, scope));
                let workspaces =
                    (row.kind == RowKind::Workspaces).then(|| sources.workspaces.clone());
                ViewRow {
                    id: row.id,
                    kind: row.kind,
                    name: row.name.clone(),
                    title: rows.title,
                    body: rows.body,
                    tiles,
                    clipboard,
                    workspaces,
                }
            })
            .collect();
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
            tabs: geometry.tabs,
            tab_cursor: None,
            full_scale: self.full_scale,
            appearance: Appearance::default(),
            app_statuses: sources.app_statuses.clone(),
            window_scale: self.window_scale,
            clipboard_page: None,
            workspaces_page: None,
            displays: sources.workspaces.displays.clone(),
            page_scroll: self.page_scroll,
            size_presets: sources.workspaces.size_presets.clone(),
            app_pinned_setups: sources.workspaces.app_pinned_setups.clone(),
            clipboard_full_height: false,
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
            RowKind::List | RowKind::Clipboard | RowKind::Workspaces => Vec::new(),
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

fn build_clipboard_view_data(
    row: &Row,
    sources: &SwitcherSources,
    scope: ViewScope,
) -> ClipboardViewData {
    let max_items = row.clipboard_rows.clamp(1, MAX_CLIPBOARD_ROWS);
    let mut items: Vec<ClipSummary> = sources
        .clipboard
        .items
        .iter()
        .filter(|item| !row.clipboard_pinned_only || item.pin_key.is_some())
        .cloned()
        .collect();
    if scope == ViewScope::Overlay && !row.clipboard_show_contents {
        for item in &mut items {
            "• • •".clone_into(&mut item.preview);
            item.custom_title = None;
            item.thumbnail_path = None;
            item.swatch = None;
        }
    }
    ClipboardViewData {
        mode: row.clipboard_mode,
        max_items,
        pinned_only: row.clipboard_pinned_only,
        show_contents: row.clipboard_show_contents || scope == ViewScope::Designer,
        enabled: sources.clipboard.enabled || scope == ViewScope::Designer,
        paused: sources.clipboard.paused,
        total_items: sources.clipboard.total_items,
        items,
        offset: 0,
        shift: 0,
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
    let mut entry = match known {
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
    };
    if let Some(name) = sources.names.get(id) {
        entry.app.display_name.clone_from(name);
    }
    entry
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
        let Some(rect) = view.tabs.get(usize::from(tab)).copied() else {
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
            .and_then(|row| {
                row.tiles
                    .iter()
                    .filter(|tile| tile.entry.is_selectable())
                    .nth(1)
            })
            .map(centre);
        let first = view
            .rows
            .iter()
            .flat_map(|row| row.tiles.iter())
            .find(|tile| tile.entry.is_selectable())
            .or_else(|| view.rows.iter().flat_map(|row| row.tiles.iter()).next())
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

    /// Move the pointer by `dx`, `dy` mouse counts using the default step size.
    /// The pointer always selects the tile it is nearest to, so gaps and edges
    /// never leave a stale selection. Returns whether the selection changed.
    pub fn motion(&mut self, dx: i16, dy: i16) -> bool {
        self.motion_with_step(dx, dy, StepPx::DEFAULT)
    }

    /// Move the pointer by `dx`, `dy` mouse counts scaled by `step`. The
    /// pointer always selects the tile it is nearest to, so gaps and edges
    /// never leave a stale selection. Returns whether the selection changed.
    pub fn motion_with_step(&mut self, dx: i16, dy: i16, step: StepPx) -> bool {
        let pitch = logical_px(self.view.cell.px() + self.view.cell.gap());
        let counts = COUNTS_PER_TILE * (f32::from(step.get()) / f32::from(StepPx::DEFAULT.get()));
        let gain = pitch / counts.max(1.0);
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
        row.tiles.push(super::super::Tile {
            col: 0,
            line: 0,
            w: 1,
            h: 1,
            content: TileContent::App("com.example.tool".to_owned()),
            locked: false,
            tint: None,
        });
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
