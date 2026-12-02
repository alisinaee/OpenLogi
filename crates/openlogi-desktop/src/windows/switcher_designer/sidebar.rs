//! The designer's resizable right sidebar: five equal-width icon tabs with
//! tooltips (Apps, Actions, Widgets, Inspector, Look), a contextual panel
//! header, and a scrollable body built with OpenLogi's shared controls.

use std::collections::BTreeSet;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ElementId, FontFeatures, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, ParentElement as _, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, div, img, px,
};
use gpui_component::{
    Disableable as _, Icon, Selectable as _, Sizable as _,
    button::{Button, ButtonGroup, ButtonVariants as _},
    h_flex,
    scroll::ScrollableElement as _,
    slider::Slider,
    tooltip::Tooltip,
    v_flex,
};
use openlogi_core::binding::{Action, ActionRingEntry, ActionRingIcon, RingAction};
use openlogi_core::switcher_layout::{
    Accent, AiTool, Appearance, ClockStyle, Corners, DEFAULT_WINDOW_SCALE, Density, Fill,
    FullScale, LayoutError, MAX_ROW_HEIGHT, Material, Membership, NetworkTarget, PageAnimation,
    Presentation, Rgb, RowAlign, RowFilter, RowKind, StartOn, StatusColors, StatusStyle,
    SwitcherLayout, Theme, TileContent, TileStyle, TileTint, Visibility, Widget, WindowsMode,
};
use openlogi_core::workspaces::{
    DesktopTarget, DisplayRole, SizeTarget, TilePinnedSetup, WindowPlacement, WindowSizeKind,
    default_window_size_presets,
};
use openlogi_ui::switcher_card::{letter_tint, widget_icon};
use uuid::Uuid;

use super::model::Selection;
use super::stage::{MINUS_ICON, PLUS_ICON, lucide};
use super::{Gesture, PathChoice, SidebarTab, SwitcherDesignerView, TILE_SIZES};
use crate::state::AppState;
use crate::ui::components::{Pill, Toggle, control_button, control_input};
use crate::ui::slider_row::SliderRow;
use crate::ui::theme::{self, Palette, SelectableStyle as _, Typography as _};

/// Tab descriptors: `(tab, id, embedded action-icon path, localized title key)`.
pub(super) const SIDEBAR_TABS: [(SidebarTab, &str, &str, &str); 5] = [
    (
        SidebarTab::Apps,
        "sidebar-tab-apps",
        "action-icons/layout-grid.svg",
        "switcher_designer.tab_apps",
    ),
    (
        SidebarTab::Actions,
        "sidebar-tab-actions",
        "action-icons/bolt.svg",
        "switcher_designer.tab_actions",
    ),
    (
        SidebarTab::Widgets,
        "sidebar-tab-widgets",
        "action-icons/gauge.svg",
        "switcher_designer.tab_widgets",
    ),
    (
        SidebarTab::Inspector,
        "sidebar-tab-inspector",
        "action-icons/sliders-horizontal.svg",
        "switcher_designer.tab_inspector",
    ),
    (
        SidebarTab::Look,
        "sidebar-tab-look",
        "action-icons/palette.svg",
        "switcher_designer.tab_look",
    ),
];

/// The resizable sidebar element: left drag splitter, five icon tabs, panel
/// header, optional sticky Apps search, and scrollable body.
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
    let resizing = matches!(view.gesture, Some(Gesture::Sidebar { .. }));
    let start_w = view.sidebar_w;

    h_flex()
        .h_full()
        .flex_none()
        .child(
            div()
                .id("sidebar-resize-handle")
                .w(px(5.0))
                .h_full()
                .flex_none()
                .cursor_col_resize()
                .border_l_1()
                .border_color(if resizing {
                    theme::accent()
                } else {
                    pal.border
                })
                .bg(if resizing {
                    theme::accent_tint()
                } else {
                    pal.panel
                })
                .hover(|s| s.border_color(theme::accent()))
                .tooltip(|window, cx| {
                    Tooltip::new(tr!("switcher_designer.resize_sidebar")).build(window, cx)
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        this.begin_gesture(
                            Gesture::Sidebar {
                                start_x: f32::from(event.position.x),
                                start_w,
                            },
                            cx,
                        );
                        cx.stop_propagation();
                    }),
                ),
        )
        .child(
            v_flex()
                .debug_selector(|| "designer-sidebar".into())
                .w(px(view.sidebar_w - 5.0))
                .h_full()
                .flex_none()
                .bg(pal.panel)
                .child(sidebar_tab_bar(view, pal, cx))
                .child(panel_header(view, pal, cx))
                .when(view.tab == SidebarTab::Apps, |col| {
                    col.child(
                        v_flex()
                            .px_4()
                            .py_2p5()
                            .gap_1p5()
                            .border_b_1()
                            .border_color(pal.border)
                            .child(control_input(&view.app_search).w_full())
                            .child(
                                div()
                                    .text_caption()
                                    .text_color(pal.text_muted)
                                    .child(tr!("switcher_designer.click_or_drag_hint").to_string()),
                            ),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .p_4()
                        .child(body),
                ),
        )
}

/// Five equal-width icon + micro-label tabs with tooltips and clear active
/// indicator — legible at a glance and immune to clipping at any sidebar width.
fn sidebar_tab_bar(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let has_selection = view.model.selection() != Selection::None;
    let mut strip = h_flex()
        .debug_selector(|| "sidebar-tabs".into())
        .w_full()
        .h(px(50.0))
        .flex_none()
        .px_1p5()
        .py_1()
        .gap_1()
        .items_center()
        .border_b_1()
        .border_color(pal.border);

    for (tab, id, icon_path, title_key) in SIDEBAR_TABS {
        let active = view.tab == tab;
        let label = SharedString::from(tr!(title_key).to_string());
        let tip = label.clone();
        let show_dot = tab == SidebarTab::Inspector && has_selection && !active;
        strip = strip.child(
            v_flex()
                .id(id)
                .debug_selector(move || id.into())
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .px_1()
                .gap_0p5()
                .items_center()
                .justify_center()
                .rounded(pal.control_radius)
                .border_1()
                .border_color(if active {
                    theme::accent().opacity(0.45)
                } else {
                    gpui::transparent_black()
                })
                .bg(if active {
                    theme::accent_tint()
                } else {
                    gpui::transparent_black()
                })
                .text_color(if active {
                    theme::accent()
                } else {
                    pal.text_muted
                })
                .when(!active, |el| {
                    el.hover(|s| s.bg(pal.control_hover).text_color(pal.text_primary))
                })
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tab = tab;
                    if tab == SidebarTab::Actions {
                        this.ensure_shortcuts(cx);
                    }
                    cx.notify();
                }))
                .child(lucide(icon_path).size(px(15.0)))
                .child(
                    div()
                        .max_w_full()
                        .truncate()
                        .text_size(px(10.0))
                        .line_height(px(12.0))
                        .when(active, |t| t.font_weight(FontWeight::SEMIBOLD))
                        .child(label),
                )
                .when(show_dot, |el| {
                    el.child(
                        div()
                            .absolute()
                            .top(px(4.0))
                            .right(px(5.0))
                            .size(px(5.0))
                            .rounded_full()
                            .bg(theme::accent()),
                    )
                }),
        );
    }
    strip
}

/// Panel title bar directly under the icon tabs, showing the full active tab
/// name plus a contextual quick action when relevant.
fn panel_header(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let title: SharedString = match view.tab {
        SidebarTab::Apps => tr!("switcher_designer.tab_apps"),
        SidebarTab::Actions => tr!("switcher_designer.tab_actions"),
        SidebarTab::Widgets => tr!("switcher_designer.tab_widgets"),
        SidebarTab::Inspector => tr!("switcher_designer.tab_inspector"),
        SidebarTab::Look => tr!("switcher_designer.look_title"),
    };
    let show_overlay_back =
        view.tab == SidebarTab::Inspector && view.model.selection() != Selection::None;
    let look_modified = view.tab == SidebarTab::Look && !view.appearance().is_default();

    h_flex()
        .w_full()
        .px_4()
        .py_2p5()
        .gap_2()
        .items_center()
        .justify_between()
        .border_b_1()
        .border_color(pal.border)
        .child(
            div()
                .text_subheading()
                .text_color(pal.text_primary)
                .truncate()
                .child(title),
        )
        .when(show_overlay_back, |bar| {
            bar.child(
                Button::new("inspector-back-overlay")
                    .xsmall()
                    .ghost()
                    .label(tr!("switcher_designer.overlay_settings"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.select(Selection::None, cx);
                    })),
            )
        })
        .when(look_modified, |bar| {
            bar.child(
                Button::new("look-header-reset")
                    .xsmall()
                    .ghost()
                    .icon(lucide("action-icons/rotate-ccw.svg"))
                    .label(tr!("switcher_designer.reset"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.change_appearance(Appearance::default(), cx);
                    })),
            )
        })
}

/// The presets the Actions tab offers: each action with its localized key.
fn presets() -> Vec<(Action, &'static str)> {
    vec![
        (Action::Copy, "common.copy"),
        (Action::Paste, "common.paste"),
        (Action::Cut, "common.cut"),
        (Action::Undo, "common.undo"),
        (Action::Redo, "common.redo"),
        (Action::SelectAll, "common.select_all"),
        (Action::Find, "actions.find"),
        (Action::Save, "common.save"),
        (Action::NewTab, "actions.new_tab"),
        (Action::CloseTab, "actions.close_tab"),
        (Action::ReopenTab, "actions.reopen_tab"),
        (Action::MissionControl, "actions.mission_control"),
        (Action::OpenSpotlight, "actions.open_spotlight"),
    ]
}

/// The actions tab: compact 2-column preset grid with icons, custom file/folder
/// and shell command builders, and smart recipes.
fn actions_body(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    let items: Vec<AnyElement> = presets()
        .into_iter()
        .enumerate()
        .filter_map(|(idx, (action, key))| {
            let icon_path = ActionRingIcon::for_action(&action).asset_path();
            let ring = RingAction::new(action).ok()?;
            let name = tr!(key).to_string();
            let entry = ActionRingEntry::new(ring).with_label(name.clone());
            Some(action_tile_button(pal, idx, entry, icon_path, name, cx))
        })
        .collect();
    let mut grid = v_flex().gap_1p5();
    let mut iter = items.into_iter();
    while let Some(left) = iter.next() {
        let mut row = h_flex().gap_1p5().child(left);
        if let Some(right) = iter.next() {
            row = row.child(right);
        } else {
            row = row.child(div().flex_1());
        }
        grid = grid.child(row);
    }
    v_flex()
        .w_full()
        .gap_4()
        .child(
            v_flex()
                .gap_2()
                .child(heading(
                    pal,
                    tr!("switcher_designer.quick").to_string().into(),
                ))
                .child(grid),
        )
        .child(workspaces_actions_section(view, pal, cx))
        .child(custom_actions(view, pal, cx))
        .into_any_element()
}

fn workspaces_actions_section(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    let mut specs: Vec<(Action, String)> = Vec::new();
    for p in &view.sources.workspaces.profiles {
        specs.push((Action::RunWorkspaceProfile(p.id), p.name.clone()));
    }
    for sc in &view.sources.workspaces.shortcuts {
        specs.push((Action::RunLaunchShortcut(sc.id), sc.name.clone()));
    }
    let presets = AppState::try_read(cx).map_or_else(default_window_size_presets, |s| {
        s.workspace_settings().size_presets.clone()
    });
    for preset in presets.into_iter().filter(|p| p.show_in_menus).take(6) {
        specs.push((Action::ApplyWindowSizePreset(preset.id), preset.title));
    }
    for &layout in &view.sources.workspaces.auto_layouts {
        let key = match layout {
            openlogi_core::workspaces::AutoLayoutPreset::Columns => {
                "workspaces.live.preset_columns"
            }
            openlogi_core::workspaces::AutoLayoutPreset::Rows => "workspaces.live.preset_rows",
            openlogi_core::workspaces::AutoLayoutPreset::Grid => "workspaces.live.preset_grid",
            openlogi_core::workspaces::AutoLayoutPreset::MainAndStack => {
                "workspaces.live.preset_main_stack"
            }
            openlogi_core::workspaces::AutoLayoutPreset::CenterFocus => {
                "workspaces.live.preset_center_focus"
            }
        };
        specs.push((
            Action::AutoLayoutActiveDisplay(layout),
            tr!(key).to_string(),
        ));
    }
    specs.push((
        Action::ShowArrangeHud,
        tr!("workspaces.settings.slot_arrange_hud").to_string(),
    ));
    specs.push((
        Action::ShowWindowMenu,
        tr!("switcher_designer.window_menu_action").to_string(),
    ));

    let items: Vec<AnyElement> = specs
        .into_iter()
        .enumerate()
        .filter_map(|(offset, (action, name))| {
            let icon_path = ActionRingIcon::for_action(&action).asset_path();
            let ring = RingAction::new(action).ok()?;
            let entry = ActionRingEntry::new(ring).with_label(name.clone());
            Some(action_tile_button(
                pal,
                1000 + offset,
                entry,
                icon_path,
                name,
                cx,
            ))
        })
        .collect();
    let mut grid = v_flex().gap_1p5();
    let mut iter = items.into_iter();
    while let Some(left) = iter.next() {
        let mut row = h_flex().gap_1p5().child(left);
        if let Some(right) = iter.next() {
            row = row.child(right);
        } else {
            row = row.child(div().flex_1());
        }
        grid = grid.child(row);
    }

    v_flex()
        .gap_2()
        .pt_3()
        .border_t_1()
        .border_color(pal.border)
        .child(heading(
            pal,
            tr!("switcher_designer.workspaces_section")
                .to_string()
                .into(),
        ))
        .child(grid)
        .into_any_element()
}

/// Your own shortcuts: a folder or a file from the disk, and a typed command.
fn custom_actions(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    let command_ok = !view.command_input.read(cx).value().trim().is_empty();
    let shortcut_ok =
        super::custom_shortcut_content(&view.shortcut_input.read(cx).value()).is_some();
    v_flex()
        .gap_3()
        .pt_3()
        .border_t_1()
        .border_color(pal.border)
        .child(field(
            pal,
            tr!("switcher_designer.custom").to_string(),
            h_flex()
                .gap_2()
                .child(
                    control_button("pick-folder")
                        .flex_1()
                        .outline()
                        .icon(lucide("action-icons/folder.svg"))
                        .label(tr!("switcher_designer.add_folder").to_string())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.choose_path(PathChoice::Folder, cx);
                        })),
                )
                .child(
                    control_button("pick-file")
                        .flex_1()
                        .outline()
                        .icon(lucide("action-icons/file.svg"))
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
                        .outline()
                        .disabled(!command_ok)
                        .label(tr!("switcher_designer.add").to_string())
                        .on_click(cx.listener(|this, _, _, cx| this.add_command(cx))),
                ),
        )
        .child(field(
            pal,
            tr!("action_ring.custom_shortcut").to_string(),
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(control_input(&view.shortcut_input)),
                )
                .child(
                    control_button("add-shortcut")
                        .outline()
                        .disabled(!shortcut_ok)
                        .label(tr!("switcher_designer.add").to_string())
                        .on_click(cx.listener(|this, _, _, cx| this.add_shortcut(cx))),
                ),
        ))
        .child(super::recipes::section(view, pal, cx))
        .into_any_element()
}

/// One preset action chip in the 2-column grid: icon + name, draggable and clickable.
fn action_tile_button(
    pal: Palette,
    index: usize,
    entry: ActionRingEntry,
    icon_path: &'static str,
    name: String,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    let label = name.clone();
    h_flex()
        .id(("switcher-action", index))
        .flex_1()
        .min_w_0()
        .h(px(32.0))
        .px_2p5()
        .gap_2()
        .items_center()
        .rounded(pal.control_radius)
        .border_1()
        .border_color(pal.border)
        .bg(pal.page)
        .hover(|style| style.bg(pal.control_hover))
        .cursor_grab()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                let start = (f32::from(event.position.x), f32::from(event.position.y));
                this.begin_item(TileContent::Action(entry.clone()), label.clone(), start, cx);
            }),
        )
        .child(lucide(icon_path).size(px(14.0)).text_color(pal.text_muted))
        .child(
            line(("switcher-action-name", index), name, 12.0)
                .flex_1()
                .text_color(pal.text_primary),
        )
        .into_any_element()
}

/// The widgets of this phase, in the order the Widgets tab lists them.
const PLACEABLE_WIDGETS: [Widget; 18] = [
    Widget::Clock(ClockStyle::H24),
    Widget::Cpu,
    Widget::Memory,
    Widget::Storage,
    Widget::Network,
    Widget::DeviceBattery,
    Widget::NowPlaying,
    Widget::KeyboardLayout,
    Widget::PersianCalendar,
    Widget::Connections,
    Widget::DataUsage,
    Widget::AiUsage(AiTool::Claude),
    Widget::AiUsage(AiTool::Antigravity),
    Widget::AiUsage(AiTool::Codex),
    Widget::KeepAwake,
    Widget::Volume,
    Widget::Clipboard,
    Widget::Workspace,
];

/// The widgets tab: icon + name + live/sample value preview per widget, plus
/// the custom Script form separated below.
fn widgets_body(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    let rows: Vec<AnyElement> = PLACEABLE_WIDGETS
        .into_iter()
        .enumerate()
        .map(|(position, widget)| widget_row(view, pal, position, widget, cx))
        .collect();
    let targets = std::iter::once(NetworkTarget::Wifi)
        .chain(view.vpns.iter().cloned().map(NetworkTarget::Vpn));
    let switches: Vec<AnyElement> = targets
        .enumerate()
        .map(|(index, target)| {
            let position = PLACEABLE_WIDGETS.len() + index;
            widget_row(view, pal, position, Widget::NetworkSwitch(target), cx)
        })
        .collect();
    v_flex()
        .w_full()
        .gap_4()
        .child(
            v_flex()
                .gap_1()
                .child(
                    div()
                        .pb_1()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(tr!("switcher_designer.click_or_drag_hint").to_string()),
                )
                .children(rows),
        )
        .child(
            v_flex()
                .gap_1()
                .child(heading(pal, tr!("switcher_designer.network_switches")))
                .children(switches),
        )
        .child(super::script_form::section(view, pal, cx))
        .into_any_element()
}

/// One widget row: icon, title, live/sample preview reading, and trailing `+`.
fn widget_row(
    view: &SwitcherDesignerView,
    pal: Palette,
    position: usize,
    widget: Widget,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    let name = super::widget_title(&widget);
    let label = name.to_string();
    let icon_path = widget_icon(&widget);
    let preview = view
        .sources
        .readings
        .get(&widget)
        .map(|reading| reading.primary.clone())
        .filter(|text| !text.is_empty());
    h_flex()
        .id(("switcher-widget", position))
        .h(px(34.0))
        .px_2p5()
        .gap_2()
        .items_center()
        .rounded(pal.control_radius)
        .border_1()
        .border_color(pal.border)
        .bg(pal.page)
        .hover(|style| style.bg(pal.control_hover))
        .cursor_grab()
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
        .child(lucide(icon_path).size(px(14.0)).text_color(pal.text_muted))
        .child(line(("switcher-widget-name", position), name, 12.5).flex_1())
        .when_some(preview, |row, value| {
            row.child(
                div()
                    .text_caption()
                    .font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
                    .text_color(pal.text_muted)
                    .child(value),
            )
        })
        .child(lucide(PLUS_ICON).size(px(12.0)).text_color(pal.text_muted))
        .into_any_element()
}

/// One line of sidebar text, cut short with an ellipsis and carrying the full
/// text as its tooltip.
pub(super) fn line(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    size: f32,
) -> Stateful<gpui::Div> {
    let text: SharedString = text.into();
    let tip = text.clone();
    div()
        .id(id)
        .min_w_0()
        .truncate()
        .text_size(px(size))
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child(text)
}

/// A small section heading in the sidebar: caption size, medium weight, muted.
pub(super) fn heading(pal: Palette, text: SharedString) -> impl IntoElement {
    line(
        ElementId::Name(format!("sidebar-heading-{text}").into()),
        text,
        12.0,
    )
    .font_weight(FontWeight::MEDIUM)
    .text_color(pal.text_muted)
}

/// A heading above its control, with an optional right-aligned value summary.
fn field_with_value(
    pal: Palette,
    title: String,
    value: Option<String>,
    control: impl IntoElement,
) -> AnyElement {
    v_flex()
        .gap_2()
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(heading(pal, title.into()))
                .when_some(value, |row, text| {
                    row.child(div().text_caption().text_color(pal.text_muted).child(text))
                }),
        )
        .child(control)
        .into_any_element()
}

/// A heading above its control: 8 px apart.
fn field(pal: Palette, title: String, control: impl IntoElement) -> AnyElement {
    field_with_value(pal, title, None, control)
}

/// A heading (with optional count pill) above a stack of rows.
fn section(pal: Palette, title: String, count: Option<usize>, rows: Vec<AnyElement>) -> AnyElement {
    v_flex()
        .gap_2()
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(heading(pal, title.into()))
                .when_some(count, |header, n| {
                    header.child(
                        div()
                            .px_1p5()
                            .h(px(18.0))
                            .flex()
                            .items_center()
                            .rounded_full()
                            .bg(pal.control)
                            .text_size(px(11.0))
                            .font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
                            .text_color(pal.text_muted)
                            .child(n.to_string()),
                    )
                }),
        )
        .child(v_flex().gap_1().children(rows))
        .into_any_element()
}

/// The apps tab body (rendered under the sticky search bar): running apps,
/// then remaining installed apps (deduplicated against running), then picker.
#[expect(
    clippy::too_many_lines,
    reason = "renders running apps, capped installed apps, show-all toggle, and add-by-bundle action"
)]
fn apps_body(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    const IDLE_INSTALLED_CAP: usize = 30;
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
        .filter(|app| !running_seen.contains(&app.id))
        .map(|app| (app.id.clone(), app.name.clone()))
        .filter(|(id, name)| app_matches(&query, id, name))
        .collect();
    let mut body = v_flex().w_full().gap_4();
    if running.is_empty() && installed.is_empty() {
        body = body.child(
            div()
                .py_4()
                .text_caption()
                .text_color(pal.text_muted)
                .child(
                    tr!("switcher_designer.no_apps_match", query => query.trim().to_owned())
                        .to_string(),
                ),
        );
    }
    let placed_ids: BTreeSet<&str> = view
        .draft()
        .rows
        .iter()
        .filter(|row| row.kind == RowKind::List)
        .flat_map(|row| row.tiles.iter())
        .filter_map(|tile| match &tile.content {
            TileContent::App(id) => Some(id.as_str()),
            _ => None,
        })
        .collect();
    if !running.is_empty() {
        let count = running.len();
        let rows = running
            .into_iter()
            .map(|(id, name)| {
                app_row(
                    view,
                    pal,
                    "running",
                    &id,
                    name,
                    placed_ids.contains(id.as_str()),
                    cx,
                )
            })
            .collect();
        body = body.child(section(
            pal,
            tr!("switcher_designer.running").to_string(),
            Some(count),
            rows,
        ));
    }
    if !installed.is_empty() {
        let total = installed.len();
        let searching = !query.trim().is_empty();
        let limit = if searching || view.show_all_installed {
            total
        } else {
            IDLE_INSTALLED_CAP.min(total)
        };
        let mut rows: Vec<AnyElement> = installed
            .into_iter()
            .take(limit)
            .map(|(id, name)| {
                let is_placed = placed_ids.contains(id.as_str());
                app_row(view, pal, "installed", &id, name, is_placed, cx)
            })
            .collect();
        if !searching && total > IDLE_INSTALLED_CAP {
            let expanded = view.show_all_installed;
            let remaining = total - IDLE_INSTALLED_CAP;
            rows.push(
                control_button("installed-toggle-all")
                    .w_full()
                    .ghost()
                    .label(if expanded {
                        "Show fewer apps".to_owned()
                    } else {
                        format!("Show all {total} apps (+{remaining} more)")
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_all_installed = !this.show_all_installed;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        body = body.child(section(
            pal,
            tr!("switcher_designer.installed").to_string(),
            Some(total),
            rows,
        ));
    }
    body.child(
        div().pt_2().border_t_1().border_color(pal.border).child(
            control_button("choose-app")
                .w_full()
                .outline()
                .icon(lucide("action-icons/folder.svg"))
                .label(tr!("switcher_designer.choose_app").to_string())
                .on_click(cx.listener(|this, _, _, cx| this.choose_path(PathChoice::App, cx))),
        ),
    )
    .into_any_element()
}

/// Whether an app matches the search: an empty query matches everything, otherwise
/// the name or the id contains it, ignoring case.
pub(super) fn app_matches(query: &str, id: &str, name: &str) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty() || name.to_lowercase().contains(&query) || id.to_lowercase().contains(&query)
}

/// A 20 px app icon (from the pre-resolved cache) or deterministic tinted
/// letter monogram matching the overlay card — zero disk I/O during render.
fn app_icon_thumb(view: &SwitcherDesignerView, _pal: Palette, id: &str, name: &str) -> AnyElement {
    match view.resolved_icons.get(id).cloned() {
        Some(chosen) => img(chosen)
            .w(px(20.0))
            .h(px(20.0))
            .flex_none()
            .into_any_element(),
        None => div()
            .w(px(20.0))
            .h(px(20.0))
            .flex_none()
            .rounded(px(5.0))
            .bg(letter_tint(name))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(gpui::white())
            .child(
                name.chars()
                    .next()
                    .map(|c| c.to_uppercase().to_string())
                    .unwrap_or_default(),
            )
            .into_any_element(),
    }
}

/// One app row: icon, truncated name with tooltip, placed checkmark, and `+`.
fn app_row(
    view: &SwitcherDesignerView,
    pal: Palette,
    scope: &'static str,
    id: &str,
    name: String,
    placed: bool,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    let face = app_icon_thumb(view, pal, id, &name);
    let item_id = id.to_owned();
    let item_name = name.clone();
    h_flex()
        .id(ElementId::Name(format!("switcher-app-{scope}-{id}").into()))
        .h(px(32.0))
        .px_2p5()
        .gap_2()
        .items_center()
        .rounded(pal.control_radius)
        .hover(|style| style.bg(pal.control_hover))
        .cursor_grab()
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
                ElementId::Name(format!("switcher-app-name-{scope}-{id}").into()),
                name,
                12.5,
            )
            .flex_1(),
        )
        .when(placed, |row| {
            row.child(
                Icon::empty()
                    .path("action-icons/check.svg")
                    .size(px(12.0))
                    .text_color(theme::accent()),
            )
        })
        .when(!placed, |row| {
            row.child(lucide(PLUS_ICON).size(px(12.0)).text_color(pal.text_muted))
        })
        .into_any_element()
}

const MATERIALS: [(Material, &str); 4] = [
    (Material::Solid, "switcher_designer.material_solid"),
    (
        Material::Translucent,
        "switcher_designer.material_translucent",
    ),
    (Material::Frosted, "switcher_designer.material_frosted"),
    (Material::LiquidGlass, "switcher_designer.material_liquid"),
];
const CORNERS: [(Corners, &str); 3] = [
    (Corners::Sharp, "switcher_designer.corners_sharp"),
    (Corners::Soft, "switcher_designer.corners_soft"),
    (Corners::Round, "switcher_designer.corners_round"),
];
const TILE_STYLES: [(TileStyle, &str); 5] = [
    (TileStyle::Filled, "switcher_designer.tiles_filled"),
    (TileStyle::Glass, "switcher_designer.tiles_glass"),
    (TileStyle::Icon, "switcher_designer.tiles_icon"),
    (TileStyle::Outlined, "switcher_designer.tiles_outlined"),
    (TileStyle::Bare, "switcher_designer.tiles_bare"),
];
const STATUS_STYLES: [(StatusStyle, &str); 3] = [
    (StatusStyle::Subtle, "switcher_designer.status_subtle"),
    (StatusStyle::Tinted, "switcher_designer.status_tinted"),
    (StatusStyle::Bordered, "switcher_designer.status_bordered"),
];
/// The field of the status colours that holds one status.
type ColorSlot = fn(&mut StatusColors) -> &mut Rgb;
/// The statuses in the order the Look tab lists them, each with the field that
/// holds its colour.
const STATUSES: [(&str, ColorSlot); 5] = [
    ("switcher_designer.status_active", |c| &mut c.active),
    ("switcher_designer.status_open", |c| &mut c.open),
    ("switcher_designer.status_minimized", |c| &mut c.minimized),
    ("switcher_designer.status_windowless", |c| &mut c.windowless),
    ("switcher_designer.status_closed", |c| &mut c.closed),
];
/// The colours a status can be given.
const STATUS_SWATCHES: [Rgb; 8] = [
    Rgb {
        r: 59,
        g: 130,
        b: 246,
    },
    Rgb {
        r: 16,
        g: 185,
        b: 129,
    },
    Rgb {
        r: 245,
        g: 158,
        b: 11,
    },
    Rgb {
        r: 239,
        g: 68,
        b: 68,
    },
    Rgb {
        r: 168,
        g: 85,
        b: 247,
    },
    Rgb {
        r: 236,
        g: 72,
        b: 153,
    },
    Rgb {
        r: 20,
        g: 184,
        b: 166,
    },
    Rgb {
        r: 100,
        g: 116,
        b: 139,
    },
];
const DENSITIES: [(Density, &str); 3] = [
    (Density::Compact, "switcher_designer.density_compact"),
    (Density::Regular, "switcher_designer.density_regular"),
    (Density::Roomy, "switcher_designer.density_roomy"),
];
const THEMES: [(Theme, &str); 9] = [
    (Theme::Graphite, "switcher_designer.theme_graphite"),
    (Theme::Midnight, "switcher_designer.theme_midnight"),
    (Theme::Slate, "switcher_designer.theme_slate"),
    (Theme::Aurora, "switcher_designer.theme_aurora"),
    (Theme::Nord, "switcher_designer.theme_nord"),
    (Theme::Espresso, "switcher_designer.theme_espresso"),
    (Theme::Mono, "switcher_designer.theme_mono"),
    (Theme::Paper, "switcher_designer.theme_paper"),
    (Theme::Mist, "switcher_designer.theme_mist"),
];

/// The Look tab: 9 visual theme preview cards, preset + custom hex accent
/// picker, Material + live Opacity slider, Corners, Tile styles (incl. Glass),
/// Density, and a separated Reset footer.
fn look_body(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    let current = view.appearance().clone();
    let shown_opacity = view.opacity_slider.shown(current.opacity);

    v_flex()
        .gap_4()
        .child(field(
            pal,
            tr!("switcher_designer.look_theme").to_string(),
            theme_swatch_grid(&current, pal, cx),
        ))
        .child(accent_section(view, &current, pal, cx))
        .child(field(
            pal,
            tr!("switcher_designer.look_material").to_string(),
            segmented_appearance(
                cx,
                "look-material",
                &current,
                &MATERIALS,
                |a| a.material,
                |a, v| a.material = v,
            ),
        ))
        .child(
            SliderRow::new(
                tr!("switcher_designer.opacity"),
                Slider::new(view.opacity_slider.slider()).horizontal(),
            )
            .value(format!("{shown_opacity}%"), ["100%"]),
        )
        .child(field(
            pal,
            tr!("switcher_designer.look_corners").to_string(),
            segmented_appearance(
                cx,
                "look-corners",
                &current,
                &CORNERS,
                |a| a.corners,
                |a, v| a.corners = v,
            ),
        ))
        .child(field(
            pal,
            tr!("switcher_designer.look_tiles").to_string(),
            segmented_appearance(
                cx,
                "look-tiles",
                &current,
                &TILE_STYLES,
                |a| a.tiles,
                |a, v| a.tiles = v,
            ),
        ))
        .child(field(
            pal,
            tr!("switcher_designer.status_style").to_string(),
            segmented_appearance(
                cx,
                "look-status",
                &current,
                &STATUS_STYLES,
                |a| a.status_style,
                |a, v| a.status_style = v,
            ),
        ))
        .when(current.status_style != StatusStyle::Subtle, |col| {
            col.child(status_colors(&current, pal, cx))
        })
        .child(field(
            pal,
            tr!("switcher_designer.look_density").to_string(),
            segmented_appearance(
                cx,
                "look-density",
                &current,
                &DENSITIES,
                |a| a.density,
                |a, v| a.density = v,
            ),
        ))
        .child(
            div().pt_3().border_t_1().border_color(pal.border).child(
                control_button("look-reset")
                    .w_full()
                    .outline()
                    .icon(lucide("action-icons/rotate-ccw.svg"))
                    .label(tr!("switcher_designer.look_reset"))
                    .disabled(current.is_default())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.change_appearance(Appearance::default(), cx);
                    })),
            ),
        )
        .into_any_element()
}

/// One line per app status: its name and the colours it can take.
fn status_colors(
    current: &Appearance,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    let mut list = v_flex().gap_2();
    for (row, (key, slot)) in STATUSES.into_iter().enumerate() {
        let mut swatches = h_flex().gap_1();
        for (index, rgb) in STATUS_SWATCHES.into_iter().enumerate() {
            let mut next = current.clone();
            let selected = *slot(&mut next.status_colors) == rgb;
            *slot(&mut next.status_colors) = rgb;
            swatches = swatches.child(
                div()
                    .id(("look-status-color", row * STATUS_SWATCHES.len() + index))
                    .size(px(18.0))
                    .rounded_full()
                    .bg(openlogi_ui::switcher_palette::custom(rgb))
                    .border_2()
                    .border_color(if selected {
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
        list = list.child(
            h_flex()
                .justify_between()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_caption()
                        .text_color(pal.text_primary)
                        .child(tr!(key).to_string()),
                )
                .child(swatches),
        );
    }
    list.into_any_element()
}

/// 2-column grid of visual theme preview cards showing each theme's real card,
/// tile, and accent palette with unmistakable selected border + fill.
fn theme_swatch_grid(
    current: &Appearance,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let cards: Vec<AnyElement> = THEMES
        .into_iter()
        .enumerate()
        .map(|(index, (theme_kind, key))| {
            let selected = current.theme == theme_kind;
            let mut next = current.clone();
            next.theme = theme_kind;
            let preview_pal = openlogi_ui::switcher_palette::Palette::of(&next);
            let label = tr!(key).to_string();
            h_flex()
                .id(("look-theme", index))
                .flex_1()
                .min_w_0()
                .h(px(38.0))
                .px_2()
                .gap_2()
                .items_center()
                .rounded(pal.control_radius)
                .bg(pal.page)
                .selected_border(selected, pal)
                .selected_fill(selected)
                .when(!selected, |card| card.hover(|s| s.bg(pal.control_hover)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_appearance(next.clone(), cx);
                }))
                .child(
                    // Miniature preview of this theme's card + tile + accented selected tile.
                    h_flex()
                        .flex_none()
                        .w(px(32.0))
                        .h(px(22.0))
                        .px(px(3.0))
                        .gap(px(2.0))
                        .items_center()
                        .justify_center()
                        .rounded(px(5.0))
                        .bg(preview_pal.card)
                        .border_1()
                        .border_color(preview_pal.border)
                        .child(
                            div()
                                .size(px(10.0))
                                .rounded(px(2.5))
                                .bg(preview_pal.tile)
                                .border_1()
                                .border_color(preview_pal.tile_border),
                        )
                        .child(
                            div()
                                .size(px(10.0))
                                .rounded(px(2.5))
                                .bg(preview_pal.tile_selected)
                                .border_1()
                                .border_color(preview_pal.accent),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_caption()
                        .when(selected, |t| t.font_weight(FontWeight::SEMIBOLD))
                        .text_color(pal.text_primary)
                        .child(label),
                )
                .when(selected, |card| {
                    card.child(
                        lucide("action-icons/check.svg")
                            .size(px(12.0))
                            .text_color(theme::accent()),
                    )
                })
                .into_any_element()
        })
        .collect();

    let mut grid = v_flex().gap_1p5();
    let mut iter = cards.into_iter();
    while let Some(left) = iter.next() {
        let mut row = h_flex().gap_1p5().child(left);
        if let Some(right) = iter.next() {
            row = row.child(right);
        } else {
            row = row.child(div().flex_1());
        }
        grid = grid.child(row);
    }
    grid
}

/// Custom `#RRGGBB` input row with live colour dot and apply button.
fn custom_hex_row(
    view: &SwitcherDesignerView,
    current: &Appearance,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let typed = view.custom_hex_input.read(cx).value().to_string();
    let parsed_hex = Rgb::from_hex(&typed);
    let preview_accent = parsed_hex.map_or(current.accent, Accent::Custom);
    let preview_colour = openlogi_ui::switcher_palette::Palette::of(&Appearance {
        accent: preview_accent,
        ..current.clone()
    })
    .accent;
    h_flex()
        .gap_2()
        .items_center()
        .child(
            div()
                .size(px(22.0))
                .flex_none()
                .rounded_full()
                .bg(preview_colour)
                .border_1()
                .border_color(pal.border),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(control_input(&view.custom_hex_input)),
        )
        .child(
            control_button("look-accent-custom-apply")
                .outline()
                .disabled(parsed_hex.is_none())
                .label(tr!("switcher_designer.accent_custom").to_string())
                .on_click(cx.listener(|this, _, _, cx| this.commit_custom_hex(cx))),
        )
}

/// Accent swatch row plus a custom `#RRGGBB` hex picker for `Accent::Custom`.
fn accent_section(
    view: &SwitcherDesignerView,
    current: &Appearance,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    const ACCENTS: [(Accent, &str); 9] = [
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
    let active_name = match current.accent {
        Accent::Custom(rgb) => Some(rgb.to_hex()),
        preset => ACCENTS
            .iter()
            .find(|(accent, _)| *accent == preset)
            .map(|(_, key)| tr!(*key).to_string()),
    };

    let mut swatches = h_flex().gap_1p5().flex_wrap().items_center();
    for (index, (accent, key)) in ACCENTS.into_iter().enumerate() {
        let selected = current.accent == accent;
        let mut next = current.clone();
        next.accent = accent;
        let colour = openlogi_ui::switcher_palette::Palette::of(&next).accent;
        let rgb = colour.to_rgb();
        let lum = 0.2126 * rgb.r + 0.7152 * rgb.g + 0.0722 * rgb.b;
        let check_color = if lum > 0.55 {
            gpui::black()
        } else {
            gpui::white()
        };
        let tip = SharedString::from(tr!(key).to_string());
        swatches = swatches.child(
            div()
                .id(("look-accent", index))
                .size(px(26.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_2()
                .border_color(if selected {
                    pal.text_primary
                } else {
                    gpui::transparent_black()
                })
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_appearance(next.clone(), cx);
                }))
                .child(
                    div()
                        .size(px(19.0))
                        .rounded_full()
                        .bg(colour)
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(selected, |swatch| {
                            swatch.child(
                                lucide("action-icons/check.svg")
                                    .size(px(11.0))
                                    .text_color(check_color),
                            )
                        }),
                ),
        );
    }

    field_with_value(
        pal,
        tr!("switcher_designer.look_accent").to_string(),
        active_name,
        v_flex()
            .gap_2()
            .child(swatches)
            .child(custom_hex_row(view, current, pal, cx)),
    )
}

/// Full-width segmented control for mutually exclusive Appearance options with
/// high-contrast `.selected_segment` styling. Automatically wraps 4+ options
/// into two balanced rows so labels never truncate at narrow sidebar widths.
fn segmented_appearance<T: Copy + PartialEq + 'static>(
    cx: &mut gpui::Context<SwitcherDesignerView>,
    prefix: &'static str,
    current: &Appearance,
    options: &[(T, &'static str)],
    value_of: fn(&Appearance) -> T,
    set: fn(&mut Appearance, T),
) -> AnyElement {
    let build_row = |row_idx: usize,
                     base_offset: usize,
                     slice: &[(T, &'static str)],
                     cx: &mut gpui::Context<SwitcherDesignerView>| {
        let mut group = ButtonGroup::new(ElementId::Name(format!("{prefix}-row-{row_idx}").into()))
            .outline()
            .w_full();
        for (i, (value, key)) in slice.iter().enumerate() {
            let index = base_offset + i;
            let value = *value;
            let selected = value_of(current) == value;
            let mut next = current.clone();
            set(&mut next, value);
            group = group.child(
                control_button(ElementId::Name(format!("{prefix}-{index}").into()))
                    .flex_1()
                    .label(tr!(*key))
                    .selected(selected)
                    .selected_segment(selected, cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change_appearance(next.clone(), cx);
                    })),
            );
        }
        group
    };
    if options.len() >= 4 {
        let split = options.len().div_ceil(2);
        let (top, bottom) = options.split_at(split);
        return v_flex()
            .gap_1p5()
            .w_full()
            .child(build_row(0, 0, top, cx))
            .child(build_row(1, split, bottom, cx))
            .into_any_element();
    }
    build_row(0, 0, options, cx).into_any_element()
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

/// Header summary card inside the Inspector naming the selected object and type.
fn selection_banner(
    pal: Palette,
    kind_label: SharedString,
    title: String,
    leading: Option<AnyElement>,
) -> impl IntoElement {
    h_flex()
        .w_full()
        .p_2p5()
        .gap_2()
        .items_center()
        .rounded(pal.control_radius)
        .border_1()
        .border_color(pal.border)
        .bg(pal.page)
        .children(leading)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_body()
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_primary)
                .child(title),
        )
        .child(
            div()
                .flex_none()
                .px_2()
                .py_0p5()
                .rounded_full()
                .bg(theme::accent_tint())
                .text_size(px(11.0))
                .text_color(theme::accent())
                .child(kind_label),
        )
}

/// One inspector toggle row: label on left, OpenLogi Toggle switch on right.
fn inspector_toggle_row(
    id: &'static str,
    pal: Palette,
    label: SharedString,
    checked: bool,
    on_change: impl Fn(&bool, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    h_flex()
        .w_full()
        .justify_between()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_body()
                .text_color(pal.text_primary)
                .child(label),
        )
        .child(Toggle::new(id).selected(checked).on_change(on_change))
}

fn tile_header_info(
    view: &SwitcherDesignerView,
    pal: Palette,
    content: &TileContent,
) -> (String, Option<AnyElement>) {
    match content {
        TileContent::App(id) => {
            let display = app_name(view, id);
            let thumb = app_icon_thumb(view, pal, id, &display);
            (display, Some(thumb))
        }
        TileContent::Action(entry) => {
            let label = entry.custom_label().filter(|s| !s.is_empty()).map_or_else(
                || tr!("switcher_designer.action").to_string(),
                str::to_owned,
            );
            let icon_path = entry
                .custom_icon()
                .unwrap_or_else(|| ActionRingIcon::for_action(entry.action()))
                .asset_path();
            (
                label,
                Some(
                    lucide(icon_path)
                        .size(px(16.0))
                        .text_color(pal.text_muted)
                        .into_any_element(),
                ),
            )
        }
        TileContent::Widget(widget) => (
            super::widget_title(widget).to_string(),
            Some(
                lucide(widget_icon(widget))
                    .size(px(16.0))
                    .text_color(pal.text_muted)
                    .into_any_element(),
            ),
        ),
        TileContent::Slot => (tr!("switcher_designer.slot").to_string(), None),
    }
}

fn tile_footer(
    pal: Palette,
    row_id: u16,
    index: usize,
    content: &TileContent,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let mut footer = v_flex()
        .gap_2()
        .pt_3()
        .border_t_1()
        .border_color(pal.border);
    if let TileContent::App(id) = content {
        let id = id.clone();
        footer = footer.child(
            control_button("tile-never-show")
                .w_full()
                .outline()
                .icon(lucide("action-icons/ban.svg"))
                .label(tr!("switcher_designer.never_show").to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = this.edit(cx, |layout| layout.set_never_show(&id, Membership::Listed));
                })),
        );
    }
    footer.child(
        control_button("tile-remove")
            .w_full()
            .danger()
            .label(tr!("switcher_designer.remove").to_string())
            .on_click(cx.listener(move |this, _, _, cx| {
                let _ = this.edit(cx, |layout| layout.remove_tile(row_id, index));
                this.select(Selection::None, cx);
            })),
    )
}

/// The colour a typed text names: one hex colour, or two for a gradient.
fn parse_tint(text: &str) -> Option<TileTint> {
    let mut colours = text.split([' ', ',']).filter(|part| !part.is_empty());
    let from = Rgb::from_hex(colours.next()?)?;
    match colours.next() {
        None => Some(TileTint::Solid(from)),
        Some(to) => Some(TileTint::Gradient {
            from,
            to: Rgb::from_hex(to)?,
            angle: 135,
        }),
    }
}

/// Resolve `(icon_path, display_name)` for the tile at `(row_id, index)`.
fn selected_tile_icon_info(
    view: &SwitcherDesignerView,
    row_id: u16,
    index: usize,
) -> (Option<String>, String) {
    view.draft()
        .rows
        .iter()
        .find(|r| r.id == row_id)
        .and_then(|r| r.tiles.get(index))
        .map_or((None, String::new()), |tile| match &tile.content {
            TileContent::App(id) => (view.sources.icons.get(id).cloned(), app_name(view, id)),
            TileContent::Action(entry) => {
                (None, entry.custom_label().unwrap_or_default().to_owned())
            }
            TileContent::Widget(w) => (None, super::widget_title(w).to_string()),
            TileContent::Slot => (None, String::new()),
        })
}

/// Preset gradient swatches for a tile's colour override, including `None` and
/// automatic app-icon colour detection (`TileTint::Icon`).
fn tint_swatches(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
    row_id: u16,
    index: usize,
    current: Option<TileTint>,
) -> gpui::Div {
    let (icon_path, tile_name) = selected_tile_icon_info(view, row_id, index);
    let mut swatches = h_flex().gap_1p5().flex_wrap().items_center();
    let choices = std::iter::once((None, None))
        .chain(std::iter::once((Some("icon"), Some(TileTint::Icon))))
        .chain(TileTint::PRESETS.map(|(name, tint)| (Some(name), Some(tint))));
    for (position, (name, choice)) in choices.enumerate() {
        let selected = current == choice;
        let fill_pair = choice.map(|tint| {
            openlogi_ui::switcher_card::tint_fill_with_icon(tint, icon_path.as_deref(), &tile_name)
        });
        let fill = fill_pair.map(|(bg, _)| bg);
        let check_color = if fill_pair.is_some_and(|(_, light)| light) {
            gpui::black()
        } else {
            gpui::white()
        };
        let is_auto_icon = choice == Some(TileTint::Icon);
        let tip = name.map(|n| {
            if n == "icon" {
                return tr!("switcher_designer.tiles_icon");
            }
            let mut chars = n.chars();
            let title = match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            };
            SharedString::from(title)
        });
        swatches = swatches.child(
            div()
                .id(("tile-tint", position))
                .size(px(30.0))
                .rounded(px(8.0))
                .border_2()
                .border_color(if selected {
                    theme::accent()
                } else {
                    pal.border
                })
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .when_some(fill, gpui::Styled::bg)
                .when_some(tip, |swatch, tip| {
                    swatch.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                })
                .when(choice.is_none(), |swatch| {
                    swatch
                        .tooltip(|window, cx| {
                            Tooltip::new(tr!("switcher_designer.tile_color_none")).build(window, cx)
                        })
                        .child(
                            lucide("action-icons/ban.svg")
                                .size(px(14.0))
                                .text_color(pal.text_muted),
                        )
                })
                .when(is_auto_icon && !selected, |swatch| {
                    swatch.child(
                        lucide("action-icons/sparkles.svg")
                            .size(px(13.0))
                            .text_color(check_color),
                    )
                })
                .when(selected && choice.is_some(), |swatch| {
                    swatch.child(
                        lucide("action-icons/check.svg")
                            .size(px(12.0))
                            .text_color(check_color),
                    )
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = this.edit(cx, |layout| layout.set_tile_tint(row_id, index, choice));
                })),
        );
    }
    swatches
}

/// The tile's colour: none, auto icon colour, a ready gradient, or typed
/// colours, plus angle pills when a gradient is active.
fn tint_field(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
    row_id: u16,
    index: usize,
    current: Option<TileTint>,
) -> AnyElement {
    let (icon_path, tile_name) = selected_tile_icon_info(view, row_id, index);
    let swatches = tint_swatches(view, pal, cx, row_id, index, current);
    let typed = parse_tint(&view.tint_input.read(cx).value());
    let live_fill = typed.or(current).map(|tint| {
        openlogi_ui::switcher_card::tint_fill_with_icon(tint, icon_path.as_deref(), &tile_name).0
    });
    let mut block = v_flex().gap_2().child(swatches);
    if let Some(TileTint::Gradient { from, to, angle }) = current {
        let mut angles = h_flex().gap_1p5();
        for (deg, label) in [(90_u16, "90° →"), (135_u16, "135° ↘"), (180_u16, "180° ↓")] {
            let active = angle == deg;
            let next = Some(TileTint::Gradient {
                from,
                to,
                angle: deg,
            });
            angles = angles.child(
                Pill::new(
                    ElementId::Name(format!("tile-tint-angle-{deg}").into()),
                    label,
                )
                .selected(active)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = this.edit(cx, |layout| layout.set_tile_tint(row_id, index, next));
                })),
            );
        }
        block = block.child(angles);
    }
    block = block.child(
        h_flex()
            .gap_2()
            .items_center()
            .child(
                div()
                    .size(px(22.0))
                    .flex_none()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(pal.border)
                    .when_some(live_fill, gpui::Styled::bg),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(control_input(&view.tint_input)),
            )
            .child(
                control_button("tile-tint-apply")
                    .outline()
                    .label(tr!("switcher_designer.tile_color_custom"))
                    .disabled(typed.is_none())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let typed = parse_tint(&this.tint_input.read(cx).value());
                        if typed.is_some() {
                            let _ =
                                this.edit(cx, |layout| layout.set_tile_tint(row_id, index, typed));
                        }
                    })),
            ),
    );
    field(pal, tr!("switcher_designer.tile_color").to_string(), block)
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
    let (name, leading) = tile_header_info(view, pal, &tile.content);
    let max_w = layout.columns.saturating_sub(tile.col);
    let max_h = MAX_ROW_HEIGHT.saturating_sub(tile.line);
    let mut size_row = h_flex().gap_1p5().flex_wrap();
    for (w, h) in TILE_SIZES {
        let selected = tile.w == w && tile.h == h;
        let fits = w <= max_w && h <= max_h;
        size_row = size_row.child(
            Pill::new(
                ElementId::Name(format!("tile-size-{w}x{h}").into()),
                format!("{w}×{h}"),
            )
            .selected(selected)
            .disabled(!fits)
            .on_click(cx.listener(move |this, _, _, cx| {
                let _ = this.edit(cx, |layout| layout.resize_tile(row_id, index, w, h));
            })),
        );
    }

    let weak = cx.entity().downgrade();
    let mut column = v_flex()
        .gap_4()
        .child(selection_banner(
            pal,
            tr!("switcher_designer.selected_tile"),
            name,
            leading,
        ))
        .child(field(
            pal,
            tr!("switcher_designer.size").to_string(),
            size_row,
        ))
        .child(inspector_toggle_row(
            "tile-lock-toggle",
            pal,
            tr!("switcher_designer.lock"),
            tile.locked,
            move |checked, _, cx| {
                let locked = *checked;
                let _ = weak.update(cx, |this, cx| {
                    let _ = this.edit(cx, |layout| layout.set_tile_locked(row_id, index, locked));
                });
            },
        ));

    column = column.child(tint_field(view, pal, cx, row_id, index, tile.tint));
    if let TileContent::Widget(Widget::Clock(style)) = &tile.content {
        column = column.child(field(
            pal,
            tr!("switcher_designer.clock_format").to_string(),
            layout_toggle(
                cx,
                "tile-clock-format",
                *style,
                [
                    (
                        ClockStyle::H24,
                        "tile-clock-24h",
                        tr!("switcher_designer.clock_24h"),
                    ),
                    (
                        ClockStyle::H12,
                        "tile-clock-12h",
                        tr!("switcher_designer.clock_12h"),
                    ),
                ],
                move |layout, choice| {
                    layout.set_tile_content(
                        row_id,
                        index,
                        TileContent::Widget(Widget::Clock(choice)),
                    )
                },
            ),
        ));
    }
    if let TileContent::Action(entry) = &tile.content {
        column = action_style_editor(view, pal, cx, row_id, index, entry, column);
    }
    if let TileContent::App(app_id) = &tile.content {
        column = column.child(pinned_setups_inspector(pal, app_id, cx));
    }
    column
        .child(tile_footer(pal, row_id, index, &tile.content, cx))
        .into_any_element()
}

#[expect(
    clippy::too_many_lines,
    reason = "one GPUI render or dispatch unit whose builder chain reads top to bottom; splitting it would scatter shared captures"
)]
fn pinned_setups_inspector(
    pal: Palette,
    app_id: &str,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    let app_key = app_id.to_owned();
    let (pins, presets) = AppState::try_read(cx).map_or_else(
        || (Vec::new(), default_window_size_presets()),
        |state| {
            let ws = state.workspace_settings();
            (
                openlogi_core::workspaces::pinned_setups(&ws.app_pinned_setups, &app_key).to_vec(),
                ws.size_presets.clone(),
            )
        },
    );

    let mut list = v_flex().gap_1p5();
    if pins.is_empty() {
        list = list.child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("switcher_designer.pinned_setups_empty")),
        );
    } else {
        for (idx, pin) in pins.iter().enumerate() {
            let pin_id = pin.id;
            let key_rm = app_key.clone();
            let title = pin
                .title
                .clone()
                .unwrap_or_else(|| format!("Setup {}", idx + 1));
            list = list.child(
                h_flex()
                    .w_full()
                    .px_2()
                    .py_1()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .rounded(pal.control_radius)
                    .bg(pal.page)
                    .border_1()
                    .border_color(pal.border)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_caption()
                            .truncate()
                            .child(format!("{}. {title}", idx + 1)),
                    )
                    .child(
                        Button::new(("pin-setup-rm", idx))
                            .xsmall()
                            .ghost()
                            .label("✕")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                let k = key_rm.clone();
                                AppState::apply(cx, move |state| {
                                    state.commit_workspace_settings(|ws| {
                                        ws.unpin_setup(&k, pin_id);
                                    })
                                });
                            })),
                    ),
            );
        }
    }

    let mut quick_adds = h_flex().gap_1p5().flex_wrap();
    if pins.len() < 6 {
        let quick_choices: Vec<(String, DisplayRole, SizeTarget)> = presets
            .iter()
            .filter(|p| p.show_in_menus)
            .take(3)
            .map(|p| {
                let role = if matches!(p.kind, WindowSizeKind::NativeFullScreen) {
                    DisplayRole::Nth(1)
                } else {
                    DisplayRole::Current
                };
                (p.title.clone(), role, SizeTarget::Preset(p.id))
            })
            .collect();
        for (qi, (title, role, size)) in quick_choices.into_iter().enumerate() {
            let k_add = app_key.clone();
            quick_adds = quick_adds.child(
                Pill::new(
                    ElementId::Name(format!("pin-add-{qi}").into()),
                    format!("+ {title}"),
                )
                .on_click(cx.listener(move |_, _, _, cx| {
                    let k = k_add.clone();
                    let setup = TilePinnedSetup {
                        id: Uuid::new_v4(),
                        title: Some(title.clone()),
                        placement: WindowPlacement {
                            display: role.clone(),
                            desktop: DesktopTarget::Current,
                            size,
                        },
                    };
                    AppState::apply(cx, move |state| {
                        state.commit_workspace_settings(|ws| {
                            ws.pin_setup(&k, setup);
                        })
                    });
                })),
            );
        }
    }

    field(
        pal,
        tr!("switcher_designer.pinned_setups").to_string(),
        v_flex().gap_2().child(list).child(quick_adds),
    )
    .into_any_element()
}

/// The Label box and the Icon grid of an action tile.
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
    let mut grid = h_flex().flex_wrap().gap_1p5();
    for (position, icon) in ActionRingIcon::ALL.into_iter().enumerate() {
        let selected = current == Some(icon);
        let tip = SharedString::from(rust_i18n::t!(icon.translation_key()).to_string());
        grid = grid.child(
            div()
                .id(("tile-icon", position))
                .size(px(30.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(pal.control_radius)
                .bg(pal.page)
                .selected_border(selected, pal)
                .selected_fill(selected)
                .when(!selected, |el| el.hover(|s| s.bg(pal.control_hover)))
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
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
                }))
                .child(
                    Icon::empty()
                        .path(icon.asset_path())
                        .size(px(14.0))
                        .text_color(if selected {
                            theme::accent()
                        } else {
                            pal.text_muted
                        }),
                ),
        );
    }
    let mut icon_block = v_flex().gap_2().child(grid);
    if current.is_some() {
        icon_block = icon_block.child(
            Button::new("tile-icon-clear")
                .xsmall()
                .ghost()
                .label(tr!("switcher_designer.clear_icon"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.restyle_tile(
                        row_id,
                        index,
                        |entry| {
                            let label = entry.custom_label().map(str::to_owned);
                            super::recipes::restyled(entry, None, label)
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
        .child(field(
            pal,
            tr!("switcher_designer.icon").to_string(),
            icon_block,
        ))
}

fn row_height_stepper(
    pal: Palette,
    row_id: u16,
    height: u8,
    min_height: u8,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let height_label: SharedString = match height {
        1 => tr!("switcher_designer.row_line"),
        n => tr!("switcher_designer.row_lines", count => n),
    };
    h_flex()
        .h(px(theme::CONTROL_H))
        .items_center()
        .rounded(pal.control_radius)
        .border_1()
        .border_color(pal.border)
        .bg(pal.page)
        .child(
            control_button("inspector-row-height-down")
                .ghost()
                .h(px(theme::CONTROL_H - 2.0))
                .w(px(30.0))
                .icon(lucide(MINUS_ICON))
                .disabled(height <= min_height)
                .tooltip(tr!("switcher_designer.shorter").to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = this.edit(cx, |layout| {
                        layout.set_row_height(row_id, height.saturating_sub(1).max(1))
                    });
                })),
        )
        .child(
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_caption()
                .font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
                .text_color(pal.text_primary)
                .child(height_label),
        )
        .child(
            control_button("inspector-row-height-up")
                .ghost()
                .h(px(theme::CONTROL_H - 2.0))
                .w(px(30.0))
                .icon(lucide(PLUS_ICON))
                .disabled(height >= MAX_ROW_HEIGHT)
                .tooltip(tr!("switcher_designer.taller").to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = this.edit(cx, |layout| {
                        layout.set_row_height(row_id, height.saturating_add(1))
                    });
                })),
        )
}

fn automatic_row_controls(
    pal: Palette,
    row_id: u16,
    filled: bool,
    row_align: RowAlign,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let weak_fill = cx.entity().downgrade();
    v_flex()
        .gap_4()
        .child(inspector_toggle_row(
            "row-fill-toggle",
            pal,
            tr!("switcher_designer.fill_rest"),
            filled,
            move |checked, _, cx| {
                let next = if *checked { Fill::Rest } else { Fill::Off };
                let _ = weak_fill.update(cx, |this, cx| {
                    let _ = this.edit(cx, |layout| layout.set_row_fill(row_id, next));
                });
            },
        ))
        .child(field(
            pal,
            tr!("switcher_designer.row_alignment").to_string(),
            layout_toggle(
                cx,
                "row-align-group",
                row_align,
                [
                    (RowAlign::Centre, "row-align-centre", tr!("common.middle")),
                    (RowAlign::Start, "row-align-start", tr!("common.left")),
                ],
                move |layout, align| layout.set_row_align(row_id, align),
            ),
        ))
}

fn clipboard_section_controls(
    pal: Palette,
    row: &openlogi_core::switcher_layout::Row,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let row_id = row.id;
    let weak_pin = cx.entity().downgrade();
    let weak_show = cx.entity().downgrade();
    v_flex()
        .gap_3()
        .child(clipboard_mode_field(pal, row, cx))
        .child(clipboard_rows_field(pal, row, cx))
        .child(inspector_toggle_row(
            "inspector-clipboard-pinned-only",
            pal,
            tr!("switcher_designer.clipboard_pinned_only"),
            row.clipboard_pinned_only,
            move |checked, _, cx| {
                let next = *checked;
                let _ = weak_pin.update(cx, |this, cx| {
                    let _ = this.edit(cx, |layout| layout.set_clipboard_pinned_only(row_id, next));
                });
            },
        ))
        .child(inspector_toggle_row(
            "inspector-clipboard-show-contents",
            pal,
            tr!("switcher_designer.clipboard_show_contents"),
            row.clipboard_show_contents,
            move |checked, _, cx| {
                let next = *checked;
                let _ = weak_show.update(cx, |this, cx| {
                    let _ = this.edit(cx, |layout| {
                        layout.set_clipboard_show_contents(row_id, next)
                    });
                });
            },
        ))
}

/// The List/Grid switch for a row's clipboard section.
fn clipboard_mode_field(
    pal: Palette,
    row: &openlogi_core::switcher_layout::Row,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let row_id = row.id;
    field(
        pal,
        tr!("switcher_designer.clipboard_mode").to_string(),
        layout_toggle(
            cx,
            "row-clipboard-mode",
            row.clipboard_mode,
            [
                (
                    openlogi_core::switcher_layout::ClipboardSectionMode::List,
                    "row-clipboard-list",
                    tr!("switcher_designer.clipboard_list"),
                ),
                (
                    openlogi_core::switcher_layout::ClipboardSectionMode::Grid,
                    "row-clipboard-grid",
                    tr!("switcher_designer.clipboard_grid"),
                ),
            ],
            move |layout, mode| layout.set_clipboard_mode(row_id, mode),
        ),
    )
}

/// The stepper for how many clipboard rows a row shows.
fn clipboard_rows_field(
    pal: Palette,
    row: &openlogi_core::switcher_layout::Row,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let row_id = row.id;
    let clip_rows = row.clipboard_rows;
    field(
        pal,
        tr!("switcher_designer.clipboard_items").to_string(),
        h_flex()
            .h(px(theme::CONTROL_H))
            .items_center()
            .rounded(pal.control_radius)
            .border_1()
            .border_color(pal.border)
            .bg(pal.page)
            .child(
                control_button("inspector-clipboard-rows-down")
                    .ghost()
                    .h(px(theme::CONTROL_H - 2.0))
                    .w(px(30.0))
                    .icon(lucide(MINUS_ICON))
                    .disabled(clip_rows <= 1)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let _ = this.edit(cx, |layout| {
                            layout.set_clipboard_rows(row_id, clip_rows.saturating_sub(1).max(1))
                        });
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_caption()
                    .font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
                    .text_color(pal.text_primary)
                    .child(clip_rows.to_string()),
            )
            .child(
                control_button("inspector-clipboard-rows-up")
                    .ghost()
                    .h(px(theme::CONTROL_H - 2.0))
                    .w(px(30.0))
                    .icon(lucide(PLUS_ICON))
                    .disabled(clip_rows >= openlogi_core::switcher_layout::MAX_CLIPBOARD_ROWS)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let _ = this.edit(cx, |layout| {
                            layout.set_clipboard_rows(
                                row_id,
                                clip_rows
                                    .saturating_add(1)
                                    .min(openlogi_core::switcher_layout::MAX_CLIPBOARD_ROWS),
                            )
                        });
                    })),
            ),
    )
}

fn windows_grouping_field(
    pal: Palette,
    row_id: u16,
    windows: WindowsMode,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> impl IntoElement {
    field(
        pal,
        tr!("switcher_designer.windows_grouping").to_string(),
        layout_toggle(
            cx,
            "row-windows-mode",
            windows,
            [
                (
                    WindowsMode::PerApp,
                    "row-windows-per-app",
                    tr!("switcher_designer.windows_per_app"),
                ),
                (
                    WindowsMode::PerWindow,
                    "row-windows-per-window",
                    tr!("switcher_designer.windows_per_window"),
                ),
            ],
            move |layout, mode| layout.set_row_windows(row_id, mode),
        ),
    )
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
    let title = match row.kind {
        RowKind::List => row.name.clone(),
        RowKind::Windows => tr!("app_switcher.windows").to_string(),
        RowKind::Recent => tr!("app_switcher.recent").to_string(),
        RowKind::MostUsed => tr!("app_switcher.most_used").to_string(),
        RowKind::Clipboard => tr!("app_switcher.clipboard").to_string(),
        RowKind::Workspaces => tr!("nav.workspaces").to_string(),
    };
    let weak_vis = cx.entity().downgrade();
    let weak_lock = cx.entity().downgrade();
    let mut column = v_flex().gap_4().child(selection_banner(
        pal,
        tr!("switcher_designer.selected_row"),
        title,
        None,
    ));

    if row.kind == RowKind::List {
        column = column.child(field(
            pal,
            tr!("switcher_designer.label").to_string(),
            control_input(&view.row_name_input).w_full(),
        ));
    }

    if row.kind != RowKind::Clipboard {
        column = column.child(field(
            pal,
            tr!("switcher_designer.height").to_string(),
            row_height_stepper(pal, row_id, row.height, row.min_height(), cx),
        ));
    }
    column = column
        .child(inspector_toggle_row(
            "inspector-row-visible",
            pal,
            tr!("switcher_designer.row_visible"),
            row.enabled,
            move |checked, _, cx| {
                let next = if *checked {
                    Visibility::Shown
                } else {
                    Visibility::Hidden
                };
                let _ = weak_vis.update(cx, |this, cx| {
                    let _ = this.edit(cx, |layout| layout.set_row_enabled(row_id, next));
                });
            },
        ))
        .child(inspector_toggle_row(
            "inspector-row-locked",
            pal,
            tr!("switcher_designer.lock_row"),
            row.locked,
            move |checked, _, cx| {
                let next = *checked;
                let _ = weak_lock.update(cx, |this, cx| {
                    let _ = this.edit(cx, |layout| layout.set_row_locked(row_id, next));
                });
            },
        ));

    if row.kind == RowKind::Windows {
        column = column.child(windows_grouping_field(pal, row_id, row.windows, cx));
    }
    if row.kind == RowKind::Clipboard {
        column = column.child(clipboard_section_controls(pal, row, cx));
    }
    if row.kind.is_automatic() {
        column = column.child(automatic_row_controls(pal, row_id, row.fill, row.align, cx));
    }
    if row.kind == RowKind::List {
        column = column.child(when_section(view, pal, cx, row_id, &row.when));
    }
    column = column.child(
        div().pt_3().border_t_1().border_color(pal.border).child(
            control_button("row-delete")
                .w_full()
                .danger()
                .label(tr!("switcher_designer.delete_row").to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.delete_row(row_id, cx);
                })),
        ),
    );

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

/// "Show only in": chosen app chips, dedicated search input, and matching apps.
fn when_section(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
    row_id: u16,
    chosen: &[String],
) -> AnyElement {
    let mut section = v_flex()
        .gap_2()
        .pt_3()
        .border_t_1()
        .border_color(pal.border)
        .child(heading(
            pal,
            if chosen.is_empty() {
                tr!("switcher_designer.show_always").to_string().into()
            } else {
                tr!("switcher_designer.show_only_in").to_string().into()
            },
        ));
    if !chosen.is_empty() {
        let mut chips = h_flex().flex_wrap().gap_1p5();
        for id in chosen {
            let apps = chosen.to_vec();
            let removed = id.clone();
            chips = chips.child(
                Button::new(ElementId::Name(format!("when-chip-{row_id}-{id}").into()))
                    .xsmall()
                    .outline()
                    .label(format!("{} ×", app_name(view, id)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let rest: Vec<String> =
                            apps.iter().filter(|a| **a != removed).cloned().collect();
                        let _ = this.edit(cx, |layout| layout.set_row_when(row_id, rest));
                    })),
            );
        }
        section = section.child(chips);
    }
    let query = view.when_search.read(cx).value().to_string();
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
    section = section.child(control_input(&view.when_search).w_full());
    if !candidates.is_empty() {
        let mut list = v_flex()
            .gap_0p5()
            .p_1()
            .rounded(pal.control_radius)
            .border_1()
            .border_color(pal.border)
            .bg(pal.page);
        for (id, name) in candidates {
            let mut apps = chosen.to_vec();
            apps.push(id.clone());
            let thumb = app_icon_thumb(view, pal, &id, &name);
            list = list.child(
                h_flex()
                    .id(ElementId::Name(format!("when-pick-{row_id}-{id}").into()))
                    .h(px(30.0))
                    .px_2()
                    .gap_2()
                    .items_center()
                    .rounded(pal.control_radius)
                    .hover(|style| style.bg(pal.control_hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            let apps = apps.clone();
                            let _ = this.edit(cx, |layout| layout.set_row_when(row_id, apps));
                        }),
                    )
                    .child(thumb)
                    .child(
                        line(
                            ElementId::Name(format!("when-pick-name-{row_id}-{id}").into()),
                            name,
                            12.0,
                        )
                        .flex_1(),
                    )
                    .child(lucide(PLUS_ICON).size(px(12.0)).text_color(pal.text_muted)),
            );
        }
        section = section.child(list);
    }
    section.into_any_element()
}

/// Full-width joined 2-option segmented toggle for layout settings with clear
/// high-contrast `.selected_segment` styling.
fn layout_toggle<T: Copy + PartialEq + 'static>(
    cx: &mut gpui::Context<SwitcherDesignerView>,
    group_id: &'static str,
    current: T,
    options: [(T, &'static str, SharedString); 2],
    apply: impl Fn(&mut SwitcherLayout, T) -> Result<(), LayoutError> + Clone + 'static,
) -> ButtonGroup {
    let mut group = ButtonGroup::new(group_id).outline().w_full();
    for (value, id, label) in options {
        let apply = apply.clone();
        let selected = current == value;
        group = group.child(
            control_button(id)
                .flex_1()
                .label(label)
                .selected(selected)
                .selected_segment(selected, cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = this.edit(cx, |layout| apply(layout, value));
                })),
        );
    }
    group
}

fn never_show_section(
    view: &SwitcherDesignerView,
    pal: Palette,
    bans: &[String],
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> impl IntoElement {
    let mut ban_rows: Vec<AnyElement> = Vec::new();
    if bans.is_empty() {
        ban_rows.push(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("switcher_designer.no_bans").to_string())
                .into_any_element(),
        );
    }
    for id in bans {
        let remove_id = id.clone();
        let display = app_name(view, id);
        let thumb = app_icon_thumb(view, pal, id, &display);
        ban_rows.push(
            h_flex()
                .h(px(32.0))
                .px_2p5()
                .gap_2()
                .items_center()
                .rounded(pal.control_radius)
                .border_1()
                .border_color(pal.border)
                .bg(pal.page)
                .child(thumb)
                .child(
                    line(
                        ElementId::Name(format!("ban-name-{id}").into()),
                        display,
                        12.0,
                    )
                    .flex_1(),
                )
                .child(
                    Button::new(ElementId::Name(format!("unban-{id}").into()))
                        .xsmall()
                        .ghost()
                        .icon(lucide("action-icons/x.svg"))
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
    let ban_count = (!bans.is_empty()).then_some(bans.len());
    div()
        .pt_3()
        .border_t_1()
        .border_color(pal.border)
        .child(section(
            pal,
            tr!("switcher_designer.never_show_title").to_string(),
            ban_count,
            ban_rows,
        ))
}

/// One size line of the overlay: its name, minus, the value, plus, and Auto.
fn size_stepper(
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
    id: &'static str,
    label: SharedString,
    value: String,
    is_auto: bool,
    apply: impl Fn(&mut SwitcherLayout, SizeStep) -> Result<(), LayoutError> + Copy + 'static,
) -> AnyElement {
    let auto_tip = tr!("switcher_designer.overlay_auto").to_string();
    let button = |step: SizeStep,
                  icon: &'static str,
                  disabled: bool,
                  tip: Option<String>,
                  cx: &mut gpui::Context<SwitcherDesignerView>| {
        let mut btn = control_button(ElementId::Name(format!("{id}-{step:?}").into()))
            .outline()
            .w(px(theme::CONTROL_H))
            .icon(lucide(icon))
            .disabled(disabled)
            .on_click(cx.listener(move |this, _, _, cx| {
                let _ = this.edit(cx, |layout| apply(layout, step));
            }));
        if let Some(tip) = tip {
            btn = btn.tooltip(tip);
        }
        btn
    };
    h_flex()
        .justify_between()
        .items_center()
        .gap_2()
        .child(div().text_body().text_color(pal.text_primary).child(label))
        .child(
            h_flex()
                .gap_1()
                .items_center()
                .child(button(
                    SizeStep::Less,
                    "action-icons/minus.svg",
                    false,
                    None,
                    cx,
                ))
                .child(
                    div()
                        .min_w(px(84.0))
                        .px_1p5()
                        .flex()
                        .justify_center()
                        .text_caption()
                        .font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
                        .text_color(pal.text_primary)
                        .child(value),
                )
                .child(button(SizeStep::More, PLUS_ICON, false, None, cx))
                .child(button(
                    SizeStep::Auto,
                    "action-icons/rotate-ccw.svg",
                    is_auto,
                    Some(auto_tip),
                    cx,
                )),
        )
        .into_any_element()
}

/// What a size button does.
#[derive(Clone, Copy, Debug)]
enum SizeStep {
    Less,
    More,
    Auto,
}

/// `current`, or `natural` when the size fits by itself, after `step`.
fn stepped(current: Option<u32>, natural: u32, step: SizeStep) -> Option<u32> {
    const STEP: u32 = 40;
    let base = current.unwrap_or(natural);
    match step {
        SizeStep::Less => Some(base.saturating_sub(STEP)),
        SizeStep::More => Some(base.saturating_add(STEP)),
        SizeStep::Auto => None,
    }
}

/// Width, height and zoom of the overlay. Width and height are the least the
/// card takes; rows that need more still get it.
fn overlay_size(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    let layout = view.draft();
    let natural = view.page_geometry(layout, RowFilter::Enabled);
    let (w, h) = (natural.w, natural.h);
    let text = |value: Option<u32>, nat: u32| {
        value.map_or_else(
            || format!("{} ({nat})", tr!("switcher_designer.overlay_auto")),
            |value| format!("{value} px"),
        )
    };
    let (width, height) = (text(layout.custom_width, w), text(layout.custom_height, h));
    let width_auto = layout.custom_width.is_none();
    let height_auto = layout.custom_height.is_none();
    let zoom_auto = layout.window_scale == DEFAULT_WINDOW_SCALE;
    let zoom = format!("{}%", layout.window_scale);
    field(
        pal,
        tr!("switcher_designer.overlay_size").to_string(),
        v_flex()
            .gap_2()
            .child(size_stepper(
                pal,
                cx,
                "overlay-width",
                tr!("switcher_designer.overlay_width"),
                width,
                width_auto,
                move |layout, step| {
                    let next = stepped(layout.custom_width, w, step);
                    layout.set_custom_size(next, layout.custom_height)
                },
            ))
            .child(size_stepper(
                pal,
                cx,
                "overlay-height",
                tr!("switcher_designer.overlay_height"),
                height,
                height_auto,
                move |layout, step| {
                    let next = stepped(layout.custom_height, h, step);
                    layout.set_custom_size(layout.custom_width, next)
                },
            ))
            .child(size_stepper(
                pal,
                cx,
                "overlay-zoom",
                tr!("switcher_designer.overlay_zoom"),
                zoom,
                zoom_auto,
                |layout, step| {
                    let next = match step {
                        SizeStep::Less => layout.window_scale.saturating_sub(5),
                        SizeStep::More => layout.window_scale.saturating_add(5),
                        SizeStep::Auto => DEFAULT_WINDOW_SCALE,
                    };
                    layout.set_window_scale(next)
                },
            )),
    )
}

/// Sandbox strip in `overlay_inspector` that runs [`PageScrollState`] live on scroll events.
fn page_scroll_try_strip(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    const SAMPLE_PAGES: [&str; 3] = [
        "app_switcher.page_main",
        "switcher_designer.try_page_work",
        "switcher_designer.try_page_tools",
    ];
    let shift_x = view.try_pull_frac * 24.0 + view.try_bounce_px * 0.5;
    let pull_pct = (view.try_pull_frac.abs() * 100.0).clamp(0.0, 100.0);
    let mut pills = h_flex().gap_1p5().items_center();
    for (idx, key) in SAMPLE_PAGES.iter().enumerate() {
        let active = usize::from(view.try_page) == idx;
        pills = pills.child(
            div()
                .px_2p5()
                .py_1()
                .rounded(pal.control_radius)
                .border_1()
                .border_color(if active { theme::accent() } else { pal.border })
                .bg(if active {
                    theme::accent_tint()
                } else {
                    pal.control
                })
                .text_caption()
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if active {
                    theme::accent()
                } else {
                    pal.text_primary
                })
                .child(tr!(*key)),
        );
    }
    v_flex()
        .gap_1p5()
        .child(
            div()
                .id("page-scroll-try-strip")
                .w_full()
                .p_2p5()
                .rounded(pal.control_radius)
                .border_1()
                .border_color(pal.border)
                .bg(pal.page)
                .overflow_hidden()
                .on_scroll_wheel(cx.listener(|this, event, _, cx| {
                    cx.stop_propagation();
                    this.try_scroll_wheel(event, cx);
                }))
                .child(
                    v_flex()
                        .gap_2()
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .child(
                                    div()
                                        .text_caption()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .child(tr!("switcher_designer.page_scroll_try_it")),
                                )
                                .child(
                                    div()
                                        .text_caption()
                                        .text_color(pal.text_muted)
                                        .child(tr!("switcher_designer.page_scroll_try_hint")),
                                ),
                        )
                        .child(div().ml(px(shift_x)).child(pills))
                        .child(
                            div()
                                .w_full()
                                .h(px(3.0))
                                .rounded_full()
                                .bg(pal.control)
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(gpui::relative(pull_pct / 100.0))
                                        .bg(theme::accent()),
                                ),
                        ),
                ),
        )
        .into_any_element()
}

/// Page-scroll threshold, direction, animation, and "Try it" sandbox in `overlay_inspector`.
#[expect(
    clippy::too_many_lines,
    reason = "one GPUI render or dispatch unit whose builder chain reads top to bottom; splitting it would scatter shared captures"
)]
fn page_scroll_section(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    const PRESETS: [(u16, &str); 4] = [
        (60, "switcher_designer.page_scroll_light"),
        (120, "switcher_designer.page_scroll_medium"),
        (200, "switcher_designer.page_scroll_firm"),
        (300, "switcher_designer.page_scroll_very_firm"),
    ];
    const ANIMS: [(PageAnimation, &str); 3] = [
        (PageAnimation::Slide, "switcher_designer.page_anim_slide"),
        (PageAnimation::Fade, "switcher_designer.page_anim_fade"),
        (PageAnimation::None, "switcher_designer.page_anim_none"),
    ];
    let ps = view.draft().page_scroll;
    let shown_px = view
        .page_scroll_preview
        .unwrap_or_else(|| ps.clamped_threshold_px());
    let weak = cx.weak_entity();
    let weak_one = weak.clone();
    let weak_nat = weak.clone();

    let mut presets = ButtonGroup::new("page-scroll-presets").outline().w_full();
    for (threshold, key) in PRESETS {
        let selected = ps.clamped_threshold_px() == threshold;
        presets = presets.child(
            control_button(ElementId::Name(
                format!("page-scroll-preset-{threshold}").into(),
            ))
            .flex_1()
            .label(tr!(key))
            .selected(selected)
            .selected_segment(selected, cx)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.page_scroll_preview = None;
                let _ = this.edit(cx, |layout| {
                    let mut next = layout.page_scroll;
                    next.threshold_px = threshold;
                    layout.set_page_scroll(next)
                });
            })),
        );
    }

    let mut anims = ButtonGroup::new("page-scroll-anim").outline().w_full();
    for (idx, (mode, key)) in ANIMS.into_iter().enumerate() {
        let selected = ps.animation == mode;
        anims = anims.child(
            control_button(ElementId::Name(format!("page-scroll-anim-{idx}").into()))
                .flex_1()
                .label(tr!(key))
                .selected(selected)
                .selected_segment(selected, cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = this.edit(cx, |layout| {
                        let mut next = layout.page_scroll;
                        next.animation = mode;
                        layout.set_page_scroll(next)
                    });
                })),
        );
    }

    field(
        pal,
        tr!("switcher_designer.page_scroll_section").to_string(),
        v_flex()
            .gap_2()
            .child(inspector_toggle_row(
                "page-scroll-enabled",
                pal,
                tr!("switcher_designer.page_scroll_enabled"),
                ps.enabled,
                move |checked, _, cx| {
                    let enabled = *checked;
                    let _ = weak.update(cx, |this, cx| {
                        let _ = this.edit(cx, |layout| {
                            let mut next = layout.page_scroll;
                            next.enabled = enabled;
                            layout.set_page_scroll(next)
                        });
                    });
                },
            ))
            .when(ps.enabled, |col| {
                col.child(presets)
                    .child(
                        SliderRow::new(
                            tr!("switcher_designer.page_scroll_threshold"),
                            Slider::new(view.page_scroll_slider.slider()).horizontal(),
                        )
                        .value(format!("{shown_px} px"), ["400 px"]),
                    )
                    .child(inspector_toggle_row(
                        "page-scroll-one-per-gesture",
                        pal,
                        tr!("switcher_designer.page_scroll_one_per_gesture"),
                        ps.one_page_per_gesture,
                        move |checked, _, cx| {
                            let one = *checked;
                            let _ = weak_one.update(cx, |this, cx| {
                                let _ = this.edit(cx, |layout| {
                                    let mut next = layout.page_scroll;
                                    next.one_page_per_gesture = one;
                                    layout.set_page_scroll(next)
                                });
                            });
                        },
                    ))
                    .child(inspector_toggle_row(
                        "page-scroll-natural",
                        pal,
                        tr!("switcher_designer.page_scroll_natural"),
                        ps.natural_direction,
                        move |checked, _, cx| {
                            let natural = *checked;
                            let _ = weak_nat.update(cx, |this, cx| {
                                let _ = this.edit(cx, |layout| {
                                    let mut next = layout.page_scroll;
                                    next.natural_direction = natural;
                                    layout.set_page_scroll(next)
                                });
                            });
                        },
                    ))
                    .child(field(
                        pal,
                        tr!("switcher_designer.page_scroll_animation").to_string(),
                        anims,
                    ))
                    .child(page_scroll_try_strip(view, pal, cx))
            }),
    )
}

/// A button per open or recent app that adds a row shown only in front of that app.
fn app_row_section(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    let mut candidates = super::capture::open_apps(&view.sources);
    for app in view
        .sources
        .rows
        .recent
        .iter()
        .chain(&view.sources.rows.most_used)
        .chain(&view.sources.rows.pinned)
    {
        if candidates.len() >= 10 {
            break;
        }
        if candidates.iter().all(|(id, _)| *id != app.app.id) {
            candidates.push((app.app.id.clone(), app.app.display_name.clone()));
        }
    }
    let mut apps = h_flex().gap_1p5().flex_wrap();
    for (id, name) in candidates {
        let label = name.clone();
        let thumb = app_icon_thumb(view, pal, &id, &name);
        apps = apps.child(
            control_button(ElementId::Name(format!("row-for-{id}").into()))
                .outline()
                .child(thumb)
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let (id, name) = (id.clone(), name.clone());
                    let added = this.edit(cx, |layout| {
                        let row = layout.add_row(RowKind::List)?;
                        layout.set_row_when(row, vec![id])?;
                        layout.rename_row(row, &name)?;
                        Ok(row)
                    });
                    if let Ok(row) = added {
                        this.select(Selection::Row(row), cx);
                    }
                })),
        );
    }
    field(
        pal,
        tr!("switcher_designer.row_for_app").to_string(),
        v_flex()
            .gap_2()
            .child(
                div()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child(tr!("switcher_designer.row_for_app_hint").to_string()),
            )
            .child(apps),
    )
}

fn overlay_inspector(
    view: &SwitcherDesignerView,
    pal: Palette,
    cx: &mut gpui::Context<SwitcherDesignerView>,
) -> AnyElement {
    let layout = view.draft();
    let bans: Vec<String> = layout.never_show.clone();
    let presentation = layout.presentation;
    let full_scale = layout.full_scale;
    let start = layout.start;
    let modes = layout_toggle(
        cx,
        "overlay-presentation",
        presentation,
        [
            (
                Presentation::Card,
                "presentation-card",
                tr!("switcher_designer.presentation_card"),
            ),
            (
                Presentation::FullScreen,
                "presentation-full-screen",
                tr!("switcher_designer.presentation_full_screen"),
            ),
        ],
        SwitcherLayout::set_presentation,
    );
    v_flex()
        .gap_4()
        .child(field(
            pal,
            tr!("switcher_designer.presentation").to_string(),
            modes,
        ))
        .when(presentation == Presentation::FullScreen, |col| {
            col.child(field(
                pal,
                tr!("switcher_designer.full_screen_scale").to_string(),
                layout_toggle(
                    cx,
                    "overlay-full-scale",
                    full_scale,
                    [
                        (
                            FullScale::Natural,
                            "full-scale-natural",
                            tr!("common.default"),
                        ),
                        (FullScale::Fill, "full-scale-fill", tr!("device.full")),
                    ],
                    SwitcherLayout::set_full_scale,
                ),
            ))
        })
        .child(field(
            pal,
            tr!("switcher_designer.start_selection").to_string(),
            layout_toggle(
                cx,
                "overlay-start-on",
                start,
                [
                    (
                        StartOn::Previous,
                        "start-on-previous",
                        tr!("common.previous"),
                    ),
                    (StartOn::First, "start-on-first", tr!("common.default")),
                ],
                SwitcherLayout::set_start_on,
            ),
        ))
        .child(overlay_size(view, pal, cx))
        .child(page_scroll_section(view, pal, cx))
        .child(app_row_section(view, pal, cx))
        .child(never_show_section(view, pal, &bans, cx))
        .into_any_element()
}

/// The inspector's text when the selection no longer exists.
fn empty_hint(pal: Palette) -> AnyElement {
    div()
        .text_caption()
        .text_color(pal.text_muted)
        .child(tr!("switcher_designer.nothing_selected").to_string())
        .into_any_element()
}
