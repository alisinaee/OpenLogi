//! Property tests for the switcher layout: geometry, edits, persistence and
//! the pointer. Every generated layout is reached through the public edit
//! operations, so each one is valid by construction.

use proptest::prelude::*;

use super::*;
use crate::switcher_layout::view::{CanvasSelection, CanvasView, ViewRow};

/// One public edit operation with random arguments. Ids and indices may be
/// unknown or out of range; the edit must then fail and change nothing.
#[derive(Clone, Debug)]
enum Op {
    SetColumns(u8),
    AddRow(RowKind),
    RemoveRow(u16),
    MoveRow(u16, usize),
    SetRowHeight(u16, u8),
    SetRowFill(u16, Fill),
    SetRowLocked(u16, bool),
    PlaceApp(u16, u8),
    RemoveTile(u16, usize),
    InsertLine(u16, u8),
    RemoveLine(u16, u8),
    RenameRow(u16, String),
}

fn arb_kind() -> impl Strategy<Value = RowKind> {
    prop_oneof![
        Just(RowKind::Windows),
        Just(RowKind::Recent),
        Just(RowKind::MostUsed),
        Just(RowKind::List),
    ]
}

fn arb_fill() -> impl Strategy<Value = Fill> {
    prop_oneof![Just(Fill::Rest), Just(Fill::Off)]
}

fn arb_op() -> impl Strategy<Value = Op> {
    let id = 0u16..12;
    prop_oneof![
        (0u8..=30).prop_map(Op::SetColumns),
        arb_kind().prop_map(Op::AddRow),
        id.clone().prop_map(Op::RemoveRow),
        (id.clone(), 0usize..10).prop_map(|(id, to)| Op::MoveRow(id, to)),
        (id.clone(), 0u8..=8).prop_map(|(id, h)| Op::SetRowHeight(id, h)),
        (id.clone(), arb_fill()).prop_map(|(id, fill)| Op::SetRowFill(id, fill)),
        (id.clone(), any::<bool>()).prop_map(|(id, locked)| Op::SetRowLocked(id, locked)),
        (id.clone(), 0u8..6).prop_map(|(id, app)| Op::PlaceApp(id, app)),
        (id.clone(), 0usize..6).prop_map(|(id, index)| Op::RemoveTile(id, index)),
        (id.clone(), 0u8..6).prop_map(|(id, line)| Op::InsertLine(id, line)),
        (id, 0u8..6).prop_map(|(id, line)| Op::RemoveLine(id, line)),
        (0u16..12, "[a-z ]{0,40}").prop_map(|(id, name)| Op::RenameRow(id, name)),
    ]
}

fn apply(layout: &mut SwitcherLayout, op: &Op) -> Result<(), LayoutError> {
    match op {
        Op::SetColumns(columns) => layout.set_columns(*columns),
        Op::AddRow(kind) => layout.add_row(*kind).map(|_| ()),
        Op::RemoveRow(id) => layout.remove_row(*id),
        Op::MoveRow(id, to) => layout.move_row(*id, *to),
        Op::SetRowHeight(id, height) => layout.set_row_height(*id, *height),
        Op::SetRowFill(id, fill) => layout.set_row_fill(*id, *fill),
        Op::SetRowLocked(id, locked) => layout.set_row_locked(*id, *locked),
        Op::PlaceApp(id, app) => layout
            .place_first_free(*id, TileContent::App(format!("app.{app}")))
            .map(|_| ()),
        Op::RemoveTile(id, index) => layout.remove_tile(*id, *index),
        Op::InsertLine(id, line) => layout.insert_line(*id, *line),
        Op::RemoveLine(id, line) => layout.remove_line(*id, *line),
        Op::RenameRow(id, name) => layout.rename_row(*id, name),
    }
}

/// A valid layout reached only through public edits: the default layout with a
/// random column count, then random placements. Failed placements are dropped,
/// which is the point: the edit layer never lets an invalid layout stand.
fn arb_layout() -> impl Strategy<Value = SwitcherLayout> {
    (
        MIN_COLUMNS..=MAX_COLUMNS,
        prop::collection::vec((0u16..4, 0u8..6), 0..24),
        prop_oneof![
            Just(Density::Compact),
            Just(Density::Regular),
            Just(Density::Roomy)
        ],
    )
        .prop_map(|(columns, placements, density)| {
            let mut layout = SwitcherLayout::default_layout();
            layout.density = density;
            let _ = layout.set_columns(columns);
            for (row, app) in placements {
                let _ = layout.place_first_free(row, TileContent::App(format!("app.{app}")));
            }
            layout
        })
}

/// Whether two rectangles share any pixel.
fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

/// Whether `inner` lies entirely inside `outer`.
fn inside(inner: Rect, outer: Rect) -> bool {
    inner.x >= outer.x
        && inner.y >= outer.y
        && inner.x + inner.w <= outer.x + outer.w
        && inner.y + inner.h <= outer.y + outer.h
}

fn tile_rects(row: &ViewRow) -> Vec<Rect> {
    row.tiles.iter().map(|tile| tile.rect).collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn tiles_do_not_overlap_and_stay_in_their_row(layout in arb_layout()) {
        let view = layout.view_for_designer(&SwitcherSources::default());
        for row in &view.rows {
            let rects = tile_rects(row);
            for (i, a) in rects.iter().enumerate() {
                prop_assert!(inside(*a, row.body), "tile {a:?} outside row body {:?}", row.body);
                for b in &rects[i + 1..] {
                    prop_assert!(!overlaps(*a, *b), "tiles {a:?} and {b:?} overlap");
                }
            }
        }
    }

    #[test]
    fn row_bodies_stay_inside_the_overlay(layout in arb_layout()) {
        let view = layout.view_for_designer(&SwitcherSources::default());
        let outer = Rect { x: 0, y: 0, w: view.w, h: view.h };
        for row in &view.rows {
            prop_assert!(inside(row.body, outer), "body {:?} outside {outer:?}", row.body);
        }
    }

    #[test]
    fn tab_rectangles_never_overlap(layout in arb_layout(), pages in 2usize..=MAX_PAGES) {
        let names: Vec<String> = (0..pages).map(|i| format!("Page {i}")).collect();
        let view = layout.view_for_designer_page(&SwitcherSources::default(), &names, 0);
        for (i, a) in view.tabs.iter().enumerate() {
            for b in &view.tabs[i + 1..] {
                prop_assert!(!overlaps(*a, *b), "tabs {a:?} and {b:?} overlap");
            }
        }
    }

    #[test]
    fn valid_layouts_validate_and_edits_keep_them_valid(
        layout in arb_layout(),
        ops in prop::collection::vec(arb_op(), 0..40),
    ) {
        let mut layout = layout;
        prop_assert!(layout.validate().is_ok());
        for op in &ops {
            let before = layout.clone();
            match apply(&mut layout, op) {
                Ok(()) => prop_assert!(layout.validate().is_ok(), "{op:?} broke the layout"),
                Err(_) => prop_assert_eq!(&layout, &before, "failed {:?} changed the layout", op),
            }
        }
    }

    #[test]
    fn layouts_survive_a_toml_round_trip(layout in arb_layout()) {
        let text = toml::to_string(&layout).expect("layout serialises");
        let back: SwitcherLayout = toml::from_str(&text).expect("layout parses back");
        // Density is runtime state the appearance supplies, never stored.
        let mut expected = layout;
        expected.density = Density::Regular;
        prop_assert_eq!(back, expected);
    }

    #[test]
    fn nearest_tile_finds_a_tile_whenever_one_exists(layout in arb_layout(), x in 0u32..4000, y in 0u32..4000) {
        let view = layout.view_for_designer(&SwitcherSources::default());
        let has_tile = !view.is_empty();
        prop_assert_eq!(view.nearest_tile(x, y).is_some(), has_tile);
    }

    #[test]
    fn no_tab_sits_under_the_close_button(layout in arb_layout(), pages in 2usize..=MAX_PAGES) {
        let names: Vec<String> = (0..pages).map(|i| format!("Page {i}")).collect();
        let view = layout.view_for_designer_page(&SwitcherSources::default(), &names, 0);
        let width = view.w;
        // The click target: the circle plus its slop on every side.
        let reach = CLOSE_HIT_SLOP;
        let close = Rect {
            x: width - CLOSE_INSET - CLOSE_SIZE - reach,
            y: CLOSE_INSET - reach,
            w: CLOSE_SIZE + 2 * reach,
            h: CLOSE_SIZE + 2 * reach,
        };
        for tab in &view.tabs {
            prop_assert!(!overlaps(*tab, close), "tab {tab:?} under the close button {close:?}");
        }
    }

    #[test]
    fn a_pinned_single_page_keeps_its_tiles_below_the_close_button(layout in arb_layout()) {
        // A click-mode canvas with one page: its band holds the Close button,
        // so no tile may sit under it and every row starts below the band.
        let view = layout.view_page_with_header(&SwitcherSources::default(), &[], 0, Header::Band);
        let reach = CLOSE_HIT_SLOP;
        let close = Rect {
            x: view.w - CLOSE_INSET - CLOSE_SIZE - reach,
            y: CLOSE_INSET - reach,
            w: CLOSE_SIZE + 2 * reach,
            h: CLOSE_SIZE + 2 * reach,
        };
        for row in &view.rows {
            prop_assert!(row.body.y >= TAB_BAND_H, "row {} starts above the band", row.id);
            for tile in &row.tiles {
                prop_assert!(!overlaps(tile.rect, close), "tile {:?} under the close button {close:?}", tile.rect);
            }
        }
    }

    #[test]
    fn selection_stays_on_a_tile_under_any_motion(
        layout in arb_layout(),
        moves in prop::collection::vec((-400i16..400, -400i16..400), 0..40),
    ) {
        let view: CanvasView = layout.view(&SwitcherSources::default());
        let mut selection = CanvasSelection::open(view.clone());
        for (dx, dy) in moves {
            selection.motion(dx, dy);
            if !view.is_empty() {
                prop_assert!(selection.selection().is_some(), "selection lost its tile");
            }
        }
    }
}

proptest! {
    #[test]
    fn centred_blocks_stay_inside_the_row_and_keep_their_order(
        columns in MIN_COLUMNS..=MAX_COLUMNS,
        spans in prop::collection::vec((1u8..=3, 0u8..=24), 1..6),
    ) {
        // Lay the spans out left to right with a gap; the row is not full.
        let mut tiles = Vec::new();
        let mut col = 0u8;
        for (w, skip) in spans {
            if u32::from(col) + u32::from(w) > u32::from(columns) {
                break;
            }
            tiles.push(Tile { col, line: 0, w, h: 1, content: TileContent::App("a".to_owned()), locked: false, look: TileLook::default()  });
            col = col.saturating_add(w).saturating_add(skip % 3);
        }
        prop_assume!(!tiles.is_empty());
        let row = Row {
            id: 1,
            kind: RowKind::MostUsed,
            name: String::new(),
            enabled: true,
            height: 1,
            fill: false,
            block: Vec::new(),
            when: Vec::new(),
            tiles: tiles.clone(),
            locked: false,
            windows: WindowsMode::PerApp,
            align: RowAlign::Centre,
            when_empty: WhenEmpty::Hide,
        };
        let shift = centring_shift(&row, columns);
        let mut last_right = i32::MIN;
        for tile in &tiles {
            let new_col = i32::from(tile.col) + shift;
            let right = new_col + i32::from(tile.w);
            prop_assert!(new_col >= 0 && right <= i32::from(columns), "tile moved out of the row");
            prop_assert!(new_col >= last_right, "tile order changed");
            last_right = right;
        }
    }
}
