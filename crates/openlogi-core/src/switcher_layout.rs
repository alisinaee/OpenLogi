//! The app switcher's layout: a vertical stack of rows, each a line of tiles on
//! a pixel-cell grid.
//!
//! This module owns the layout's shape, its validation, the overlay's size cap
//! and every tile rectangle. [`SwitcherLayout::geometry`] is the only place a
//! rectangle is computed: the overlay, the designer and the pointer all consume
//! it. Pure data: no I/O, no GPUI, no platform calls. Coordinates are logical
//! pixels, origin at the top left.

use serde::{Deserialize, Serialize};

use crate::binding::ActionRingEntry;
use crate::switcher_rows::{SwitcherRow, SwitcherRowRules};

mod appearance;
mod edit;
mod page_scroll;
mod templates;
mod view;
mod widget;

#[cfg(test)]
mod properties;
#[cfg(test)]
mod tests;

pub use appearance::{
    Accent, AppStatus, Appearance, AppearanceError, Corners, DEFAULT_OPACITY, Density, MAX_OPACITY,
    MIN_OPACITY, Material, Rgb, StatusColors, StatusStyle, Theme, TileStyle, TileTint,
};
pub use page_scroll::{
    DEFAULT_PAGE_SCROLL_THRESHOLD_PX, IDLE_SPRING_BACK_MS, MAX_EDGE_BOUNCE_PX,
    MAX_PAGE_SCROLL_THRESHOLD_PX, MIN_PAGE_SCROLL_THRESHOLD_PX, MOMENTUM_ABSORB_MS, PageAnimation,
    PageScrollSettings, PageScrollState, PageScrollStep, ScrollInput, ScrollPhase, ScrollUnit,
    WHEEL_LINE_PX,
};
pub use templates::Template;
pub use view::{
    COUNTS_PER_TILE, CanvasSelection, CanvasView, ClipboardRowData, ClipboardViewData, Fit, Pick,
    SwitcherDisplayItem, SwitcherShortcutItem, SwitcherSources, ViewEntry, ViewRow, ViewScope,
    ViewTile, WorkspacePreviewDisplay, WorkspacePreviewWindow, WorkspaceRowData, WorkspaceRowItem,
    centre_shown, centres_shown, fit, fit_fill,
};
pub use widget::{
    AiTool, ClockStyle, Freshness, MonthGrid, NetworkTarget, Reading, ReadingRow, ScriptWidget,
    Widget, WidgetView,
};

/// Fewest columns an overlay may have.
pub const MIN_COLUMNS: u8 = 4;
/// Most columns an overlay may have.
pub const MAX_COLUMNS: u8 = 24;
/// Tallest a row may be, in cells.
pub const MAX_ROW_HEIGHT: u8 = 6;
/// Widest or tallest a tile may be, in cells.
pub const MAX_TILE_SPAN: u8 = 6;
/// Most rows a layout holds.
pub const MAX_ROWS: usize = 8;
/// Default number of clipboard items shown in a [`RowKind::Clipboard`] section.
pub const DEFAULT_CLIPBOARD_ROWS: u8 = 6;
/// Maximum number of clipboard items configurable in a [`RowKind::Clipboard`] section.
pub const MAX_CLIPBOARD_ROWS: u8 = 20;
/// Most list rows a layout holds. Automatic rows do not count.
pub const MAX_LISTS: usize = 5;
/// Most tiles a layout holds across all rows.
pub const MAX_TILES: usize = 160;
/// Longest a list row's title may be, in characters.
pub const MAX_NAME_CHARS: usize = 32;
/// Most pages a switcher holds: the layout in `app_switcher_layout` plus at
/// most five more.
pub const MAX_PAGES: usize = 6;
/// Most saved profiles a switcher keeps.
pub const MAX_PROFILES: usize = 12;
/// Longest a profile's name may be, in characters.
pub const MAX_PROFILE_NAME_CHARS: usize = 40;
/// The share of the display's usable area the overlay may use, per axis.
pub const MAX_USABLE_SHARE: f32 = 1.0;

/// The spacing a density gives, in logical px. The one owner of the density
/// numbers; geometry and the card both read them from here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Metrics {
    /// Padding around the overlay's rows.
    pub pad: u32,
    /// Gap between two rows.
    pub row_gap: u32,
    /// Padding inside a tile, in logical px at scale 1.
    pub tile_pad: u32,
}

impl Metrics {
    /// The metrics of `density`.
    #[must_use]
    pub const fn of(density: Density) -> Self {
        match density {
            Density::Compact => Self {
                pad: 10,
                row_gap: 8,
                tile_pad: 3,
            },
            Density::Regular => Self {
                pad: 14,
                row_gap: 10,
                tile_pad: 4,
            },
            Density::Roomy => Self {
                pad: 20,
                row_gap: 14,
                tile_pad: 6,
            },
        }
    }
}
/// Height of a row's title band, in logical px.
pub const TITLE_H: u32 = 18;
/// Gap between a row's title band and its body, in logical px.
const TITLE_GAP: u32 = 4;
/// Height of one page tab inside the overlay card, in logical px.
pub const TAB_H: u32 = 30;
/// Height of the band that holds the page tabs, in logical px: one generous
/// pill tab row plus breathing room above the first row.
pub const TAB_BAND_H: u32 = TAB_H + 12;
/// Gap between two page tabs, in logical px.
const TAB_GAP: u32 = 8;
/// Minimum custom overlay card width, in logical px.
pub const MIN_CUSTOM_WIDTH: u32 = 320;
/// Maximum custom overlay card width, in logical px.
pub const MAX_CUSTOM_WIDTH: u32 = 2400;
/// Minimum custom overlay card height, in logical px.
pub const MIN_CUSTOM_HEIGHT: u32 = 160;
/// Maximum custom overlay card height, in logical px.
pub const MAX_CUSTOM_HEIGHT: u32 = 1600;
/// Lowest overlay window scale, in percent.
pub const MIN_WINDOW_SCALE: u8 = 60;
/// Default overlay window scale, in percent.
pub const DEFAULT_WINDOW_SCALE: u8 = 100;
/// Highest overlay window scale, in percent.
pub const MAX_WINDOW_SCALE: u8 = 150;

/// The Close button of a click-mode card without page tabs: its inset from the
/// top-right corner and its side, in logical px. [`CanvasView::close_rect`] is the
/// one owner of where it goes.
const CLOSE_INSET: u32 = 10;
/// See [`CLOSE_INSET`].
const CLOSE_SIZE: u32 = 26;

/// Width at the right end of the tab band kept free for the Close button, which
/// ends the line of tabs: as tall as a tab, one tab gap after the last one.
pub const TAB_TRAILING: u32 = TAB_GAP + TAB_H;

/// The five grid cell sizes the user picks from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CellSize {
    /// 32 px cells.
    Xs,
    /// 40 px cells.
    S,
    /// 48 px cells.
    #[default]
    M,
    /// 64 px cells.
    L,
    /// 80 px cells.
    Xl,
}

impl CellSize {
    /// Every size, smallest first.
    pub const ALL: [Self; 5] = [Self::Xs, Self::S, Self::M, Self::L, Self::Xl];

    /// Side of one cell in logical px.
    #[must_use]
    pub const fn px(self) -> u32 {
        match self {
            Self::Xs => 32,
            Self::S => 40,
            Self::M => 48,
            Self::L => 64,
            Self::Xl => 80,
        }
    }

    /// Gap between two neighbouring cells in logical px.
    #[must_use]
    pub const fn gap(self) -> u32 {
        match self {
            Self::Xs | Self::S => 4,
            Self::M => 6,
            Self::L | Self::Xl => 8,
        }
    }

    /// Short label for the size picker.
    #[must_use]
    pub const fn short(self) -> &'static str {
        match self {
            Self::Xs => "XS",
            Self::S => "S",
            Self::M => "M",
            Self::L => "L",
            Self::Xl => "XL",
        }
    }
}

/// Whether something is shown. Used for label, title and row visibility.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    /// Shown.
    #[default]
    Shown,
    /// Hidden.
    Hidden,
}

/// Whether an automatic row fills its free cells with 1×1 slots.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fill {
    /// Fill every free cell with a 1×1 slot.
    #[default]
    Rest,
    /// Only the slots the user placed.
    Off,
}

/// How the overlay sits on the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Presentation {
    /// A card at the layout's own size in the middle of the screen.
    #[default]
    Card,
    /// The card scaled up to the usable-screen cap, over a dimmed screen.
    FullScreen,
}

/// Whether an app is in a ban list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Membership {
    /// The app is in the list.
    Listed,
    /// The app is not in the list.
    Unlisted,
}

/// What a row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RowKind {
    /// The open windows, filled by the agent.
    Windows,
    /// Recently used apps, filled by the agent.
    Recent,
    /// Most used apps, filled by the agent.
    MostUsed,
    /// A user-made list of tiles.
    List,
    /// Full-width responsive clipboard history section (List or Grid).
    Clipboard,
    /// Native workspace profiles section for one-click restore or capture.
    Workspaces,
}

impl RowKind {
    /// Whether the agent fills tile slots in rows of this kind.
    #[must_use]
    pub const fn is_automatic(self) -> bool {
        matches!(self, Self::Windows | Self::Recent | Self::MostUsed)
    }

    /// Whether at most one row of this kind may appear on a page.
    #[must_use]
    pub const fn is_unique(self) -> bool {
        !matches!(self, Self::List)
    }
}

/// How a [`RowKind::Clipboard`] section arranges its items.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipboardSectionMode {
    /// Full-width rows stacked vertically.
    #[default]
    List,
    /// Responsive multi-column cards.
    Grid,
}

impl ClipboardSectionMode {
    /// Whether this is the default, so the setting is left out of `config.toml`.
    #[must_use]
    pub const fn is_default(&self) -> bool {
        matches!(self, Self::List)
    }
}

/// What a tile holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TileContent {
    /// A slot an automatic row fills with its next entry.
    Slot,
    /// An app, by identifier (bundle id on macOS).
    App(String),
    /// A shortcut, script or other action the Actions Ring accepts.
    Action(ActionRingEntry),
    /// A live tile. Only list rows hold one.
    Widget(Widget),
}

impl TileContent {
    /// The size in cells a new tile of this content is placed at: 1×1, except
    /// a widget, which takes [`Widget::default_span`] (also 1×1).
    #[must_use]
    pub const fn default_span(&self) -> (u8, u8) {
        match self {
            Self::Widget(widget) => widget.default_span(),
            Self::Slot | Self::App(_) | Self::Action(_) => (1, 1),
        }
    }
}

/// A tile: its position and size in cells inside its row, and what it holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tile {
    /// Column of the left edge, 0-based.
    pub col: u8,
    /// Cell line of the top edge inside the row, 0-based.
    pub line: u8,
    /// Width in cells, `1..=MAX_TILE_SPAN`.
    pub w: u8,
    /// Height in cells, `1..=MAX_TILE_SPAN`, and no taller than its row.
    pub h: u8,
    /// What the tile holds.
    pub content: TileContent,
    /// A locked tile never moves, resizes or goes away until it is unlocked.
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
    /// Optional custom solid or gradient colour fill for this tile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tint: Option<TileTint>,
}

/// Serde default for a flag that is on unless the config turns it off.
const fn yes() -> bool {
    true
}

/// Serde helper: omit a `true` flag from the stored config.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
const fn is_true(value: &bool) -> bool {
    *value
}

/// Serde helper: omit a `false` flag from the stored config.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
const fn is_false(value: &bool) -> bool {
    !*value
}

/// One row of the overlay.
#[expect(
    clippy::struct_excessive_bools,
    reason = "Row holds independent boolean configuration flags for visibility, filling, locking, and clipboard section options"
)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    /// Stable id, unique in the layout.
    pub id: u16,
    /// What the row is.
    pub kind: RowKind,
    /// Title of a list row. Empty for automatic rows, which use their localized name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Whether the row is shown.
    pub enabled: bool,
    /// Height in cells, `1..=MAX_ROW_HEIGHT`.
    pub height: u8,
    /// Automatic rows only: fill the cells no tile covers with 1×1 slots.
    #[serde(default = "default_fill")]
    pub fill: bool,
    /// Automatic rows only: apps this row never shows.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub block: Vec<String>,
    /// The tiles placed in this row.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tiles: Vec<Tile>,
    /// List rows only: app ids this row is tied to. Empty means always shown;
    /// otherwise the row shows only while one of these apps is in front.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub when: Vec<String>,
    /// A locked row holds every tile in it fixed, as if each were locked.
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
    /// `Windows` rows only: one tile per app, or one per window.
    #[serde(default, skip_serializing_if = "WindowsMode::is_default")]
    pub windows: WindowsMode,
    /// Automatic rows without fill only: where the placed tiles sit across the row.
    #[serde(default, skip_serializing_if = "RowAlign::is_default")]
    pub align: RowAlign,
    /// `Clipboard` rows only: how many items to show (`1..=MAX_CLIPBOARD_ROWS`).
    #[serde(
        default = "default_clipboard_rows",
        skip_serializing_if = "is_default_clipboard_rows"
    )]
    pub clipboard_rows: u8,
    /// `Clipboard` rows only: list or responsive grid layout.
    #[serde(default, skip_serializing_if = "ClipboardSectionMode::is_default")]
    pub clipboard_mode: ClipboardSectionMode,
    /// `Clipboard` rows only: show only pinned items.
    #[serde(default, skip_serializing_if = "is_false")]
    pub clipboard_pinned_only: bool,
    /// `Clipboard` rows only: reveal clipboard text/image previews in the
    /// switcher. On unless turned off: a history the user cannot read is no
    /// help, and the stored file only records the opt-out.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub clipboard_show_contents: bool,
}

const fn default_clipboard_rows() -> u8 {
    DEFAULT_CLIPBOARD_ROWS
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
const fn is_default_clipboard_rows(value: &u8) -> bool {
    *value == DEFAULT_CLIPBOARD_ROWS
}

/// Where an automatic row's placed tiles sit across the row when it has room.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RowAlign {
    /// Centred in the row.
    #[default]
    Centre,
    /// From the left edge, as stored.
    Start,
}

impl RowAlign {
    /// Whether this is the default, so the setting is left out of the file.
    #[must_use]
    pub const fn is_default(&self) -> bool {
        matches!(self, Self::Centre)
    }
}

/// How the `Windows` row lists the open windows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowsMode {
    /// One tile per app, at the app's front-most window, as Cmd-Tab lists them.
    #[default]
    PerApp,
    /// One tile per window.
    PerWindow,
}

impl WindowsMode {
    /// Whether this is the default, so the setting is left out of the file.
    #[must_use]
    pub const fn is_default(&self) -> bool {
        matches!(self, Self::PerApp)
    }
}

const fn default_fill() -> bool {
    true
}

impl Row {
    /// The shortest this row may be: the lowest bottom edge of its own tiles, at least one cell.
    #[must_use]
    pub fn min_height(&self) -> u8 {
        self.tiles
            .iter()
            .map(|tile| tile.line + tile.h)
            .max()
            .unwrap_or(1)
            .max(1)
    }

    /// A new automatic row of `kind`, one cell high, filling its free cells.
    fn automatic(id: u16, kind: RowKind) -> Self {
        Self {
            id,
            kind,
            name: String::new(),
            enabled: true,
            height: 1,
            fill: true,
            block: Vec::new(),
            tiles: Vec::new(),
            when: Vec::new(),
            locked: false,
            windows: WindowsMode::PerApp,
            align: RowAlign::Centre,
            clipboard_rows: DEFAULT_CLIPBOARD_ROWS,
            clipboard_mode: ClipboardSectionMode::List,
            clipboard_pinned_only: false,
            clipboard_show_contents: true,
        }
    }

    /// A new, empty list row titled `name`, one cell high.
    fn list(id: u16, name: String) -> Self {
        Self {
            id,
            kind: RowKind::List,
            name,
            enabled: true,
            height: 1,
            fill: false,
            block: Vec::new(),
            tiles: Vec::new(),
            when: Vec::new(),
            locked: false,
            windows: WindowsMode::PerApp,
            align: RowAlign::Centre,
            clipboard_rows: DEFAULT_CLIPBOARD_ROWS,
            clipboard_mode: ClipboardSectionMode::List,
            clipboard_pinned_only: false,
            clipboard_show_contents: true,
        }
    }
}

const fn default_window_scale() -> u8 {
    DEFAULT_WINDOW_SCALE
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
const fn is_default_window_scale(value: &u8) -> bool {
    *value == DEFAULT_WINDOW_SCALE
}

/// The whole switcher layout, as stored in the config.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SwitcherLayout {
    /// The cell size.
    pub cell: CellSize,
    /// Overlay width in cells, `MIN_COLUMNS..=MAX_COLUMNS`.
    pub columns: u8,
    /// Whether each tile's name is drawn under its icon.
    pub labels: Visibility,
    /// Whether each row's title is drawn above it.
    pub titles: Visibility,
    /// Apps the switcher never shows, in any row.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub never_show: Vec<String>,
    /// The rows, top to bottom.
    pub rows: Vec<Row>,
    /// How the overlay sits on the screen.
    pub presentation: Presentation,
    /// Where the pointer starts when the switcher opens.
    #[serde(default, skip_serializing_if = "StartOn::is_default")]
    pub start: StartOn,
    /// The spacing the geometry uses. Set from the appearance when a view is
    /// built; never stored, so the config keeps its own copy in the appearance.
    #[serde(skip)]
    pub density: Density,
    /// How a full-screen card is scaled.
    #[serde(default, skip_serializing_if = "FullScale::is_default")]
    pub full_scale: FullScale,
    /// Optional minimum overlay card width in logical px (`MIN_CUSTOM_WIDTH..=MAX_CUSTOM_WIDTH`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_width: Option<u32>,
    /// Optional minimum overlay card height in logical px (`MIN_CUSTOM_HEIGHT..=MAX_CUSTOM_HEIGHT`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_height: Option<u32>,
    /// Overlay window zoom scale in percent (`MIN_WINDOW_SCALE..=MAX_WINDOW_SCALE`).
    #[serde(
        default = "default_window_scale",
        skip_serializing_if = "is_default_window_scale"
    )]
    pub window_scale: u8,
    /// Scroll-to-page threshold, direction, and Spaces-like transition settings.
    #[serde(default)]
    pub page_scroll: PageScrollSettings,
}

/// How a full-screen card is scaled on the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FullScale {
    /// Scaled up to fill as much of the screen as it can.
    Fill,
    /// Never larger than its own size; only the backdrop covers the screen.
    #[default]
    Natural,
}

impl FullScale {
    /// Whether this is the default, so the setting is left out of the file.
    #[must_use]
    pub const fn is_default(&self) -> bool {
        matches!(self, Self::Natural)
    }
}

/// Where the pointer starts when a switcher opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartOn {
    /// On the first tile of the first row.
    First,
    /// On the second tile of the `Windows` row, so a quick hold and release
    /// switches to the previous app as Cmd-Tab does.
    #[default]
    Previous,
}

impl StartOn {
    /// Whether this is the default, so the setting is left out of the file.
    #[must_use]
    pub const fn is_default(&self) -> bool {
        matches!(self, Self::Previous)
    }
}

impl Default for SwitcherLayout {
    fn default() -> Self {
        Self::default_layout()
    }
}

/// A rule the layout breaks. A rejected edit reports one of these and leaves
/// the layout unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LayoutError {
    /// More rows than [`MAX_ROWS`].
    #[error("too many rows")]
    TooManyRows,
    /// More list rows than [`MAX_LISTS`].
    #[error("too many lists")]
    TooManyLists,
    /// More tiles than [`MAX_TILES`].
    #[error("too many tiles")]
    TooManyTiles,
    /// Two rows share an id.
    #[error("duplicate row id")]
    DuplicateRowId,
    /// Two automatic rows of the same kind.
    #[error("automatic row already present")]
    DuplicateAutomaticKind,
    /// The column count is outside `MIN_COLUMNS..=MAX_COLUMNS`, or a tile no longer fits.
    #[error("column count out of range")]
    Columns,
    /// A row's height is outside `1..=MAX_ROW_HEIGHT`.
    #[error("row height out of range")]
    RowHeight,
    /// A tile's width or height is outside `1..=MAX_TILE_SPAN`.
    #[error("tile size out of range")]
    TileSpan,
    /// A tile reaches past its row's columns or height.
    #[error("tile is outside its row")]
    TileOutsideRow,
    /// Two tiles of one row share a cell.
    #[error("tiles overlap")]
    TileOverlap,
    /// A slot was placed in a list row.
    #[error("slots only fit automatic rows")]
    SlotInList,
    /// An app or action was placed in an automatic row.
    #[error("automatic rows take slots only")]
    ItemInAutomaticRow,
    /// The row id names no row.
    #[error("no such row")]
    UnknownRow,
    /// The tile index names no tile.
    #[error("no such tile")]
    UnknownTile,
    /// The row is a list, and the edit only applies to automatic rows.
    #[error("the row is not automatic")]
    NotAutomatic,
    /// The row is automatic, and the edit only applies to lists.
    #[error("the row is not a list")]
    NotList,
    /// A list title is empty or longer than [`MAX_NAME_CHARS`].
    #[error("list title must have 1 to 32 characters")]
    NameLength,
    /// The edit would move, resize, remove or cover a locked tile.
    #[error("a locked tile is in the way")]
    Locked,
    /// The line index is outside the row.
    #[error("no such line")]
    UnknownLine,
    /// A tile covers the line, so it cannot be removed.
    #[error("the line still holds a tile")]
    LineNotEmpty,
    /// No free cell is left in the row.
    #[error("no free cell in this row")]
    NoFreeCell,
    /// Pushed tiles have no room left, even with the row at its tallest.
    #[error("no room for the tiles in this row")]
    NoRoom,
    /// A script widget has no command, or runs outside `2..=3600` seconds.
    #[error("script widget needs a command and 2 to 3600 seconds between runs")]
    Script,
    /// More extra pages than [`MAX_PAGES`] allows.
    #[error("too many pages")]
    TooManyPages,
    /// The page index names no page, or the edit does not apply to the first page.
    #[error("no such page")]
    UnknownPage,
    /// More profiles than [`MAX_PROFILES`] allows.
    #[error("too many profiles")]
    TooManyProfiles,
    /// A profile name is empty or longer than [`MAX_PROFILE_NAME_CHARS`].
    #[error("profile name must have 1 to 40 characters")]
    ProfileNameLength,
    /// Two profiles share a name, ignoring case.
    #[error("a profile with that name already exists")]
    DuplicateProfileName,
}

/// A page of the switcher after the first: a name for its tab and its layout.
/// The first page is `app_switcher_layout` and has no name of its own.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitcherPage {
    /// The tab's text, `1..=MAX_NAME_CHARS` characters.
    pub name: String,
    /// What the page shows.
    pub layout: SwitcherLayout,
}

/// Check the extra pages: at most `MAX_PAGES - 1`, each named and valid.
///
/// # Errors
///
/// Returns the first rule a page breaks.
pub fn validate_pages(pages: &[SwitcherPage]) -> Result<(), LayoutError> {
    if pages.len() >= MAX_PAGES {
        return Err(LayoutError::TooManyPages);
    }
    for page in pages {
        let chars = page.name.chars().count();
        if chars == 0 || chars > MAX_NAME_CHARS {
            return Err(LayoutError::NameLength);
        }
        page.layout.validate()?;
    }
    Ok(())
}

/// A saved switcher setup: a named copy of the first page's layout and the
/// pages after it. Loading one replaces the live layout and pages; the profile
/// itself stays as saved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwitcherProfile {
    /// The profile's name, `1..=MAX_PROFILE_NAME_CHARS` characters, unique
    /// among profiles ignoring case.
    pub name: String,
    /// The first page's layout.
    pub layout: SwitcherLayout,
    /// The pages after the first.
    #[serde(default)]
    pub pages: Vec<SwitcherPage>,
}

/// Whether `name` is an acceptable profile name on its own: 1 to
/// [`MAX_PROFILE_NAME_CHARS`] characters.
///
/// # Errors
///
/// Returns [`LayoutError::ProfileNameLength`] otherwise.
pub fn validate_profile_name(name: &str) -> Result<(), LayoutError> {
    let chars = name.chars().count();
    if chars == 0 || chars > MAX_PROFILE_NAME_CHARS {
        return Err(LayoutError::ProfileNameLength);
    }
    Ok(())
}

/// Check the saved profiles: at most [`MAX_PROFILES`], names valid and unique
/// ignoring case, layouts and pages valid.
///
/// # Errors
///
/// Returns the first rule a profile breaks.
pub fn validate_profiles(profiles: &[SwitcherProfile]) -> Result<(), LayoutError> {
    if profiles.len() > MAX_PROFILES {
        return Err(LayoutError::TooManyProfiles);
    }
    for (index, profile) in profiles.iter().enumerate() {
        validate_profile_name(&profile.name)?;
        let lower = profile.name.to_lowercase();
        if profiles[..index]
            .iter()
            .any(|other| other.name.to_lowercase() == lower)
        {
            return Err(LayoutError::DuplicateProfileName);
        }
        profile.layout.validate()?;
        validate_pages(&profile.pages)?;
    }
    Ok(())
}

/// Logical-pixel rectangle, top-left origin.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    /// Left edge.
    pub x: u32,
    /// Top edge.
    pub y: u32,
    /// Width.
    pub w: u32,
    /// Height.
    pub h: u32,
}

impl Rect {
    /// Whether the point `(x, y)` lies inside `self`.
    #[must_use]
    pub const fn contains(&self, x: u32, y: u32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// Which rows a geometry lays out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowFilter {
    /// Only rows the user shows.
    Enabled,
    /// Every row, hidden ones included.
    All,
}

impl RowFilter {
    /// Whether a row with visibility `enabled` belongs in this filter.
    #[must_use]
    const fn admits(self, enabled: bool) -> bool {
        match self {
            Self::Enabled => enabled,
            Self::All => true,
        }
    }
}

/// The rectangles of one row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowGeometry {
    /// The row's id.
    pub id: u16,
    /// The title band, when titles are shown.
    pub title: Option<Rect>,
    /// The row's cell area.
    pub body: Rect,
    /// One rectangle per effective tile, in the order of [`SwitcherLayout::effective_tiles`].
    pub tiles: Vec<Rect>,
}

/// The overlay's size and every row's rectangles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Geometry {
    /// Overlay width in logical px.
    pub w: u32,
    /// Overlay height in logical px.
    pub h: u32,
    /// The laid-out rows, top to bottom.
    pub rows: Vec<RowGeometry>,
    /// One tab rectangle per page, left to right. Empty with a single page.
    pub tabs: Vec<Rect>,
}

/// The size of a card in logical px.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CardSize {
    /// Width in logical px.
    pub w: u32,
    /// Height in logical px.
    pub h: u32,
}

impl CardSize {
    /// How far content `w` by `h` moves right and down to sit centred in a card
    /// grown to this size. Zero on an axis that does not grow.
    const fn inset_of(self, w: u32, h: u32) -> (u32, u32) {
        (self.w.saturating_sub(w) / 2, self.h.saturating_sub(h) / 2)
    }

    /// The per-axis maximum of the two sizes.
    #[must_use]
    pub fn max(self, other: Self) -> Self {
        Self {
            w: self.w.max(other.w),
            h: self.h.max(other.h),
        }
    }
}

/// The one size every page of a switcher is drawn at: the per-axis maximum of
/// each layout's [`SwitcherLayout::geometry_paged`] over `pages` pages and `filter`.
#[must_use]
pub fn shared_size<'a>(
    layouts: impl IntoIterator<Item = &'a SwitcherLayout>,
    filter: RowFilter,
    pages: usize,
) -> CardSize {
    layouts
        .into_iter()
        .fold(CardSize::default(), |size, layout| {
            let geometry = layout.geometry_paged(filter, pages);
            size.max(CardSize {
                w: geometry.w,
                h: geometry.h,
            })
        })
}

impl Geometry {
    /// Grow the card to `size`, never shrink it. Width and height take the
    /// larger of the two; every row moves by half the extra width and height, so
    /// the content stays centred. The page tabs stay at the top.
    pub fn expand_to(&mut self, size: CardSize) {
        let by = size.inset_of(self.w, self.h);
        self.w = self.w.max(size.w);
        self.h = self.h.max(size.h);
        for row in &mut self.rows {
            shift(row.title.as_mut(), by);
            shift(Some(&mut row.body), by);
            for tile in &mut row.tiles {
                shift(Some(tile), by);
            }
        }
        expand_tabs(&mut self.tabs, self.w);
    }
}

/// Move `rect`, when there is one, right and down by `(dx, dy)` logical px.
fn shift(rect: Option<&mut Rect>, (dx, dy): (u32, u32)) {
    if let Some(rect) = rect {
        rect.x += dx;
        rect.y += dy;
    }
}

/// Re-lay the page tabs over a card `w` wide, keeping their left padding.
fn expand_tabs(tabs: &mut Vec<Rect>, w: u32) {
    if let Some(pad) = tabs.first().map(|tab| tab.x) {
        *tabs = tab_rects(w.saturating_sub(2 * pad), tabs.len(), pad);
    }
}

/// A logical-pixel length as a float, for scaling. Layout lengths are far
/// below 2^24 px, so the conversion is exact.
#[must_use]
#[expect(
    clippy::cast_precision_loss,
    reason = "layout lengths stay far below 2^24 px"
)]
pub fn logical_px(value: u32) -> f32 {
    value as f32
}

/// Height of one clipboard list row in logical px.
pub const CLIPBOARD_LIST_ROW_H: u32 = 44;
/// Vertical gap between clipboard list rows in logical px.
pub const CLIPBOARD_LIST_GAP: u32 = 6;
/// Maximum visible list rows before the section scrolls internally.
pub const MAX_CLIPBOARD_VISIBLE_LIST_ROWS: u32 = 10;
/// Height of one clipboard grid card in logical px.
pub const CLIPBOARD_GRID_CARD_H: u32 = 96;
/// Gap between clipboard grid cards in logical px.
pub const CLIPBOARD_GRID_GAP: u32 = 8;
/// Maximum visible grid lines before the section scrolls internally.
pub const MAX_CLIPBOARD_VISIBLE_GRID_LINES: u32 = 4;
/// The row id of the pinned items on [`SwitcherLayout::clipboard_page`].
pub const CLIPBOARD_PAGE_PINNED_ROW: u16 = 1;
/// The row id of the rest of the history on [`SwitcherLayout::clipboard_page`].
pub const CLIPBOARD_PAGE_HISTORY_ROW: u16 = 2;
/// The row id of the workspaces section on [`SwitcherLayout::workspaces_page`].
pub const WORKSPACES_PAGE_ROW: u16 = 3;
/// The row id of the recently used items on [`SwitcherLayout::clipboard_page`].
pub const CLIPBOARD_PAGE_RECENT_ROW: u16 = 4;
/// The most items the Recently used section of the clipboard page shows.
pub const MAX_CLIPBOARD_RECENT_ITEMS: usize = 4;
/// Height of a clipboard section's footer: the item range and Show more.
pub const CLIPBOARD_FOOTER_H: u32 = 24;

/// Number of responsive grid columns for a clipboard section of pixel width `body_w`.
#[must_use]
pub fn clipboard_grid_columns(body_w: u32) -> u32 {
    const MIN_CARD_W: u32 = 152;
    ((body_w + CLIPBOARD_GRID_GAP) / (MIN_CARD_W + CLIPBOARD_GRID_GAP)).clamp(2, 4)
}

fn clipboard_section_height(row: &Row, body_w: u32) -> u32 {
    clipboard_items_height(row, body_w) + CLIPBOARD_LIST_GAP + CLIPBOARD_FOOTER_H
}

/// The height of the items of a clipboard section, its footer not included.
fn clipboard_items_height(row: &Row, body_w: u32) -> u32 {
    let count = u32::from(row.clipboard_rows.clamp(1, MAX_CLIPBOARD_ROWS));
    match row.clipboard_mode {
        ClipboardSectionMode::List => {
            let visible = count.min(MAX_CLIPBOARD_VISIBLE_LIST_ROWS);
            visible * CLIPBOARD_LIST_ROW_H + visible.saturating_sub(1) * CLIPBOARD_LIST_GAP
        }
        ClipboardSectionMode::Grid => {
            let cols = clipboard_grid_columns(body_w);
            let lines = count.div_ceil(cols).min(MAX_CLIPBOARD_VISIBLE_GRID_LINES);
            lines * CLIPBOARD_GRID_CARD_H + lines.saturating_sub(1) * CLIPBOARD_GRID_GAP
        }
    }
}

/// The pixel span of `count` cells with `gap` between them.
const fn span(count: u32, cell: u32, gap: u32) -> u32 {
    count * cell + count.saturating_sub(1) * gap
}

impl SwitcherLayout {
    /// The page that shows only the clipboard history, built on `first`, the
    /// first page: its cell, columns and shared settings. A Pinned section
    /// tall enough for all `pinned` items comes first (none without pins),
    /// then a Recently used section for the `recent` unpinned items OpenLogi
    /// pasted or copied last (none when nothing was used, at most
    /// [`MAX_CLIPBOARD_RECENT_ITEMS`]), then a History section for the rest,
    /// which the overlay stretches to the card's bottom. Not stored: the
    /// agent adds it to the user's pages.
    #[must_use]
    pub fn clipboard_page(first: &Self, pinned: usize, recent: usize) -> Self {
        let section = |id, name: &str, rows: u8, pinned_only| Row {
            name: name.to_owned(),
            clipboard_rows: rows,
            clipboard_mode: ClipboardSectionMode::Grid,
            clipboard_pinned_only: pinned_only,
            ..Row::automatic(id, RowKind::Clipboard)
        };
        let mut page = first.clone();
        page.rows = Vec::new();
        if pinned > 0 {
            let rows = u8::try_from(pinned)
                .unwrap_or(u8::MAX)
                .clamp(1, MAX_CLIPBOARD_ROWS);
            page.rows
                .push(section(CLIPBOARD_PAGE_PINNED_ROW, "Pinned", rows, true));
        }
        if recent > 0 {
            let rows = u8::try_from(recent.min(MAX_CLIPBOARD_RECENT_ITEMS))
                .unwrap_or(u8::MAX)
                .clamp(1, MAX_CLIPBOARD_ROWS);
            page.rows.push(section(
                CLIPBOARD_PAGE_RECENT_ROW,
                "Recently used",
                rows,
                false,
            ));
        }
        page.rows.push(section(
            CLIPBOARD_PAGE_HISTORY_ROW,
            "History",
            MAX_CLIPBOARD_ROWS,
            false,
        ));
        page
    }

    /// The dedicated page that shows saved Workspace profiles, capture actions,
    /// and live displays inside the App Switcher overlay. Not stored: the agent
    /// appends it when `workspaces.switcher_page` is enabled.
    #[must_use]
    pub fn workspaces_page(first: &Self) -> Self {
        let mut page = first.clone();
        page.rows = vec![Row {
            name: "Workspaces".to_owned(),
            ..Row::automatic(WORKSPACES_PAGE_ROW, RowKind::Workspaces)
        }];
        page
    }

    /// Take the settings every page of one switcher shares from `first`, the
    /// first page: how the overlay sits on the screen, how it is scaled, where
    /// the pointer starts, and any custom window dimensions.
    pub fn adopt_shared(&mut self, first: &Self) {
        self.presentation = first.presentation;
        self.full_scale = first.full_scale;
        self.start = first.start;
        self.custom_width = first.custom_width;
        self.custom_height = first.custom_height;
        self.window_scale = first.window_scale;
        self.page_scroll = first.page_scroll;
    }

    /// The layout's rectangles, rows stacked top-down.
    ///
    /// Each row is as wide as the overlay's cells, and each row's height is a
    /// whole number of cells. A tile's rectangle is its cell span, gaps included.
    #[must_use]
    pub fn geometry(&self, filter: RowFilter) -> Geometry {
        self.geometry_paged(filter, 1)
    }

    /// Like [`geometry`](Self::geometry) for a switcher of `pages` pages. With
    /// more than one, a band of [`TAB_BAND_H`] at the top holds one tab per page
    /// and every row sits below it.
    #[must_use]
    pub fn geometry_paged(&self, filter: RowFilter, pages: usize) -> Geometry {
        let cell = self.cell.px();
        let gap = self.cell.gap();
        let body_w = span(u32::from(self.columns), cell, gap);
        let metrics = Metrics::of(self.density);
        let mut y = metrics.pad;
        let tabs = tab_rects(body_w, pages, metrics.pad);
        if !tabs.is_empty() {
            y += TAB_BAND_H;
        }
        let mut rows = Vec::new();
        for row in self.rows.iter().filter(|row| filter.admits(row.enabled)) {
            // A clipboard section always has its band: its view controls live there.
            let titled = self.titles == Visibility::Shown || row.kind == RowKind::Clipboard;
            let title = titled.then_some(Rect {
                x: metrics.pad,
                y,
                w: body_w,
                h: TITLE_H,
            });
            if title.is_some() {
                y += TITLE_H + TITLE_GAP;
            }
            let body_h = if row.kind == RowKind::Clipboard {
                clipboard_section_height(row, body_w)
            } else {
                span(u32::from(row.height), cell, gap)
            };
            let body = Rect {
                x: metrics.pad,
                y,
                w: body_w,
                h: body_h,
            };
            let tiles = if row.kind == RowKind::Clipboard {
                Vec::new()
            } else {
                let centring = centring_shift(row, self.columns);
                self.effective_tiles(row)
                    .into_iter()
                    .map(|mut placed| {
                        placed.col = shift_col(placed.col, centring);
                        tile_rect(body, cell, gap, &placed)
                    })
                    .collect()
            };
            rows.push(RowGeometry {
                id: row.id,
                title,
                body,
                tiles,
            });
            y += body_h + metrics.row_gap;
        }
        let h = if rows.is_empty() {
            metrics.pad * 2 + if tabs.is_empty() { 0 } else { TAB_H }
        } else {
            y.saturating_sub(metrics.row_gap) + metrics.pad
        };
        let mut geometry = Geometry {
            w: body_w + metrics.pad * 2,
            h,
            rows,
            tabs,
        };
        if self.custom_width.is_some() || self.custom_height.is_some() {
            geometry.expand_to(CardSize {
                w: self.custom_width.unwrap_or(0),
                h: self.custom_height.unwrap_or(0),
            });
        }
        geometry
    }

    /// The tiles a row really shows: its own tiles, then, for an automatic row
    /// with fill on, a 1×1 slot in every cell no tile covers, row by row.
    #[must_use]
    pub fn effective_tiles(&self, row: &Row) -> Vec<Tile> {
        let mut tiles = row.tiles.clone();
        if row.kind.is_automatic() && row.fill {
            let columns = usize::from(self.columns);
            let mut covered = vec![false; columns * usize::from(row.height)];
            for tile in &row.tiles {
                for (col, line) in cells_of(tile) {
                    covered[usize::from(line) * columns + usize::from(col)] = true;
                }
            }
            for line in 0..row.height {
                for col in 0..self.columns {
                    if !covered[usize::from(line) * columns + usize::from(col)] {
                        tiles.push(Tile {
                            col,
                            line,
                            w: 1,
                            h: 1,
                            content: TileContent::Slot,
                            locked: false,
                            tint: None,
                        });
                    }
                }
            }
        }
        tiles
    }

    /// The cell `(col, line)` under the point `(x, y)` in row `row_id`, or
    /// `None` when the point is in a gap, outside the row, or in another row.
    #[must_use]
    pub fn cell_at(&self, geometry: &Geometry, row_id: u16, x: u32, y: u32) -> Option<(u8, u8)> {
        let body = geometry.rows.iter().find(|row| row.id == row_id)?.body;
        if !body.contains(x, y) {
            return None;
        }
        let step = self.cell.px() + self.cell.gap();
        let (dx, dy) = (x - body.x, y - body.y);
        if dx % step >= self.cell.px() || dy % step >= self.cell.px() {
            return None;
        }
        let col = u8::try_from(dx / step).ok()?;
        let line = u8::try_from(dy / step).ok()?;
        (col < self.columns).then_some((col, line))
    }

    /// Check every rule the editor and the overlay rely on.
    ///
    /// # Errors
    ///
    /// Returns the first rule the layout breaks.
    pub fn validate(&self) -> Result<(), LayoutError> {
        if !(MIN_COLUMNS..=MAX_COLUMNS).contains(&self.columns) {
            return Err(LayoutError::Columns);
        }
        if self.rows.len() > MAX_ROWS {
            return Err(LayoutError::TooManyRows);
        }
        if self
            .rows
            .iter()
            .filter(|row| row.kind == RowKind::List)
            .count()
            > MAX_LISTS
        {
            return Err(LayoutError::TooManyLists);
        }
        let mut tiles = 0;
        for (index, row) in self.rows.iter().enumerate() {
            let earlier = &self.rows[..index];
            if earlier.iter().any(|other| other.id == row.id) {
                return Err(LayoutError::DuplicateRowId);
            }
            if row.kind.is_unique() && earlier.iter().any(|other| other.kind == row.kind) {
                return Err(LayoutError::DuplicateAutomaticKind);
            }
            if row.kind == RowKind::List {
                let chars = row.name.chars().count();
                if chars == 0 || chars > MAX_NAME_CHARS {
                    return Err(LayoutError::NameLength);
                }
            }
            if row.kind != RowKind::List && !row.when.is_empty() {
                return Err(LayoutError::NotList);
            }
            if !(1..=MAX_ROW_HEIGHT).contains(&row.height) {
                return Err(LayoutError::RowHeight);
            }
            for (tile_index, tile) in row.tiles.iter().enumerate() {
                if !(1..=MAX_TILE_SPAN).contains(&tile.w) || !(1..=MAX_TILE_SPAN).contains(&tile.h)
                {
                    return Err(LayoutError::TileSpan);
                }
                let right = u32::from(tile.col) + u32::from(tile.w);
                let bottom = u32::from(tile.line) + u32::from(tile.h);
                if right > u32::from(self.columns) || bottom > u32::from(row.height) {
                    return Err(LayoutError::TileOutsideRow);
                }
                if row.tiles[..tile_index]
                    .iter()
                    .any(|other| tiles_overlap(other, tile))
                {
                    return Err(LayoutError::TileOverlap);
                }
                match (row.kind.is_automatic(), &tile.content) {
                    (true, TileContent::Slot)
                    | (false, TileContent::App(_) | TileContent::Action(_)) => {}
                    (false, TileContent::Widget(widget)) => validate_widget(widget)?,
                    (true, _) => return Err(LayoutError::ItemInAutomaticRow),
                    (false, TileContent::Slot) => return Err(LayoutError::SlotInList),
                }
            }
            tiles += row.tiles.len();
        }
        if tiles > MAX_TILES {
            return Err(LayoutError::TooManyTiles);
        }
        Ok(())
    }

    /// The layout the user gets with nothing customised: the open windows,
    /// a "Pinned" list, then recent and most used apps.
    #[must_use]
    pub fn default_layout() -> Self {
        Self {
            cell: CellSize::default(),
            columns: 10,
            labels: Visibility::Shown,
            titles: Visibility::Shown,
            never_show: Vec::new(),
            rows: vec![
                Row::automatic(1, RowKind::Windows),
                Row::list(2, "Pinned".to_owned()),
                Row::automatic(3, RowKind::Recent),
                Row::automatic(4, RowKind::MostUsed),
            ],
            presentation: Presentation::Card,
            start: StartOn::Previous,
            full_scale: FullScale::Natural,
            density: Density::Regular,
            custom_width: None,
            custom_height: None,
            window_scale: DEFAULT_WINDOW_SCALE,
            page_scroll: PageScrollSettings::default(),
        }
    }

    /// Whether this is the layout that [`default_layout`](Self::default_layout) returns.
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default_layout()
    }

    /// The layout the switcher uses: `stored` when the user has made one,
    /// otherwise the layout the legacy Pinned list and row switches describe.
    #[must_use]
    pub fn resolve(stored: &Self, pinned: &[String], rules: &SwitcherRowRules) -> Self {
        if stored.is_default() {
            Self::from_legacy(pinned, rules)
        } else {
            stored.clone()
        }
    }

    /// The default layout with the legacy settings carried over: the global
    /// ban, each row's switch and block list, and the pinned apps as tiles in
    /// the list row. Legacy allow lists have no place here and are dropped.
    #[must_use]
    pub fn from_legacy(pinned: &[String], rules: &SwitcherRowRules) -> Self {
        let mut layout = Self::default_layout();
        layout.never_show.clone_from(&rules.never_show);
        for row in &mut layout.rows {
            let switch = match row.kind {
                RowKind::Windows => SwitcherRow::Windows,
                RowKind::Recent => SwitcherRow::Recent,
                RowKind::MostUsed => SwitcherRow::MostUsed,
                RowKind::List | RowKind::Clipboard | RowKind::Workspaces => SwitcherRow::Pinned,
            };
            let policy = rules.policy(switch);
            row.enabled = policy.enabled;
            if row.kind.is_automatic() {
                row.block.clone_from(&policy.block);
            }
        }
        let columns = usize::from(layout.columns);
        if let Some(list) = layout.rows.iter_mut().find(|row| row.kind == RowKind::List) {
            list.tiles = pinned
                .iter()
                .take(columns)
                .enumerate()
                .filter_map(|(index, id)| {
                    Some(Tile {
                        col: u8::try_from(index).ok()?,
                        line: 0,
                        w: 1,
                        h: 1,
                        content: TileContent::App(id.clone()),
                        locked: false,
                        tint: None,
                    })
                })
                .collect();
        }
        layout
    }
}

/// The cells `(col, line)` a tile covers.
fn cells_of(tile: &Tile) -> impl Iterator<Item = (u8, u8)> + '_ {
    (tile.line..tile.line + tile.h)
        .flat_map(move |line| (tile.col..tile.col + tile.w).map(move |col| (col, line)))
}

/// Whether two tiles of one row share a cell.
fn tiles_overlap(a: &Tile, b: &Tile) -> bool {
    let (a_right, a_bottom) = (
        u16::from(a.col) + u16::from(a.w),
        u16::from(a.line) + u16::from(a.h),
    );
    let (b_right, b_bottom) = (
        u16::from(b.col) + u16::from(b.w),
        u16::from(b.line) + u16::from(b.h),
    );
    u16::from(a.col) < b_right
        && u16::from(b.col) < a_right
        && u16::from(a.line) < b_bottom
        && u16::from(b.line) < a_bottom
}

/// The tab rectangles of `pages` pages over a body `body_w` wide: equal widths in
/// one line at the top padding. Empty for fewer than two pages.
fn tab_rects(body_w: u32, pages: usize, pad: u32) -> Vec<Rect> {
    let Some(count) = u32::try_from(pages).ok().filter(|count| *count > 1) else {
        return Vec::new();
    };
    let usable = body_w.saturating_sub(TAB_TRAILING);
    let width = (usable.saturating_sub(TAB_GAP * (count - 1)) / count).max(1);
    (0..count)
        .map(|index| Rect {
            x: pad + index * (width + TAB_GAP),
            y: pad,
            w: width,
            h: TAB_H,
        })
        .collect()
}

/// How many cells the placed tiles of `row` move right so they sit centred in
/// `columns`. Zero unless the row is automatic, has no fill, aligns to the
/// centre and has room to spare. Only whole cells move.
#[must_use]
pub fn centring_shift(row: &Row, columns: u8) -> i32 {
    if !row.kind.is_automatic() || row.fill || row.align != RowAlign::Centre {
        return 0;
    }
    let Some(first) = row.tiles.iter().map(|tile| i32::from(tile.col)).min() else {
        return 0;
    };
    let last = row
        .tiles
        .iter()
        .map(|tile| i32::from(tile.col) + i32::from(tile.w))
        .max()
        .unwrap_or(first);
    let block = last - first;
    let start = (i32::from(columns) - block) / 2;
    start - first
}

/// `col` moved by `shift` cells, never left of the row's edge.
fn shift_col(col: u8, shift: i32) -> u8 {
    u8::try_from((i32::from(col) + shift).max(0)).unwrap_or(u8::MAX)
}

/// The rectangle of `tile` inside a row whose cell area is `body`.
fn tile_rect(body: Rect, cell: u32, gap: u32, tile: &Tile) -> Rect {
    let step = cell + gap;
    Rect {
        x: body.x + u32::from(tile.col) * step,
        y: body.y + u32::from(tile.line) * step,
        w: span(u32::from(tile.w), cell, gap),
        h: span(u32::from(tile.h), cell, gap),
    }
}

/// Check the parts of a widget the type cannot: a script's command, interval
/// and title.
fn validate_widget(widget: &Widget) -> Result<(), LayoutError> {
    if let Widget::Script(script) = widget {
        if script.command.trim().is_empty() || !(2..=3600).contains(&script.every_s) {
            return Err(LayoutError::Script);
        }
        if script.title.chars().count() > MAX_NAME_CHARS {
            return Err(LayoutError::NameLength);
        }
    }
    Ok(())
}
