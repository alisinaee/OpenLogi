//! The app switcher's layout: a vertical stack of rows, each a line of tiles on
//! a pixel-cell grid.
//!
//! This module owns the layout's shape, its validation, the overlay's size cap
//! and every tile rectangle. [`SwitcherLayout::geometry`] is the only place a
//! rectangle is computed: the overlay, the designer and the pointer all consume
//! it. Pure data: no I/O, no GPUI, no platform calls. Coordinates are logical
//! pixels, origin at the top left.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::binding::ActionRingEntry;
use crate::switcher_rows::{SwitcherRow, SwitcherRowRules};

mod appearance;
mod edit;
mod templates;
mod view;
mod widget;

#[cfg(test)]
mod properties;
#[cfg(test)]
mod tests;

pub use appearance::{
    Accent, Appearance, AppearanceError, Corners, Density, MAX_OPACITY, MIN_OPACITY, Material, Rgb,
    Theme, TileStyle,
};
pub use templates::Template;
pub use view::{
    COUNTS_PER_TILE, CanvasSelection, CanvasView, Fit, Pick, SwitcherSources, ViewEntry, ViewRow,
    ViewScope, ViewTile, common_frame, fit, fit_fill,
};
pub use widget::{ClockStyle, Freshness, Reading, ScriptWidget, Widget, WidgetView};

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
pub const MAX_USABLE_SHARE: f32 = 0.8;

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
/// Height of the band that holds the page tabs, in logical px: a tab as high as
/// a title band, then the gap to the first row.
pub const TAB_BAND_H: u32 = TITLE_H + 10;
/// Gap between two page tabs, in logical px.
const TAB_GAP: u32 = 6;

/// The room a card keeps on every side of its window for its drop shadow, in
/// logical px. The card is centred in its window, so this is also its inset.
pub const SHADOW_MARGIN: u32 = 28;

/// The Close button of a click-mode card: its inset from the top-right corner
/// and its side, in logical px. The one owner of its geometry.
pub const CLOSE_INSET: u32 = 10;
/// The Close button's visible circle, in logical px. See [`CLOSE_INSET`].
pub const CLOSE_SIZE: u32 = 22;
/// The top band of a canvas: the page tabs, and the Close button of a
/// click-mode canvas. Rows sit below it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Header {
    /// No band unless the canvas has more than one page.
    #[default]
    None,
    /// A band even with one page: the canvas shows a Close button.
    Band,
}

/// The glyph inside the Close button's disc, in logical px.
pub const CLOSE_GLYPH: u32 = 12;
/// How far the Close button's click target reaches past its circle on each
/// side, in logical px.
pub const CLOSE_HIT_SLOP: u32 = 4;

/// Width at the right end of the tab band kept free for the Close button, so
/// no tab sits under it. The click target reaches past the circle, so the
/// band covers that too.
pub const TAB_TRAILING: u32 = CLOSE_INSET + CLOSE_SIZE + CLOSE_HIT_SLOP;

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
}

impl RowKind {
    /// Whether the agent fills rows of this kind.
    #[must_use]
    pub const fn is_automatic(self) -> bool {
        !matches!(self, Self::List)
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
    /// This tile's own colour and style, over the switcher-wide look. Appended
    /// last, so older files load with every tile inheriting.
    #[serde(default, skip_serializing_if = "TileLook::is_default")]
    pub look: TileLook,
}

/// Per-tile overrides of the switcher-wide look. `None` inherits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileLook {
    /// The colour the tile's fill and selection ring take, in place of the
    /// switcher's accent. Never skipped on serialize: this type also rides the
    /// bincode IPC, where a skipped field misaligns every later field.
    #[serde(default)]
    pub tint: Option<Accent>,
    /// How the tile is drawn, in place of the switcher's tile style.
    #[serde(default)]
    pub style: Option<TileStyle>,
}

impl TileLook {
    /// Whether this inherits everything, which is not written to the file.
    #[must_use]
    pub const fn is_default(&self) -> bool {
        self.tint.is_none() && self.style.is_none()
    }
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
    /// What a list row does when it has no tile to show: the overlay drops it,
    /// the designer keeps it on screen. Appended last so older files still load.
    #[serde(default, skip_serializing_if = "WhenEmpty::is_default")]
    pub when_empty: WhenEmpty,
}

/// Whether a row with no tiles to show stays in the overlay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WhenEmpty {
    /// The overlay drops the row; the designer shows it so it can be filled.
    #[default]
    Hide,
    /// The overlay keeps the row's height, as an empty band.
    Keep,
}

impl WhenEmpty {
    /// Whether this is the default, which is not written to the file.
    #[must_use]
    pub const fn is_default(&self) -> bool {
        matches!(self, Self::Hide)
    }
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
            when_empty: WhenEmpty::Hide,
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
            when_empty: WhenEmpty::Hide,
        }
    }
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
}

/// How a full-screen card is scaled on the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FullScale {
    /// Scaled up to fill as much of the screen as the 80% cap allows.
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

/// Whether `name` still holds the raw page-number template an old build saved,
/// such as `Page {number}`, instead of a page name.
#[must_use]
pub fn is_template_name(name: &str) -> bool {
    name.contains("{number}")
}

/// The text every page tab shows, for the pages whose stored names are `names`,
/// the first page first. The one owner of page titles: the agent's tab list and
/// the designer both read their titles here, so they agree.
///
/// - The first page with no name shows `main`, the caller's localized title.
/// - A template name (`Page {number}`) shows `numbered(K)` for its 1-based tab
///   position K, or for the first later K that no other page shows.
/// - Any other name is shown as stored, except that a later page repeating an
///   earlier name (ignoring case) gets the first free " 2", " 3", … suffix. A
///   name is free when no other page's name, as stored or shown, uses it.
///
/// The result has one entry per page, in order.
#[must_use]
pub fn page_display_names(
    names: &[String],
    main: &str,
    numbered: impl Fn(usize) -> String,
) -> Vec<String> {
    // Every real name is reserved from the start, so a suffix or a number never
    // takes the name of a page further along.
    let reserved: BTreeSet<String> = names
        .iter()
        .enumerate()
        .filter(|(index, name)| !(*index == 0 && name.is_empty()) && !is_template_name(name))
        .map(|(_, name)| name.to_lowercase())
        .collect();
    let mut shown: BTreeSet<String> = BTreeSet::new();
    let mut out = vec![String::new(); names.len()];
    // Real names first, so a template never takes a name a later page keeps.
    for (index, name) in names.iter().enumerate() {
        if index == 0 && name.is_empty() {
            out[index] = main.to_owned();
        } else if !is_template_name(name) {
            let mut candidate = name.clone();
            let mut suffix = 2_usize;
            while shown.contains(&candidate.to_lowercase())
                || (candidate.to_lowercase() != name.to_lowercase()
                    && reserved.contains(&candidate.to_lowercase()))
            {
                candidate = format!("{name} {suffix}");
                suffix += 1;
            }
            shown.insert(candidate.to_lowercase());
            out[index] = candidate;
        }
    }
    for (index, name) in names.iter().enumerate() {
        if is_template_name(name) {
            let mut number = index + 1;
            let mut candidate = numbered(number);
            while shown.contains(&candidate.to_lowercase())
                || reserved.contains(&candidate.to_lowercase())
            {
                number += 1;
                candidate = numbered(number);
            }
            shown.insert(candidate.to_lowercase());
            out[index] = candidate;
        }
    }
    out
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
    /// One tab rectangle per page, left to right, at the narrowest tab width.
    /// Empty with a single page. The laid-out tabs with their names come from
    /// [`tab_layout`].
    pub tabs: Vec<Rect>,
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

/// The pixel span of `count` cells with `gap` between them.
const fn span(count: u32, cell: u32, gap: u32) -> u32 {
    count * cell + count.saturating_sub(1) * gap
}

impl SwitcherLayout {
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
        self.geometry_with(filter, pages, Header::None)
    }

    /// Like [`geometry_paged`](Self::geometry_paged) with the top band decided by
    /// `header`: the band is there with more than one page, or when `header` asks.
    #[must_use]
    pub fn geometry_with(&self, filter: RowFilter, pages: usize, header: Header) -> Geometry {
        let cell = self.cell.px();
        let gap = self.cell.gap();
        let body_w = span(u32::from(self.columns), cell, gap);
        let metrics = Metrics::of(self.density);
        let mut y = metrics.pad;
        let tabs = tab_rects(pages, metrics.pad);
        let band = header == Header::Band || !tabs.is_empty();
        if band {
            y += TAB_BAND_H;
        }
        let mut rows = Vec::new();
        for row in self.rows.iter().filter(|row| filter.admits(row.enabled)) {
            let title = (self.titles == Visibility::Shown).then_some(Rect {
                x: metrics.pad,
                y,
                w: body_w,
                h: TITLE_H,
            });
            if title.is_some() {
                y += TITLE_H + TITLE_GAP;
            }
            let body_h = span(u32::from(row.height), cell, gap);
            let body = Rect {
                x: metrics.pad,
                y,
                w: body_w,
                h: body_h,
            };
            let shift = centring_shift(row, self.columns);
            let tiles = self
                .effective_tiles(row)
                .iter()
                .map(|source| {
                    let mut placed = source.clone();
                    placed.col = shift_col(placed.col, shift);
                    tile_rect(body, cell, gap, &placed)
                })
                .collect();
            rows.push(RowGeometry {
                id: row.id,
                title,
                body,
                tiles,
            });
            y += body_h + metrics.row_gap;
        }
        let h = if rows.is_empty() {
            metrics.pad * 2 + if band { TITLE_H } else { 0 }
        } else {
            y.saturating_sub(metrics.row_gap) + metrics.pad
        };
        Geometry {
            w: body_w + metrics.pad * 2,
            h,
            rows,
            tabs,
        }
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
                            look: TileLook::default(),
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
            if row.kind.is_automatic() && earlier.iter().any(|other| other.kind == row.kind) {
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
                RowKind::List => SwitcherRow::Pinned,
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
                        look: TileLook::default(),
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

/// The estimated width, in logical px, of a label `chars` characters long at
/// the switcher's 11 px label size: about 6.5 px a character. Tabs and row titles
/// size their pills from this one estimate.
#[must_use]
pub const fn label_width_estimate(chars: u32) -> u32 {
    chars.saturating_mul(13) / 2
}

/// The height of a page tab, in logical px.
pub const TAB_H: u32 = 22;
/// The narrowest a tab is, in logical px: a tab named by its text is never
/// narrower, and the widest a named tab is.
const TAB_NAMED_MIN_W: u32 = 56;
const TAB_MAX_W: u32 = 160;

/// The page tabs of a canvas, laid out in one horizontally scrolling strip.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabStrip {
    /// One rectangle per page, left to right, in strip coordinates: `x` counts
    /// from the strip's left edge before the scroll, and `y` is 0.
    pub tabs: Vec<Rect>,
    /// The part of the canvas the strip shows, in canvas px. Its right edge is
    /// left of the Close button, so no visible tab pixel sits under it.
    pub visible: Rect,
    /// How far the tabs are scrolled left, in strip px.
    pub scroll: u32,
}

/// The page-tab strip for the page `names` (the first name empty) over a body
/// `body_w` wide, with the page `selected` shown. Each tab is as wide as its
/// name needs, clamped to [`TAB_NAMED_MIN_W`]..[`TAB_MAX_W`] and to the strip.
/// When the tabs do not fit, the strip scrolls: `scroll` is the least shift
/// that brings the selected tab fully into view. Empty for fewer than two pages.
#[must_use]
pub fn tab_layout(names: &[String], body_w: u32, pad: u32, selected: usize) -> TabStrip {
    let Ok(count) = u32::try_from(names.len()) else {
        return TabStrip::default();
    };
    if count < 2 {
        return TabStrip::default();
    }
    // About 6.5 px a character plus 20 px of padding. An empty name is shown as
    // "Page N", so it measures as six characters; a name is measured as typed.
    let visible = Rect {
        x: pad,
        y: pad,
        w: body_w.saturating_sub(TAB_TRAILING),
        h: TAB_H,
    };
    let mut x = 0;
    let mut tabs = Vec::with_capacity(names.len());
    for name in names {
        let chars = if name.is_empty() {
            6
        } else {
            u32::try_from(name.chars().count()).unwrap_or(u32::MAX)
        };
        let wanted = (label_width_estimate(chars) + 20).clamp(TAB_NAMED_MIN_W, TAB_MAX_W);
        let w = wanted.min(visible.w);
        tabs.push(Rect {
            x,
            y: 0,
            w,
            h: TAB_H,
        });
        x += w + TAB_GAP;
    }
    let content_w = x.saturating_sub(TAB_GAP);
    let scroll = match tabs.get(selected) {
        Some(tab) if content_w > visible.w => (tab.x + tab.w)
            .saturating_sub(visible.w)
            .min(content_w - visible.w),
        _ => 0,
    };
    TabStrip {
        tabs,
        visible,
        scroll,
    }
}

/// The tab rectangles of `pages` pages at the narrowest tab width, in one line
/// from the top padding. Empty for fewer than two pages.
fn tab_rects(pages: usize, pad: u32) -> Vec<Rect> {
    let Some(count) = u32::try_from(pages).ok().filter(|count| *count > 1) else {
        return Vec::new();
    };
    (0..count)
        .map(|index| Rect {
            x: pad + index * (TAB_NAMED_MIN_W + TAB_GAP),
            y: pad,
            w: TAB_NAMED_MIN_W,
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
