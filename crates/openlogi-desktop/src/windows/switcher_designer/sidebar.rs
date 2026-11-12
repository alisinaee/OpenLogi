//! The designer's sidebar: the apps to drag onto a list, and the inspector for
//! the selection (or the overlay's global bans when nothing is selected).

use std::collections::BTreeSet;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ElementId, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, div,
    img, px,
};
use gpui_component::{
    ActiveTheme as _, Icon, Selectable as _, Sizable as _, button::ButtonVariants as _, h_flex,
    scroll::ScrollableElement as _, tooltip::Tooltip, v_flex,
};
use openlogi_core::switcher_layout::{
    Accent, ClockStyle, Fill, Membership, Presentation, RowKind, TileContent, TileLook, TileStyle,
    Visibility, WhenEmpty, Widget,
};

use openlogi_core::binding::{Action, ActionRingEntry, ActionRingIcon, RingAction};

use super::model::Selection;
use super::stage::{PLUS_ICON, lucide};
use super::{PathChoice, SidebarTab, SwitcherDesignerView};
use crate::ui::components::{control_button, control_input, truncated_with_id};
use crate::ui::theme::{self, Palette};

/// The sidebar element: its icon tabs, the open tab's title and body, and a handle
/// on its left edge that resizes it.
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
        SidebarTab::Look => look_body(view, pal, cx),
    };
    let title = SharedString::from(tr!(tab_key(view.tab)).to_string());
    v_flex()
        .relative()
        .debug_selector(|| "designer-sidebar".into())
        .w(px(view.sidebar_w))
        .h_full()
        .flex_none()
        .border_l_1()
        .border_color(pal.border)
        .bg(pal.panel)
        .child(tab_strip(view, cx))
        .child(
            div()
                .px_4()
                .pt_3()
                .text_size(px(14.0))
                .text_color(pal.text_primary)
                .child(title),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .p_4()
                .child(body),
        )
        .child(resize_handle(view, cx))
}

/// The sidebar's tabs in strip order: the tab, its glyph and its name's key.
const SIDEBAR_TABS: [(SidebarTab, &str, &str); 5] = [
    (
        SidebarTab::Apps,
        "action-icons/layout-grid.svg",
        "switcher_designer.tab_apps",
    ),
    (
        SidebarTab::Actions,
        "action-icons/keyboard.svg",
        "switcher_designer.tab_actions",
    ),
    (
        SidebarTab::Widgets,
        "action-icons/gauge.svg",
        "switcher_designer.tab_widgets",
    ),
    (
        SidebarTab::Inspector,
        "action-icons/sliders-horizontal.svg",
        "switcher_designer.tab_inspector",
    ),
    (
        SidebarTab::Look,
        "action-icons/palette.svg",
        "switcher_designer.tab_look",
    ),
];

/// The tag a tab carries for layout tests: `sidebar-tab-<name>`.
pub(super) fn tab_tag(tab: SidebarTab) -> &'static str {
    match tab {
        SidebarTab::Apps => "sidebar-tab-apps",
        SidebarTab::Actions => "sidebar-tab-actions",
        SidebarTab::Widgets => "sidebar-tab-widgets",
        SidebarTab::Inspector => "sidebar-tab-inspector",
        SidebarTab::Look => "sidebar-tab-look",
    }
}

/// The translation key of a tab's name.
fn tab_key(tab: SidebarTab) -> &'static str {
    SIDEBAR_TABS
        .iter()
        .find(|(candidate, _, _)| *candidate == tab)
        .map_or("switcher_designer.tab_apps", |(_, _, key)| key)
}

/// The strip of icon tabs: five equal cells, the open one underlined in the accent.
/// Each cell names itself in a tooltip.
fn tab_strip(
    view: &SwitcherDesignerView,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let pal = theme::palette(cx);
    let accent = cx.theme().accent;
    h_flex()
        .w_full()
        .px_2()
        .pt_2()
        .border_b_1()
        .border_color(pal.border)
        .children(SIDEBAR_TABS.into_iter().map(|(tab, icon, key)| {
            let selected = view.tab == tab;
            let name = SharedString::from(tr!(key).to_string());
            div()
                .id(tab_tag(tab))
                .debug_selector(move || tab_tag(tab).into())
                .flex_1()
                .min_w_0()
                .h(theme::control_h())
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .border_b_2()
                .border_color(if selected {
                    accent
                } else {
                    gpui::transparent_black()
                })
                .text_color(if selected {
                    pal.text_primary
                } else {
                    pal.text_muted
                })
                .child(gpui::svg().path(icon).size(px(16.0)))
                .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tab = tab;
                    if tab == SidebarTab::Actions {
                        this.ensure_shortcuts(cx);
                    }
                    cx.notify();
                }))
        }))
}

/// The handle on the sidebar's left edge: drag it to resize the sidebar.
fn resize_handle(
    _view: &SwitcherDesignerView,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> impl IntoElement {
    div()
        .id("sidebar-resize")
        .absolute()
        .left(px(-3.0))
        .top_0()
        .h_full()
        .w(px(6.0))
        .cursor_col_resize()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &MouseDownEvent, _, _| {
                this.sidebar_resize = Some((f32::from(event.position.x), this.sidebar_w));
            }),
        )
}

/// The presets the Actions tab offers: each action with the locale key of its
/// short label. The key also names the row, so it does not change with the language.
fn presets() -> Vec<(Action, &'static str)> {
    vec![
        (Action::Copy, "switcher_designer.preset_copy"),
        (Action::Paste, "switcher_designer.preset_paste"),
        (Action::Cut, "switcher_designer.preset_cut"),
        (Action::Undo, "switcher_designer.preset_undo"),
        (Action::Redo, "switcher_designer.preset_redo"),
        (Action::SelectAll, "switcher_designer.preset_select_all"),
        (Action::Find, "switcher_designer.preset_find"),
        (Action::Save, "switcher_designer.preset_save"),
        (Action::NewTab, "switcher_designer.preset_new_tab"),
        (Action::CloseTab, "switcher_designer.preset_close_tab"),
        (Action::ReopenTab, "switcher_designer.preset_reopen_tab"),
        (Action::MissionControl, "switcher_designer.preset_mission_control"),
    ]
}

/// The actions tab: preset shortcuts, each draggable onto a list and placed by
/// a click in the target list.
fn actions_body(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    let mut rows: Vec<AnyElement> = Vec::new();
    for (action, key) in presets() {
        let Ok(ring) = RingAction::new(action) else {
            continue;
        };
        let name = tr!(key).to_string();
        let entry = ActionRingEntry::new(ring).with_label(name.clone());
        rows.push(action_row(pal, entry, key, name, cx));
    }
    v_flex()
        .w_full()
        .gap_4()
        .child(section(
            pal,
            tr!("switcher_designer.quick").to_string(),
            rows,
        ))
        .child(custom_actions(view, pal, cx))
        .into_any_element()
}

/// Your own shortcuts: a folder or a file from the disk, and a typed command.
fn custom_actions(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    v_flex()
        .gap_4()
        .child(field(
            pal,
            tr!("switcher_designer.custom").to_string(),
            h_flex()
                .gap_2()
                .child(
                    control_button("pick-folder")
                        .small()
                        .label(tr!("switcher_designer.add_folder").to_string())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.choose_path(PathChoice::Folder, cx);
                        })),
                )
                .child(
                    control_button("pick-file")
                        .small()
                        .label(tr!("switcher_designer.add_file").to_string())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.choose_path(PathChoice::File, cx);
                        })),
                ),
        ))
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(control_input(&view.command_input)),
                )
                .child(
                    control_button("add-command")
                        .small()
                        .label(tr!("switcher_designer.add").to_string())
                        .on_click(cx.listener(|this, _, _, cx| this.add_command(cx))),
                ),
        )
        .child(super::recipes::section(view, pal, cx))
        .into_any_element()
}

/// One preset action row: a drag source and a click target. `key` names the row
/// in element ids; `name` is the label shown.
fn action_row(
    pal: Palette,
    entry: ActionRingEntry,
    key: &'static str,
    name: String,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    let item = entry;
    let added = item.clone();
    let label = name.clone();
    h_flex()
        .id(ElementId::Name(format!("switcher-action-{key}").into()))
        .h(px(32.0))
        .px_3()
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
            line(
                ElementId::Name(format!("switcher-action-name-{key}").into()),
                name,
                12.0,
            )
            .flex_1(),
        )
        .child(add_button(
            format!("switcher-action-add-{key}"),
            TileContent::Action(added),
            cx,
        ))
        .into_any_element()
}

/// The "+" of a library item: places the item in the target list, the same as
/// a double-click or a drop onto the canvas. A click on the item itself only
/// selects it.
fn add_button(
    id: String,
    content: TileContent,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    let tip = tr!("switcher_designer.add_item").to_string();
    control_button(ElementId::Name(id.into()))
        .ghost()
        .small()
        .w(px(24.0))
        .h(px(24.0))
        .px_0()
        .icon(lucide(PLUS_ICON))
        .tooltip(tip)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.place_library_item(content.clone(), cx);
        }))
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
        .gap_4()
        .child(v_flex().gap_0p5().children(rows))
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
    let added = widget.clone();
    h_flex()
        .id(ElementId::Name(
            format!("switcher-widget-{position}").into(),
        ))
        .h(px(32.0))
        .px_3()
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
        .child(
            line(
                ElementId::Name(format!("switcher-widget-name-{position}").into()),
                name,
                12.0,
            )
            .flex_1(),
        )
        .child(add_button(
            format!("switcher-widget-add-{position}"),
            TileContent::Widget(added),
            cx,
        ))
        .into_any_element()
}

/// One line of sidebar text, cut short with an ellipsis and, since the cut hides
/// words, carrying the full text as its tooltip.
pub(super) fn line(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    size: f32,
) -> Stateful<gpui::Div> {
    truncated_with_id(id, text).text_size(px(size))
}

/// A small section heading in the sidebar: 12 px, muted, one line.
pub(super) fn heading(pal: Palette, text: SharedString) -> impl IntoElement {
    line(
        ElementId::Name(format!("sidebar-heading-{text}").into()),
        text,
        12.0,
    )
    .text_color(pal.text_muted)
}

/// A heading above its control: 8 px apart.
fn field(pal: Palette, title: String, control: impl IntoElement) -> AnyElement {
    v_flex()
        .gap_2()
        .child(heading(pal, title.into()))
        .child(control)
        .into_any_element()
}

/// A heading above a stack of rows. Sections sit 16 px apart in their tab.
fn section(pal: Palette, title: String, rows: Vec<AnyElement>) -> AnyElement {
    v_flex()
        .gap_2()
        .child(heading(pal, title.into()))
        .child(v_flex().gap_0p5().children(rows))
        .into_any_element()
}

/// The name of the selected object at the top of the inspector: 14 px.
fn title_line(id: &'static str, text: impl Into<SharedString>) -> AnyElement {
    line(id, text, 14.0).into_any_element()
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
    let mut body = v_flex()
        .w_full()
        .gap_4()
        .child(control_input(&view.app_search).w_full());
    if running.is_empty() && installed.is_empty() {
        body = body.child(div().text_size(px(12.0)).text_color(pal.text_muted).child(
            tr!("switcher_designer.no_apps_match", query => query.trim().to_owned()).to_string(),
        ));
    }
    if !running.is_empty() {
        let rows = running
            .into_iter()
            .map(|(id, name)| app_row(view, pal, &id, name, cx))
            .collect();
        body = body.child(section(
            pal,
            tr!("switcher_designer.running").to_string(),
            rows,
        ));
    }
    if !installed.is_empty() {
        let rows = installed
            .into_iter()
            .map(|(id, name)| app_row(view, pal, &id, name, cx))
            .collect();
        body = body.child(section(
            pal,
            tr!("switcher_designer.installed").to_string(),
            rows,
        ));
    }
    body.child(
        control_button("choose-app")
            .small()
            .label(tr!("switcher_designer.choose_app").to_string())
            .on_click(cx.listener(|this, _, _, cx| this.choose_path(PathChoice::App, cx))),
    )
    .into_any_element()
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
    let added_id = id.to_owned();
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
        .h(px(32.0))
        .px_3()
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
            line(
                ElementId::Name(format!("switcher-app-name-{id}").into()),
                name,
                12.0,
            )
            .flex_1(),
        )
        .child(add_button(
            format!("switcher-app-add-{id}"),
            TileContent::App(added_id),
            cx,
        ))
        .when(placed, |row| {
            row.child(
                Icon::empty()
                    .path("action-icons/check.svg")
                    .size(px(12.0))
                    .text_color(pal.text_muted),
            )
        })
        .into_any_element()
}

/// The inspector tab: the selected tile or row, or the overlay's bans.
/// The Look tab: how the switcher looks. Every control stores at once, so the
/// stage and the real overlay follow the change; Undo steps back through them.
fn look_body(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    use openlogi_core::switcher_layout::{
        Accent, Appearance, Corners, Density, MAX_OPACITY, MIN_OPACITY, Material, Theme, TileStyle,
    };
    let current = view.model.appearance().clone();

    let themes = [
        (Theme::Graphite, "switcher_designer.theme_graphite"),
        (Theme::Midnight, "switcher_designer.theme_midnight"),
        (Theme::Slate, "switcher_designer.theme_slate"),
        (Theme::Paper, "switcher_designer.theme_paper"),
        (Theme::Mono, "switcher_designer.theme_mono"),
    ];
    let accents = [
        (Accent::Blue, "switcher_designer.accent_blue"),
        (Accent::Purple, "switcher_designer.accent_purple"),
        (Accent::Pink, "switcher_designer.accent_pink"),
        (Accent::Red, "switcher_designer.accent_red"),
        (Accent::Orange, "switcher_designer.accent_orange"),
        (Accent::Yellow, "switcher_designer.accent_yellow"),
        (Accent::Green, "switcher_designer.accent_green"),
        (Accent::Teal, "switcher_designer.accent_teal"),
        (Accent::Graphite, "switcher_designer.accent_graphite"),
    ];
    let materials = [
        (Material::Solid, "switcher_designer.material_solid"),
        (
            Material::Translucent,
            "switcher_designer.material_translucent",
        ),
        (Material::Frosted, "switcher_designer.material_frosted"),
    ];
    let corners = [
        (Corners::Sharp, "switcher_designer.corners_sharp"),
        (Corners::Soft, "switcher_designer.corners_soft"),
        (Corners::Round, "switcher_designer.corners_round"),
    ];
    let styles = [
        (TileStyle::Filled, "switcher_designer.tiles_filled"),
        (TileStyle::Outlined, "switcher_designer.tiles_outlined"),
        (TileStyle::Bare, "switcher_designer.tiles_bare"),
    ];
    let densities = [
        (Density::Compact, "switcher_designer.density_compact"),
        (Density::Regular, "switcher_designer.density_regular"),
        (Density::Roomy, "switcher_designer.density_roomy"),
    ];

    let mut column = v_flex().gap_4().child(title_line(
        "look-title",
        tr!("switcher_designer.look_title"),
    ));

    let theme_row = choice_buttons(
        cx,
        "look-theme",
        &current,
        &themes,
        |a| a.theme,
        |a, v| a.theme = v,
    );
    column = column.child(field(
        pal,
        tr!("switcher_designer.look_theme").to_string(),
        theme_row,
    ));

    let mut accent_row = h_flex().gap_2().flex_wrap();
    for (index, (accent, _)) in accents.iter().enumerate() {
        let accent = *accent;
        let mut next = current.clone();
        next.accent = accent;
        let colour = openlogi_ui::switcher_palette::Palette::of(&next).accent;
        accent_row = accent_row.child(
            div()
                .id(ElementId::Name(format!("look-accent-{index}").into()))
                .size(px(22.0))
                .rounded_full()
                .bg(colour)
                .border_2()
                .border_color(if current.accent == accent {
                    pal.text_primary
                } else {
                    gpui::transparent_black()
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_appearance(next.clone(), cx);
                })),
        );
    }
    column = column.child(field(
        pal,
        tr!("switcher_designer.look_accent").to_string(),
        accent_row,
    ));

    let material_row = choice_buttons(
        cx,
        "look-material",
        &current,
        &materials,
        |a| a.material,
        |a, v| a.material = v,
    );
    column = column.child(field(
        pal,
        tr!("switcher_designer.look_material").to_string(),
        material_row,
    ));

    if current.material != Material::Solid {
        let lower = current.clone();
        let higher = current.clone();
        let opacity_title =
            tr!("switcher_designer.look_opacity", value => current.opacity.to_string());
        let opacity_tip = opacity_title.to_string();
        column = column.child(field(
            pal,
            opacity_title.to_string(),
            h_flex()
                .gap_2()
                .child(
                    control_button("look-opacity-down")
                        .small()
                        .label("−10")
                        .tooltip(opacity_tip.clone())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let opacity = lower.opacity.saturating_sub(10).max(MIN_OPACITY);
                            this.change_appearance(
                                Appearance {
                                    opacity,
                                    ..lower.clone()
                                },
                                cx,
                            );
                        })),
                )
                .child(
                    control_button("look-opacity-up")
                        .small()
                        .label("+10")
                        .tooltip(opacity_tip.clone())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let opacity = higher.opacity.saturating_add(10).min(MAX_OPACITY);
                            this.change_appearance(
                                Appearance {
                                    opacity,
                                    ..higher.clone()
                                },
                                cx,
                            );
                        })),
                ),
        ));
    }

    let corner_row = choice_buttons(
        cx,
        "look-corners",
        &current,
        &corners,
        |a| a.corners,
        |a, v| a.corners = v,
    );
    column = column.child(field(
        pal,
        tr!("switcher_designer.look_corners").to_string(),
        corner_row,
    ));

    let style_row = choice_buttons(
        cx,
        "look-tiles",
        &current,
        &styles,
        |a| a.tiles,
        |a, v| a.tiles = v,
    );
    column = column.child(field(
        pal,
        tr!("switcher_designer.look_tiles").to_string(),
        style_row,
    ));

    let density_row = choice_buttons(
        cx,
        "look-density",
        &current,
        &densities,
        |a| a.density,
        |a, v| a.density = v,
    );
    column = column.child(field(
        pal,
        tr!("switcher_designer.look_density").to_string(),
        density_row,
    ));

    // Undo covers Look changes too, so the Look tab has only Reset here.
    let actions = h_flex().gap_2().child(
        control_button("look-reset")
            .small()
            .label(tr!("switcher_designer.look_reset"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.change_appearance(Appearance::default(), cx);
            })),
    );
    column = column.child(actions);
    column.into_any_element()
}

/// One button per option, the chosen one selected. Picking an option stores the
/// appearance with that option set and everything else as it is now.
fn choice_buttons<T: Copy + PartialEq + 'static>(
    cx: &mut gpui::Context<SwitcherDesignerView>,
    prefix: &'static str,
    current: &openlogi_core::switcher_layout::Appearance,
    options: &[(T, &'static str)],
    value_of: fn(&openlogi_core::switcher_layout::Appearance) -> T,
    set: fn(&mut openlogi_core::switcher_layout::Appearance, T),
) -> gpui::Div {
    let mut row = h_flex().gap_2().flex_wrap();
    for (index, (value, key)) in options.iter().enumerate() {
        let value = *value;
        let mut next = current.clone();
        set(&mut next, value);
        row = row.child(
            control_button(ElementId::Name(format!("{prefix}-{index}").into()))
                .small()
                .label(tr!(*key))
                .tooltip(tr!(*key).to_string())
                .selected(value_of(current) == value)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_appearance(next.clone(), cx);
                })),
        );
    }
    row
}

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

/// The Colour and Style of one tile: each its own choice, with Inherit
/// meaning the switcher-wide look. Each click rewrites the tile's look.
fn tile_look_fields(
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
    row_id: u16,
    index: usize,
    look: TileLook,
) -> AnyElement {
    let accents = [
        (Accent::Blue, "switcher_designer.accent_blue"),
        (Accent::Purple, "switcher_designer.accent_purple"),
        (Accent::Pink, "switcher_designer.accent_pink"),
        (Accent::Red, "switcher_designer.accent_red"),
        (Accent::Orange, "switcher_designer.accent_orange"),
        (Accent::Yellow, "switcher_designer.accent_yellow"),
        (Accent::Green, "switcher_designer.accent_green"),
        (Accent::Teal, "switcher_designer.accent_teal"),
        (Accent::Graphite, "switcher_designer.accent_graphite"),
    ];
    let styles = [
        (TileStyle::Filled, "switcher_designer.tiles_filled"),
        (TileStyle::Outlined, "switcher_designer.tiles_outlined"),
        (TileStyle::Bare, "switcher_designer.tiles_bare"),
    ];
    let inherit = tr!("switcher_designer.look_inherit").to_string();
    let mut colours = h_flex().gap_2().flex_wrap().child(
        control_button("tile-tint-inherit")
            .small()
            .label(inherit.clone())
            .tooltip(inherit.clone())
            .selected(look.tint.is_none())
            .on_click(cx.listener(move |this, _, _, cx| {
                let next = TileLook { tint: None, ..look };
                let _ = this.edit(cx, |layout| layout.set_tile_look(row_id, index, next));
            })),
    );
    for (slot, (accent, key)) in accents.into_iter().enumerate() {
        colours = colours.child(
            control_button(ElementId::Name(format!("tile-tint-{slot}").into()))
                .small()
                .label(tr!(key).to_string())
                .tooltip(tr!(key).to_string())
                .selected(look.tint == Some(accent))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let next = TileLook {
                        tint: Some(accent),
                        ..look
                    };
                    let _ = this.edit(cx, |layout| layout.set_tile_look(row_id, index, next));
                })),
        );
    }
    let mut style_row = h_flex().gap_2().flex_wrap().child(
        control_button("tile-style-inherit")
            .small()
            .label(inherit.clone())
            .tooltip(inherit)
            .selected(look.style.is_none())
            .on_click(cx.listener(move |this, _, _, cx| {
                let next = TileLook {
                    style: None,
                    ..look
                };
                let _ = this.edit(cx, |layout| layout.set_tile_look(row_id, index, next));
            })),
    );
    for (slot, (style, key)) in styles.into_iter().enumerate() {
        style_row = style_row.child(
            control_button(ElementId::Name(format!("tile-style-{slot}").into()))
                .small()
                .label(tr!(key).to_string())
                .selected(look.style == Some(style))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let next = TileLook {
                        style: Some(style),
                        ..look
                    };
                    let _ = this.edit(cx, |layout| layout.set_tile_look(row_id, index, next));
                })),
        );
    }
    v_flex()
        .gap_3()
        .child(field(
            pal,
            tr!("switcher_designer.look_colour").to_string(),
            colours,
        ))
        .child(field(
            pal,
            tr!("switcher_designer.look_style").to_string(),
            style_row,
        ))
        .into_any_element()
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
    let mut column = v_flex().gap_4().child(title_line("tile-title", name));
    let mut size_row = h_flex().gap_2().flex_wrap();
    for (w, h) in super::stage::TILE_SIZES {
        size_row = size_row.child(
            control_button(ElementId::Name(format!("tile-size-{w}x{h}").into()))
                .small()
                .label(format!("{w}×{h}"))
                .tooltip(format!("{w} × {h}"))
                .selected(tile.w == w && tile.h == h)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = this.edit(cx, |layout| layout.resize_tile(row_id, index, w, h));
                })),
        );
    }
    column = column.child(field(
        pal,
        tr!("switcher_designer.size").to_string(),
        size_row,
    ));
    column = column.child(tile_look_fields(pal, cx, row_id, index, tile.look));
    if let TileContent::App(id) = &tile.content {
        let id = id.clone();
        column = column.child(
            control_button("tile-never-show")
                .small()
                .label(tr!("switcher_designer.never_show").to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = this.edit(cx, |layout| layout.set_never_show(&id, Membership::Listed));
                })),
        );
    }
    if let TileContent::Widget(Widget::Clock(style)) = &tile.content {
        let current = *style;
        let mut toggle = h_flex().gap_2();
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
                control_button(id)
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
            control_button("tile-remove")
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
    let mut grid = h_flex().flex_wrap().gap_2();
    for (position, icon) in ActionRingIcon::ALL.into_iter().enumerate() {
        grid = grid.child(
            control_button(("tile-icon", position))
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
        .child(field(
            pal,
            tr!("switcher_designer.label").to_string(),
            control_input(&view.label_input),
        ))
        .child(field(pal, tr!("switcher_designer.icon").to_string(), grid))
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
        .gap_4()
        .child(title_line("row-title", title))
        .child(field(
            pal,
            tr!("switcher_designer.height").to_string(),
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    control_button("row-height-down")
                        .small()
                        .icon(super::stage::lucide(super::stage::MINUS_ICON))
                        .tooltip(tr!("switcher_designer.shorter").to_string())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.edit(cx, |layout| {
                                layout.set_row_height(row_id, height.saturating_sub(1).max(1))
                            });
                        })),
                )
                .child(div().text_size(px(12.0)).child(height.to_string()))
                .child(
                    control_button("row-height-up")
                        .small()
                        .icon(super::stage::lucide(super::stage::PLUS_ICON))
                        .tooltip(tr!("switcher_designer.taller").to_string())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.edit(cx, |layout| {
                                layout.set_row_height(row_id, height.saturating_add(1))
                            });
                        })),
                ),
        ))
        .child(
            control_button("row-visible")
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
            control_button("row-fill")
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
        let hides = row.when_empty == WhenEmpty::Hide;
        column = column
            .child(
                control_button("row-hide-empty")
                    .small()
                    .label(tr!("switcher_designer.hide_when_empty").to_string())
                    .selected(hides)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let next = if hides {
                            WhenEmpty::Keep
                        } else {
                            WhenEmpty::Hide
                        };
                        let _ = this.edit(cx, |layout| layout.set_row_when_empty(row_id, next));
                    })),
            )
            .child(when_section(view, pal, cx, row_id, &row.when));
    }
    let delete = control_button("row-delete")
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
    let mut chips = h_flex().flex_wrap().gap_2();
    for id in chosen {
        let apps = chosen.to_vec();
        let removed = id.clone();
        chips = chips.child(
            control_button(ElementId::Name(format!("when-chip-{row_id}-{id}").into()))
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
                .h(px(32.0))
                .px_3()
                .items_center()
                .rounded(pal.control_radius)
                .hover(|style| style.bg(pal.control_hover))
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        let apps = apps.clone();
                        let _ = this.edit(cx, |layout| layout.set_row_when(row_id, apps));
                    }),
                )
                .child(
                    line(
                        ElementId::Name(format!("when-pick-name-{row_id}-{id}").into()),
                        name,
                        12.0,
                    )
                    .flex_1(),
                ),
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
    let mut modes = h_flex().gap_2();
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
            control_button(id)
                .small()
                .label(label)
                .selected(presentation == mode)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = this.edit(cx, |layout| layout.set_presentation(mode));
                })),
        );
    }
    let mut ban_rows: Vec<AnyElement> = Vec::new();
    if bans.is_empty() {
        ban_rows.push(
            div()
                .text_size(px(12.0))
                .text_color(pal.text_muted)
                .child(tr!("switcher_designer.no_bans").to_string())
                .into_any_element(),
        );
    }
    for id in bans {
        let remove_id = id.clone();
        ban_rows.push(
            h_flex()
                .h(px(32.0))
                .px_3()
                .gap_2()
                .justify_between()
                .items_center()
                .child(
                    line(
                        ElementId::Name(format!("ban-name-{id}").into()),
                        id.clone(),
                        12.0,
                    )
                    .flex_1(),
                )
                .child(
                    control_button(ElementId::Name(format!("unban-{id}").into()))
                        .small()
                        .ghost()
                        .icon(super::stage::lucide("action-icons/x.svg"))
                        .tooltip(tr!("switcher_designer.remove").to_string())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.edit(cx, |layout| {
                                layout.set_never_show(&remove_id, Membership::Unlisted)
                            });
                        })),
                )
                .into_any_element(),
        );
    }
    v_flex()
        .gap_4()
        .child(field(
            pal,
            tr!("switcher_designer.presentation").to_string(),
            modes,
        ))
        .child(section(
            pal,
            tr!("switcher_designer.never_show_title").to_string(),
            ban_rows,
        ))
        .into_any_element()
}

/// The inspector's text when the selection no longer exists.
fn empty_hint(pal: Palette) -> AnyElement {
    div()
        .text_size(px(12.0))
        .text_color(pal.text_muted)
        .child(tr!("switcher_designer.nothing_selected").to_string())
        .into_any_element()
}
