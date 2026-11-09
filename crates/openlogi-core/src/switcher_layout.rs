//! The app switcher's layout: a free canvas of sections, each a grid of cells.
//!
//! This module is the single owner of the layout's shape, its validation, the
//! overlay's size cap and the geometry the editor and the overlay both use. It
//! is pure data: no I/O, no GPUI, no platform calls. Coordinates are logical
//! pixels in the overlay's own canvas, origin at the top left.

use serde::{Deserialize, Serialize};

use crate::binding::ActionRingEntry;

/// Most sections a layout may hold.
pub const MAX_SECTIONS: usize = 8;
/// The most list sections a layout holds. The automatic kinds do not count.
pub const MAX_LISTS: usize = 5;
/// Most filled cells a layout may hold across all sections.
pub const MAX_CELLS: usize = 128;
/// Columns a grid may have.
pub const MAX_COLS: u8 = 12;
/// Rows a grid may have.
pub const MAX_ROWS: u8 = 8;
/// The share of the display's usable area the overlay may use, per axis.
pub const MAX_USABLE_SHARE: f32 = 0.8;

/// An axis-aligned rectangle in canvas pixels.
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
    /// Whether `self` and `other` share any area.
    #[must_use]
    pub const fn overlaps(&self, other: &Self) -> bool {
        self.x < other.x + other.w
            && other.x < self.x + self.w
            && self.y < other.y + other.h
            && other.y < self.y + self.h
    }

    /// Whether `self` lies entirely inside `canvas`.
    #[must_use]
    pub const fn inside(&self, canvas: &Canvas) -> bool {
        self.x + self.w <= canvas.w && self.y + self.h <= canvas.h
    }

    /// Whether every edge and size of `self` is a multiple of `step`.
    #[must_use]
    pub const fn on_grid(&self, step: u32) -> bool {
        self.x % step == 0 && self.y % step == 0 && self.w % step == 0 && self.h % step == 0
    }

    /// Whether the point `(x, y)` lies inside `self`.
    #[must_use]
    pub const fn contains(&self, x: u32, y: u32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// The overlay's full size in canvas pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Canvas {
    /// Width.
    pub w: u32,
    /// Height.
    pub h: u32,
}

/// A grid laid over a section: how many columns and rows, and the gap between
/// cells. Cell size is derived from the section's rectangle, never stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grid {
    /// Columns, `1..=MAX_COLS`.
    pub cols: u8,
    /// Rows, `1..=MAX_ROWS`.
    pub rows: u8,
    /// Gap between cells and around nothing else, in pixels.
    pub gap: u32,
}

impl Grid {
    /// The rectangle of the cell at `(col, row)` inside `section`, or `None`
    /// when the cell is outside the grid.
    #[must_use]
    pub fn cell_rect(&self, section: Rect, col: u8, row: u8) -> Option<Rect> {
        if col >= self.cols || row >= self.rows {
            return None;
        }
        let cols = u32::from(self.cols);
        let rows = u32::from(self.rows);
        let cell_w = section.w.saturating_sub(self.gap * (cols - 1)) / cols;
        let cell_h = section.h.saturating_sub(self.gap * (rows - 1)) / rows;
        Some(Rect {
            x: section.x + u32::from(col) * (cell_w + self.gap),
            y: section.y + u32::from(row) * (cell_h + self.gap),
            w: cell_w,
            h: cell_h,
        })
    }
}

/// What a section shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionKind {
    /// Open windows. Filled automatically.
    Windows,
    /// Recently used apps. Filled automatically.
    Recent,
    /// Most used apps. Filled automatically.
    MostUsed,
    /// A list the user places items in by hand.
    List,
}

impl SectionKind {
    /// Whether the agent fills this kind, so the user cannot place items in it.
    #[must_use]
    pub const fn is_automatic(self) -> bool {
        !matches!(self, Self::List)
    }
}

/// One item in a cell: an app, or any validated action.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CellItem {
    /// An app by its identifier.
    App(String),
    /// Any action the ring accepts (shortcuts, shell, AppleScript, open app,
    /// workflow). The ring already rejects the switcher itself.
    Action(ActionRingEntry),
}

/// An item placed at grid position `at` = `(col, row)`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cell {
    /// Column and row.
    pub at: (u8, u8),
    /// What the cell holds.
    pub item: CellItem,
}

/// One section of the canvas.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    /// Stable identifier, unique within the layout.
    pub id: u16,
    /// What the section shows.
    pub kind: SectionKind,
    /// The name shown above the section. Empty for automatic kinds, which use
    /// the built-in name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Whether the section is drawn and navigable.
    pub enabled: bool,
    /// Where the section sits on the canvas.
    pub rect: Rect,
    /// The grid laid over `rect`.
    pub grid: Grid,
    /// Apps this section never shows. Automatic kinds only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub block: Vec<String>,
    /// Placed items. Lists only; automatic kinds leave this empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cells: Vec<Cell>,
}

impl Section {
    /// The rectangle of the cell at `(col, row)` on the canvas.
    #[must_use]
    pub fn cell_rect(&self, col: u8, row: u8) -> Option<Rect> {
        self.grid.cell_rect(self.rect, col, row)
    }
}

/// The whole layout.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitcherLayout {
    /// The overlay's size.
    pub canvas: Canvas,
    /// The layout grid: every section's position and size is a multiple of this
    /// step, as in Figma's layout grid. `0` turns the grid off.
    #[serde(default = "default_grid_step")]
    pub grid_step: u32,
    /// Apps no section shows.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub never_show: Vec<String>,
    /// The sections, drawn in order.
    pub sections: Vec<Section>,
}

/// The layout grid's default step, in pixels.
pub const DEFAULT_GRID_STEP: u32 = 8;

const fn default_grid_step() -> u32 {
    DEFAULT_GRID_STEP
}

/// Why a layout is not valid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LayoutError {
    /// A section's position or size is not a multiple of the layout grid.
    #[error("section off the layout grid")]
    OffGrid,
    /// More sections than `MAX_SECTIONS`.
    #[error("too many sections")]
    TooManySections,
    /// Two sections share an id.
    #[error("duplicate section id")]
    DuplicateId,
    /// A grid has no columns or rows, or more than the limit.
    #[error("grid size out of range")]
    GridSize,
    /// A section reaches past the canvas.
    #[error("section outside the canvas")]
    OutsideCanvas,
    /// Two sections overlap.
    #[error("sections overlap")]
    Overlap,
    /// A cell lies outside its grid.
    #[error("cell outside its grid")]
    CellOutsideGrid,
    /// Two items share one cell.
    #[error("two items in one cell")]
    CellTaken,
    /// An automatic section holds placed items.
    #[error("automatic section holds items")]
    AutomaticWithCells,
    /// More filled cells than `MAX_CELLS`.
    #[error("too many items")]
    TooManyCells,
}

impl SwitcherLayout {
    /// Check every rule the editor and the overlay rely on.
    ///
    /// # Errors
    ///
    /// Returns the first rule the layout breaks.
    pub fn validate(&self) -> Result<(), LayoutError> {
        if self.sections.len() > MAX_SECTIONS {
            return Err(LayoutError::TooManySections);
        }
        let mut cells = 0;
        for (index, section) in self.sections.iter().enumerate() {
            if self.sections[..index].iter().any(|other| other.id == section.id) {
                return Err(LayoutError::DuplicateId);
            }
            let grid = section.grid;
            if !(1..=MAX_COLS).contains(&grid.cols) || !(1..=MAX_ROWS).contains(&grid.rows) {
                return Err(LayoutError::GridSize);
            }
            if !section.rect.inside(&self.canvas) {
                return Err(LayoutError::OutsideCanvas);
            }
            if self.grid_step > 0 && !section.rect.on_grid(self.grid_step) {
                return Err(LayoutError::OffGrid);
            }
            if self.sections[..index]
                .iter()
                .any(|other| other.rect.overlaps(&section.rect))
            {
                return Err(LayoutError::Overlap);
            }
            if section.kind.is_automatic() && !section.cells.is_empty() {
                return Err(LayoutError::AutomaticWithCells);
            }
            for (cell_index, cell) in section.cells.iter().enumerate() {
                let (col, row) = cell.at;
                if col >= grid.cols || row >= grid.rows {
                    return Err(LayoutError::CellOutsideGrid);
                }
                if section.cells[..cell_index].iter().any(|other| other.at == cell.at) {
                    return Err(LayoutError::CellTaken);
                }
            }
            cells += section.cells.len();
        }
        if cells > MAX_CELLS {
            return Err(LayoutError::TooManyCells);
        }
        Ok(())
    }

    /// The section and cell under the canvas point `(x, y)`, if any. Sections
    /// do not overlap, so at most one section matches.
    #[must_use]
    pub fn hit(&self, x: u32, y: u32) -> Option<Hit> {
        let section = self.sections.iter().find(|s| s.rect.contains(x, y))?;
        let cell = (0..section.grid.cols)
            .flat_map(|col| (0..section.grid.rows).map(move |row| (col, row)))
            .find(|&(col, row)| {
                section
                    .cell_rect(col, row)
                    .is_some_and(|rect| rect.contains(x, y))
            });
        Some(Hit {
            section: section.id,
            cell,
        })
    }
}

/// What is under a canvas point: a section, and the grid cell inside it when
/// the point is on one (gaps between cells hit the section only).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    /// The section's id.
    pub section: u16,
    /// The cell `(col, row)`, when the point is on one.
    pub cell: Option<(u8, u8)>,
}

/// The size the overlay opens at, and how much it was scaled to fit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    /// Scale applied to the canvas, `0 < scale <= 1`.
    pub scale: f32,
    /// Whether the cap, not the layout's own size, limited the scale.
    pub capped: bool,
}

/// The overlay's scale on a display whose usable area is `usable`: at most the
/// layout's own size, and at most `MAX_USABLE_SHARE` of the usable area on each
/// axis. This is the single rule behind the editor warning and the overlay.
#[must_use]
pub fn fit(canvas: Canvas, usable: Canvas) -> Fit {
    let share = MAX_USABLE_SHARE;
    let by_w = share * usable.w as f32 / canvas.w.max(1) as f32;
    let by_h = share * usable.h as f32 / canvas.h.max(1) as f32;
    let scale = by_w.min(by_h).min(1.0);
    Fit {
        scale,
        capped: scale < 1.0,
    }
}

/// `value` rounded to the nearest multiple of `step` (`step` 0 keeps it).
#[must_use]
pub const fn snap(value: u32, step: u32) -> u32 {
    if step == 0 {
        return value;
    }
    ((value + step / 2) / step) * step
}

/// `rect` with every edge and size snapped to the layout grid `step`. A step of
/// `0` keeps the rectangle as it is. The right and bottom edges snap together,
/// so a snapped rectangle never grows or shrinks by a pixel of rounding.
#[must_use]
pub const fn snap_rect(rect: Rect, step: u32) -> Rect {
    if step == 0 {
        return rect;
    }
    let x = snap(rect.x, step);
    let y = snap(rect.y, step);
    let right = snap(rect.x + rect.w, step);
    let bottom = snap(rect.y + rect.h, step);
    Rect {
        x,
        y,
        w: right.saturating_sub(x),
        h: bottom.saturating_sub(y),
    }
}

/// `rect` moved so it lies inside `canvas`, keeping its size. A rectangle larger
/// than the canvas is pinned to the top left.
#[must_use]
pub fn clamp_inside(rect: Rect, canvas: Canvas) -> Rect {
    Rect {
        x: rect.x.min(canvas.w.saturating_sub(rect.w)),
        y: rect.y.min(canvas.h.saturating_sub(rect.h)),
        ..rect
    }
}

impl SwitcherLayout {
    /// The layout the switcher uses: `stored` when the user has made one,
    /// otherwise the layout the legacy Pinned list and row switches describe,
    /// so an existing configuration keeps its behaviour.
    #[must_use]
    pub fn resolve(
        stored: &Self,
        pinned: &[String],
        rules: &crate::switcher_rows::SwitcherRowRules,
    ) -> Self {
        if stored.is_default() {
            Self::from_legacy(pinned, rules)
        } else {
            stored.clone()
        }
    }

    /// The layout every install starts with: four stacked full-width sections,
    /// the same rows the switcher has always shown, in the same order.
    #[must_use]
    pub fn default_layout() -> Self {
        let section = |id: u16, kind: SectionKind, y: u32| Section {
            id,
            kind,
            name: String::new(),
            enabled: true,
            rect: Rect {
                x: 16,
                y,
                w: 1008,
                h: 112,
            },
            grid: Grid {
                cols: 12,
                rows: 1,
                gap: 8,
            },
            block: Vec::new(),
            cells: Vec::new(),
        };
        Self {
            canvas: Canvas { w: 1040, h: 528 },
            grid_step: DEFAULT_GRID_STEP,
            never_show: Vec::new(),
            sections: vec![
                section(1, SectionKind::Windows, 16),
                section(2, SectionKind::List, 144),
                section(3, SectionKind::Recent, 272),
                section(4, SectionKind::MostUsed, 400),
            ],
        }
    }

    /// Whether this is the layout a fresh install has, so it need not be saved.
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default_layout()
    }

    /// The layout the old per-row switches and Pinned list describe, so an
    /// existing configuration keeps its behaviour. Row allow-lists have no
    /// place in the new layout and are dropped; block lists and the global ban
    /// carry over, and each row's on/off switch becomes its section's.
    #[must_use]
    pub fn from_legacy(
        pinned: &[String],
        rules: &crate::switcher_rows::SwitcherRowRules,
    ) -> Self {
        use crate::switcher_rows::SwitcherRow;
        let mut layout = Self::default_layout();
        layout.never_show = rules.never_show.clone();
        for section in &mut layout.sections {
            let row = match section.kind {
                SectionKind::Windows => SwitcherRow::Windows,
                SectionKind::Recent => SwitcherRow::Recent,
                SectionKind::MostUsed => SwitcherRow::MostUsed,
                SectionKind::List => SwitcherRow::Pinned,
            };
            let policy = rules.policy(row);
            section.enabled = policy.enabled;
            if section.kind.is_automatic() {
                section.block = policy.block.clone();
            }
        }
        if let Some(list) = layout.sections.iter_mut().find(|s| s.kind == SectionKind::List) {
            list.cells = pinned
                .iter()
                .take(usize::from(list.grid.cols) * usize::from(list.grid.rows))
                .enumerate()
                .map(|(index, id)| Cell {
                    at: (index as u8, 0),
                    item: CellItem::App(id.clone()),
                })
                .collect();
        }
        layout
    }
}

impl Default for SwitcherLayout {
    fn default() -> Self {
        Self::default_layout()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canvas() -> Canvas {
        Canvas { w: 1000, h: 600 }
    }

    fn section(id: u16, rect: Rect) -> Section {
        Section {
            id,
            kind: SectionKind::List,
            name: String::new(),
            enabled: true,
            rect,
            grid: Grid {
                cols: 4,
                rows: 2,
                gap: 8,
            },
            block: Vec::new(),
            cells: Vec::new(),
        }
    }

    fn layout(sections: Vec<Section>) -> SwitcherLayout {
        SwitcherLayout {
            canvas: canvas(),
            grid_step: DEFAULT_GRID_STEP,
            never_show: Vec::new(),
            sections,
        }
    }

    const A: Rect = Rect {
        x: 0,
        y: 0,
        w: 400,
        h: 200,
    };

    #[test]
    fn a_plain_layout_validates() {
        assert_eq!(layout(vec![section(1, A)]).validate(), Ok(()));
    }

    #[test]
    fn overlap_and_outside_are_rejected() {
        let b = Rect {
            x: 296,
            y: 96,
            w: 200,
            h: 104,
        };
        assert_eq!(
            layout(vec![section(1, A), section(2, b)]).validate(),
            Err(LayoutError::Overlap)
        );
        let far = Rect {
            x: 900,
            y: 0,
            w: 200,
            h: 100,
        };
        assert_eq!(
            layout(vec![section(1, far)]).validate(),
            Err(LayoutError::OutsideCanvas)
        );
    }

    #[test]
    fn ids_grids_and_limits_are_checked() {
        let far = Rect {
            x: 500,
            y: 300,
            w: 100,
            h: 100,
        };
        assert_eq!(
            layout(vec![section(1, A), section(1, far)]).validate(),
            Err(LayoutError::DuplicateId)
        );
        let mut zero = section(1, A);
        zero.grid.cols = 0;
        assert_eq!(layout(vec![zero]).validate(), Err(LayoutError::GridSize));
        let many: Vec<Section> = (0..9)
            .map(|i| section(i, Rect { x: 0, y: 0, w: 1, h: 1 }))
            .collect();
        assert_eq!(
            layout(many).validate(),
            Err(LayoutError::TooManySections)
        );
    }

    #[test]
    fn cells_must_fit_their_grid_and_be_unique() {
        let item = || {
            CellItem::App("com.x".to_owned())
        };
        let mut s = section(1, A);
        s.cells.push(Cell { at: (4, 0), item: item() });
        assert_eq!(
            layout(vec![s]).validate(),
            Err(LayoutError::CellOutsideGrid)
        );
        let mut s = section(1, A);
        s.cells.push(Cell { at: (0, 0), item: item() });
        s.cells.push(Cell { at: (0, 0), item: item() });
        assert_eq!(layout(vec![s]).validate(), Err(LayoutError::CellTaken));
    }

    #[test]
    fn automatic_sections_hold_no_placed_items() {
        let mut s = section(1, A);
        s.kind = SectionKind::Recent;
        s.cells.push(Cell {
            at: (0, 0),
            item: CellItem::App("com.x".to_owned()),
        });
        assert_eq!(
            layout(vec![s]).validate(),
            Err(LayoutError::AutomaticWithCells)
        );
    }

    #[test]
    fn grid_cells_tile_the_section_with_gaps() {
        let grid = Grid {
            cols: 4,
            rows: 2,
            gap: 8,
        };
        // 400 wide: (400 - 3*8) / 4 = 94 per cell.
        assert_eq!(
            grid.cell_rect(A, 1, 0),
            Some(Rect {
                x: 102,
                y: 0,
                w: 94,
                h: 96
            })
        );
        assert_eq!(grid.cell_rect(A, 4, 0), None, "outside the grid");
    }

    #[test]
    fn hit_finds_the_section_and_its_cell_but_not_a_gap() {
        let l = layout(vec![section(7, A)]);
        assert_eq!(
            l.hit(5, 5),
            Some(Hit {
                section: 7,
                cell: Some((0, 0))
            })
        );
        // x = 98 is the gap between columns 0 and 1.
        assert_eq!(
            l.hit(98, 5),
            Some(Hit {
                section: 7,
                cell: None
            })
        );
        assert_eq!(l.hit(900, 500), None);
    }

    #[test]
    fn fit_keeps_small_layouts_and_caps_large_ones_at_eighty_percent() {
        let usable = Canvas { w: 1000, h: 800 };
        let small = fit(Canvas { w: 500, h: 400 }, usable);
        assert!((small.scale - 1.0).abs() < f32::EPSILON);
        assert!(!small.capped);
        let wide = fit(Canvas { w: 2000, h: 100 }, usable);
        assert!((wide.scale - 0.4).abs() < 1e-6, "0.8 * 1000 / 2000");
        assert!(wide.capped);
        let tall = fit(Canvas { w: 100, h: 1600 }, usable);
        assert!((tall.scale - 0.4).abs() < 1e-6, "0.8 * 800 / 1600");
    }

    #[test]
    fn snap_rounds_to_the_step_and_zero_keeps_the_value() {
        assert_eq!(snap(13, 8), 16);
        assert_eq!(snap(11, 8), 8);
        assert_eq!(snap(13, 0), 13);
    }

    #[test]
    fn sections_must_sit_on_the_layout_grid() {
        let off = Rect {
            x: 4,
            y: 0,
            w: 400,
            h: 200,
        };
        let mut l = layout(vec![section(1, off)]);
        assert_eq!(l.validate(), Err(LayoutError::OffGrid));
        l.grid_step = 0;
        assert_eq!(l.validate(), Ok(()), "a zero step turns the grid off");
        assert_eq!(
            layout(vec![section(1, A)]).validate(),
            Ok(()),
            "a grid-aligned section is fine"
        );
    }

    #[test]
    fn snap_rect_moves_edges_to_the_grid_without_drifting_size() {
        let snapped = snap_rect(
            Rect {
                x: 13,
                y: 5,
                w: 100,
                h: 50,
            },
            8,
        );
        assert_eq!(
            snapped,
            Rect {
                x: 16,
                y: 8,
                w: 96,
                h: 48
            }
        );
        assert!(snapped.on_grid(8));
    }

    #[test]
    fn the_default_layout_is_valid_and_is_the_default() {
        let l = SwitcherLayout::default_layout();
        assert_eq!(l.validate(), Ok(()));
        assert!(l.is_default());
        assert_eq!(
            l.sections.iter().map(|s| s.kind).collect::<Vec<_>>(),
            [
                SectionKind::Windows,
                SectionKind::List,
                SectionKind::Recent,
                SectionKind::MostUsed
            ]
        );
    }

    #[test]
    fn legacy_rows_carry_over_their_switch_bans_and_pins() {
        use crate::switcher_rows::SwitcherRowRules;
        let mut rules = SwitcherRowRules::default();
        rules.recent.enabled = false;
        rules.recent.block = vec!["com.a".to_owned()];
        rules.never_show = vec!["com.n".to_owned()];
        let l = SwitcherLayout::from_legacy(&["com.p".to_owned()], &rules);
        assert_eq!(l.validate(), Ok(()));
        assert_eq!(l.never_show, ["com.n"]);
        let recent = l.sections.iter().find(|s| s.kind == SectionKind::Recent).unwrap();
        assert!(!recent.enabled);
        assert_eq!(recent.block, ["com.a"]);
        let list = l.sections.iter().find(|s| s.kind == SectionKind::List).unwrap();
        assert_eq!(list.cells.len(), 1);
    }

    #[test]
    fn clamp_keeps_a_rectangle_on_the_canvas() {
        let r = clamp_inside(
            Rect {
                x: 950,
                y: 590,
                w: 100,
                h: 20,
            },
            canvas(),
        );
        assert_eq!((r.x, r.y), (900, 580));
    }
}

/// What one cell of the overlay shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewEntry {
    /// An open window.
    Window(crate::switcher_rows::SwitcherWindow),
    /// An app, running or not.
    App(crate::switcher_rows::RowApp),
    /// An action the ring accepts.
    Action(ActionRingEntry),
}

/// One filled cell of a section in the overlay view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewCell {
    /// Column and row.
    pub at: (u8, u8),
    /// What the cell shows.
    pub entry: ViewEntry,
}

/// One enabled section of the overlay view, with its cells filled.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewSection {
    /// The section's id in the layout.
    pub id: u16,
    /// What the section shows.
    pub kind: SectionKind,
    /// The name the user gave a list section; empty for automatic kinds.
    pub name: String,
    /// Where the section sits on the canvas.
    pub rect: Rect,
    /// The section's grid.
    pub grid: Grid,
    /// The filled cells.
    pub cells: Vec<ViewCell>,
}

/// Everything the overlay draws: the canvas size and the enabled sections with
/// their cells, in layout order. Built from the layout by
/// [`SwitcherLayout::view`], which is the only place this is decided.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasView {
    /// The overlay's size.
    pub canvas: Canvas,
    /// The enabled sections.
    pub sections: Vec<ViewSection>,
    /// Rendered icon file per app id, for the apps that have one.
    pub icons: std::collections::BTreeMap<String, String>,
    /// The filled cell the cursor is on, as `(section id, (col, row))`.
    pub cursor: Option<(u16, (u8, u8))>,
}

impl CanvasView {
    /// Whether the view has any filled cell to draw.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.sections.iter().all(|section| section.cells.is_empty())
    }
}

impl SwitcherLayout {
    /// The overlay's view of this layout: enabled sections only, each filled.
    /// Automatic sections take their entries in order and skip the apps their
    /// `block` list or the global `never_show` names, and stop at their grid's
    /// capacity. List sections show their placed items, minus `never_show` apps.
    #[must_use]
    pub fn view(
        &self,
        windows: &[crate::switcher_rows::SwitcherWindow],
        rows: &crate::switcher_rows::SwitcherRows,
        icons: std::collections::BTreeMap<String, String>,
    ) -> CanvasView {
        let sections = self
            .sections
            .iter()
            .filter(|section| section.enabled)
            .map(|section| ViewSection {
                id: section.id,
                kind: section.kind,
                name: section.name.clone(),
                rect: section.rect,
                grid: section.grid,
                cells: self.cells_of(section, windows, rows),
            })
            .collect();
        CanvasView {
            canvas: self.canvas,
            sections,
            icons,
            cursor: None,
        }
    }

    /// The filled cells of one enabled section.
    fn cells_of(
        &self,
        section: &Section,
        windows: &[crate::switcher_rows::SwitcherWindow],
        rows: &crate::switcher_rows::SwitcherRows,
    ) -> Vec<ViewCell> {
        let allowed = |id: &str| {
            !self.never_show.iter().any(|blocked| blocked == id)
                && !section.block.iter().any(|blocked| blocked == id)
        };
        if section.kind == SectionKind::List {
            return section
                .cells
                .iter()
                .filter_map(|cell| {
                    let entry = match &cell.item {
                        CellItem::App(id) => {
                            if self.never_show.iter().any(|blocked| blocked == id) {
                                return None;
                            }
                            ViewEntry::App(
                                rows.pinned
                                    .iter()
                                    .find(|app| &app.app.id == id)
                                    .cloned()
                                    .unwrap_or_else(|| crate::switcher_rows::RowApp {
                                        app: crate::app::ForegroundApp {
                                            id: id.clone(),
                                            display_name: id.clone(),
                                        },
                                        open: false,
                                    }),
                            )
                        }
                        CellItem::Action(entry) => ViewEntry::Action(entry.clone()),
                    };
                    Some(ViewCell { at: cell.at, entry })
                })
                .collect();
        }
        let entries: Vec<ViewEntry> = match section.kind {
            SectionKind::Windows => windows
                .iter()
                .filter(|window| allowed(&window.app.id))
                .cloned()
                .map(ViewEntry::Window)
                .collect(),
            SectionKind::Recent => app_entries(&rows.recent, &allowed),
            SectionKind::MostUsed => app_entries(&rows.most_used, &allowed),
            SectionKind::List => Vec::new(),
        };
        let cols = usize::from(section.grid.cols);
        let capacity = cols * usize::from(section.grid.rows);
        entries
            .into_iter()
            .take(capacity)
            .enumerate()
            .map(|(index, entry)| ViewCell {
                at: ((index % cols) as u8, (index / cols) as u8),
                entry,
            })
            .collect()
    }
}

/// The apps of an automatic row that `allowed` lets through.
fn app_entries(
    apps: &[crate::switcher_rows::RowApp],
    allowed: &dyn Fn(&str) -> bool,
) -> Vec<ViewEntry> {
    apps.iter()
        .filter(|app| allowed(&app.app.id))
        .cloned()
        .map(ViewEntry::App)
        .collect()
}

#[cfg(test)]
mod view_tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::app::ForegroundApp;
    use crate::switcher_rows::{RowApp, SwitcherRows, SwitcherWindow};

    fn app(id: &str) -> ForegroundApp {
        ForegroundApp {
            id: id.to_owned(),
            display_name: id.to_owned(),
        }
    }

    fn window(id: u32, app_id: &str) -> SwitcherWindow {
        SwitcherWindow {
            id,
            pid: 1,
            app: app(app_id),
            title: String::new(),
        }
    }

    fn rows() -> SwitcherRows {
        SwitcherRows {
            pinned: vec![RowApp {
                app: app("com.p"),
                open: true,
            }],
            recent: vec![
                RowApp {
                    app: app("com.a"),
                    open: true,
                },
                RowApp {
                    app: app("com.b"),
                    open: false,
                },
            ],
            most_used: Vec::new(),
        }
    }

    #[test]
    fn disabled_sections_are_not_in_the_view() {
        let mut layout = SwitcherLayout::default_layout();
        layout.sections[2].enabled = false;
        let view = layout.view(&[], &rows(), BTreeMap::new());
        assert!(view.sections.iter().all(|s| s.kind != SectionKind::Recent));
        assert_eq!(view.sections.len(), 3);
    }

    #[test]
    fn automatic_sections_fill_in_order_and_skip_bans() {
        let mut layout = SwitcherLayout::default_layout();
        layout.never_show = vec!["com.x".to_owned()];
        layout.sections[2].block = vec!["com.a".to_owned()];
        let view = layout.view(
            &[window(1, "com.x"), window(2, "com.w")],
            &rows(),
            BTreeMap::new(),
        );
        let windows = &view.sections[0];
        assert_eq!(windows.cells.len(), 1, "the global ban removes com.x");
        assert_eq!(windows.cells[0].at, (0, 0));
        let recent = view.sections.iter().find(|s| s.kind == SectionKind::Recent).unwrap();
        assert_eq!(
            recent.cells.iter().map(|c| c.entry.clone()).collect::<Vec<_>>(),
            [ViewEntry::App(RowApp { app: app("com.b"), open: false })],
            "the section's block removes com.a"
        );
    }

    #[test]
    fn a_list_shows_its_placed_apps_at_their_cells_minus_the_global_ban() {
        let mut layout = SwitcherLayout::default_layout();
        layout.never_show = vec!["com.n".to_owned()];
        let list = &mut layout.sections[1];
        list.cells = vec![
            Cell {
                at: (0, 0),
                item: CellItem::App("com.p".to_owned()),
            },
            Cell {
                at: (3, 0),
                item: CellItem::App("com.n".to_owned()),
            },
        ];
        let view = layout.view(&[], &rows(), BTreeMap::new());
        let list = view.sections.iter().find(|s| s.kind == SectionKind::List).unwrap();
        assert_eq!(list.cells.len(), 1);
        assert_eq!(list.cells[0].at, (0, 0));
        assert!(matches!(&list.cells[0].entry, ViewEntry::App(a) if a.app.id == "com.p" && a.open));
    }

    #[test]
    fn an_automatic_section_stops_at_its_grid_capacity() {
        let mut layout = SwitcherLayout::default_layout();
        layout.sections[0].grid = Grid { cols: 2, rows: 1, gap: 8 };
        let wins: Vec<SwitcherWindow> = (0..5).map(|i| window(i, "com.w")).collect();
        let view = layout.view(&wins, &rows(), BTreeMap::new());
        assert_eq!(view.sections[0].cells.len(), 2);
    }
}

/// Canvas pixels the pointer moves per count of mouse travel. Four makes a
/// sweep of the mouse cross a typical section without lifting.
pub const POINTER_PX_PER_COUNT: i32 = 4;

impl CanvasView {
    /// The filled cell under the canvas point `(x, y)`, as
    /// `(section id, (col, row))`. Empty cells, gaps and disabled sections give
    /// `None`; the view only holds enabled sections.
    #[must_use]
    pub fn cell_at(&self, x: u32, y: u32) -> Option<(u16, (u8, u8))> {
        let section = self.sections.iter().find(|s| s.rect.contains(x, y))?;
        let (col, row) = (0..section.grid.cols)
            .flat_map(|col| (0..section.grid.rows).map(move |row| (col, row)))
            .find(|&(col, row)| {
                section
                    .grid
                    .cell_rect(section.rect, col, row)
                    .is_some_and(|rect| rect.contains(x, y))
            })?;
        section
            .cells
            .iter()
            .any(|cell| cell.at == (col, row))
            .then_some((section.id, (col, row)))
    }

    /// The entry of the filled cell `cursor` names, if it still exists.
    #[must_use]
    pub fn entry_at(&self, cursor: (u16, (u8, u8))) -> Option<&ViewEntry> {
        let section = self.sections.iter().find(|s| s.id == cursor.0)?;
        section
            .cells
            .iter()
            .find(|cell| cell.at == cursor.1)
            .map(|cell| &cell.entry)
    }

    /// The centre of the cell `at` in section `section`, the point the pointer
    /// starts on.
    fn centre_of(&self, cursor: (u16, (u8, u8))) -> Option<(u32, u32)> {
        let section = self.sections.iter().find(|s| s.id == cursor.0)?;
        let rect = section.grid.cell_rect(section.rect, cursor.1 .0, cursor.1 .1)?;
        Some((rect.x + rect.w / 2, rect.y + rect.h / 2))
    }
}

/// An open canvas switcher: its view and a pointer that moves over it.
///
/// The cursor is the filled cell under the pointer. Over a gap or an empty
/// cell the last selection is kept, so the selection never blanks while the
/// mouse crosses the grid. The view it returns always carries the cursor, so
/// the overlay and a release activate the same cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanvasSelection {
    view: CanvasView,
    pointer: (u32, u32),
}

impl CanvasSelection {
    /// Open on `view`, the pointer on its first filled cell, or at the canvas
    /// centre when nothing is filled.
    #[must_use]
    pub fn open(mut view: CanvasView) -> Self {
        let first = view
            .sections
            .iter()
            .find(|section| !section.cells.is_empty())
            .and_then(|section| {
                let cell = section.cells.first()?;
                Some((section.id, cell.at))
            });
        let pointer = first
            .and_then(|cursor| view.centre_of(cursor))
            .unwrap_or((view.canvas.w / 2, view.canvas.h / 2));
        view.cursor = first;
        Self { view, pointer }
    }

    /// Account for one mouse report. Returns whether the selected cell changed.
    pub fn motion(&mut self, dx: i16, dy: i16) -> bool {
        let clamp = |value: i64, max: u32| -> u32 {
            value.clamp(0, i64::from(max.saturating_sub(1))) as u32
        };
        let step = i64::from(POINTER_PX_PER_COUNT);
        self.pointer = (
            clamp(i64::from(self.pointer.0) + i64::from(dx) * step, self.view.canvas.w),
            clamp(i64::from(self.pointer.1) + i64::from(dy) * step, self.view.canvas.h),
        );
        let under = self.view.cell_at(self.pointer.0, self.pointer.1);
        match under {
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

    /// The entry a release activates, if the cursor is on a filled cell.
    #[must_use]
    pub fn selection(&self) -> Option<&ViewEntry> {
        self.view.cursor.and_then(|cursor| self.view.entry_at(cursor))
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;
    use crate::app::ForegroundApp;
    use crate::switcher_rows::{RowApp, SwitcherRows};
    use std::collections::BTreeMap;

    fn view() -> CanvasView {
        let mut layout = SwitcherLayout::default_layout();
        // Section 2 is the list; fill its first cell only.
        layout.sections[1].cells = vec![Cell {
            at: (0, 0),
            item: CellItem::App("com.p".to_owned()),
        }];
        let rows = SwitcherRows {
            pinned: vec![RowApp {
                app: ForegroundApp {
                    id: "com.p".to_owned(),
                    display_name: "P".to_owned(),
                },
                open: true,
            }],
            recent: Vec::new(),
            most_used: Vec::new(),
        };
        layout.view(&[], &rows, BTreeMap::new())
    }

    #[test]
    fn open_places_the_pointer_on_the_first_filled_cell() {
        let s = CanvasSelection::open(view());
        assert_eq!(s.view().cursor, Some((2, (0, 0))));
        assert!(matches!(s.selection(), Some(ViewEntry::App(a)) if a.app.id == "com.p"));
    }

    #[test]
    fn motion_moves_the_selection_only_over_filled_cells() {
        let mut s = CanvasSelection::open(view());
        // Travel down from the list cell into the empty Recent section: the
        // selection keeps the list cell (the magnet).
        assert!(!s.motion(0, 40));
        assert_eq!(s.view().cursor, Some((2, (0, 0))));
        assert!(s.selection().is_some(), "still selected over an empty area");
    }

    #[test]
    fn pointer_is_clamped_to_the_canvas() {
        let mut s = CanvasSelection::open(view());
        s.motion(-10_000, -10_000);
        assert_eq!(s.pointer, (0, 0));
        s.motion(10_000, 10_000);
        assert_eq!(s.pointer, (1039, 527));
    }

    #[test]
    fn a_disabled_section_is_never_selected() {
        let mut layout = SwitcherLayout::default_layout();
        layout.sections[1].enabled = false;
        let v = layout.view(&[], &SwitcherRows::default(), BTreeMap::new());
        assert_eq!(CanvasSelection::open(v).view().cursor, None);
    }
}

impl SwitcherLayout {
    /// The section with `id`, if there is one.
    #[must_use]
    pub fn section(&self, id: u16) -> Option<&Section> {
        self.sections.iter().find(|s| s.id == id)
    }

    fn section_index(&self, id: u16) -> Option<usize> {
        self.sections.iter().position(|s| s.id == id)
    }

    /// Whether `layout` with its own sections checked is valid, so an edit can
    /// be refused without changing anything.
    fn accepts(&self) -> bool {
        self.validate().is_ok()
    }

    /// Move or resize section `id` to `rect`, snapped to the layout grid. The
    /// edit is kept only if the result is valid: on the grid, inside the canvas,
    /// clear of the other sections and at least one grid step in each direction.
    /// Returns whether it was applied.
    pub fn try_set_rect(&mut self, id: u16, rect: Rect) -> bool {
        let Some(index) = self.section_index(id) else {
            return false;
        };
        let step = self.grid_step.max(1);
        let snapped = snap_rect(rect, step);
        if snapped.w < step || snapped.h < step {
            return false;
        }
        let snapped = clamp_inside(snapped, self.canvas);
        let before = self.sections[index].rect;
        self.sections[index].rect = snapped;
        if self.accepts() {
            true
        } else {
            self.sections[index].rect = before;
            false
        }
    }

    /// Add a list section in the first clear place on the grid, sized to show
    /// four cells across. Returns its id, or `None` when the canvas is full or
    /// the layout already holds [`MAX_SECTIONS`].
    pub fn add_list_section(&mut self) -> Option<u16> {
        let lists = self.sections.iter().filter(|s| s.kind == SectionKind::List).count();
        if self.sections.len() >= MAX_SECTIONS || lists >= MAX_LISTS {
            return None;
        }
        let step = self.grid_step.max(1);
        let (w, h) = (step * 40, step * 14);
        let id = self.sections.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        let mut y = step * 2;
        while y + h <= self.canvas.h {
            let mut x = step * 2;
            while x + w <= self.canvas.w {
                let rect = Rect { x, y, w, h };
                if !self.sections.iter().any(|s| s.rect.overlaps(&rect)) {
                    self.sections.push(Section {
                        id,
                        kind: SectionKind::List,
                        name: String::new(),
                        enabled: true,
                        rect,
                        grid: Grid {
                            cols: 4,
                            rows: 1,
                            gap: 8,
                        },
                        block: Vec::new(),
                        cells: Vec::new(),
                    });
                    return Some(id);
                }
                x += step;
            }
            y += step;
        }
        None
    }

    /// Remove section `id`. Returns whether it existed.
    pub fn remove_section(&mut self, id: u16) -> bool {
        match self.section_index(id) {
            Some(index) => {
                self.sections.remove(index);
                true
            }
            None => false,
        }
    }

    /// Turn section `id` on or off.
    pub fn set_enabled(&mut self, id: u16, enabled: bool) -> bool {
        match self.section_index(id) {
            Some(index) => {
                self.sections[index].enabled = enabled;
                true
            }
            None => false,
        }
    }

    /// Set the grid of section `id`. Refused when it would leave a placed item
    /// outside the grid, or when the grid is out of range.
    pub fn set_grid(&mut self, id: u16, cols: u8, rows: u8, gap: u32) -> bool {
        let Some(index) = self.section_index(id) else {
            return false;
        };
        let before = self.sections[index].grid;
        self.sections[index].grid = Grid { cols, rows, gap };
        if self.accepts() {
            true
        } else {
            self.sections[index].grid = before;
            false
        }
    }

    /// Set the overlay's size. Refused when a section would reach past it.
    pub fn set_canvas(&mut self, w: u32, h: u32) -> bool {
        let before = self.canvas;
        self.canvas = Canvas { w, h };
        if self.accepts() {
            true
        } else {
            self.canvas = before;
            false
        }
    }

    /// Place `app` in the first empty cell of list section `id`, reading the
    /// grid row by row. Returns whether it was placed.
    pub fn place_app(&mut self, id: u16, app: &str) -> bool {
        self.place_item(id, CellItem::App(app.to_owned()))
    }

    /// Place `item` in the first empty cell of list section `id`.
    pub fn place_item(&mut self, id: u16, item: CellItem) -> bool {
        let Some(index) = self.section_index(id) else {
            return false;
        };
        let section = &self.sections[index];
        if section.kind != SectionKind::List {
            return false;
        }
        let free = (0..section.grid.rows)
            .flat_map(|row| (0..section.grid.cols).map(move |col| (col, row)))
            .find(|at| !section.cells.iter().any(|cell| cell.at == *at));
        let Some(at) = free else {
            return false;
        };
        let before = self.sections[index].cells.clone();
        self.sections[index].cells.push(Cell { at, item });
        if self.accepts() {
            true
        } else {
            self.sections[index].cells = before;
            false
        }
    }

    /// Place `item` in cell `at` of list section `id`. Refused when the cell
    /// is outside the grid or already holds an item.
    pub fn place_item_at(&mut self, id: u16, at: (u8, u8), item: CellItem) -> bool {
        let Some(index) = self.section_index(id) else {
            return false;
        };
        let section = &self.sections[index];
        let inside = at.0 < section.grid.cols && at.1 < section.grid.rows;
        if section.kind != SectionKind::List || !inside || section.cells.iter().any(|c| c.at == at) {
            return false;
        }
        self.sections[index].cells.push(Cell { at, item });
        true
    }

    /// Remove the item in cell `at` of list section `id`. Returns whether one
    /// was removed.
    pub fn remove_item_at(&mut self, id: u16, at: (u8, u8)) -> bool {
        let Some(index) = self.section_index(id) else {
            return false;
        };
        let cells = &mut self.sections[index].cells;
        let before = cells.len();
        cells.retain(|cell| cell.at != at);
        cells.len() != before
    }

    /// Ban or allow `app` in automatic section `id`. Lists take no bans.
    /// Returns whether the ban list changed.
    pub fn set_blocked(&mut self, id: u16, app: &str, blocked: bool) -> bool {
        let Some(index) = self.section_index(id) else {
            return false;
        };
        let section = &mut self.sections[index];
        if !section.kind.is_automatic() {
            return false;
        }
        set_member(&mut section.block, app, blocked)
    }

    /// Ban or allow `app` in every section. Returns whether the list changed.
    pub fn set_never_show(&mut self, app: &str, banned: bool) -> bool {
        set_member(&mut self.never_show, app, banned)
    }

    /// Remove the last placed item of list section `id`. Returns whether one
    /// was removed.
    pub fn remove_last_item(&mut self, id: u16) -> bool {
        match self.section_index(id) {
            Some(index) if !self.sections[index].cells.is_empty() => {
                self.sections[index].cells.pop();
                true
            }
            _ => false,
        }
    }
}

/// Add or remove `app` in `list`, keeping it free of duplicates. Returns
/// whether the list changed.
fn set_member(list: &mut Vec<String>, app: &str, member: bool) -> bool {
    let present = list.iter().any(|id| id == app);
    if member && !present {
        list.push(app.to_owned());
        true
    } else if !member && present {
        list.retain(|id| id != app);
        true
    } else {
        false
    }
}

#[cfg(test)]
mod edit_tests {
    use super::*;

    fn default_layout() -> SwitcherLayout {
        SwitcherLayout::default_layout()
    }

    #[test]
    fn a_move_snaps_to_the_grid_and_stays_inside_the_canvas() {
        let mut l = default_layout();
        let id = l.sections[1].id;
        assert!(l.try_set_rect(
            id,
            Rect {
                x: 21,
                y: 150,
                w: 500,
                h: 100
            }
        ));
        let r = l.section(id).unwrap().rect;
        assert_eq!((r.x, r.y), (24, 152), "snapped to 8 px");
        assert!(r.on_grid(8));
    }

    #[test]
    fn an_overlapping_move_is_refused_and_leaves_the_layout_as_it_was() {
        let mut l = default_layout();
        let before = l.clone();
        // Section 2 moved onto section 1 (y 16..128).
        assert!(!l.try_set_rect(
            2,
            Rect {
                x: 16,
                y: 16,
                w: 1008,
                h: 112
            }
        ));
        assert_eq!(l, before);
    }

    #[test]
    fn a_section_cannot_shrink_below_one_grid_step() {
        let mut l = default_layout();
        assert!(!l.try_set_rect(2, Rect { x: 16, y: 144, w: 2, h: 112 }), "rounds to zero width");
    }

    #[test]
    fn a_new_list_section_lands_in_clear_space() {
        let mut l = default_layout();
        assert_eq!(l.add_list_section(), None, "the default canvas is full");
        assert!(l.set_canvas(1040, 800));
        let id = l.add_list_section().expect("room on the canvas");
        assert_eq!(l.validate(), Ok(()));
        assert!(l.section(id).unwrap().kind == SectionKind::List);
    }

    #[test]
    fn placing_apps_fills_cells_row_by_row_and_stops_when_full() {
        let mut l = default_layout();
        let id = l.sections[1].id; // 12 cols x 1 row
        for i in 0..12 {
            assert!(l.place_app(id, &format!("com.a{i}")), "cell {i}");
        }
        assert!(!l.place_app(id, "com.full"), "the grid is full");
        assert_eq!(l.validate(), Ok(()));
    }

    #[test]
    fn a_grid_that_would_drop_an_item_is_refused() {
        let mut l = default_layout();
        let id = l.sections[1].id;
        assert!(l.place_app(id, "com.a"));
        assert!(l.place_app(id, "com.b"));
        assert!(l.place_app(id, "com.c"));
        assert!(!l.set_grid(id, 2, 1, 8), "item at (2,0) would be outside");
        assert!(l.set_grid(id, 3, 1, 8));
    }

    #[test]
    fn a_canvas_too_small_for_a_section_is_refused() {
        let mut l = default_layout();
        assert!(!l.set_canvas(400, 300));
        assert!(l.set_canvas(1200, 700));
    }

    #[test]
    fn removing_and_disabling_sections_and_items() {
        let mut l = default_layout();
        let id = l.sections[1].id;
        assert!(l.place_app(id, "com.a"));
        assert!(l.remove_last_item(id));
        assert!(!l.remove_last_item(id));
        assert!(l.set_enabled(id, false));
        assert!(!l.section(id).unwrap().enabled);
        assert!(l.remove_section(id));
        assert!(!l.remove_section(id));
    }

    #[test]
    fn items_can_be_placed_and_removed_in_a_chosen_cell() {
        let mut l = default_layout();
        assert!(l.set_canvas(1040, 800));
        let id = l.add_list_section().unwrap();
        assert!(l.place_item_at(id, (1, 0), CellItem::App("com.a".into())));
        assert!(!l.place_item_at(id, (1, 0), CellItem::App("com.b".into())), "occupied");
        assert!(!l.place_item_at(id, (99, 0), CellItem::App("com.b".into())), "outside grid");
        assert!(l.remove_item_at(id, (1, 0)));
        assert!(!l.remove_item_at(id, (1, 0)), "already empty");
    }

    #[test]
    fn bans_apply_to_automatic_sections_and_globally_without_duplicates() {
        let mut l = default_layout();
        assert!(l.set_canvas(1040, 800));
        let recent = l.sections[2].id;
        let list = l.add_list_section().unwrap();
        assert!(l.set_blocked(recent, "com.a", true));
        assert!(!l.set_blocked(recent, "com.a", true), "no duplicate");
        assert!(!l.set_blocked(list, "com.a", true), "lists take no bans");
        assert!(l.set_never_show("com.n", true));
        assert!(l.set_never_show("com.n", false));
        assert!(l.never_show.is_empty());
    }
}
