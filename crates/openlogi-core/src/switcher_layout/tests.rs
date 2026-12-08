use std::collections::BTreeMap;

use super::*;
use crate::app::ForegroundApp;
use crate::switcher_rows::{SwitcherRowRules, SwitcherWindow};

fn app(id: &str) -> TileContent {
    TileContent::App(id.to_owned())
}

fn window(id: u32, app_id: &str) -> SwitcherWindow {
    SwitcherWindow {
        id,
        pid: 1,
        app: ForegroundApp::unnamed(app_id.to_owned()),
        title: String::new(),
    }
}

fn sources_with_windows(ids: &[&str]) -> SwitcherSources {
    SwitcherSources {
        windows: ids
            .iter()
            .enumerate()
            .map(|(index, id)| window(u32::try_from(index).expect("small index") + 1, id))
            .collect(),
        ..SwitcherSources::default()
    }
}

#[test]
fn cell_sizes_are_32_40_48_64_80() {
    let px: Vec<u32> = CellSize::ALL.iter().map(|size| size.px()).collect();
    assert_eq!(px, vec![32, 40, 48, 64, 80]);
}

#[test]
fn geometry_width_and_height_follow_cells_gaps_and_titles() {
    let layout = SwitcherLayout::default_layout();
    let geometry = layout.geometry(RowFilter::All);
    // 10 columns of 48 px with 6 px gaps, plus 14 px padding on each side.
    assert_eq!(geometry.w, 14 * 2 + 10 * 48 + 9 * 6);
    assert_eq!(geometry.w, 562);
    // Four rows, each a 22 px title band, one 48 px cell line, then 10 px gaps.
    assert_eq!(geometry.rows.len(), 4);
    assert_eq!(geometry.h, 14 + 4 * (18 + 4 + 48) + 3 * 10 + 14);
}

#[test]
fn a_2x2_tile_spans_two_cells_and_one_gap() {
    let mut layout = SwitcherLayout::default_layout();
    layout.set_row_height(2, 2).expect("height 2 fits");
    layout.place(2, (0, 0), (2, 2), app("com.a")).expect("fits");
    let geometry = layout.geometry(RowFilter::All);
    let tile = geometry.rows[1].tiles[0];
    assert_eq!(tile.w, 2 * 48 + 6);
    assert_eq!(tile.h, 2 * 48 + 6);
}

#[test]
fn titles_hidden_removes_title_bands() {
    let mut layout = SwitcherLayout::default_layout();
    let shown = layout.geometry(RowFilter::All);
    layout.set_titles(Visibility::Hidden).expect("never fails");
    let hidden = layout.geometry(RowFilter::All);
    assert!(hidden.rows.iter().all(|row| row.title.is_none()));
    assert_eq!(shown.h - hidden.h, 4 * (TITLE_H + 4));
}

#[test]
fn hidden_rows_leave_the_enabled_geometry() {
    let mut layout = SwitcherLayout::default_layout();
    layout
        .set_row_enabled(3, Visibility::Hidden)
        .expect("row 3 exists");
    let enabled = layout.geometry(RowFilter::Enabled);
    assert_eq!(enabled.rows.len(), 3);
    assert_eq!(layout.geometry(RowFilter::All).rows.len(), 4);
}

#[test]
fn fill_adds_1x1_slots_only_in_free_cells() {
    let layout = SwitcherLayout {
        columns: 4,
        rows: vec![Row {
            id: 1,
            kind: RowKind::Windows,
            name: String::new(),
            enabled: true,
            height: 1,
            fill: true,
            block: Vec::new(),
            when: Vec::new(),
            tiles: vec![Tile {
                col: 0,
                line: 0,
                w: 2,
                h: 1,
                content: TileContent::Slot,
                locked: false,
                tint: None,
            }],
            locked: false,
            windows: WindowsMode::PerApp,
            align: RowAlign::Centre,
            clipboard_rows: DEFAULT_CLIPBOARD_ROWS,
            clipboard_mode: ClipboardSectionMode::List,
            clipboard_pinned_only: false,
            clipboard_show_contents: false,
        }],
        ..SwitcherLayout::default_layout()
    };
    let tiles = layout.effective_tiles(&layout.rows[0]);
    let free: Vec<(u8, u8)> = tiles[1..]
        .iter()
        .map(|tile| (tile.col, tile.line))
        .collect();
    assert_eq!(free, vec![(2, 0), (3, 0)]);
}

#[test]
fn automatic_entries_fill_slots_in_line_then_col_order() {
    let mut layout = SwitcherLayout::default_layout();
    layout.set_columns(4).expect("4 columns fit");
    layout.rows.retain(|row| row.kind == RowKind::Windows);
    layout.rows[0].fill = false;
    layout.rows[0].tiles = vec![
        Tile {
            col: 2,
            line: 0,
            w: 1,
            h: 1,
            content: TileContent::Slot,
            locked: false,
            tint: None,
        },
        Tile {
            col: 0,
            line: 0,
            w: 1,
            h: 1,
            content: TileContent::Slot,
            locked: false,
            tint: None,
        },
    ];
    let view = layout.view(&sources_with_windows(&["com.a", "com.b", "com.c"]));
    let row = &view.rows[0];
    // Two slots, three windows: the first two in reading order fill, the third is dropped.
    assert_eq!(row.tiles.len(), 2);
    let left = row
        .tiles
        .iter()
        .find(|tile| tile.rect.x == 14)
        .expect("left slot");
    assert_eq!(left.entry, ViewEntry::Window(window(1, "com.a")));
    let right = row
        .tiles
        .iter()
        .find(|tile| tile.rect.x != 14)
        .expect("right slot");
    assert_eq!(right.entry, ViewEntry::Window(window(2, "com.b")));
}

#[test]
fn overlapping_tiles_are_rejected() {
    let mut layout = SwitcherLayout::default_layout();
    layout
        .place(2, (0, 0), (1, 1), app("com.a"))
        .expect("first tile fits");
    assert_eq!(
        layout.place(2, (0, 0), (1, 1), app("com.b")),
        Err(LayoutError::TileOverlap)
    );
}

#[test]
fn a_tile_outside_its_row_is_rejected() {
    let mut layout = SwitcherLayout::default_layout();
    assert_eq!(
        layout.place(2, (9, 0), (2, 1), app("com.a")),
        Err(LayoutError::TileOutsideRow)
    );
}

#[test]
fn a_slot_in_a_list_and_an_item_in_an_automatic_row_are_rejected() {
    let mut layout = SwitcherLayout::default_layout();
    assert_eq!(
        layout.place(2, (0, 0), (1, 1), TileContent::Slot),
        Err(LayoutError::SlotInList)
    );
    assert_eq!(
        layout.place(1, (0, 0), (1, 1), app("com.a")),
        Err(LayoutError::ItemInAutomaticRow)
    );
}

#[test]
fn failed_edit_leaves_layout_unchanged() {
    let mut layout = SwitcherLayout::default_layout();
    layout.place(2, (0, 0), (1, 1), app("com.a")).expect("fits");
    let before = layout.clone();
    assert!(layout.place(2, (0, 0), (1, 1), app("com.b")).is_err());
    assert!(layout.set_columns(3).is_err());
    assert_eq!(layout, before);
}

#[test]
fn shrinking_row_or_columns_that_would_cut_a_tile_fails() {
    let mut layout = SwitcherLayout::default_layout();
    layout.set_row_height(2, 2).expect("fits");
    layout.place(2, (0, 1), (1, 1), app("com.a")).expect("fits");
    assert_eq!(
        layout.set_row_height(2, 1),
        Err(LayoutError::TileOutsideRow)
    );
    layout.place(2, (9, 0), (1, 1), app("com.b")).expect("fits");
    assert_eq!(layout.set_columns(9), Err(LayoutError::TileOutsideRow));
    assert_eq!(layout.columns, 10);
}

#[test]
fn move_tile_between_lists_and_reject_into_auto_row() {
    let mut layout = SwitcherLayout::default_layout();
    let second_list = layout.add_row(RowKind::List).expect("room for a list");
    layout.place(2, (0, 0), (1, 1), app("com.a")).expect("fits");
    layout
        .move_tile(2, 0, second_list, (1, 0))
        .expect("list to list");
    let moved = &layout
        .rows
        .iter()
        .find(|row| row.id == second_list)
        .expect("row")
        .tiles;
    assert_eq!(moved.len(), 1);
    assert_eq!((moved[0].col, moved[0].line), (1, 0));

    let before = layout.clone();
    assert_eq!(
        layout.move_tile(second_list, 0, 1, (0, 0)),
        Err(LayoutError::ItemInAutomaticRow)
    );
    assert_eq!(layout, before);
}

#[test]
fn never_show_and_block_remove_apps_from_view() {
    let mut layout = SwitcherLayout::default_layout();
    layout
        .set_never_show("com.x", Membership::Listed)
        .expect("fits");
    layout
        .set_blocked(1, "com.w", Membership::Listed)
        .expect("automatic row");
    let view = layout.view(&sources_with_windows(&["com.x", "com.w", "com.k"]));
    let shown: Vec<&ViewEntry> = view.rows[0].tiles.iter().map(|tile| &tile.entry).collect();
    assert_eq!(shown, vec![&ViewEntry::Window(window(3, "com.k"))]);
}

#[test]
fn selection_follows_the_pointer_to_the_nearest_tile() {
    let layout = SwitcherLayout::default_layout();
    let view = layout.view(&sources_with_windows(&["com.a", "com.b"]));
    let mut selection = CanvasSelection::open(view);
    // Tile one spans x 14..62 and tile two 68..116. The pointer starts on tile one.
    assert_eq!(
        selection.selection(),
        Some(&ViewEntry::Window(window(1, "com.a")))
    );
    // 14 counts is 31.5 px at 2.25 px per count: x lands on tile two.
    assert!(selection.motion(14, 0));
    assert_eq!(
        selection.selection(),
        Some(&ViewEntry::Window(window(2, "com.b")))
    );
    // Back past the gap and onto tile one, with no stale selection on the way.
    assert!(selection.motion(-20, 0));
    assert_eq!(
        selection.selection(),
        Some(&ViewEntry::Window(window(1, "com.a")))
    );
}

#[test]
fn slow_movement_adds_up_across_reports() {
    let layout = SwitcherLayout::default_layout();
    let view = layout.view(&sources_with_windows(&["com.a", "com.b"]));
    let mut selection = CanvasSelection::open(view);
    // One count is a fraction of a pixel; a hundred of them must still cross a tile.
    let mut changed = false;
    for _ in 0..40 {
        changed |= selection.motion(1, 0);
    }
    assert!(
        changed,
        "forty single counts move the selection to tile two"
    );
}

#[test]
fn from_legacy_puts_pinned_apps_in_the_list_row() {
    let pinned = vec!["com.a".to_owned(), "com.b".to_owned()];
    let rules = SwitcherRowRules {
        never_show: vec!["com.x".to_owned()],
        ..SwitcherRowRules::default()
    };
    let layout = SwitcherLayout::from_legacy(&pinned, &rules);
    let list = layout
        .rows
        .iter()
        .find(|row| row.kind == RowKind::List)
        .expect("list");
    assert_eq!(list.tiles.len(), 2);
    assert_eq!(list.tiles[1].content, app("com.b"));
    assert_eq!(layout.never_show, vec!["com.x".to_owned()]);
    layout.validate().expect("the layout is valid");
}

#[test]
fn place_first_free_reads_left_to_right_then_stops_when_full() {
    let mut layout = SwitcherLayout::default_layout();
    assert_eq!(layout.place_first_free(2, app("com.a")), Ok((0, 0)));
    assert_eq!(layout.place_first_free(2, app("com.b")), Ok((1, 0)));
    for _ in 2..10 {
        layout.place_first_free(2, app("com.z")).expect("room left");
    }
    assert_eq!(
        layout.place_first_free(2, app("com.y")),
        Err(LayoutError::NoFreeCell)
    );
}

#[test]
fn rows_lists_and_names_are_limited() {
    let mut layout = SwitcherLayout::default_layout();
    assert_eq!(
        layout.add_row(RowKind::Recent),
        Err(LayoutError::DuplicateAutomaticKind)
    );
    layout
        .remove_row(4)
        .expect("drop most used to make room for rows");
    for _ in 0..4 {
        layout.add_row(RowKind::List).expect("up to five lists");
    }
    assert_eq!(
        layout.add_row(RowKind::List),
        Err(LayoutError::TooManyLists)
    );
    assert_eq!(layout.rename_row(2, "   "), Err(LayoutError::NameLength));
    assert_eq!(
        layout.rename_row(2, &"x".repeat(33)),
        Err(LayoutError::NameLength)
    );
    assert_eq!(layout.rename_row(1, "Work"), Err(LayoutError::NotList));
    assert_eq!(layout.remove_row(99), Err(LayoutError::UnknownRow));
}

#[test]
fn default_layout_validates_and_is_the_default() {
    let layout = SwitcherLayout::default_layout();
    layout.validate().expect("the layout is valid");
    assert!(layout.is_default());
    assert_eq!(SwitcherLayout::default(), layout);
}

#[test]
fn toml_round_trip_keeps_the_layout() {
    let mut layout = SwitcherLayout::default_layout();
    layout.set_cell(CellSize::Xl).expect("fits");
    layout.place(2, (0, 0), (2, 1), app("com.a")).expect("fits");
    let text = toml::to_string(&layout).expect("serialize");
    let back: SwitcherLayout = toml::from_str(&text).expect("parse");
    assert_eq!(back, layout);
}

#[test]
fn a_row_cannot_shrink_below_its_lowest_tile() {
    let mut layout = SwitcherLayout::default_layout();
    layout.set_row_height(2, 3).expect("fits");
    layout.place(2, (0, 2), (1, 1), app("com.a")).expect("fits");
    let row = layout.rows.iter().find(|row| row.id == 2).expect("row");
    assert_eq!(row.min_height(), 3);
    assert_eq!(layout.rows[0].min_height(), 1);
}

#[test]
fn growing_a_tile_pushes_its_neighbour_along() {
    let mut layout = SwitcherLayout::default_layout();
    layout.place(2, (0, 0), (1, 1), app("com.a")).expect("fits");
    layout.place(2, (1, 0), (1, 1), app("com.b")).expect("fits");
    layout
        .resize_tile(2, 0, 2, 1)
        .expect("the neighbour moves out of the way");
    let row = layout.rows.iter().find(|row| row.id == 2).expect("row");
    assert_eq!(
        (row.tiles[0].col, row.tiles[0].line),
        (0, 0),
        "the anchor stays put"
    );
    assert_eq!(
        (row.tiles[1].col, row.tiles[1].line),
        (2, 0),
        "the neighbour slides right"
    );
    assert_eq!(
        row.tiles[1].content,
        app("com.b"),
        "order and content are kept"
    );
}

#[test]
fn a_pushed_tile_wraps_to_the_next_line_and_the_row_grows() {
    let mut layout = SwitcherLayout::default_layout();
    layout.set_columns(4).expect("fits");
    layout.place(2, (0, 0), (3, 1), app("com.a")).expect("fits");
    layout.place(2, (3, 0), (1, 1), app("com.b")).expect("fits");
    layout.resize_tile(2, 0, 4, 1).expect("the neighbour wraps");
    let row = layout.rows.iter().find(|row| row.id == 2).expect("row");
    assert_eq!((row.tiles[1].col, row.tiles[1].line), (0, 1));
    assert_eq!(row.height, 2);
}

#[test]
fn a_resize_with_no_room_leaves_the_layout_unchanged() {
    let mut layout = SwitcherLayout::default_layout();
    layout.set_columns(4).expect("fits");
    layout
        .set_row_height(2, MAX_ROW_HEIGHT)
        .expect("tallest row");
    for col in 0..4 {
        for line in 0..MAX_ROW_HEIGHT {
            layout
                .place(2, (col, line), (1, 1), app("com.x"))
                .expect("a full row");
        }
    }
    let before = layout.clone();
    assert_eq!(layout.resize_tile(2, 0, 2, 1), Err(LayoutError::NoRoom));
    assert_eq!(layout, before);
}

#[test]
fn reflow_is_stable_on_a_valid_layout() {
    let mut layout = SwitcherLayout::default_layout();
    layout.place(2, (0, 0), (2, 1), app("com.a")).expect("fits");
    layout.place(2, (2, 0), (1, 1), app("com.b")).expect("fits");
    let before = layout.clone();
    layout.resize_tile(2, 0, 2, 1).expect("same size");
    assert_eq!(layout, before);
}

#[test]
fn moving_a_tile_onto_another_pushes_it_aside() {
    let mut layout = SwitcherLayout::default_layout();
    layout.place(2, (0, 0), (1, 1), app("com.a")).expect("fits");
    layout.place(2, (4, 0), (1, 1), app("com.b")).expect("fits");
    let list = layout.add_row(RowKind::List).expect("room");
    layout
        .place(list, (0, 0), (1, 1), app("com.c"))
        .expect("fits");
    layout
        .move_tile(list, 0, 2, (0, 0))
        .expect("the moved tile lands on a");
    let row = layout.rows.iter().find(|row| row.id == 2).expect("row");
    assert_eq!(row.tiles.len(), 3);
    let at = |id: &str| {
        row.tiles
            .iter()
            .find(|tile| tile.content == app(id))
            .expect("kept")
    };
    assert_eq!(
        (at("com.c").col, at("com.c").line),
        (0, 0),
        "the moved tile takes the spot"
    );
    assert_eq!(
        (at("com.a").col, at("com.a").line),
        (1, 0),
        "the displaced tile slides right"
    );
    layout.validate().unwrap();
}

#[test]
fn dropping_on_a_filled_cell_takes_the_next_free_one_and_moves_nothing() {
    let mut layout = SwitcherLayout::default_layout();
    layout.place(2, (0, 0), (1, 1), app("com.a")).expect("fits");
    layout
        .drop_tile(2, (0, 0), app("com.b"))
        .expect("the drop lands");
    let row = layout.rows.iter().find(|row| row.id == 2).expect("row");
    let at = |id: &str| {
        row.tiles
            .iter()
            .find(|tile| tile.content == app(id))
            .expect("kept")
    };
    assert_eq!((at("com.a").col, at("com.a").line), (0, 0));
    assert_eq!((at("com.b").col, at("com.b").line), (1, 0));
    assert_eq!(layout.validate(), Ok(()));
}

#[test]
fn a_resize_leaves_tiles_it_does_not_touch_in_place() {
    let mut layout = SwitcherLayout::default_layout();
    layout.set_columns(10).expect("fits");
    layout.place(2, (0, 0), (1, 1), app("com.a")).expect("fits");
    layout.place(2, (4, 0), (1, 1), app("com.b")).expect("fits");
    layout.place(2, (9, 0), (1, 1), app("com.c")).expect("fits");
    layout
        .resize_tile(2, 0, 2, 1)
        .expect("the neighbour slides");
    let row = layout.rows.iter().find(|row| row.id == 2).expect("row");
    let at = |id: &str| {
        row.tiles
            .iter()
            .find(|tile| tile.content == app(id))
            .expect("kept")
    };
    assert_eq!(
        (at("com.b").col, at("com.b").line),
        (4, 0),
        "a far tile does not move"
    );
    assert_eq!(
        (at("com.c").col, at("com.c").line),
        (9, 0),
        "a far tile does not move"
    );
}

#[test]
fn fit_fill_fills_the_share_of_the_tighter_axis_and_may_exceed_one() {
    // A 400 x 200 layout on a 1000 x 1000 area: width is the tighter axis.
    let fill = view::fit_fill(400, 200, 1000.0, 1000.0);
    let expected = MAX_USABLE_SHARE * 1000.0 / logical_px(400);
    assert!(fill.scale > 1.0, "fill grows past the layout's own size");
    assert!((fill.scale - expected).abs() < 1.0e-6);
    assert!(fill.capped);
    // A tall layout is limited by height instead.
    let tall = view::fit_fill(200, 400, 1000.0, 1000.0);
    assert!((tall.scale - expected).abs() < 1.0e-6);
    // fit() on the same input still never exceeds 1.0.
    let plain = view::fit(400, 200, 1000.0, 1000.0);
    assert!((plain.scale - 1.0).abs() < f32::EPSILON);
    assert!(!plain.capped);
}

#[test]
fn set_presentation_changes_it_and_setting_back_restores_it() {
    let mut layout = SwitcherLayout::default_layout();
    let before = layout.presentation;
    assert_eq!(before, Presentation::Card);
    layout
        .set_presentation(Presentation::FullScreen)
        .expect("always fits");
    assert_eq!(layout.presentation, Presentation::FullScreen);
    layout.set_presentation(before).expect("always fits");
    assert_eq!(layout.presentation, before);
}

fn context_layout() -> SwitcherLayout {
    let mut layout = SwitcherLayout::default_layout();
    let arc = layout.add_row(RowKind::List).expect("a list fits");
    layout
        .set_row_when(arc, vec!["company.thebrowser.Browser".to_owned()])
        .expect("a list takes apps");
    layout
}

fn row_ids(layout: &SwitcherLayout) -> Vec<u16> {
    layout.rows.iter().map(|row| row.id).collect()
}

#[test]
fn for_context_keeps_unconditional_and_matching_rows() {
    let layout = context_layout();
    let ids = row_ids(&layout);
    let inside = layout.for_context(Some("company.thebrowser.Browser"));
    assert_eq!(row_ids(&inside), ids);
    let outside = layout.for_context(Some("com.apple.finder"));
    assert_eq!(row_ids(&outside), ids[..ids.len() - 1]);
}

#[test]
fn for_context_without_frontmost_drops_every_conditional_row() {
    let layout = context_layout();
    let ids = row_ids(&layout);
    assert_eq!(row_ids(&layout.for_context(None)), ids[..ids.len() - 1]);
}

#[test]
fn set_row_when_rejects_a_non_list_row() {
    let mut layout = SwitcherLayout::default_layout();
    assert_eq!(
        layout.set_row_when(1, vec!["a".to_owned()]),
        Err(LayoutError::NotList)
    );
    assert!(layout.rows[0].when.is_empty());
}

#[test]
fn the_overlay_view_hides_context_rows_but_the_designer_shows_them() {
    let mut layout = context_layout();
    layout
        .place(2, (0, 0), (1, 1), app("com.pinned"))
        .expect("fits");
    layout
        .place(5, (0, 0), (1, 1), app("com.arc.tool"))
        .expect("fits");
    let mut sources = SwitcherSources::sample();
    assert_eq!(layout.view(&sources).rows.len(), 4);
    assert_eq!(layout.view_for_designer(&sources).rows.len(), 5);
    sources.frontmost = Some("company.thebrowser.Browser".to_owned());
    assert_eq!(layout.view(&sources).rows.len(), 5);
}

#[test]
fn view_copies_the_dock_badges() {
    let mut sources = sources_with_windows(&["a"]);
    sources
        .badges
        .insert("Telegram".to_owned(), "51".to_owned());
    let view = SwitcherLayout::default_layout().view(&sources);
    assert_eq!(view.badges, sources.badges);
}

fn clock_layout() -> SwitcherLayout {
    let mut layout = SwitcherLayout::default_layout();
    layout.set_row_height(2, 2).expect("height 2 fits");
    layout
        .place(
            2,
            (0, 0),
            (2, 2),
            TileContent::Widget(Widget::Clock(ClockStyle::H24)),
        )
        .expect("fits");
    layout
        .place(2, (2, 0), (2, 2), TileContent::Widget(Widget::Cpu))
        .expect("fits");
    layout
}

fn fresh(text: &str) -> Reading {
    Reading {
        primary: text.to_owned(),
        freshness: Freshness::Fresh,
        ..Reading::default()
    }
}

#[test]
fn a_widget_tile_shows_its_reading_or_waits() {
    let layout = clock_layout();
    let mut sources = SwitcherSources::default();
    let view = layout.view(&sources);
    let row = view
        .rows
        .iter()
        .find(|row| row.id == 2)
        .expect("pinned row");
    let ViewEntry::Widget(waiting) = &row.tiles[1].entry else {
        panic!("a widget tile");
    };
    assert_eq!(waiting.reading.freshness, Freshness::Waiting);
    sources.readings.insert(Widget::Cpu, fresh("37%"));
    let view = layout.view(&sources);
    let row = view
        .rows
        .iter()
        .find(|row| row.id == 2)
        .expect("pinned row");
    let ViewEntry::Widget(shown) = &row.tiles[1].entry else {
        panic!("a widget tile");
    };
    assert_eq!(shown.reading.primary, "37%");
}

#[test]
fn widgets_lists_each_distinct_widget_once() {
    let mut layout = clock_layout();
    layout
        .place(2, (4, 0), (2, 2), TileContent::Widget(Widget::Cpu))
        .expect("fits");
    let view = layout.view(&SwitcherSources::default());
    assert_eq!(
        view.widgets(),
        vec![Widget::Clock(ClockStyle::H24), Widget::Cpu]
    );
    assert!(
        SwitcherLayout::default_layout()
            .view(&SwitcherSources::default())
            .widgets()
            .is_empty()
    );
}

#[test]
fn set_readings_reports_only_real_changes() {
    let mut view = clock_layout().view(&SwitcherSources::default());
    let mut readings = BTreeMap::new();
    readings.insert(Widget::Cpu, fresh("37%"));
    assert!(view.set_readings(&readings));
    assert!(!view.set_readings(&readings));
    readings.insert(Widget::Cpu, fresh("38%"));
    assert!(view.set_readings(&readings));
    assert!(!view.set_readings(&BTreeMap::new()));
}

#[test]
fn widgets_belong_in_list_rows_only() {
    let mut layout = SwitcherLayout::default_layout();
    layout.rows[0].tiles.push(Tile {
        col: 0,
        line: 0,
        w: 1,
        h: 1,
        content: TileContent::Widget(Widget::Cpu),
        locked: false,
        tint: None,
    });
    assert_eq!(layout.validate(), Err(LayoutError::ItemInAutomaticRow));
}

#[test]
fn a_script_widget_needs_a_command_and_a_sane_interval() {
    let script = |command: &str, every_s: u16| {
        let mut layout = SwitcherLayout::default_layout();
        layout.rows[1].tiles.push(Tile {
            col: 0,
            line: 0,
            w: 1,
            h: 1,
            content: TileContent::Widget(Widget::Script(ScriptWidget {
                command: command.to_owned(),
                every_s,
                title: "t".to_owned(),
                on_choose: String::new(),
            })),
            locked: false,
            tint: None,
        });
        layout.validate()
    };
    assert_eq!(script("date", 5), Ok(()));
    assert_eq!(script("date", 2), Ok(()));
    assert_eq!(script("date", 3600), Ok(()));
    assert_eq!(script("date", 1), Err(LayoutError::Script));
    assert_eq!(script("date", 3601), Err(LayoutError::Script));
    assert_eq!(script("  ", 5), Err(LayoutError::Script));
}

#[test]
fn widget_intervals_are_fixed_per_kind() {
    assert_eq!(Widget::Clock(ClockStyle::H12).interval().as_secs(), 1);
    assert_eq!(Widget::Storage.interval().as_secs(), 60);
    assert_eq!(Widget::DeviceBattery.interval().as_secs(), 30);
}

#[test]
fn a_widget_is_placed_one_by_one_and_pushes_nothing() {
    let mut layout = SwitcherLayout::default_layout();
    layout
        .place_first_free(2, TileContent::Widget(Widget::Cpu))
        .expect("fits");
    layout
        .place_first_free(2, TileContent::Widget(Widget::Network))
        .expect("fits");
    assert_eq!(layout.rows[1].height, 1);
    for tile in &layout.rows[1].tiles {
        assert_eq!((tile.w, tile.h), (1, 1));
    }
    let before = layout.rows[1].tiles.clone();
    layout
        .drop_tile(2, (0, 0), TileContent::Widget(Widget::Memory))
        .expect("lands in a free cell");
    let row = &layout.rows[1];
    assert_eq!(row.tiles[..2], before[..]);
    let dropped = &row.tiles[2];
    assert_eq!(
        (dropped.col, dropped.line, dropped.w, dropped.h),
        (2, 0, 1, 1)
    );
    assert_eq!(layout.validate(), Ok(()));
}

#[test]
fn a_drop_into_a_full_row_adds_a_line_then_reports_no_free_cell() {
    let mut layout = SwitcherLayout::default_layout();
    let columns = usize::from(layout.columns);
    for _ in 0..columns {
        layout.drop_tile(2, (0, 0), app("com.z")).expect("fits");
    }
    assert_eq!(layout.rows[1].height, 1);
    layout.drop_tile(2, (0, 0), app("com.y")).expect("new line");
    assert_eq!(layout.rows[1].height, 2);
    assert_eq!(
        layout.rows[1].tiles.last().map(|t| (t.col, t.line)),
        Some((0, 1))
    );
    while layout.rows[1].height < MAX_ROW_HEIGHT
        || layout.rows[1].tiles.len() < columns * usize::from(MAX_ROW_HEIGHT)
    {
        if layout.drop_tile(2, (0, 0), app("com.x")).is_err() {
            break;
        }
    }
    let before = layout.clone();
    assert_eq!(
        layout.drop_tile(2, (0, 0), app("com.w")),
        Err(LayoutError::NoFreeCell)
    );
    assert_eq!(layout, before);
}

fn locked_layout() -> SwitcherLayout {
    let mut layout = SwitcherLayout::default_layout();
    layout.place(2, (0, 0), (1, 1), app("com.a")).expect("fits");
    layout.place(2, (3, 0), (1, 1), app("com.b")).expect("fits");
    layout.set_tile_locked(2, 0, true).expect("locks");
    layout
}

#[test]
fn a_locked_tile_never_moves_under_reflow() {
    let mut layout = locked_layout();
    layout
        .resize_tile(2, 1, 2, 1)
        .expect("the unlocked tile resizes");
    assert_eq!(
        (layout.rows[1].tiles[0].col, layout.rows[1].tiles[0].line),
        (0, 0)
    );
    let before = layout.clone();
    assert_eq!(layout.resize_tile(2, 0, 2, 1), Err(LayoutError::Locked));
    assert_eq!(layout.remove_tile(2, 0), Err(LayoutError::Locked));
    assert_eq!(layout, before);
}

#[test]
fn landing_on_a_locked_tile_is_refused() {
    let mut layout = locked_layout();
    assert_eq!(layout.move_tile(2, 1, 2, (0, 0)), Err(LayoutError::Locked));
    assert_eq!(layout.move_tile(2, 0, 2, (5, 0)), Err(LayoutError::Locked));
    assert_eq!(
        layout.drop_tile(2, (0, 0), app("com.c")),
        Err(LayoutError::Locked)
    );
    assert_eq!(layout.set_columns(4), Ok(()));
    layout.set_tile_locked(2, 1, true).expect("locks");
    assert_eq!(layout.set_columns(3), Err(LayoutError::Locked));
}

#[test]
fn a_locked_row_holds_all_its_tiles() {
    let mut layout = SwitcherLayout::default_layout();
    layout.place(2, (0, 0), (1, 1), app("com.a")).expect("fits");
    layout.set_row_locked(2, true).expect("locks");
    assert_eq!(layout.remove_tile(2, 0), Err(LayoutError::Locked));
    assert_eq!(layout.move_tile(2, 0, 2, (1, 0)), Err(LayoutError::Locked));
    assert_eq!(layout.insert_line(2, 0), Err(LayoutError::Locked));
}

#[test]
fn locked_false_is_left_out_of_the_stored_layout() {
    let mut layout = locked_layout();
    let body = toml::to_string(&layout).expect("serializes");
    assert_eq!(body.matches("locked").count(), 1);
    layout.set_tile_locked(2, 0, false).expect("unlocks");
    assert!(
        !toml::to_string(&layout)
            .expect("serializes")
            .contains("locked")
    );
    let back: SwitcherLayout = toml::from_str(&body).expect("parses");
    assert!(back.rows[1].tiles[0].locked);
}

#[test]
fn inserting_a_line_shifts_tiles_down() {
    let mut layout = SwitcherLayout::default_layout();
    layout.place(2, (0, 0), (1, 1), app("com.a")).expect("fits");
    layout.insert_line(2, 1).expect("appends a line");
    layout.place(2, (0, 1), (1, 1), app("com.b")).expect("fits");
    layout.insert_line(2, 1).expect("inserts");
    assert_eq!(layout.rows[1].height, 3);
    assert_eq!(
        (layout.rows[1].tiles[0].line, layout.rows[1].tiles[1].line),
        (0, 2)
    );
    assert_eq!(layout.insert_line(2, 9), Err(LayoutError::UnknownLine));
}

#[test]
fn removing_a_non_empty_line_is_refused() {
    let mut layout = SwitcherLayout::default_layout();
    layout.place(2, (0, 0), (1, 1), app("com.a")).expect("fits");
    assert_eq!(layout.remove_line(2, 0), Err(LayoutError::LineNotEmpty));
    layout.insert_line(2, 1).expect("adds");
    assert_eq!(layout.remove_line(2, 0), Err(LayoutError::LineNotEmpty));
    assert_eq!(layout.remove_line(2, 1), Ok(()));
    assert_eq!(layout.remove_line(2, 5), Err(LayoutError::UnknownLine));
}

#[test]
fn removing_an_empty_line_shifts_tiles_up() {
    let mut layout = SwitcherLayout::default_layout();
    layout.insert_line(2, 0).expect("adds");
    layout.insert_line(2, 0).expect("adds");
    layout.place(2, (0, 2), (1, 1), app("com.a")).expect("fits");
    layout.remove_line(2, 0).expect("removes the empty line");
    assert_eq!(
        (layout.rows[1].height, layout.rows[1].tiles[0].line),
        (2, 1)
    );
}

fn page(name: &str) -> SwitcherPage {
    SwitcherPage {
        name: name.to_owned(),
        layout: SwitcherLayout::default_layout(),
    }
}

#[test]
fn pages_are_limited_and_named() {
    assert_eq!(validate_pages(&[]), Ok(()));
    let five: Vec<SwitcherPage> = (0..MAX_PAGES - 1).map(|n| page(&format!("p{n}"))).collect();
    assert_eq!(validate_pages(&five), Ok(()));
    let six: Vec<SwitcherPage> = (0..MAX_PAGES).map(|n| page(&format!("p{n}"))).collect();
    assert_eq!(validate_pages(&six), Err(LayoutError::TooManyPages));
    assert_eq!(validate_pages(&[page("")]), Err(LayoutError::NameLength));
    let long = "x".repeat(MAX_NAME_CHARS + 1);
    assert_eq!(validate_pages(&[page(&long)]), Err(LayoutError::NameLength));
}

#[test]
fn tabs_reserve_a_band_above_the_first_row() {
    let layout = SwitcherLayout::default_layout();
    let single = layout.geometry(RowFilter::All);
    let paged = layout.geometry_paged(RowFilter::All, 3);
    assert!(single.tabs.is_empty());
    assert_eq!(paged.tabs.len(), 3);
    assert_eq!(paged.h, single.h + TAB_BAND_H);
    assert_eq!(paged.w, single.w);
    for (paged_row, row) in paged.rows.iter().zip(&single.rows) {
        assert_eq!(paged_row.body.y, row.body.y + TAB_BAND_H);
    }
    let first = paged.tabs[0];
    assert!(first.y + first.h < paged.rows[0].body.y);
    assert!(
        paged
            .tabs
            .windows(2)
            .all(|pair| pair[0].x + pair[0].w < pair[1].x)
    );
    let last = paged.tabs[2];
    assert!(last.x + last.w <= paged.w - Metrics::of(Density::Regular).pad);
}

#[test]
fn a_view_with_pages_carries_names_page_and_tabs() {
    let layout = SwitcherLayout::default_layout();
    let names = vec![String::new(), "Work".to_owned()];
    let view = layout.view_page(&SwitcherSources::default(), &names, 1);
    assert_eq!(view.pages, names);
    assert_eq!(view.page, 1);
    assert_eq!(view.tabs.len(), 2);
    let plain = layout.view(&SwitcherSources::default());
    assert!(plain.pages.is_empty() && plain.tabs.is_empty());
}

#[test]
fn the_pointer_reaches_a_tab_and_opens_on_one() {
    let layout = SwitcherLayout::default_layout();
    let names = vec![String::new(), "Work".to_owned()];
    let view = layout.view_page(&sources_with_windows(&["a"]), &names, 0);
    let mut selection = CanvasSelection::open(view.clone());
    assert!(selection.view().cursor.is_some());
    let mut reached = false;
    for _ in 0..40 {
        selection.motion(0, -24);
        if selection.selected_tab().is_some() {
            reached = true;
            break;
        }
    }
    assert!(reached, "moving up must end on a tab");
    assert_eq!(selection.view().cursor, None);
    for _ in 0..40 {
        selection.motion(-24, 0);
    }
    assert_eq!(selection.selected_tab(), Some(0));
    for _ in 0..40 {
        selection.motion(24, 0);
    }
    assert_eq!(selection.selected_tab(), Some(1));
    let opened = CanvasSelection::open_on_tab(view, 1);
    assert_eq!(opened.selected_tab(), Some(1));
    assert!(opened.selection().is_none());
}

fn profile(name: &str) -> SwitcherProfile {
    SwitcherProfile {
        name: name.to_owned(),
        layout: SwitcherLayout::default_layout(),
        pages: Vec::new(),
    }
}

#[test]
fn profiles_are_limited_named_and_unique_ignoring_case() {
    assert_eq!(validate_profiles(&[]), Ok(()));
    let full: Vec<SwitcherProfile> = (0..MAX_PROFILES)
        .map(|n| profile(&format!("p{n}")))
        .collect();
    assert_eq!(validate_profiles(&full), Ok(()));
    let over: Vec<SwitcherProfile> = (0..=MAX_PROFILES)
        .map(|n| profile(&format!("p{n}")))
        .collect();
    assert_eq!(validate_profiles(&over), Err(LayoutError::TooManyProfiles));
    assert_eq!(
        validate_profiles(&[profile("")]),
        Err(LayoutError::ProfileNameLength)
    );
    let long = "x".repeat(MAX_PROFILE_NAME_CHARS + 1);
    assert_eq!(
        validate_profiles(&[profile(&long)]),
        Err(LayoutError::ProfileNameLength)
    );
    assert_eq!(
        validate_profiles(&[profile("Work"), profile("wORK")]),
        Err(LayoutError::DuplicateProfileName)
    );
}

#[test]
fn a_profile_with_an_invalid_layout_or_page_is_refused() {
    let mut bad = profile("Bad");
    bad.layout.columns = 3;
    assert_eq!(validate_profiles(&[bad]), Err(LayoutError::Columns));
    let mut nameless = profile("Pages");
    nameless.pages = vec![page("")];
    assert_eq!(validate_profiles(&[nameless]), Err(LayoutError::NameLength));
}

fn no_fill_row(tiles: Vec<Tile>, align: RowAlign) -> Row {
    Row {
        id: 1,
        kind: RowKind::MostUsed,
        name: String::new(),
        enabled: true,
        height: 1,
        fill: false,
        block: Vec::new(),
        when: Vec::new(),
        tiles,
        locked: false,
        windows: WindowsMode::PerApp,
        align,
        clipboard_rows: DEFAULT_CLIPBOARD_ROWS,
        clipboard_mode: ClipboardSectionMode::List,
        clipboard_pinned_only: false,
        clipboard_show_contents: false,
    }
}

#[test]
fn clipboard_section_supports_list_and_grid_with_ten_rows() {
    let mut layout = SwitcherLayout::default_layout();
    let row_id = layout
        .add_row(RowKind::Clipboard)
        .expect("add clipboard row");
    layout.set_clipboard_rows(row_id, 10).expect("set 10 rows");
    layout
        .set_clipboard_mode(row_id, ClipboardSectionMode::List)
        .expect("set list");
    let list_geom = layout.geometry(RowFilter::Enabled);
    let list_body = list_geom
        .rows
        .iter()
        .find(|r| r.id == row_id)
        .expect("row")
        .body;
    // Ten rows, then the footer with the item range and Show more.
    assert_eq!(
        list_body.h,
        10 * CLIPBOARD_LIST_ROW_H + 10 * CLIPBOARD_LIST_GAP + CLIPBOARD_FOOTER_H
    );

    layout
        .set_clipboard_mode(row_id, ClipboardSectionMode::Grid)
        .expect("set grid");
    let grid_geom = layout.geometry(RowFilter::Enabled);
    let grid_body = grid_geom
        .rows
        .iter()
        .find(|r| r.id == row_id)
        .expect("row")
        .body;
    assert!(grid_body.h < list_body.h);
    layout.validate().unwrap();
}

fn wide_tile(col: u8, w: u8) -> Tile {
    Tile {
        col,
        line: 0,
        w,
        h: 1,
        content: TileContent::App("a".to_owned()),
        locked: false,
        tint: None,
    }
}

#[test]
fn a_placed_block_is_centred_in_a_no_fill_row() {
    // A 2-cell block at the left of a 10-column row moves 4 cells right.
    let row = no_fill_row(vec![wide_tile(0, 2)], RowAlign::Centre);
    assert_eq!(centring_shift(&row, 10), 4);
}

#[test]
fn start_alignment_and_fill_keep_tiles_where_they_are() {
    let start = no_fill_row(vec![wide_tile(0, 2)], RowAlign::Start);
    assert_eq!(centring_shift(&start, 10), 0);
    let mut filled = no_fill_row(vec![wide_tile(0, 2)], RowAlign::Centre);
    filled.fill = true;
    assert_eq!(centring_shift(&filled, 10), 0);
}

#[test]
fn a_list_row_is_never_centred() {
    let mut row = no_fill_row(vec![wide_tile(0, 2)], RowAlign::Centre);
    row.kind = RowKind::List;
    assert_eq!(centring_shift(&row, 10), 0);
}

#[test]
fn a_centred_tile_keeps_its_place_in_the_row_geometry() {
    let mut layout = SwitcherLayout::default_layout();
    layout.columns = 10;
    layout.rows = vec![no_fill_row(vec![wide_tile(0, 2)], RowAlign::Centre)];
    let geometry = layout.geometry(RowFilter::Enabled);
    let body = geometry.rows[0].body;
    let tile = geometry.rows[0].tiles[0];
    assert_eq!(tile.x - body.x, 4 * (layout.cell.px() + layout.cell.gap()));
}

#[test]
fn density_sets_the_padding_of_the_rows() {
    for density in [Density::Compact, Density::Regular, Density::Roomy] {
        let mut layout = SwitcherLayout::default_layout();
        layout.density = density;
        let geometry = layout.geometry(RowFilter::Enabled);
        let pad = Metrics::of(density).pad;
        assert_eq!(
            geometry.rows[0].body.x, pad,
            "{density:?}: body starts at the pad"
        );
        assert!(
            geometry.w >= 2 * pad,
            "{density:?}: the pad surrounds the body"
        );
    }
    assert!(Metrics::of(Density::Compact).pad < Metrics::of(Density::Regular).pad);
    assert!(Metrics::of(Density::Roomy).pad > Metrics::of(Density::Regular).pad);
}

/// Two layouts that differ in width and height, so each axis of the shared size
/// comes from a different one of them.
fn wide_and_tall() -> (SwitcherLayout, SwitcherLayout) {
    let wide = SwitcherLayout {
        columns: 14,
        ..SwitcherLayout::default_layout()
    };
    let mut tall = SwitcherLayout::default_layout();
    tall.rows[0].height = 4;
    (wide, tall)
}

#[test]
fn shared_size_is_the_per_axis_maximum() {
    let (wide, tall) = wide_and_tall();
    let wide_geometry = wide.geometry_paged(RowFilter::All, 2);
    let tall_geometry = tall.geometry_paged(RowFilter::All, 2);
    assert!(wide_geometry.w > tall_geometry.w);
    assert!(tall_geometry.h > wide_geometry.h);
    let size = shared_size([&wide, &tall], RowFilter::All, 2);
    assert_eq!(
        size,
        CardSize {
            w: wide_geometry.w,
            h: tall_geometry.h,
        }
    );
}

#[test]
fn an_expanded_geometry_is_centred_on_both_axes() {
    let layout = SwitcherLayout::default_layout();
    let before = layout.geometry_paged(RowFilter::All, 2);
    let size = CardSize {
        w: before.w + 40,
        h: before.h + 30,
    };
    let mut after = before.clone();
    after.expand_to(size);
    assert_eq!((after.w, after.h), (size.w, size.h));
    let (dx, dy) = (20, 15);
    for (new, old) in after.rows.iter().zip(&before.rows) {
        assert_eq!(new.body.x, old.body.x + dx);
        assert_eq!(new.body.y, old.body.y + dy);
        assert_eq!(
            new.title.map(|r| (r.x, r.y)),
            old.title.map(|r| (r.x + dx, r.y + dy))
        );
        for (new_tile, old_tile) in new.tiles.iter().zip(&old.tiles) {
            assert_eq!(new_tile.x, old_tile.x + dx);
            assert_eq!(new_tile.y, old_tile.y + dy);
        }
    }
    let pad = Metrics::of(Density::Regular).pad;
    assert_eq!(after.tabs.len(), 2);
    assert_eq!(after.tabs[0].x, pad);
    assert_eq!(after.tabs[0].y, before.tabs[0].y);
    assert!(after.tabs[1].x + after.tabs[1].w <= after.w - pad);
}

#[test]
fn expanded_pages_share_their_size_and_tabs() {
    let (wide, tall) = wide_and_tall();
    let names = vec![String::new(), "Two".to_owned()];
    let size = shared_size([&wide, &tall], RowFilter::Enabled, 2);
    let mut first = wide.view_page(&SwitcherSources::default(), &names, 0);
    let mut second = tall.view_page(&SwitcherSources::default(), &names, 1);
    first.expand_to(size);
    second.expand_to(size);
    assert_eq!((first.w, first.h), (second.w, second.h));
    assert_eq!(first.tabs, second.tabs);
}

#[test]
fn expanding_to_a_smaller_size_changes_nothing() {
    let layout = SwitcherLayout::default_layout();
    let before = layout.geometry_paged(RowFilter::All, 3);
    let mut geometry = before.clone();
    geometry.expand_to(CardSize {
        w: before.w - 1,
        h: 0,
    });
    assert_eq!(geometry, before);

    let names = vec![String::new(), "a".to_owned(), "b".to_owned()];
    let view = layout.view_page(&SwitcherSources::default(), &names, 0);
    let mut expanded = view.clone();
    expanded.expand_to(CardSize { w: 1, h: 1 });
    assert_eq!(expanded, view);
}

#[test]
fn the_view_and_the_geometry_agree_once_expanded() {
    let (mut wide, mut tall) = wide_and_tall();
    wide.place(2, (0, 0), (1, 1), app("com.pinned"))
        .expect("fits");
    tall.place(2, (0, 0), (1, 1), app("com.pinned"))
        .expect("fits");
    let mut sources = SwitcherSources::sample();
    sources.rows.most_used.push(crate::switcher_rows::RowApp {
        app: ForegroundApp::unnamed("com.apple.Preview".to_owned()),
        open: false,
    });
    let names = vec![String::new(), "Two".to_owned()];
    let size = shared_size([&wide, &tall], RowFilter::Enabled, 2);
    let mut geometry = wide.geometry_paged(RowFilter::Enabled, 2);
    geometry.expand_to(size);
    let mut view = wide.view_page(&sources, &names, 0);
    view.expand_to(size);

    assert_eq!((view.w, view.h), (geometry.w, geometry.h));
    assert_eq!(view.tabs, geometry.tabs);
    assert_eq!(view.rows.len(), geometry.rows.len());
    for (row, rows) in view.rows.iter().zip(&geometry.rows) {
        assert_eq!(row.title, rows.title);
        assert_eq!(row.body, rows.body);
        for tile in &row.tiles {
            assert!(rows.tiles.contains(&tile.rect));
        }
    }
}

#[test]
fn overlay_view_drops_empty_rows_while_designer_keeps_them() {
    let mut layout = SwitcherLayout::default_layout();
    assert!(layout.view(&SwitcherSources::default()).rows.is_empty());
    assert_eq!(
        layout
            .view_for_designer(&SwitcherSources::default())
            .rows
            .len(),
        4
    );
    layout
        .place(2, (0, 0), (1, 1), app("com.pinned"))
        .expect("fits");
    let view = layout.view(&sources_with_windows(&["com.a"]));
    let ids: Vec<u16> = view.rows.iter().map(|row| row.id).collect();
    assert_eq!(ids, vec![1, 2]);
}

#[test]
fn filled_automatic_row_centres_fewer_tiles_in_overlay_only() {
    let mut layout = SwitcherLayout::default_layout();
    let src = sources_with_windows(&["com.a", "com.b", "com.c"]);
    let overlay = layout.view(&src);
    let row = &overlay.rows[0];
    assert_eq!(row.tiles.len(), 3);
    let left_gap = row.tiles[0].rect.x - row.body.x;
    let right_edge = row.tiles[2].rect.x + row.tiles[2].rect.w;
    let right_gap = (row.body.x + row.body.w) - right_edge;
    assert_eq!(left_gap, right_gap);
    assert!(left_gap > 0);

    let designer = layout.view_for_designer(&src);
    assert_eq!(designer.rows[0].tiles[0].rect.x, designer.rows[0].body.x);

    layout
        .set_row_align(1, RowAlign::Start)
        .expect("windows row accepts align");
    let left_aligned = layout.view(&src);
    assert_eq!(
        left_aligned.rows[0].tiles[0].rect.x,
        left_aligned.rows[0].body.x
    );
}

#[test]
fn view_entry_selectability_and_selection_skip_readonly_widgets() {
    use crate::binding::{Action, ActionRingEntry, RingAction, StepPx};

    let widget_entry = |widget: Widget| {
        ViewEntry::Widget(WidgetView {
            widget,
            reading: Reading::default(),
        })
    };
    assert!(ViewEntry::Window(window(1, "com.a")).is_selectable());
    assert!(
        ViewEntry::App(crate::switcher_rows::RowApp {
            app: ForegroundApp::unnamed("com.a".to_owned()),
            open: false,
        })
        .is_selectable()
    );
    let ring_action = RingAction::new(Action::LeftClick).expect("valid ring action");
    assert!(ViewEntry::Action(ActionRingEntry::new(ring_action)).is_selectable());
    assert!(widget_entry(Widget::NowPlaying).is_selectable());
    assert!(widget_entry(Widget::KeyboardLayout).is_selectable());
    assert!(
        widget_entry(Widget::Script(ScriptWidget {
            command: "echo hi".to_owned(),
            every_s: 5,
            title: "t".to_owned(),
            on_choose: "open -a Terminal".to_owned(),
        }))
        .is_selectable()
    );
    assert!(
        !widget_entry(Widget::Script(ScriptWidget {
            command: "echo hi".to_owned(),
            every_s: 5,
            title: "t".to_owned(),
            on_choose: String::new(),
        }))
        .is_selectable()
    );
    assert!(!widget_entry(Widget::Clock(ClockStyle::H24)).is_selectable());
    assert!(!widget_entry(Widget::Cpu).is_selectable());
    assert!(!ViewEntry::EmptySlot.is_selectable());

    let mut layout = clock_layout();
    layout
        .place(2, (4, 0), (1, 1), app("com.target"))
        .expect("fits");
    let view = layout.view(&SwitcherSources::default());
    let mut selection = CanvasSelection::open_from(view, StartOn::First);
    assert!(matches!(
        selection.selection(),
        Some(ViewEntry::App(row_app)) if row_app.app.id == "com.target"
    ));
    // Move left onto the Clock/Cpu widgets; selection must stay on the selectable app.
    assert!(!selection.motion_with_step(-48, 0, StepPx::DEFAULT));
    assert!(matches!(
        selection.selection(),
        Some(ViewEntry::App(row_app)) if row_app.app.id == "com.target"
    ));

    // When a view holds only read-only widgets, selection falls back to one of them.
    let readonly_view = clock_layout().view(&SwitcherSources::default());
    let fallback = CanvasSelection::open_from(readonly_view, StartOn::First);
    assert!(matches!(fallback.selection(), Some(ViewEntry::Widget(_))));
}

#[test]
fn motion_with_step_scales_travel_by_step_px() {
    use crate::binding::StepPx;

    let layout = SwitcherLayout::default_layout();
    let view = layout.view(&sources_with_windows(&["com.a", "com.b"]));

    let mut slow = CanvasSelection::open(view.clone());
    let doubled = StepPx::try_from(240).expect("in range");
    assert!(
        !slow.motion_with_step(14, 0, doubled),
        "14 counts is not enough to cross to tile two at doubled step"
    );
    assert!(
        slow.motion_with_step(14, 0, doubled),
        "another 14 counts (28 total) crosses to tile two"
    );
    assert_eq!(
        slow.selection(),
        Some(&ViewEntry::Window(window(2, "com.b")))
    );

    let mut fast = CanvasSelection::open(view);
    let halved = StepPx::try_from(60).expect("in range");
    assert!(
        fast.motion_with_step(7, 0, halved),
        "7 counts crosses to tile two at halved step"
    );
    assert_eq!(
        fast.selection(),
        Some(&ViewEntry::Window(window(2, "com.b")))
    );
}

#[test]
fn edit_methods_set_row_windows_align_full_scale_and_start_on() {
    let mut layout = SwitcherLayout::default_layout();
    layout
        .set_row_windows(1, WindowsMode::PerWindow)
        .expect("windows row");
    assert_eq!(layout.rows[0].windows, WindowsMode::PerWindow);
    let before = layout.clone();
    assert_eq!(
        layout.set_row_windows(3, WindowsMode::PerWindow),
        Err(LayoutError::NotAutomatic)
    );
    assert_eq!(
        layout.set_row_windows(2, WindowsMode::PerWindow),
        Err(LayoutError::NotAutomatic)
    );
    assert_eq!(
        layout.set_row_windows(99, WindowsMode::PerWindow),
        Err(LayoutError::UnknownRow)
    );
    assert_eq!(layout, before);

    layout
        .set_row_align(3, RowAlign::Start)
        .expect("automatic row");
    assert_eq!(layout.rows[2].align, RowAlign::Start);
    assert_eq!(
        layout.set_row_align(2, RowAlign::Start),
        Err(LayoutError::NotAutomatic)
    );

    layout.set_full_scale(FullScale::Fill).expect("always fits");
    assert_eq!(layout.full_scale, FullScale::Fill);
    layout.set_start_on(StartOn::First).expect("always fits");
    assert_eq!(layout.start, StartOn::First);
}

#[test]
fn moving_a_tile_along_a_line_closes_its_gap_and_across_lines_swaps() {
    let mut layout = SwitcherLayout::default_layout();
    let list = layout.add_row(RowKind::List).expect("room for a list");
    let app = |id: &str| TileContent::App(id.to_owned());
    for (cell, id) in [((0, 0), "a"), ((1, 0), "b"), ((2, 0), "c"), ((0, 1), "d")] {
        layout.set_row_height(list, 2).expect("two lines");
        layout.place(list, cell, (1, 1), app(id)).expect("fits");
    }
    let at = |layout: &SwitcherLayout, id: &str| {
        layout
            .rows
            .iter()
            .flat_map(|row| &row.tiles)
            .find(|tile| tile.content == app(id))
            .map(|tile| (tile.col, tile.line))
    };
    layout.move_tile(list, 0, list, (2, 0)).expect("a moves");
    assert_eq!(at(&layout, "b"), Some((0, 0)));
    assert_eq!(at(&layout, "c"), Some((1, 0)));
    assert_eq!(at(&layout, "a"), Some((2, 0)));
    // `a` is last now, `d` sits before it.
    layout.move_tile(list, 3, list, (0, 1)).expect("a moves");
    assert_eq!(at(&layout, "a"), Some((0, 1)));
    assert_eq!(at(&layout, "d"), Some((2, 0)));
}

#[test]
fn overlay_view_retains_clipboard_section_even_when_empty_or_disabled() {
    let mut layout = SwitcherLayout::default_layout();
    let clip_id = layout
        .add_row(RowKind::Clipboard)
        .expect("room for clipboard row");
    let view = layout.view(&SwitcherSources::default());
    let row = view
        .rows
        .iter()
        .find(|row| row.id == clip_id)
        .expect("overlay view must retain enabled Clipboard row");
    assert_eq!(row.kind, RowKind::Clipboard);
    assert!(row.clipboard.is_some());
}

fn clip(id: u64) -> crate::clipboard::ClipSummary {
    crate::clipboard::ClipSummary {
        id,
        kind: crate::clipboard::ClipKind::Text,
        preview: format!("item {id}"),
        direction: crate::clipboard::TextDirection::default(),
        source_app_id: None,
        source_app_name: None,
        first_copied_ms: 0,
        last_copied_ms: 0,
        copy_count: 1,
        byte_size: 6,
        pin_key: None,
        custom_title: None,
        image_size: None,
        file_count: 0,
        swatch: None,
        thumbnail_path: None,
        preview_matches: Vec::new(),
        title_matches: Vec::new(),
        last_used_ms: None,
    }
}

#[test]
fn a_clipboard_section_carries_the_whole_history_to_scroll_through() {
    let mut layout = SwitcherLayout::default_layout();
    let id = layout.add_row(RowKind::Clipboard).expect("room");
    layout.set_clipboard_rows(id, 3).expect("rows");
    let mut sources = SwitcherSources::default();
    sources.clipboard.enabled = true;
    sources.clipboard.items = (1..=40).map(clip).collect();
    sources.clipboard.total_items = 40;
    let view = layout.view(&sources);
    let clip = view
        .rows
        .iter()
        .find(|row| row.id == id)
        .and_then(|row| row.clipboard.as_ref())
        .expect("clipboard section");
    // Three show at once, all forty are there for the scroll.
    assert_eq!((clip.max_items, clip.items.len(), clip.offset), (3, 40, 0));
}

#[test]
fn the_clipboard_page_puts_every_pin_above_the_rest_of_the_history() {
    let mut first = SwitcherLayout::default_layout();
    first.columns = 7;
    let page = SwitcherLayout::clipboard_page(&first, 9, 0);
    assert_eq!(page.columns, 7);
    let rows: Vec<_> = page
        .rows
        .iter()
        .map(|row| {
            (
                row.id,
                row.kind,
                row.clipboard_rows,
                row.clipboard_pinned_only,
            )
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            (CLIPBOARD_PAGE_PINNED_ROW, RowKind::Clipboard, 9, true),
            (
                CLIPBOARD_PAGE_HISTORY_ROW,
                RowKind::Clipboard,
                MAX_CLIPBOARD_ROWS,
                false
            ),
        ]
    );
    // Never stored, so the one-section-per-kind rule of saved layouts does
    // not apply: this page has two Clipboard sections on purpose.
    // Nothing pinned: no empty Pinned section.
    let bare = SwitcherLayout::clipboard_page(&first, 0, 0);
    assert_eq!(bare.rows.len(), 1);
    assert_eq!(bare.rows[0].id, CLIPBOARD_PAGE_HISTORY_ROW);
}

#[test]
fn the_clipboard_page_fills_a_taller_card_and_history_skips_the_pins() {
    let first = SwitcherLayout::default_layout();
    let page = SwitcherLayout::clipboard_page(&first, 2, 0);
    let names = vec![String::new(), String::new()];
    let mut sources = SwitcherSources::default();
    sources.clipboard.enabled = true;
    sources.clipboard.items = (1..=30)
        .map(|id| crate::clipboard::ClipSummary {
            pin_key: (id <= 2).then_some(if id == 1 { 'a' } else { 'b' }),
            ..clip(id)
        })
        .collect();
    let mut view = page.view_page(&sources, &names, 1);
    let before: Vec<_> = view.rows.iter().map(|row| (row.title, row.body)).collect();
    let tall = CardSize {
        w: view.w,
        h: view.h + 400,
    };
    view.finish_clipboard_page(tall);
    let pad = view.tabs[0].y;
    let (pins, history) = (&view.rows[0], &view.rows[1]);
    // Both keep their place at the top; History runs to the bottom edge.
    assert_eq!((pins.title, pins.body), before[0]);
    assert_eq!(history.body.y, before[1].1.y);
    assert_eq!(history.body.y + history.body.h + pad, view.h);
    let pinned: Vec<u64> = pins
        .clipboard
        .as_ref()
        .expect("pins")
        .items
        .iter()
        .map(|i| i.id)
        .collect();
    assert_eq!(pinned, vec![1, 2]);
    let history_items = &history.clipboard.as_ref().expect("history").items;
    assert_eq!(history_items.len(), 28);
    assert!(history_items.iter().all(|item| item.pin_key.is_none()));
}

#[test]
fn the_clipboard_page_takes_a_shorter_card_without_growing_it() {
    let first = SwitcherLayout::default_layout();
    let page = SwitcherLayout::clipboard_page(&first, 0, 0);
    let names = vec![String::new(), String::new()];
    let mut sources = SwitcherSources::default();
    sources.clipboard.enabled = true;
    sources.clipboard.items = (1..=50).map(clip).collect();
    let mut view = page.view_page(&sources, &names, 1);
    let short = CardSize {
        w: view.w,
        h: view.h - 120,
    };
    view.finish_clipboard_page(short);
    assert_eq!(view.h, short.h);
    let history = &view.rows[0];
    assert_eq!(history.body.y + history.body.h + view.tabs[0].y, short.h);
}

#[test]
fn stretch_clipboard_height_extends_history_on_clipboard_page_and_noops_elsewhere() {
    let first = SwitcherLayout::default_layout();
    let page = SwitcherLayout::clipboard_page(&first, 2, 0);
    let names = vec![String::new(), String::new()];
    let mut sources = SwitcherSources::default();
    sources.clipboard.enabled = true;
    sources.clipboard.items = (1..=30)
        .map(|id| crate::clipboard::ClipSummary {
            pin_key: (id <= 2).then_some(if id == 1 { 'a' } else { 'b' }),
            ..clip(id)
        })
        .collect();

    let mut view = page.view_page(&sources, &names, 1);
    view.clipboard_page = Some(1);
    let shared = CardSize {
        w: view.w,
        h: view.h,
    };
    view.finish_clipboard_page(shared);
    let pad = view.tabs[0].y;
    let pins_before = view.rows[0].body;
    let tabs_before = view.tabs.clone();
    let target_h = view.h + 320;

    // Smaller or equal target is a no-op.
    let original_h = view.h;
    view.stretch_clipboard_height(original_h);
    assert_eq!(view.h, original_h);

    // Growing target stretches view.h and History row while leaving Pinned and tabs untouched.
    view.stretch_clipboard_height(target_h);
    assert_eq!(view.h, target_h);
    assert_eq!(view.rows[0].body, pins_before);
    assert_eq!(view.tabs, tabs_before);
    let history = &view.rows[1];
    assert_eq!(history.body.y + history.body.h + pad, target_h);

    // Non-clipboard page is a no-op.
    view.page = 0;
    view.stretch_clipboard_height(target_h + 200);
    assert_eq!(view.h, target_h);
}

#[test]
fn the_clipboard_page_shows_the_unpinned_items_used_last_newest_first() {
    let first = SwitcherLayout::default_layout();
    // Six used items, one of them pinned: four of the five unpinned fit.
    let page = SwitcherLayout::clipboard_page(&first, 1, 9);
    let ids: Vec<u16> = page.rows.iter().map(|row| row.id).collect();
    assert_eq!(
        ids,
        vec![
            CLIPBOARD_PAGE_PINNED_ROW,
            CLIPBOARD_PAGE_RECENT_ROW,
            CLIPBOARD_PAGE_HISTORY_ROW
        ]
    );
    assert_eq!(
        page.rows[1].clipboard_rows,
        u8::try_from(MAX_CLIPBOARD_RECENT_ITEMS).expect("small")
    );
    let names = vec![String::new(), String::new()];
    let mut sources = SwitcherSources::default();
    sources.clipboard.enabled = true;
    sources.clipboard.items = (1..=20)
        .map(|id| crate::clipboard::ClipSummary {
            pin_key: (id == 1).then_some('a'),
            last_used_ms: (id <= 6).then(|| i64::try_from(id).expect("small") * 10),
            ..clip(id)
        })
        .collect();
    let mut view = page.view_page(&sources, &names, 1);
    let size = CardSize {
        w: view.w,
        h: view.h,
    };
    view.finish_clipboard_page(size);
    let recent: Vec<u64> = view
        .rows
        .iter()
        .find(|row| row.id == CLIPBOARD_PAGE_RECENT_ROW)
        .and_then(|row| row.clipboard.as_ref())
        .expect("recent section")
        .items
        .iter()
        .map(|item| item.id)
        .collect();
    // Newest use first; the pinned item 1 and the never-used items stay out.
    assert_eq!(recent, vec![6, 5, 4, 3]);
}

#[test]
fn the_clipboard_page_has_no_recent_section_before_anything_is_used() {
    let page = SwitcherLayout::clipboard_page(&SwitcherLayout::default_layout(), 2, 0);
    assert!(
        page.rows
            .iter()
            .all(|row| row.id != CLIPBOARD_PAGE_RECENT_ROW)
    );
}
