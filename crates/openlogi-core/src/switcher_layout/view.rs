//! The layout filled from live sources: what the overlay and the designer draw,
//! and the pointer that selects a tile.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{CellSize, Rect, Row, RowFilter, RowKind, SwitcherLayout, TileContent, Visibility};
use crate::app::ForegroundApp;
use crate::binding::ActionRingEntry;
use crate::switcher_rows::{RowApp, SwitcherRows, SwitcherWindow};

/// The share of a tile's pointer movement per count of the scroll wheel, in px.
pub const POINTER_PX_PER_COUNT: i32 = 4;

/// Everything the agent knows that a switcher view is filled from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitcherSources {
    /// The open windows, in z-order.
    pub windows: Vec<SwitcherWindow>,
    /// The apps of the Recent and Most used rows and the Pinned list.
    pub rows: SwitcherRows,
    /// Rendered icon file per app id.
    pub icons: BTreeMap<String, String>,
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
}

/// One tile of a row in the view, with its rectangle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewTile {
    /// The tile's rectangle, in the overlay's pixels.
    pub rect: Rect,
    /// What the tile shows.
    pub entry: ViewEntry,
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
}

impl CanvasView {
    /// Whether no row holds a tile to draw.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.iter().all(|row| row.tiles.is_empty())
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
        self.build(sources, ViewScope::Overlay)
    }

    /// The designer's view: every row, with unfilled slots marked as such.
    #[must_use]
    pub fn view_for_designer(&self, sources: &SwitcherSources) -> CanvasView {
        self.build(sources, ViewScope::Designer)
    }

    fn build(&self, sources: &SwitcherSources, scope: ViewScope) -> CanvasView {
        let geometry = self.geometry(scope.rows());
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
                    .filter_map(|(entry, rect)| entry.map(|entry| ViewTile { rect: *rect, entry }))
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
        CanvasView {
            w: geometry.w,
            h: geometry.h,
            cell: self.cell,
            labels: self.labels,
            rows,
            icons: sources.icons.clone(),
            cursor: None,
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
            RowKind::Windows => sources
                .windows
                .iter()
                .filter(|window| allowed(&window.app.id))
                .cloned()
                .map(ViewEntry::Window)
                .collect(),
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanvasSelection {
    view: CanvasView,
    pointer: (u32, u32),
}

impl CanvasSelection {
    /// Start a selection with the pointer on the centre of the first tile, and
    /// select that tile.
    #[must_use]
    pub fn open(mut view: CanvasView) -> Self {
        let pointer = view
            .rows
            .iter()
            .flat_map(|row| row.tiles.iter())
            .next()
            .map_or((view.w / 2, view.h / 2), |tile| {
                (tile.rect.x + tile.rect.w / 2, tile.rect.y + tile.rect.h / 2)
            });
        view.cursor = view.tile_at(pointer.0, pointer.1);
        Self { view, pointer }
    }

    /// Move the pointer by `dx`, `dy` counts; returns whether the selection changed.
    pub fn motion(&mut self, dx: i16, dy: i16) -> bool {
        let step = i64::from(POINTER_PX_PER_COUNT);
        let x = clamp_axis(
            i64::from(self.pointer.0) + i64::from(dx) * step,
            self.view.w,
        );
        let y = clamp_axis(
            i64::from(self.pointer.1) + i64::from(dy) * step,
            self.view.h,
        );
        self.pointer = (x, y);
        match self.view.tile_at(x, y) {
            Some(cursor) if Some(cursor) != self.view.cursor => {
                self.view.cursor = Some(cursor);
                true
            }
            _ => false,
        }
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

/// `value` kept inside `0..size`.
fn clamp_axis(value: i64, size: u32) -> u32 {
    let max = i64::from(size.saturating_sub(1));
    u32::try_from(value.clamp(0, max)).unwrap_or(0)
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

/// The size the overlay opens at, and how much it was scaled to fit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    /// Scale applied to the canvas, `0 < scale <= 1`.
    pub scale: f32,
    /// Whether the cap, not the layout's own size, limited the scale.
    pub capped: bool,
}
