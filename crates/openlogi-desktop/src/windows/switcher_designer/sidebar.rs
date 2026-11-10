//! The designer's sidebar: the apps to drag onto a list, and the inspector for
//! the selection (or the overlay's global bans when nothing is selected).

use std::collections::BTreeSet;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ElementId, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, SharedString, Styled as _, div, img, px,
};
use gpui_component::{
    Icon, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    scroll::ScrollableElement as _,
    v_flex,
};
use openlogi_core::switcher_layout::{
    ClockStyle, Fill, Membership, Presentation, RowKind, TileContent, Visibility, Widget,
};

use openlogi_core::binding::{Action, ActionRingEntry, ActionRingIcon, RingAction};

use super::model::Selection;
use super::{PathChoice, SidebarTab, SwitcherDesignerView};
use crate::ui::components::control_input;
use crate::ui::theme::{self, Palette};

/// The sidebar element: its tabs, then the open tab's body.
pub(super) fn sidebar(
    view: &SwitcherDesignerView,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let pal = theme::palette(cx);
    let body = match view.tab {
        SidebarTab::Apps => apps_body(view, pal, cx),
        SidebarTab::Actions => actions_body(view, pal, cx),
        SidebarTab::Widgets => widgets_body(view, pal, cx),
        SidebarTab::Inspector => inspector_body(view, pal, cx),
    };
    v_flex()
        .w(px(320.0))
        .h_full()
        .flex_none()
        .border_l_1()
        .border_color(pal.border)
        .bg(pal.panel)
        .child(
            h_flex()
                .gap_2()
                .p_2()
                .border_b_1()
                .border_color(pal.border)
                .child(
                    Button::new("sidebar-tab-apps")
                        .small()
                        .label(tr!("switcher_designer.tab_apps").to_string())
                        .selected(view.tab == SidebarTab::Apps)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.tab = SidebarTab::Apps;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("sidebar-tab-actions")
                        .small()
                        .label(tr!("switcher_designer.tab_actions").to_string())
                        .selected(view.tab == SidebarTab::Actions)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.tab = SidebarTab::Actions;
                            this.ensure_shortcuts(cx);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("sidebar-tab-widgets")
                        .small()
                        .label(tr!("switcher_designer.tab_widgets").to_string())
                        .selected(view.tab == SidebarTab::Widgets)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.tab = SidebarTab::Widgets;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("sidebar-tab-inspector")
                        .small()
                        .label(tr!("switcher_designer.tab_inspector").to_string())
                        .selected(view.tab == SidebarTab::Inspector)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.tab = SidebarTab::Inspector;
                            cx.notify();
                        })),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .p_2()
                .child(body),
        )
}

/// The presets the Actions tab offers: each action with its short label.
fn presets() -> Vec<(Action, &'static str)> {
    vec![
        (Action::Copy, "Copy"),
        (Action::Paste, "Paste"),
        (Action::Cut, "Cut"),
        (Action::Undo, "Undo"),
        (Action::Redo, "Redo"),
        (Action::SelectAll, "Select all"),
        (Action::Find, "Find"),
        (Action::Save, "Save"),
        (Action::NewTab, "New tab"),
        (Action::CloseTab, "Close tab"),
        (Action::ReopenTab, "Reopen tab"),
        (Action::MissionControl, "Mission Control"),
    ]
}

/// The actions tab: preset shortcuts, each draggable onto a list and placed by
/// a click in the target list.
fn actions_body(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    let mut rows: Vec<AnyElement> =
        vec![heading(pal, tr!("switcher_designer.quick").to_string().into()).into_any_element()];
    for (action, name) in presets() {
        let Ok(ring) = RingAction::new(action) else {
            continue;
        };
        let entry = ActionRingEntry::new(ring).with_label(name);
        rows.push(action_row(pal, entry, name, cx));
    }
    rows.push(custom_actions(view, pal, cx));
    v_flex().w_full().children(rows).into_any_element()
}

/// Your own shortcuts: a folder or a file from the disk, and a typed command.
fn custom_actions(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    v_flex()
        .gap_2()
        .pt_4()
        .child(heading(
            pal,
            tr!("switcher_designer.custom").to_string().into(),
        ))
        .child(
            h_flex()
                .gap_2()
                .child(
                    Button::new("pick-folder")
                        .small()
                        .label(tr!("switcher_designer.add_folder").to_string())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.choose_path(PathChoice::Folder, cx);
                        })),
                )
                .child(
                    Button::new("pick-file")
                        .small()
                        .label(tr!("switcher_designer.add_file").to_string())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.choose_path(PathChoice::File, cx);
                        })),
                ),
        )
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(div().flex_1().child(control_input(&view.command_input)))
                .child(
                    Button::new("add-command")
                        .small()
                        .label(tr!("switcher_designer.add").to_string())
                        .on_click(cx.listener(|this, _, _, cx| this.add_command(cx))),
                ),
        )
        .child(super::recipes::section(view, pal, cx))
        .into_any_element()
}

/// One preset action row: a drag source and a click target.
fn action_row(
    pal: Palette,
    entry: ActionRingEntry,
    name: &'static str,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    let item = entry;
    let label = name.to_owned();
    h_flex()
        .id(ElementId::Name(format!("switcher-action-{name}").into()))
        .h(px(36.0))
        .px_2()
        .items_center()
        .rounded(pal.control_radius)
        .hover(|style| style.bg(pal.control_hover))
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                let start = (f32::from(event.position.x), f32::from(event.position.y));
                this.begin_item(TileContent::Action(item.clone()), label.clone(), start, cx);
            }),
        )
        .child(
            div()
                .flex_1()
                .text_size(px(12.0))
                .child(SharedString::from(name)),
        )
        .into_any_element()
}

/// The widgets of this phase, in the order the Widgets tab lists them.
const PLACEABLE_WIDGETS: [Widget; 8] = [
    Widget::Clock(ClockStyle::H24),
    Widget::Cpu,
    Widget::Memory,
    Widget::Storage,
    Widget::Network,
    Widget::DeviceBattery,
    Widget::NowPlaying,
    Widget::KeyboardLayout,
];

/// The widgets tab: one row per live tile, draggable onto a list and placed by
/// a click in the target list, like an action.
fn widgets_body(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    let mut rows: Vec<AnyElement> = Vec::new();
    for (position, widget) in PLACEABLE_WIDGETS.into_iter().enumerate() {
        rows.push(widget_row(pal, position, widget, cx));
    }
    v_flex()
        .w_full()
        .children(rows)
        .child(super::script_form::section(view, pal, cx))
        .into_any_element()
}

/// One widget row: a drag source and a click target.
fn widget_row(
    pal: Palette,
    position: usize,
    widget: Widget,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    let name = super::widget_title(&widget);
    let label = name.to_string();
    h_flex()
        .id(ElementId::Name(
            format!("switcher-widget-{position}").into(),
        ))
        .h(px(36.0))
        .px_2()
        .items_center()
        .rounded(pal.control_radius)
        .hover(|style| style.bg(pal.control_hover))
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                let start = (f32::from(event.position.x), f32::from(event.position.y));
                this.begin_item(
                    TileContent::Widget(widget.clone()),
                    label.clone(),
                    start,
                    cx,
                );
            }),
        )
        .child(div().flex_1().text_size(px(12.0)).child(name))
        .into_any_element()
}

/// A small section heading in the sidebar.
pub(super) fn heading(pal: Palette, text: SharedString) -> impl IntoElement {
    div()
        .pb_1()
        .text_size(px(12.0))
        .text_color(pal.text_muted)
        .child(text)
}

/// The apps tab: the running apps, then every installed app. Each row is
/// draggable onto a list, and a click places it in the target list.
fn apps_body(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    let query = view.app_search.read(cx).value().to_string();
    let mut running_seen = BTreeSet::new();
    let running: Vec<(String, String)> = view
        .sources
        .windows
        .iter()
        .filter(|window| running_seen.insert(window.app.id.clone()))
        .map(|window| (window.app.id.clone(), window.app.display_name.clone()))
        .filter(|(id, name)| app_matches(&query, id, name))
        .collect();
    let installed: Vec<(String, String)> = view
        .installed
        .iter()
        .map(|app| (app.id.clone(), app.name.clone()))
        .filter(|(id, name)| app_matches(&query, id, name))
        .collect();
    let mut rows: Vec<AnyElement> =
        vec![control_input(&view.app_search).w_full().into_any_element()];
    if running.is_empty() && installed.is_empty() {
        rows.push(
            div()
                .py_4()
                .text_size(px(12.0))
                .text_color(pal.text_muted)
                .child(
                    tr!("switcher_designer.no_apps_match", query => query.trim().to_owned())
                        .to_string(),
                )
                .into_any_element(),
        );
    }
    if !running.is_empty() {
        rows.push(
            heading(pal, tr!("switcher_designer.running").to_string().into()).into_any_element(),
        );
        for (id, name) in running {
            rows.push(app_row(view, pal, &id, name, cx));
        }
    }
    if !installed.is_empty() {
        rows.push(
            heading(pal, tr!("switcher_designer.installed").to_string().into()).into_any_element(),
        );
        for (id, name) in installed {
            rows.push(app_row(view, pal, &id, name, cx));
        }
    }
    rows.push(
        Button::new("choose-app")
            .small()
            .label(tr!("switcher_designer.choose_app").to_string())
            .on_click(cx.listener(|this, _, _, cx| this.choose_path(PathChoice::App, cx)))
            .into_any_element(),
    );
    v_flex().w_full().gap_1().children(rows).into_any_element()
}

/// Whether an app matches the search: an empty query matches everything, otherwise
/// the name or the id contains it, ignoring case.
pub(super) fn app_matches(query: &str, id: &str, name: &str) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty() || name.to_lowercase().contains(&query) || id.to_lowercase().contains(&query)
}

/// One app row: its icon or letter, its name, a drag source and a click target.
fn app_row(
    view: &SwitcherDesignerView,
    pal: Palette,
    id: &str,
    name: String,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    let icon = view.sources.icons.get(id).cloned();
    let face: AnyElement = match icon {
        Some(path) => img(std::path::PathBuf::from(path))
            .w(px(20.0))
            .h(px(20.0))
            .into_any_element(),
        None => div()
            .w(px(20.0))
            .h(px(20.0))
            .rounded(px(5.0))
            .bg(pal.control)
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(11.0))
            .child(
                name.chars()
                    .next()
                    .map(|c| c.to_uppercase().to_string())
                    .unwrap_or_default(),
            )
            .into_any_element(),
    };
    let placed = view.draft().rows.iter().any(|row| {
        row.kind == RowKind::List
            && row
                .tiles
                .iter()
                .any(|tile| tile.content == TileContent::App(id.to_owned()))
    });
    let item_id = id.to_owned();
    let item_name = name.clone();
    h_flex()
        .id(ElementId::Name(format!("switcher-app-{id}").into()))
        .h(px(36.0))
        .px_2()
        .gap_2()
        .items_center()
        .rounded(pal.control_radius)
        .hover(|style| style.bg(pal.control_hover))
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                let start = (f32::from(event.position.x), f32::from(event.position.y));
                this.begin_item(
                    TileContent::App(item_id.clone()),
                    item_name.clone(),
                    start,
                    cx,
                );
            }),
        )
        .child(face)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(12.0))
                .child(name),
        )
        .when(placed, |row| {
            row.child(
                div()
                    .text_size(px(11.0))
                    .text_color(pal.text_muted)
                    .child("✓"),
            )
        })
        .into_any_element()
}

/// The inspector tab: the selected tile or row, or the overlay's bans.
fn inspector_body(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    match view.model.selection() {
        Selection::Tile(row_id, index) => tile_inspector(view, pal, cx, row_id, index),
        Selection::Row(row_id) => row_inspector(view, pal, cx, row_id),
        Selection::None => overlay_inspector(view, pal, cx),
    }
}

fn tile_inspector(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
    row_id: u16,
    index: usize,
) -> AnyElement {
    let layout = view.draft();
    let Some(row) = layout.rows.iter().find(|row| row.id == row_id) else {
        return empty_hint(pal);
    };
    let Some(tile) = row.tiles.get(index) else {
        return empty_hint(pal);
    };
    let name = match &tile.content {
        TileContent::App(id) => id.clone(),
        TileContent::Action(_) => tr!("switcher_designer.action").to_string(),
        TileContent::Widget(widget) => super::widget_title(widget).to_string(),
        TileContent::Slot => tr!("switcher_designer.slot").to_string(),
    };
    let mut column = v_flex()
        .gap_3()
        .child(div().text_size(px(13.0)).child(SharedString::from(name)))
        .child(heading(
            pal,
            tr!("switcher_designer.size").to_string().into(),
        ));
    let sizes = [(1, 1), (2, 1), (1, 2), (2, 2), (3, 1), (3, 2), (4, 2)];
    let mut size_row = h_flex().gap_1().flex_wrap();
    for (w, h) in sizes {
        size_row = size_row.child(
            Button::new(ElementId::Name(format!("tile-size-{w}x{h}").into()))
                .small()
                .label(format!("{w}×{h}"))
                .selected(tile.w == w && tile.h == h)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = this.edit(cx, |layout| layout.resize_tile(row_id, index, w, h));
                })),
        );
    }
    column = column.child(size_row);
    if let TileContent::App(id) = &tile.content {
        let id = id.clone();
        column = column.child(
            Button::new("tile-never-show")
                .small()
                .label(tr!("switcher_designer.never_show").to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = this.edit(cx, |layout| layout.set_never_show(&id, Membership::Listed));
                })),
        );
    }
    if let TileContent::Widget(Widget::Clock(style)) = &tile.content {
        let current = *style;
        let mut toggle = h_flex().gap_1();
        for (id, choice, label) in [
            (
                "tile-clock-24h",
                ClockStyle::H24,
                tr!("switcher_designer.clock_24h"),
            ),
            (
                "tile-clock-12h",
                ClockStyle::H12,
                tr!("switcher_designer.clock_12h"),
            ),
        ] {
            toggle = toggle.child(
                Button::new(id)
                    .small()
                    .label(label.to_string())
                    .selected(current == choice)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let _ = this.edit(cx, |layout| {
                            layout.set_tile_content(
                                row_id,
                                index,
                                TileContent::Widget(Widget::Clock(choice)),
                            )
                        });
                    })),
            );
        }
        column = column.child(toggle);
    }
    if let TileContent::Action(entry) = &tile.content {
        column = action_style_editor(view, pal, cx, row_id, index, entry, column);
    }
    column
        .child(
            Button::new("tile-remove")
                .small()
                .danger()
                .label(tr!("switcher_designer.remove").to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = this.edit(cx, |layout| layout.remove_tile(row_id, index));
                    this.select(Selection::None, cx);
                })),
        )
        .into_any_element()
}

/// The Label box and the Icon grid of an action tile. Both rewrite the tile
/// through `set_tile_content`, so undo works.
fn action_style_editor(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
    row_id: u16,
    index: usize,
    entry: &ActionRingEntry,
    column: gpui::Div,
) -> gpui::Div {
    let current = entry.custom_icon();
    let mut grid = h_flex().flex_wrap().gap_1();
    for (position, icon) in ActionRingIcon::ALL.into_iter().enumerate() {
        grid = grid.child(
            Button::new(("tile-icon", position))
                .size(px(32.0))
                .rounded(px(16.0))
                .selected(current == Some(icon))
                .icon(
                    Icon::empty()
                        .path(icon.asset_path())
                        .text_color(pal.text_muted),
                )
                .tooltip(rust_i18n::t!(icon.translation_key()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.restyle_tile(
                        row_id,
                        index,
                        |entry| {
                            let label = entry.custom_label().map(str::to_owned);
                            super::recipes::restyled(entry, Some(icon), label)
                        },
                        cx,
                    );
                })),
        );
    }
    column
        .child(heading(
            pal,
            tr!("switcher_designer.label").to_string().into(),
        ))
        .child(control_input(&view.label_input))
        .child(heading(
            pal,
            tr!("switcher_designer.icon").to_string().into(),
        ))
        .child(grid)
}

fn row_inspector(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
    row_id: u16,
) -> AnyElement {
    let layout = view.draft();
    let Some(row) = layout.rows.iter().find(|row| row.id == row_id) else {
        return empty_hint(pal);
    };
    let title = if row.kind == RowKind::List {
        row.name.clone()
    } else {
        match row.kind {
            RowKind::Windows => tr!("app_switcher.windows").to_string(),
            RowKind::Recent => tr!("app_switcher.recent").to_string(),
            RowKind::MostUsed | RowKind::List => tr!("app_switcher.most_used").to_string(),
        }
    };
    let height = row.height;
    let enabled = row.enabled;
    let filled = row.fill;
    let mut column = v_flex()
        .gap_3()
        .child(div().text_size(px(13.0)).child(SharedString::from(title)))
        .child(heading(
            pal,
            tr!("switcher_designer.height").to_string().into(),
        ))
        .child(
            h_flex()
                .gap_2()
                .child(
                    Button::new("row-height-down")
                        .small()
                        .label("−")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.edit(cx, |layout| {
                                layout.set_row_height(row_id, height.saturating_sub(1).max(1))
                            });
                        })),
                )
                .child(div().text_size(px(12.0)).child(height.to_string()))
                .child(
                    Button::new("row-height-up")
                        .small()
                        .label("+")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.edit(cx, |layout| {
                                layout.set_row_height(row_id, height.saturating_add(1))
                            });
                        })),
                ),
        )
        .child(
            Button::new("row-visible")
                .small()
                .label(if enabled {
                    tr!("switcher_designer.hide_row").to_string()
                } else {
                    tr!("switcher_designer.show_row").to_string()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    let next = if enabled {
                        Visibility::Hidden
                    } else {
                        Visibility::Shown
                    };
                    let _ = this.edit(cx, |layout| layout.set_row_enabled(row_id, next));
                })),
        );
    if row.kind.is_automatic() {
        column = column.child(
            Button::new("row-fill")
                .small()
                .label(tr!("switcher_designer.fill_rest").to_string())
                .selected(filled)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let next = if filled { Fill::Off } else { Fill::Rest };
                    let _ = this.edit(cx, |layout| layout.set_row_fill(row_id, next));
                })),
        );
    }
    if row.kind == RowKind::List {
        column = column.child(when_section(view, pal, cx, row_id, &row.when));
    }
    let delete = Button::new("row-delete")
        .small()
        .danger()
        .label(tr!("switcher_designer.delete_row").to_string())
        .on_click(cx.listener(move |this, _, _, cx| {
            let _ = this.edit(cx, |layout| layout.remove_row(row_id));
            this.select(Selection::None, cx);
        }));
    // Automatic rows are filled by the agent; only a list can be deleted.
    let column = if row.kind == RowKind::List {
        column.child(delete)
    } else {
        column
    };
    column.into_any_element()
}

/// The display name of an app: its window's name, its catalogue name, or its id.
pub(super) fn app_name(view: &SwitcherDesignerView, id: &str) -> String {
    view.sources
        .windows
        .iter()
        .find(|window| window.app.id == id)
        .map(|window| window.app.display_name.clone())
        .or_else(|| {
            view.installed
                .iter()
                .find(|app| app.id == id)
                .map(|app| app.name.clone())
        })
        .unwrap_or_else(|| id.to_owned())
}

/// How many matching apps the "Show only in" picker lists at once.
const WHEN_PICKER_ROWS: usize = 6;

/// "Show only in": a chip per chosen app, then the app search and the matches.
fn when_section(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
    row_id: u16,
    chosen: &[String],
) -> AnyElement {
    let mut section = v_flex().gap_2().child(heading(
        pal,
        if chosen.is_empty() {
            tr!("switcher_designer.show_always").to_string().into()
        } else {
            tr!("switcher_designer.show_only_in").to_string().into()
        },
    ));
    let mut chips = h_flex().flex_wrap().gap_1();
    for id in chosen {
        let apps = chosen.to_vec();
        let removed = id.clone();
        chips = chips.child(
            Button::new(ElementId::Name(format!("when-chip-{row_id}-{id}").into()))
                .small()
                .label(format!("{} ×", app_name(view, id)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let rest: Vec<String> =
                        apps.iter().filter(|a| **a != removed).cloned().collect();
                    let _ = this.edit(cx, |layout| layout.set_row_when(row_id, rest));
                })),
        );
    }
    section = section.child(chips);
    let query = view.app_search.read(cx).value().to_string();
    let mut seen = BTreeSet::new();
    let candidates: Vec<(String, String)> = view
        .sources
        .windows
        .iter()
        .map(|window| (window.app.id.clone(), window.app.display_name.clone()))
        .chain(
            view.installed
                .iter()
                .map(|app| (app.id.clone(), app.name.clone())),
        )
        .filter(|(id, name)| {
            !chosen.contains(id) && app_matches(&query, id, name) && seen.insert(id.clone())
        })
        .take(WHEN_PICKER_ROWS)
        .collect();
    section = section.child(control_input(&view.app_search).w_full());
    for (id, name) in candidates {
        let mut apps = chosen.to_vec();
        apps.push(id.clone());
        section = section.child(
            h_flex()
                .id(ElementId::Name(format!("when-pick-{row_id}-{id}").into()))
                .h(px(28.0))
                .px_2()
                .items_center()
                .rounded(pal.control_radius)
                .hover(|style| style.bg(pal.control_hover))
                .cursor_pointer()
                .text_size(px(12.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        let apps = apps.clone();
                        let _ = this.edit(cx, |layout| layout.set_row_when(row_id, apps));
                    }),
                )
                .child(div().truncate().child(name)),
        );
    }
    section.into_any_element()
}

fn overlay_inspector(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    let layout = view.draft();
    let bans: Vec<String> = layout.never_show.clone();
    let presentation = layout.presentation;
    let mut modes = h_flex().gap_1();
    for (mode, id, label) in [
        (
            Presentation::Card,
            "presentation-card",
            tr!("switcher_designer.presentation_card").to_string(),
        ),
        (
            Presentation::FullScreen,
            "presentation-full-screen",
            tr!("switcher_designer.presentation_full_screen").to_string(),
        ),
    ] {
        modes = modes.child(
            Button::new(id)
                .small()
                .label(label)
                .selected(presentation == mode)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = this.edit(cx, |layout| layout.set_presentation(mode));
                })),
        );
    }
    let mut column = v_flex()
        .gap_3()
        .child(heading(
            pal,
            tr!("switcher_designer.presentation").to_string().into(),
        ))
        .child(modes)
        .child(heading(
            pal,
            tr!("switcher_designer.never_show_title").to_string().into(),
        ));
    if bans.is_empty() {
        column = column.child(
            div()
                .text_size(px(12.0))
                .text_color(pal.text_muted)
                .child(tr!("switcher_designer.no_bans").to_string()),
        );
    }
    for id in bans {
        let remove_id = id.clone();
        column = column.child(
            h_flex()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_size(px(12.0))
                        .child(SharedString::from(id.clone())),
                )
                .child(
                    Button::new(ElementId::Name(format!("unban-{id}").into()))
                        .small()
                        .ghost()
                        .label("×")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.edit(cx, |layout| {
                                layout.set_never_show(&remove_id, Membership::Unlisted)
                            });
                        })),
                ),
        );
    }
    column.into_any_element()
}

/// The inspector's text when the selection no longer exists.
fn empty_hint(pal: Palette) -> AnyElement {
    div()
        .text_size(px(12.0))
        .text_color(pal.text_muted)
        .child(tr!("switcher_designer.nothing_selected").to_string())
        .into_any_element()
}
