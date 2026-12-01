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

#[test]
fn an_empty_search_matches_every_app_and_a_query_matches_name_or_id() {
    use super::sidebar::app_matches;
    assert!(app_matches("", "com.apple.Safari", "Safari"));
    assert!(
        app_matches("   ", "com.apple.Safari", "Safari"),
        "spaces count as empty"
    );
    assert!(
        app_matches("SAF", "com.apple.Safari", "Safari"),
        "ignores case"
    );
    assert!(
        app_matches("apple.safari", "com.apple.Safari", "Safari"),
        "matches the id"
    );
    assert!(!app_matches("chrome", "com.apple.Safari", "Safari"));
}

#[test]
fn a_picked_app_with_a_bundle_id_is_an_app_tile_and_one_without_is_a_shortcut() {
    use super::{TileContent, picked_app_content};
    use std::path::Path;
    let with_id = picked_app_content(
        Path::new("/Applications/Safari.app"),
        Some("com.apple.Safari".into()),
    );
    assert_eq!(with_id, Some(TileContent::App("com.apple.Safari".into())));
    let without = picked_app_content(Path::new("/Applications/Tool.app"), None);
    assert!(
        matches!(without, Some(TileContent::Action(_))),
        "opens the bundle instead"
    );
    assert_eq!(
        picked_app_content(Path::new("/Users/a/notes.txt"), None),
        None,
        "only .app bundles"
    );
}

#[test]
fn a_blank_command_is_refused_and_a_long_one_gets_a_short_label() {
    use super::{TileContent, command_content};
    assert_eq!(command_content("   "), None);
    let Some(TileContent::Action(entry)) =
        command_content("open ~/Downloads and then some more words")
    else {
        unreachable!("a command makes an action tile");
    };
    assert_eq!(entry.custom_label().map(str::len), Some(24));
}

#[test]
fn undo_restores_the_previous_presentation() {
    use openlogi_core::switcher_layout::Presentation;
    let mut model = model();
    let before = model.draft().presentation;
    model
        .apply(|layout| layout.set_presentation(Presentation::FullScreen))
        .expect("always fits");
    assert_eq!(model.draft().presentation, Presentation::FullScreen);
    assert!(model.undo());
    assert_eq!(model.draft().presentation, before);
}

#[test]
fn page_changes_share_one_history_and_undo_brings_back_a_removed_page() {
    let mut model = model();
    model.add_page("Work".to_owned()).expect("a second page");
    assert_eq!(model.current_page(), 1);
    model
        .apply(|layout| layout.set_columns(12))
        .expect("edits the new page");
    assert_eq!(model.stored().0.columns, 10, "the first page is untouched");
    model.remove_page(1).expect("removes the page");
    assert_eq!(model.page_names().len(), 1);
    assert_eq!(model.current_page(), 0);

    assert!(model.undo());
    assert_eq!(model.page_names(), ["", "Work"]);
    assert_eq!(model.stored().1[0].layout.columns, 12);
    assert!(model.undo());
    assert!(model.undo());
    assert_eq!(model.page_names().len(), 1);
    assert!(!model.can_undo());
}

#[test]
fn pages_are_capped_named_and_the_first_stays_put() {
    use openlogi_core::switcher_layout::MAX_PAGES;
    let mut model = model();
    for number in 1..MAX_PAGES {
        model.add_page(format!("p{number}")).expect("room left");
    }
    assert_eq!(
        model.add_page("one too many".to_owned()),
        Err(LayoutError::TooManyPages)
    );
    assert_eq!(model.page_names().len(), MAX_PAGES);
    assert_eq!(
        model.rename_page(1, String::new()),
        Err(LayoutError::NameLength)
    );
    assert_eq!(model.page_names()[1], "p1");
    assert_eq!(
        model.rename_page(0, "x".to_owned()),
        Err(LayoutError::UnknownPage)
    );
    assert_eq!(model.remove_page(0), Err(LayoutError::UnknownPage));
}

#[test]
fn a_duplicated_page_is_one_undo_step_and_copies_the_layout() {
    let mut model = model();
    model.add_page("Work".to_owned()).expect("a second page");
    model
        .apply(|layout| layout.set_columns(10))
        .expect("edits the page");
    model
        .duplicate_page(1, "Work copy".to_owned())
        .expect("room left");
    assert_eq!(model.page_names(), ["", "Work", "Work copy"]);
    assert_eq!(model.current_page(), 2);
    assert_eq!(model.draft().columns, 10, "the copy keeps the layout");
    assert!(model.undo());
    assert_eq!(model.page_names(), ["", "Work"]);
    assert!(model.redo());
    assert_eq!(model.page_names(), ["", "Work", "Work copy"]);
}

#[test]
fn duplicating_is_refused_past_the_page_cap_or_for_an_unknown_page() {
    use openlogi_core::switcher_layout::MAX_PAGES;
    let mut model = model();
    assert_eq!(
        model.duplicate_page(3, "x".to_owned()),
        Err(LayoutError::UnknownPage)
    );
    for number in 1..MAX_PAGES {
        model.add_page(format!("p{number}")).expect("room left");
    }
    let names = model.page_names().to_vec();
    assert!(model.duplicate_page(0, "full".to_owned()).is_err());
    assert_eq!(model.page_names(), names);
}

#[test]
fn a_moved_page_is_one_undo_step_and_the_first_page_stays_put() {
    let mut model = model();
    model.add_page("A".to_owned()).expect("page");
    model.add_page("B".to_owned()).expect("page");
    assert_eq!(model.current_page(), 2);
    model.move_page(2, 1).expect("moves left");
    assert_eq!(model.page_names(), ["", "B", "A"]);
    assert_eq!(model.current_page(), 1, "the shown page moves with itself");
    assert!(model.undo());
    assert_eq!(model.page_names(), ["", "A", "B"]);
    assert_eq!(model.current_page(), 2);
    assert_eq!(model.move_page(1, 0), Err(LayoutError::UnknownPage));
    assert_eq!(model.move_page(0, 1), Err(LayoutError::UnknownPage));
    assert_eq!(model.move_page(1, 3), Err(LayoutError::UnknownPage));
    assert_eq!(model.page_names(), ["", "A", "B"]);
}

#[test]
fn loading_a_profile_is_one_undo_step() {
    use openlogi_core::switcher_layout::SwitcherPage;
    let mut model = model();
    model.add_page("Work".to_owned()).expect("page");
    let before = model.stored();
    let before_names = model.page_names().to_vec();
    let first = SwitcherLayout {
        columns: 12,
        ..SwitcherLayout::default_layout()
    };
    let extra = vec![
        SwitcherPage {
            name: "Media".to_owned(),
            layout: SwitcherLayout::default_layout(),
        },
        SwitcherPage {
            name: "Play".to_owned(),
            layout: SwitcherLayout::default_layout(),
        },
    ];
    model
        .load_pages(first.clone(), extra)
        .expect("valid profile");
    assert_eq!(model.page_names(), ["", "Media", "Play"]);
    assert_eq!(model.current_page(), 0);
    assert_eq!(model.draft(), &first);
    assert!(model.undo());
    assert_eq!(model.stored(), before, "undo restores the previous draft");
    assert_eq!(model.page_names(), before_names);
    assert!(model.redo());
    assert_eq!(model.draft(), &first);
}

#[test]
fn loading_an_invalid_profile_changes_nothing() {
    let mut model = model();
    let before = model.stored();
    let bad = SwitcherLayout {
        columns: 3,
        ..SwitcherLayout::default_layout()
    };
    assert_eq!(model.load_pages(bad, Vec::new()), Err(LayoutError::Columns));
    assert_eq!(model.stored(), before);
    assert!(!model.can_undo());
}

#[test]
fn add_duplicate_and_load_are_each_one_undo_step() {
    let mut model = model();
    let first = model.stored();
    model.add_page("Two".to_owned()).expect("adds");
    let with_two = model.stored();
    model.duplicate_page(1, "Copy".to_owned()).expect("copies");
    assert_eq!(model.page_names().len(), 3);
    assert_eq!(model.current_page(), 2);
    assert!(model.undo());
    assert_eq!(model.stored(), with_two);
    assert_eq!(model.page_names().len(), 2);
    assert_eq!(model.current_page(), 1);
    assert!(model.undo());
    assert_eq!(model.stored(), first);
    assert_eq!(model.current_page(), 0);
    assert!(!model.can_undo());
}

#[test]
fn loading_pages_then_undo_restores_the_previous_pages() {
    let mut model = model();
    model.add_page("Two".to_owned()).expect("adds");
    let before = model.stored();
    let mut loaded = SwitcherLayout::default_layout();
    loaded.set_cell(CellSize::L).expect("fits");
    model.load_pages(loaded.clone(), Vec::new()).expect("loads");
    assert_eq!(model.page_names().len(), 1);
    assert_eq!(model.draft(), &loaded);
    assert!(model.undo());
    assert_eq!(model.stored(), before);
    assert_eq!(model.page_names().len(), 2);
    assert!(model.redo());
    assert_eq!(model.page_names().len(), 1);
}

mod render {
    use std::time::{Duration, Instant};

    use gpui::{
        AppContext as _, Bounds, MouseButton, Pixels, Size, TestAppContext, VisualTestContext, px,
    };
    use gpui_component::{Theme, ThemeMode};
    use openlogi_core::config::Config;
    use openlogi_core::switcher_layout::{
        Appearance, CellSize, FullScale, Material, Presentation, Rect, RowAlign, RowKind, StartOn,
        SwitcherLayout, Theme as SwitcherTheme, TileContent, WindowsMode,
    };

    use super::super::model::Selection;
    use super::super::sidebar;
    use super::super::{
        DRAG_SLOP, Gesture, HistoryStep, MOTION, Motion, NoticeKind, SIDEBAR_MAX_W, SIDEBAR_MIN_W,
        SidebarTab, StageBackdrop, StageMode, SwitcherDesignerView, drag_has_started, edges,
        magnet_pull, sticky_cell,
    };
    use crate::services::assets::AssetResolver;
    use crate::state::{AppState, Sources};
    use crate::ui::theme;

    fn init_state(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        cx.update(theme::register_builtin_themes);
        cx.update(|cx| {
            let (commands, _receiver) = tokio::sync::mpsc::unbounded_channel();
            let resolver = AssetResolver::new();
            let state = cx.new(|_| {
                AppState::new(Sources::in_memory(Config::ephemeral(), &resolver, commands))
            });
            AppState::set_global(state, cx);
        });
    }

    fn assert_contained(outer: Bounds<Pixels>, inner: Bounds<Pixels>, name: &str) {
        assert!(
            inner.left() >= outer.left() - px(0.5)
                && inner.right() <= outer.right() + px(0.5)
                && inner.top() >= outer.top() - px(0.5)
                && inner.bottom() <= outer.bottom() + px(0.5),
            "{name} ({inner:?}) overflows container ({outer:?})"
        );
    }

    #[test]
    fn a_press_becomes_a_drag_only_after_pointer_travel() {
        let start = (100.0, 100.0);
        assert!(!drag_has_started(start, (100.0 + DRAG_SLOP - 1.0, 100.0)));
        assert!(drag_has_started(start, (100.0 + DRAG_SLOP, 100.0)));
    }

    #[test]
    fn a_held_cell_sticks_past_halfway_and_the_magnet_fades_before_it_lets_go() {
        assert_eq!(sticky_cell(1.55, Some(1), 5), 1);
        assert_eq!(sticky_cell(1.65, Some(1), 5), 2);
        assert!(magnet_pull(0.0) > 0.5);
        assert!(
            magnet_pull(0.4).abs() < 1e-4,
            "no jump when the cell switches"
        );
    }

    #[test]
    fn a_retargeted_slide_keeps_its_place_and_speed() {
        let rect = |x| Rect {
            x,
            y: 0,
            w: 10,
            h: 10,
        };
        let start = Instant::now();
        let mid = start + Duration::from_millis(60);
        let slide = Motion::between(rect(0), rect(100), start);
        let turned = slide.retarget(rect(200), mid);
        assert_eq!(turned.at(mid), slide.at(mid));
        assert!(turned.state(mid).1[0] > 0.0);
        assert_eq!(slide.at(start + MOTION), rect(100));
    }

    #[gpui::test]
    fn dragging_over_a_neighbour_moves_it_live_and_dropping_commits(cx: &mut TestAppContext) {
        init_state(cx);
        let (view, cx) = cx.add_window_view(SwitcherDesignerView::new);
        let list = view.update(cx, |designer, cx| {
            let list = designer
                .draft()
                .rows
                .iter()
                .find(|row| row.kind == RowKind::List)
                .map(|row| row.id)
                .expect("a list");
            designer
                .edit(cx, |layout| {
                    while layout.remove_tile(list, 0).is_ok() {}
                    for (col, id) in [(0, "com.a"), (1, "com.b")] {
                        layout.place(list, (col, 0), (1, 1), TileContent::App(id.into()))?;
                    }
                    Ok(())
                })
                .expect("two tiles fit");
            list
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let (from, to) = view.read_with(cx, |designer, _| {
            let scale = designer.stage_scale.get();
            let (left, top) = designer.stage_origin.get();
            let key = |id: &str| (list, format!("own:{:?}:0", TileContent::App(id.into())));
            let centre = |id: &str| {
                let [x, y, w, h] = edges(designer.targets[&key(id)]);
                gpui::point(
                    px(left + (x + w / 2.0) * scale),
                    px(top + (y + h / 2.0) * scale),
                )
            };
            (centre("com.a"), centre("com.b"))
        });
        let mods = gpui::Modifiers::default();
        cx.simulate_mouse_down(from, MouseButton::Left, mods);
        cx.simulate_mouse_move(to, MouseButton::Left, mods);
        let cols = |designer: &SwitcherDesignerView, layout: &SwitcherLayout| {
            let _ = designer;
            let row = layout.rows.iter().find(|row| row.id == list).expect("list");
            let mut cols: Vec<_> = row
                .tiles
                .iter()
                .map(|tile| (format!("{:?}", tile.content), tile.col))
                .collect();
            cols.sort();
            cols.into_iter().map(|(_, col)| col).collect::<Vec<_>>()
        };
        view.read_with(cx, |designer, _| {
            assert_eq!(cols(designer, &designer.preview_layout()), [1, 0], "live");
            assert_eq!(cols(designer, designer.draft()), [0, 1], "not saved yet");
            assert!(designer.held_rect(Instant::now()).is_some());
        });
        cx.simulate_mouse_up(to, MouseButton::Left, mods);
        view.read_with(cx, |designer, _| {
            assert_eq!(cols(designer, designer.draft()), [1, 0], "saved");
            assert!(designer.gesture.is_none() && designer.landing.is_none());
        });
    }

    #[gpui::test]
    fn an_automatic_row_can_be_deleted_and_added_back(cx: &mut TestAppContext) {
        init_state(cx);
        let (view, cx) = cx.add_window_view(SwitcherDesignerView::new);
        view.update(cx, |designer, cx| {
            let recent = designer
                .draft()
                .rows
                .iter()
                .find(|row| row.kind == RowKind::Recent)
                .map(|row| row.id)
                .expect("a Recent row");
            assert_eq!(
                designer.missing_rows(),
                [RowKind::Clipboard, RowKind::Workspaces]
            );
            designer.delete_row(recent, cx);
            assert_eq!(
                designer.missing_rows(),
                [RowKind::Recent, RowKind::Clipboard, RowKind::Workspaces]
            );
            designer.add_row_of(RowKind::Recent, cx);
            assert_eq!(
                designer.missing_rows(),
                [RowKind::Clipboard, RowKind::Workspaces]
            );
            designer.add_row_of(RowKind::Clipboard, cx);
            assert_eq!(designer.missing_rows(), [RowKind::Workspaces]);
            designer.add_row_of(RowKind::Workspaces, cx);
            assert!(designer.missing_rows().is_empty());
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }

    #[gpui::test]
    fn the_designer_opens_with_sample_sources_and_draws_every_sidebar_tab(cx: &mut TestAppContext) {
        init_state(cx);
        let (view, cx) = cx.add_window_view(SwitcherDesignerView::new);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.read_with(cx, |designer, _| {
            assert!(!designer.live, "no agent: the sample stands in");
        });
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            for tab in [
                SidebarTab::Apps,
                SidebarTab::Actions,
                SidebarTab::Widgets,
                SidebarTab::Inspector,
                SidebarTab::Look,
            ] {
                view.update(cx, |designer, cx| {
                    designer.tab = tab;
                    cx.notify();
                });
                cx.update(|window, cx| {
                    Theme::change(mode, Some(window), cx);
                    window.draw(cx).clear(cx);
                });
            }
        }
    }

    #[gpui::test]
    fn look_and_layout_changes_share_one_undo_redo_history(cx: &mut TestAppContext) {
        init_state(cx);
        let (view, cx) = cx.add_window_view(SwitcherDesignerView::new);
        let paper = Appearance {
            theme: SwitcherTheme::Paper,
            material: Material::Translucent,
            opacity: 75,
            ..Appearance::default()
        };
        view.update(cx, |designer, cx| {
            designer.change_appearance(paper.clone(), cx);
            designer
                .edit(cx, |layout| layout.set_cell(CellSize::L))
                .expect("valid cell size");
        });
        assert_eq!(
            view.read_with(cx, |designer, _| designer.appearance().clone()),
            paper
        );
        assert_eq!(
            view.read_with(cx, |designer, _| designer.draft().cell),
            CellSize::L
        );

        // First undo reverts the cell-size edit; appearance stays Paper.
        view.update(cx, |designer, cx| {
            designer.step_history(HistoryStep::Undo, cx);
        });
        assert_eq!(
            view.read_with(cx, |designer, _| designer.draft().cell),
            CellSize::M
        );
        assert_eq!(
            view.read_with(cx, |designer, _| designer.appearance().clone()),
            paper
        );

        // Second undo reverts the Look change back to default.
        view.update(cx, |designer, cx| {
            designer.step_history(HistoryStep::Undo, cx);
        });
        assert_eq!(
            view.read_with(cx, |designer, _| designer.appearance().clone()),
            Appearance::default()
        );
        assert!(!view.read_with(cx, |designer, _| designer.model.can_undo()));

        // Redo restores the Look change, then the cell-size edit.
        view.update(cx, |designer, cx| {
            designer.step_history(HistoryStep::Redo, cx);
        });
        assert_eq!(
            view.read_with(cx, |designer, _| designer.appearance().clone()),
            paper
        );
        view.update(cx, |designer, cx| {
            designer.step_history(HistoryStep::Redo, cx);
        });
        assert_eq!(
            view.read_with(cx, |designer, _| designer.draft().cell),
            CellSize::L
        );
    }

    #[gpui::test]
    fn sidebar_tabs_page_strip_row_toggle_and_contextual_height_keep_exact_bounds(
        cx: &mut TestAppContext,
    ) {
        init_state(cx);
        let (view, cx) = cx.add_window_view(SwitcherDesignerView::new);
        cx.simulate_resize(Size::new(px(960.0), px(640.0)));
        view.update(cx, |designer, cx| {
            designer.sidebar_w = SIDEBAR_MIN_W;
            designer.tab = SidebarTab::Look;
            designer.change_appearance(
                Appearance {
                    material: Material::Translucent,
                    ..Appearance::default()
                },
                cx,
            );
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));

        // 1. All five icon tabs stay strictly inside the sidebar tab bar even at minimum width.
        let tab_strip =
            VisualTestContext::debug_bounds(cx, "sidebar-tabs").expect("sidebar tab bar drawn");
        for id in [
            "sidebar-tab-apps",
            "sidebar-tab-actions",
            "sidebar-tab-widgets",
            "sidebar-tab-inspector",
            "sidebar-tab-look",
        ] {
            let bounds = VisualTestContext::debug_bounds(cx, id).expect("sidebar tab drawn");
            assert_contained(tab_strip, bounds, id);
            assert!(bounds.size.width >= px(40.0), "{id} collapsed too narrow");
        }

        // 2. The page strip is docked flush to the top of the workspace (not vertically centred).
        let workspace =
            VisualTestContext::debug_bounds(cx, "designer-workspace").expect("workspace drawn");
        let page_strip =
            VisualTestContext::debug_bounds(cx, "designer-page-strip").expect("page strip drawn");
        assert!(
            (page_strip.top() - workspace.top()).abs() <= px(1.0),
            "page strip ({page_strip:?}) should sit flush at top of workspace ({workspace:?})"
        );

        // 3. The row-height toolbar stepper is always visible in the toolbar alongside Width.
        let toolbar =
            VisualTestContext::debug_bounds(cx, "designer-toolbar").expect("toolbar drawn");
        let default_height_stepper = VisualTestContext::debug_bounds(cx, "toolbar-row-height")
            .expect("toolbar always shows the height stepper next to Width");
        assert_contained(
            toolbar,
            default_height_stepper,
            "toolbar row-height stepper",
        );

        // 4. Every row's eye toggle fits strictly inside its row title band.
        let first_row = view.read_with(cx, |designer, _| designer.draft().rows[0].id);
        let title_bounds =
            VisualTestContext::debug_bounds(cx, "first-row-title").expect("row title band drawn");
        let toggle_bounds =
            VisualTestContext::debug_bounds(cx, "first-row-toggle").expect("row eye toggle drawn");
        assert_contained(title_bounds, toggle_bounds, "row eye toggle");

        // 5. Selecting a row keeps the row-height stepper contained in the toolbar.
        view.update(cx, |designer, cx| {
            designer.select(Selection::Row(first_row), cx);
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let toolbar =
            VisualTestContext::debug_bounds(cx, "designer-toolbar").expect("toolbar drawn");
        let height_stepper = VisualTestContext::debug_bounds(cx, "toolbar-row-height")
            .expect("row-height stepper stays visible when a row is selected");
        assert_contained(toolbar, height_stepper, "toolbar row-height stepper");
    }

    #[gpui::test]
    fn sidebar_resize_gesture_clamps_to_bounds_and_reset_shows_undoable_notice(
        cx: &mut TestAppContext,
    ) {
        init_state(cx);
        let (view, cx) = cx.add_window_view(SwitcherDesignerView::new);
        view.update(cx, |designer, cx| {
            let start_w = designer.sidebar_w;
            designer.begin_gesture(
                Gesture::Sidebar {
                    start_x: 900.0,
                    start_w,
                },
                cx,
            );
            designer.drag_to(100.0, 200.0, cx);
            assert!((designer.sidebar_w - SIDEBAR_MAX_W).abs() < f32::EPSILON);
            designer.drag_to(1500.0, 200.0, cx);
            assert!((designer.sidebar_w - SIDEBAR_MIN_W).abs() < f32::EPSILON);
            designer.finish_gesture(cx);

            designer.replace_layout_with_notice(
                SwitcherLayout::default_layout(),
                Some("Reset".into()),
                cx,
            );
            assert_eq!(
                designer.notice.as_ref().map(|n| n.kind),
                Some(NoticeKind::Undoable)
            );
        });
    }

    #[gpui::test]
    fn inspector_draws_overlay_row_and_tile_editors(cx: &mut TestAppContext) {
        init_state(cx);
        let (view, cx) = cx.add_window_view(SwitcherDesignerView::new);
        let (windows_row, list_row) = view.read_with(cx, |designer, _| {
            let rows = &designer.draft().rows;
            let windows = rows
                .iter()
                .find(|row| row.kind == RowKind::Windows)
                .map(|row| row.id)
                .expect("default layout has a Windows row");
            let list = rows
                .iter()
                .find(|row| row.kind == RowKind::List)
                .map(|row| row.id)
                .expect("default layout has a List row");
            (windows, list)
        });
        view.update(cx, |designer, cx| {
            designer.tab = SidebarTab::Inspector;
            designer
                .edit(cx, |layout| {
                    layout.set_presentation(Presentation::FullScreen)?;
                    layout.set_full_scale(FullScale::Fill)?;
                    layout.set_start_on(StartOn::First)?;
                    layout.set_row_windows(windows_row, WindowsMode::PerWindow)?;
                    layout.set_row_align(windows_row, RowAlign::Start)?;
                    layout.place(
                        list_row,
                        (0, 0),
                        (1, 1),
                        TileContent::App("com.apple.Safari".to_owned()),
                    )
                })
                .expect("valid layout options");
            designer.select(Selection::None, cx);
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.update(cx, |designer, cx| {
            designer.select(Selection::Row(windows_row), cx);
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.update(cx, |designer, cx| {
            designer.select(Selection::Row(list_row), cx);
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.update(cx, |designer, cx| {
            designer.select(Selection::Tile(list_row, 0), cx);
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }

    #[test]
    fn every_designer_icon_path_loads_from_app_assets() {
        use gpui::AssetSource as _;
        let mut paths: Vec<&str> = sidebar::SIDEBAR_TABS
            .iter()
            .map(|(_, _, icon, _)| *icon)
            .collect();
        paths.extend([
            "action-icons/rotate-ccw.svg",
            "action-icons/folder.svg",
            "action-icons/file.svg",
            "action-icons/check.svg",
            "action-icons/ban.svg",
            "action-icons/x.svg",
            "action-icons/bookmark.svg",
            "action-icons/lock.svg",
            "action-icons/plus.svg",
            "action-icons/minus.svg",
            "action-icons/undo-2.svg",
            "action-icons/redo-2.svg",
            "action-icons/layout-template.svg",
            "action-icons/sliders-horizontal.svg",
            "icons/eye.svg",
            "icons/eye-off.svg",
            "icons/ellipsis.svg",
        ]);
        for path in paths {
            let bytes = crate::app_assets::AppAssets
                .load(path)
                .unwrap_or_else(|err| panic!("failed to load {path}: {err}"))
                .unwrap_or_else(|| panic!("missing icon asset {path}"));
            let text = std::str::from_utf8(&bytes).expect("SVG is UTF-8");
            assert!(text.contains("<svg"), "{path} is not an SVG");
        }
    }

    #[gpui::test]
    fn preview_mode_backdrops_and_custom_hex_accent_render_cleanly(cx: &mut TestAppContext) {
        init_state(cx);
        let (view, cx) = cx.add_window_view(SwitcherDesignerView::new);
        let hex_input = view.read_with(cx, |designer, _| designer.custom_hex_input.clone());
        cx.update(|window, cx| {
            hex_input.update(cx, |input, cx| input.set_value("#FF6B35", window, cx));
        });
        view.update(cx, |designer, cx| {
            designer.tab = SidebarTab::Look;
            designer.commit_custom_hex(cx);
            assert_eq!(
                designer.appearance().accent,
                openlogi_core::switcher_layout::Accent::Custom(
                    openlogi_core::switcher_layout::Rgb {
                        r: 0xFF,
                        g: 0x6B,
                        b: 0x35,
                    }
                )
            );
            let mut next = designer.appearance().clone();
            next.theme = openlogi_core::switcher_layout::Theme::Aurora;
            next.tiles = openlogi_core::switcher_layout::TileStyle::Glass;
            next.material = openlogi_core::switcher_layout::Material::Frosted;
            designer.change_appearance(next, cx);
            designer.set_stage_mode(StageMode::Preview, cx);
        });
        for backdrop in [
            StageBackdrop::Studio,
            StageBackdrop::Wallpaper,
            StageBackdrop::Light,
        ] {
            view.update(cx, |designer, cx| {
                designer.stage_backdrop = backdrop;
                cx.notify();
            });
            cx.update(|window, cx| window.draw(cx).clear(cx));
            assert!(
                cx.debug_bounds("designer-preview-card").is_some(),
                "preview card renders in {backdrop:?}"
            );
        }
    }

    #[gpui::test]
    fn duplicate_tile_and_keyboard_nudge_update_the_selected_tile(cx: &mut TestAppContext) {
        init_state(cx);
        let (view, cx) = cx.add_window_view(SwitcherDesignerView::new);
        let list_row = view.read_with(cx, |designer, _| {
            designer
                .draft()
                .rows
                .iter()
                .find(|row| row.kind == RowKind::List)
                .map(|row| row.id)
                .expect("default layout has a List row")
        });
        view.update(cx, |designer, cx| {
            designer
                .edit(cx, |layout| {
                    layout.set_row_height(list_row, 2)?;
                    layout.place(
                        list_row,
                        (0, 0),
                        (1, 1),
                        TileContent::App("com.apple.Safari".to_owned()),
                    )
                })
                .expect("place tile");
            designer.select(Selection::Tile(list_row, 0), cx);
            designer.nudge_selected_tile(1, 0, false, cx);
            designer.nudge_selected_tile(1, 1, true, cx);
            designer.duplicate_tile(list_row, 0, cx);
            let row = designer
                .draft()
                .rows
                .iter()
                .find(|r| r.id == list_row)
                .expect("list row exists");
            assert_eq!(row.tiles.len(), 2);
            assert_eq!((row.tiles[0].col, row.tiles[0].line), (1, 0));
            assert_eq!((row.tiles[0].w, row.tiles[0].h), (2, 2));
        });
    }

    #[gpui::test]
    fn workspace_shortcut_and_size_action_tiles_can_be_placed(cx: &mut TestAppContext) {
        use openlogi_core::binding::{Action, ActionRingEntry, RingAction};
        use uuid::Uuid;

        init_state(cx);
        let (view, cx) = cx.add_window_view(SwitcherDesignerView::new);
        let list_row = view.read_with(cx, |designer, _| {
            designer
                .draft()
                .rows
                .iter()
                .find(|row| row.kind == RowKind::List)
                .map(|row| row.id)
                .expect("default layout has a List row")
        });
        view.update(cx, |designer, cx| {
            let prof_entry = ActionRingEntry::new(
                RingAction::new(Action::RunWorkspaceProfile(Uuid::from_u128(1))).unwrap(),
            );
            let sc_entry = ActionRingEntry::new(
                RingAction::new(Action::RunLaunchShortcut(Uuid::from_u128(2))).unwrap(),
            );
            let size_entry = ActionRingEntry::new(
                RingAction::new(Action::ApplyWindowSizePreset(
                    openlogi_core::workspaces::PRESET_LEFT_HALF_ID,
                ))
                .unwrap(),
            );
            let auto_entry = ActionRingEntry::new(
                RingAction::new(Action::AutoLayoutActiveDisplay(
                    openlogi_core::workspaces::AutoLayoutPreset::Columns,
                ))
                .unwrap(),
            );
            designer
                .edit(cx, |layout| {
                    layout.place(list_row, (0, 0), (1, 1), TileContent::Action(prof_entry))?;
                    layout.place(list_row, (1, 0), (1, 1), TileContent::Action(sc_entry))?;
                    layout.place(list_row, (2, 0), (1, 1), TileContent::Action(size_entry))?;
                    layout.place(list_row, (3, 0), (1, 1), TileContent::Action(auto_entry))
                })
                .expect("place workspace, shortcut, size, and auto-layout tiles");
            let row = designer
                .draft()
                .rows
                .iter()
                .find(|r| r.id == list_row)
                .expect("list row exists");
            assert_eq!(row.tiles.len(), 4);
        });
    }
}
