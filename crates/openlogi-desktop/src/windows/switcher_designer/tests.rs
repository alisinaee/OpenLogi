use openlogi_core::switcher_layout::{CellSize, LayoutError, SwitcherLayout, TileContent};

use super::model::{DesignerModel, HISTORY_CAP, Selection};

fn model() -> DesignerModel {
    DesignerModel::new(SwitcherLayout::default_layout())
}

#[test]
fn an_applied_edit_is_one_undo_step() {
    let mut model = model();
    model
        .apply(|layout| layout.set_cell(CellSize::L))
        .expect("fits");
    assert!(model.can_undo());
    assert!(model.undo());
    assert_eq!(model.draft().cell, CellSize::M);
    assert!(!model.can_undo());
}

#[test]
fn a_failed_edit_changes_nothing_and_adds_no_step() {
    let mut model = model();
    let before = model.draft().clone();
    let result = model.apply(|layout| layout.set_columns(3));
    assert_eq!(result, Err(LayoutError::Columns));
    assert_eq!(model.draft(), &before);
    assert!(!model.can_undo());
}

#[test]
fn an_edit_that_changes_nothing_adds_no_step() {
    let mut model = model();
    model
        .apply(|layout| layout.set_cell(CellSize::M))
        .expect("same size");
    assert!(!model.can_undo());
}

#[test]
fn undo_then_redo_restores_the_edit() {
    let mut model = model();
    model.apply(|layout| layout.set_columns(12)).expect("fits");
    let edited = model.draft().clone();
    assert!(model.undo());
    assert_eq!(model.draft().columns, 10);
    assert!(model.redo());
    assert_eq!(model.draft(), &edited);
    assert!(!model.redo());
}

#[test]
fn a_new_edit_clears_the_redo_steps() {
    let mut model = model();
    model.apply(|layout| layout.set_columns(12)).expect("fits");
    model.undo();
    assert!(model.can_redo());
    model
        .apply(|layout| layout.set_cell(CellSize::S))
        .expect("fits");
    assert!(!model.can_redo());
}

#[test]
fn history_keeps_at_most_the_cap() {
    let mut model = model();
    for step in 0..HISTORY_CAP + 50 {
        let cell = if step % 2 == 0 {
            CellSize::S
        } else {
            CellSize::M
        };
        model.apply(|layout| layout.set_cell(cell)).expect("fits");
    }
    let mut undone = 0;
    while model.undo() {
        undone += 1;
    }
    assert_eq!(undone, HISTORY_CAP);
}

#[test]
fn undo_drops_a_selection_whose_tile_is_gone() {
    let mut model = model();
    let list = model
        .draft()
        .rows
        .iter()
        .find(|row| row.kind == openlogi_core::switcher_layout::RowKind::List)
        .map(|row| row.id)
        .expect("a list");
    model
        .apply(|layout| layout.place(list, (0, 0), (1, 1), TileContent::App("com.a".to_owned())))
        .expect("fits");
    model.select(Selection::Tile(list, 0));
    assert!(model.undo());
    assert_eq!(model.selection(), Selection::None);
}

#[test]
fn a_tile_resize_stops_at_its_limit() {
    use super::Gesture;
    let gesture = Gesture::Tile {
        row: 1,
        index: 0,
        base: (1, 1),
        preview: (1, 1),
        max: (3, 2),
        start: (0.0, 0.0),
        px_per_cell: 10.0,
    };
    let Gesture::Tile { preview, .. } = gesture.moved(100.0, 0.0) else {
        unreachable!("a tile gesture stays a tile gesture");
    };
    assert_eq!(preview, (3, 1), "grows to the limit, never past it");
}

#[test]
fn a_row_height_drag_keeps_the_lowest_tile_visible() {
    use super::Gesture;
    let gesture = Gesture::Height {
        row: 2,
        base: 3,
        preview: 3,
        min: 2,
        start_y: 0.0,
        px_per_cell: 10.0,
    };
    let Gesture::Height { preview, .. } = gesture.moved(0.0, -500.0) else {
        unreachable!("a height gesture stays a height gesture");
    };
    assert_eq!(preview, 2, "never shorter than the lowest tile");
    let Gesture::Height { preview, .. } = gesture.moved(0.0, 500.0) else {
        unreachable!("a height gesture stays a height gesture");
    };
    assert_eq!(preview, 6, "never taller than the maximum row height");
}

#[test]
fn a_tile_keeps_its_animation_identity_when_another_tile_moves() {
    use super::tile_key;
    use openlogi_core::switcher_layout::{RowKind, SwitcherLayout, TileContent};
    let mut layout = SwitcherLayout::default_layout();
    let list = layout.add_row(RowKind::List).expect("room for a list");
    let app = |id: &str| TileContent::App(id.to_owned());
    layout
        .place(list, (0, 0), (1, 1), app("com.a"))
        .expect("fits");
    layout
        .place(list, (1, 0), (1, 1), app("com.b"))
        .expect("fits");
    let row = layout.rows.iter().find(|row| row.id == list).expect("list");
    let before = tile_key(row, 1);
    layout
        .move_tile(list, 0, list, (5, 0))
        .expect("com.a moves away");
    let row = layout.rows.iter().find(|row| row.id == list).expect("list");
    assert_eq!(
        tile_key(row, 0),
        before,
        "com.b is the same tile at its new index"
    );
}
