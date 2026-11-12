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
fn a_tile_drags_only_after_the_hold_and_the_travel() {
    use std::time::Duration;
    // Click: released before the hold, however far it moved.
    assert!(!super::drag_has_started(Duration::from_millis(40), 80.0, 0.0));
    // Held long enough but still: no drag.
    assert!(!super::drag_has_started(Duration::from_millis(400), 2.0, 1.0));
    // Quick flick under the hold: no drag.
    assert!(!super::drag_has_started(Duration::from_millis(149), 30.0, 30.0));
    // Hold, then travel past the slop: a drag, on either axis.
    assert!(super::drag_has_started(Duration::from_millis(150), 0.0, 6.0));
    assert!(super::drag_has_started(Duration::from_millis(300), -6.5, 0.0));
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
    use gpui::{AppContext as _, TestAppContext};
    use gpui_component::{Theme, ThemeMode};
    use openlogi_core::config::Config;

    use super::super::{SidebarTab, SwitcherDesignerView};
    use crate::services::assets::AssetResolver;
    use crate::state::{AppState, Sources};
    use crate::ui::theme;

    #[gpui::test]
    fn the_designer_opens_with_sample_sources_and_draws_every_sidebar_tab(cx: &mut TestAppContext) {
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
        let (view, cx) = cx.add_window_view(SwitcherDesignerView::new);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.read_with(cx, |designer, _| {
            assert!(!designer.live, "no agent: the sample stands in");
        });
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
                Theme::change(ThemeMode::Dark, Some(window), cx);
                window.draw(cx).clear(cx);
            });
        }
    }

    #[gpui::test]
    fn look_changes_are_undone_one_step_at_a_time(cx: &mut TestAppContext) {
        use openlogi_core::switcher_layout::{Appearance, Theme};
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
        let (view, cx) = cx.add_window_view(SwitcherDesignerView::new);
        let first = Appearance {
            theme: Theme::Paper,
            ..Appearance::default()
        };
        let appearance = |cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |designer, _| designer.model.appearance().clone())
        };
        view.update(cx, |designer, cx| designer.change_appearance(first.clone(), cx));
        assert_eq!(appearance(cx), first);
        view.update(cx, |designer, cx| designer.step_history(false, cx));
        assert_eq!(appearance(cx), Appearance::default());
        // Undo with nothing left to undo leaves the appearance alone.
        view.update(cx, |designer, cx| designer.step_history(false, cx));
        assert_eq!(appearance(cx), Appearance::default());
        // Redo brings the Look change back.
        view.update(cx, |designer, cx| designer.step_history(true, cx));
        assert_eq!(appearance(cx), first);
    }

    #[gpui::test]
    fn a_layout_edit_and_a_look_change_undo_in_the_order_made(cx: &mut TestAppContext) {
        use openlogi_core::switcher_layout::{Appearance, MIN_COLUMNS, Theme};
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
        let (view, cx) = cx.add_window_view(SwitcherDesignerView::new);
        let read = |cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |designer, _| {
                (designer.model.draft().columns, designer.model.appearance().clone())
            })
        };
        let (start_columns, start_look) = read(cx);
        let edited_columns = if start_columns > MIN_COLUMNS {
            start_columns - 1
        } else {
            start_columns + 1
        };
        let paper = Appearance {
            theme: Theme::Paper,
            ..Appearance::default()
        };
        // Layout edit, then Look change, then Look change to the default again.
        view.update(cx, |designer, cx| {
            let _ = designer.edit(cx, |layout| layout.set_columns(edited_columns));
            designer.change_appearance(paper.clone(), cx);
        });
        assert_eq!(read(cx), (edited_columns, paper.clone()));
        view.update(cx, |designer, cx| designer.step_history(false, cx));
        assert_eq!(read(cx), (edited_columns, start_look.clone()));
        view.update(cx, |designer, cx| designer.step_history(false, cx));
        assert_eq!(read(cx), (start_columns, start_look.clone()));
        view.update(cx, |designer, cx| designer.step_history(true, cx));
        assert_eq!(read(cx), (edited_columns, start_look.clone()));
        view.update(cx, |designer, cx| designer.step_history(true, cx));
        assert_eq!(read(cx), (edited_columns, paper));
    }
}

/// Layout tests: the designer drawn in a window at its floor size.
mod layout {
    use std::{cell::RefCell, rc::Rc};

    use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext, px, size};
    use gpui_component::Root;

    use super::super::sidebar::tab_tag;
    use super::super::{SIDEBAR_DEFAULT_W, SIDEBAR_MAX_W, SIDEBAR_MIN_W, SidebarTab, SwitcherDesignerView};
    use crate::services::assets::AssetResolver;
    use crate::state::{AgentLink, AppState, Sources};
    use crate::test_support::assert_inside;

    /// The designer drawn at `width` by `height`, with its sidebar `sidebar_w` wide.
    fn drawn(
        cx: &mut TestAppContext,
        width: f32,
        height: f32,
        sidebar_w: f32,
    ) -> (Entity<SwitcherDesignerView>, VisualTestContext) {
        rust_i18n::set_locale("en");
        cx.update(gpui_component::init);
        cx.update(|cx| {
            let (commands, _receiver) = tokio::sync::mpsc::unbounded_channel();
            let resolver = AssetResolver::new();
            let state = cx.new(|_| {
                let mut state = AppState::new(Sources::in_memory(
                    openlogi_core::config::Config::ephemeral(),
                    &resolver,
                    commands,
                ));
                let _ = state.set_agent_link(AgentLink::Connecting);
                state
            });
            AppState::set_global(state, cx);
        });
        let hosted = Rc::new(RefCell::new(None));
        let slot = Rc::clone(&hosted);
        let (_, mut cx) = cx.add_window_view(move |window, cx| {
            let view = cx.new(|cx| SwitcherDesignerView::new(window, cx));
            *slot.borrow_mut() = Some(view.clone());
            Root::new(view, window, cx)
        });
        let view = hosted.borrow_mut().take().expect("the window hosts the designer");
        cx.simulate_resize(size(px(width), px(height)));
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.sidebar_w = sidebar_w;
                cx.notify();
            });
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        (view, cx.clone())
    }

    #[gpui::test]
    fn the_history_controls_stay_inside_the_toolbar_at_the_floor(cx: &mut TestAppContext) {
        let (_view, mut cx) = drawn(cx, 1000., 640., SIDEBAR_DEFAULT_W);
        assert_inside(&mut cx, "designer-toolbar", &["designer-history"]);
    }

    #[gpui::test]
    fn six_long_page_names_scroll_in_the_strip_and_add_stays_visible(cx: &mut TestAppContext) {
        let (view, mut cx) = drawn(cx, 1000., 640., SIDEBAR_DEFAULT_W);
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                // Six pages (the cap), each name 32 characters long.
                for n in 1..6 {
                    let _ = this.model.add_page(format!("{n:x<32}"));
                }
                cx.notify();
            });
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_inside(
            &mut cx,
            "designer-page-strip",
            &["designer-page-tabs-area", "designer-page-add"],
        );
        let area = cx
            .debug_bounds("designer-page-tabs-area")
            .expect("the tabs area is drawn");
        let last = cx
            .debug_bounds("designer-page-5")
            .expect("the sixth page is drawn");
        assert!(
            last.right() > area.right(),
            "the tabs run past the area, so the strip must scroll them: {last:?} in {area:?}"
        );
    }

    #[gpui::test]
    fn a_reset_offers_undo_and_undo_brings_the_layout_back(cx: &mut TestAppContext) {
        use gpui::SharedString;
        use openlogi_core::switcher_layout::{MIN_COLUMNS, SwitcherLayout};

        let (view, mut cx) = drawn(cx, 1000., 640., SIDEBAR_DEFAULT_W);
        let default_columns = SwitcherLayout::default_layout().columns;
        let other = if default_columns > MIN_COLUMNS {
            default_columns - 1
        } else {
            default_columns + 1
        };
        view.update(&mut cx, |designer, cx| {
            let _ = designer.edit(cx, |layout| layout.set_columns(other));
        });
        view.update(&mut cx, |designer, cx| {
            designer.edit_with_undo_notice(
                cx,
                SharedString::from("reset"),
                |layout| {
                    *layout = SwitcherLayout::default_layout();
                    Ok(())
                },
            );
        });
        let offers_undo = view.read_with(&cx, |designer, _| {
            designer.notice.as_ref().map(|notice| notice.undo)
        });
        assert_eq!(offers_undo, Some(true));
        view.update(&mut cx, |designer, cx| designer.step_history(false, cx));
        let (columns, notice) = view.read_with(&cx, |designer, _| {
            (designer.model.draft().columns, designer.notice.is_some())
        });
        assert_eq!(columns, other);
        assert!(!notice, "Undo clears the notice");
    }

    #[gpui::test]
    fn a_reset_that_changes_nothing_shows_no_notice(cx: &mut TestAppContext) {
        use gpui::SharedString;
        use openlogi_core::switcher_layout::SwitcherLayout;

        let (view, mut cx) = drawn(cx, 1000., 640., SIDEBAR_DEFAULT_W);
        view.update(&mut cx, |designer, cx| {
            designer.edit_with_undo_notice(
                cx,
                SharedString::from("reset"),
                |layout| {
                    *layout = SwitcherLayout::default_layout();
                    Ok(())
                },
            );
        });
        assert!(view.read_with(&cx, |designer, _| designer.notice.is_none()));
    }

    #[gpui::test]
    fn the_stage_and_sidebar_stay_inside_the_window_at_the_floor(cx: &mut TestAppContext) {
        let (_view, mut cx) = drawn(cx, 1000., 640., SIDEBAR_MAX_W);
        assert_inside(&mut cx, "designer-toolbar", &["designer-history"]);
        assert_inside(&mut cx, "designer-sidebar", &["sidebar-tab-look"]);
        assert!(cx.debug_bounds("designer-stage").is_some());
    }

    #[gpui::test]
    fn every_sidebar_tab_stays_inside_the_sidebar_at_the_narrowest_width(cx: &mut TestAppContext) {
        let (_view, mut cx) = drawn(cx, 1000., 640., SIDEBAR_MIN_W);
        let tabs: Vec<&'static str> = [
            SidebarTab::Apps,
            SidebarTab::Actions,
            SidebarTab::Widgets,
            SidebarTab::Inspector,
            SidebarTab::Look,
        ]
        .map(tab_tag)
        .to_vec();
        assert_inside(&mut cx, "designer-sidebar", &tabs);
    }
}
