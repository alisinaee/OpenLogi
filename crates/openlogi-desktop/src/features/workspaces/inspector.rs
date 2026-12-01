//! 4-tab Details Inspector (`Selection | Options | Apps | Live`) with working
//! Edit-mode geometry, Space placement, title matching, and live SkyLight/Spaces telemetry.

use std::collections::BTreeMap;

use gpui::SharedString;
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, img, prelude::FluentBuilder as _, px, rgba,
};
use gpui_component::{
    Disableable as _, Icon, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    menu::ContextMenuExt as _,
    v_flex,
};
use openlogi_core::binding::ActionRingIcon;
use openlogi_core::workspaces::GridSpec;
use openlogi_workspaces_core::layout::LayoutPreset;
use openlogi_workspaces_core::menu::{self, MenuTarget};
use openlogi_workspaces_core::model::SpacePlacement;
use openlogi_workspaces_core::profile::{
    DefaultRestoreScope, OtherAppsPolicy, StageManagerMode, TitleMatch,
};
use openlogi_workspaces_core::studio_map::validate_profile_draft;
use openlogi_workspaces_core::wire::WorkspaceHotkeyTarget;

use super::{
    InspectorTab, StudioMode, WorkspacesView, canvas, context_menu::populate_popup_menu,
    launch_order, layout_editor, tools,
};
use crate::ui::theme::{Palette, Typography as _};

pub(super) fn render_inspector(
    view: &WorkspacesView,
    pal: &Palette,
    width: f32,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let tab = view.inspector_tab;
    let tab_bar = h_flex()
        .w_full()
        .gap_1()
        .child(tab_btn(
            tr!("workspaces.inspector.tab_selection"),
            InspectorTab::Selection,
            tab,
            cx,
        ))
        .child(tab_btn(
            tr!("workspaces.inspector.tab_workspace"),
            InspectorTab::Workspace,
            tab,
            cx,
        ))
        .child(tab_btn(
            tr!("workspaces.inspector.tab_apps"),
            InspectorTab::Apps,
            tab,
            cx,
        ))
        .child(tab_btn(
            tr!("workspaces.inspector.tab_live"),
            InspectorTab::Live,
            tab,
            cx,
        ));

    let body = match tab {
        InspectorTab::Selection => render_selection_tab(view, pal, cx).into_any_element(),
        InspectorTab::Workspace => render_workspace_tab(view, pal, cx).into_any_element(),
        InspectorTab::Apps => render_apps_tab(view, pal, cx).into_any_element(),
        InspectorTab::Live => render_live_tab(view, pal, cx).into_any_element(),
    };

    v_flex()
        .w(px(width))
        .h_full()
        .p_3()
        .gap_3()
        .border_l_1()
        .border_color(pal.border)
        .bg(pal.panel)
        .child(tab_bar)
        .child(
            div()
                .id("ws-inspector-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(body),
        )
}

fn tab_btn(
    label: impl Into<SharedString>,
    target: InspectorTab,
    current: InspectorTab,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let active = target == current;
    let label: SharedString = label.into();
    Button::new(label.clone())
        .xsmall()
        .flex_1()
        .label(label)
        .when(active, Button::primary)
        .when(!active, Button::ghost)
        .on_click(cx.listener(move |v, _, _, cx| {
            v.inspector_tab = target;
            cx.notify();
        }))
}

#[expect(
    clippy::too_many_lines,
    reason = "renders selected window geometry, quick-snap controls, display picker, and Space/title flags"
)]
fn render_selection_tab(
    view: &WorkspacesView,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let is_edit = view.mode == StudioMode::Edit;
    let Some(profile) = view.active_profile() else {
        return div()
            .text_caption()
            .text_color(pal.text_muted)
            .child(tr!("workspaces.inspector.select_profile"))
            .into_any_element();
    };
    let Some(win_id) = view.selected_window_id else {
        let problems = validate_profile_draft(profile);
        return v_flex()
            .gap_2()
            .child(div().text_body().child(profile.name.clone()))
            .child(div().text_caption().text_color(pal.text_muted).child(tr!(
                "workspaces.inspector.windows_across",
                windows => profile.windows.len().to_string(),
                displays => profile.displays.len().to_string()
            )))
            .child(
                div()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child(tr!("workspaces.inspector.click_tile")),
            )
            .when(!problems.is_empty(), |col| {
                let mut p_col = col.gap_1();
                for prob in problems {
                    p_col = p_col.child(
                        div()
                            .text_caption()
                            .text_color(pal.text_primary)
                            .child(format!("• {}", prob.message)),
                    );
                }
                p_col
            })
            .into_any_element();
    };

    let Some(win) = profile.windows.iter().find(|w| w.id == win_id) else {
        return div()
            .text_caption()
            .text_color(pal.text_muted)
            .child(tr!("workspaces.inspector.window_not_found"))
            .into_any_element();
    };

    let desktop_label = match win.placement {
        SpacePlacement::Desktop { number } => {
            tr!("workspaces.inspector.desktop_number", number => number.to_string())
        }
        SpacePlacement::FullScreen { position } => {
            tr!("workspaces.inspector.full_screen_position", position => position.to_string())
        }
        SpacePlacement::AllDesktops => tr!("workspaces.common.all_desktops"),
        SpacePlacement::Unknown => tr!("workspaces.inspector.unknown_space"),
    };
    let match_label = match &win.title_match {
        TitleMatch::Any => tr!("workspaces.inspector.title_any"),
        TitleMatch::Exact(_) => tr!("workspaces.inspector.title_exact"),
        TitleMatch::Contains(_) => tr!("workspaces.inspector.title_contains"),
        TitleMatch::Regex(_) => tr!("workspaces.inspector.title_regex"),
    };

    let sel_icon = view
        .icon_for_app(win.app.bundle_id.as_deref(), &win.app.name)
        .cloned();
    let mut col = v_flex()
        .gap_2()
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .when_some(sel_icon, |r, p| {
                    r.child(img(p).w(px(22.0)).h(px(22.0)).rounded(px(5.0)))
                })
                .child(div().text_body().child(win.app.name.clone())),
        )
        .when_some(win.app.bundle_id.clone(), |c, bid| {
            c.child(div().text_caption().text_color(pal.text_muted).child(bid))
        })
        .when_some(win.title.clone(), |c, t| {
            c.child(
                div()
                    .p_2()
                    .rounded(px(6.0))
                    .bg(pal.page)
                    .border_1()
                    .border_color(pal.border)
                    .text_caption()
                    .child(t),
            )
        })
        .child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!(
                    "workspaces.inspector.frame",
                    width => format!("{:.0}", win.frame.width),
                    height => format!("{:.0}", win.frame.height),
                    x => format!("{:.0}", win.frame.x),
                    y => format!("{:.0}", win.frame.y)
                )),
        )
        .child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("workspaces.inspector.space_match", space => desktop_label.to_string(), rule => match_label.to_string())),
        )
        .when_some(win.stage.filter(|s| !s.is_active), |c, st| {
            c.child(
                div()
                    .px_2()
                    .py_0p5()
                    .rounded(px(4.0))
                    .bg(crate::ui::theme::accent_tint())
                    .text_caption()
                    .text_color(crate::ui::theme::accent())
                    .child(tr!(
                        "workspaces.inspector.strip_stage_badge",
                        group => st.group.max(1).to_string()
                    )),
            )
        });

    if is_edit {
        col = col
            .child(
                div()
                    .pt_2()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child(tr!("workspaces.inspector.quick_snap")),
            )
            .child(
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .child(snap_btn(
                        tr!("workspaces.inspector.snap_left"),
                        openlogi_core::workspaces::WindowSizeKind::RelativeRect {
                            x_milli: 0,
                            y_milli: 0,
                            w_milli: 500,
                            h_milli: 1000,
                        },
                        cx,
                    ))
                    .child(snap_btn(
                        tr!("workspaces.inspector.snap_right"),
                        openlogi_core::workspaces::WindowSizeKind::RelativeRect {
                            x_milli: 500,
                            y_milli: 0,
                            w_milli: 500,
                            h_milli: 1000,
                        },
                        cx,
                    ))
                    .child(snap_btn(
                        tr!("workspaces.inspector.snap_full"),
                        openlogi_core::workspaces::WindowSizeKind::Maximize,
                        cx,
                    ))
                    .child(snap_btn(
                        tr!("workspaces.inspector.snap_top"),
                        openlogi_core::workspaces::WindowSizeKind::RelativeRect {
                            x_milli: 0,
                            y_milli: 0,
                            w_milli: 1000,
                            h_milli: 500,
                        },
                        cx,
                    ))
                    .child(snap_btn(
                        tr!("workspaces.inspector.snap_bottom"),
                        openlogi_core::workspaces::WindowSizeKind::RelativeRect {
                            x_milli: 0,
                            y_milli: 500,
                            w_milli: 1000,
                            h_milli: 500,
                        },
                        cx,
                    ))
                    .child(snap_btn(
                        tr!("workspaces.inspector.snap_center"),
                        openlogi_core::workspaces::WindowSizeKind::Anchored {
                            w_milli: 700,
                            h_milli: 800,
                            anchor: openlogi_core::workspaces::Anchor9::Center,
                        },
                        cx,
                    )),
            )
            .child(
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .child(
                        Button::new("win-nudge-l")
                            .outline()
                            .xsmall()
                            .label("←")
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.nudge_selected_window((-0.05, 0.0, 0.0, 0.0), cx);
                            })),
                    )
                    .child(
                        Button::new("win-nudge-r")
                            .outline()
                            .xsmall()
                            .label("→")
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.nudge_selected_window((0.05, 0.0, 0.0, 0.0), cx);
                            })),
                    )
                    .child(
                        Button::new("win-nudge-u")
                            .outline()
                            .xsmall()
                            .label("↑")
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.nudge_selected_window((0.0, -0.05, 0.0, 0.0), cx);
                            })),
                    )
                    .child(
                        Button::new("win-nudge-d")
                            .outline()
                            .xsmall()
                            .label("↓")
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.nudge_selected_window((0.0, 0.05, 0.0, 0.0), cx);
                            })),
                    )
                    .child(
                        Button::new("win-w-dec")
                            .outline()
                            .xsmall()
                            .label("W-")
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.nudge_selected_window((0.0, 0.0, -0.05, 0.0), cx);
                            })),
                    )
                    .child(
                        Button::new("win-w-inc")
                            .outline()
                            .xsmall()
                            .label("W+")
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.nudge_selected_window((0.0, 0.0, 0.05, 0.0), cx);
                            })),
                    )
                    .child(
                        Button::new("win-h-dec")
                            .outline()
                            .xsmall()
                            .label("H-")
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.nudge_selected_window((0.0, 0.0, 0.0, -0.05), cx);
                            })),
                    )
                    .child(
                        Button::new("win-h-inc")
                            .outline()
                            .xsmall()
                            .label("H+")
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.nudge_selected_window((0.0, 0.0, 0.0, 0.05), cx);
                            })),
                    ),
            )
            .when(profile.displays.len() > 1, |col| {
                let mut row = h_flex().gap_1().flex_wrap();
                for (di, d) in profile.displays.iter().enumerate() {
                    let target_uuid = d.uuid.clone();
                    let active = win.display_uuid.eq_ignore_ascii_case(&d.uuid);
                    row = row.child(
                        Button::new(("win-disp", di))
                            .xsmall()
                            .label(d.name.clone())
                            .when(active, Button::primary)
                            .when(!active, Button::outline)
                            .on_click(cx.listener(move |v, _, _, cx| {
                                v.move_selected_to_display(target_uuid.clone(), cx);
                            })),
                    );
                }
                col.child(
                    div()
                        .pt_1()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(tr!("workspaces.inspector.display_caps")),
                )
                .child(row)
            })
            .child(
                div()
                    .pt_1()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child(tr!("workspaces.inspector.desktop_flags")),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        Button::new("win-desk-prev")
                            .outline()
                            .xsmall()
                            .label(tr!("workspaces.inspector.desktop_prev"))
                            .on_click(cx.listener(|v, _, _, cx| v.shift_selected_desktop(-1, cx))),
                    )
                    .child(
                        Button::new("win-desk-next")
                            .outline()
                            .xsmall()
                            .label(tr!("workspaces.inspector.desktop_next"))
                            .on_click(cx.listener(|v, _, _, cx| v.shift_selected_desktop(1, cx))),
                    ),
            )
            .child(
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .child(
                        Button::new("win-toggle-restore")
                            .outline()
                            .xsmall()
                            .label(if win.restore {
                                tr!("workspaces.inspector.restore_on")
                            } else {
                                tr!("workspaces.inspector.restore_off")
                            })
                            .on_click(cx.listener(|v, _, _, cx| v.toggle_selected_restore(cx))),
                    )
                    .child(
                        Button::new("win-toggle-fs")
                            .outline()
                            .xsmall()
                            .label(if win.is_full_screen {
                                tr!("workspaces.inspector.full_screen_on")
                            } else {
                                tr!("workspaces.inspector.full_screen_off")
                            })
                            .on_click(cx.listener(|v, _, _, cx| v.toggle_selected_fullscreen(cx))),
                    )
                    .child(
                        Button::new("win-title-match")
                            .outline()
                            .xsmall()
                            .label(
                                tr!("workspaces.inspector.match", rule => match_label.to_string()),
                            )
                            .on_click(cx.listener(|v, _, _, cx| v.cycle_selected_title_match(cx))),
                    )
                    .child(
                        Button::new("win-toggle-lock")
                            .xsmall()
                            .when(win.locked, Button::primary)
                            .when(!win.locked, Button::outline)
                            .label(if win.locked {
                                tr!("workspaces.tools.lock_position_on")
                            } else {
                                tr!("workspaces.tools.lock_position_off")
                            })
                            .on_click(cx.listener(|v, _, _, cx| v.toggle_selected_locked(cx))),
                    ),
            )
            .child(
                Button::new("win-remove")
                    .ghost()
                    .small()
                    .label(tr!("workspaces.inspector.remove_window"))
                    .on_click(cx.listener(|v, _, _, cx| v.remove_selected_window(cx))),
            );
    } else {
        col = col.child(
            Button::new("insp-enter-edit")
                .outline()
                .small()
                .label(tr!("workspaces.inspector.edit_profile"))
                .on_click(cx.listener(|v, _, _, cx| v.enter_edit_mode(cx))),
        );
    }

    col.into_any_element()
}

fn snap_btn(
    label: impl Into<SharedString>,
    kind: openlogi_core::workspaces::WindowSizeKind,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let label: SharedString = label.into();
    Button::new(label.clone())
        .outline()
        .xsmall()
        .label(label)
        .on_click(cx.listener(move |v, _, _, cx| v.snap_selected_window_kind(kind, cx)))
}

fn render_workspace_tab(
    view: &WorkspacesView,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let Some(profile) = view.active_profile() else {
        return div()
            .text_caption()
            .text_color(pal.text_muted)
            .child(tr!("workspaces.common.select_profile_first"))
            .into_any_element();
    };

    let is_edit = view.mode == StudioMode::Edit;
    v_flex()
        .gap_3()
        .child(workspace_general_section(view, profile, is_edit, pal, cx))
        .child(workspace_run_section(view, profile, is_edit, pal, cx))
        .child(workspace_layout_section(view, profile, pal, cx))
        .child(workspace_tools_section(view, profile, pal, cx))
        .child(workspace_danger_section(profile, pal, cx))
        .when(!is_edit, |col| {
            col.child(
                div()
                    .pt_1()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child(tr!("workspaces.inspector.options_hint")),
            )
        })
        .into_any_element()
}

fn section_card(title: SharedString, pal: &Palette) -> gpui::Div {
    v_flex()
        .gap_1p5()
        .p_2()
        .rounded(px(6.0))
        .border_1()
        .border_color(pal.border)
        .bg(pal.page)
        .child(
            div()
                .text_body()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(pal.text_primary)
                .child(title),
        )
}

fn inspector_stepper(
    id: &'static str,
    label: SharedString,
    value_label: String,
    can_dec: bool,
    can_inc: bool,
    on_dec: impl Fn(&mut WorkspacesView, &mut Context<WorkspacesView>) + 'static,
    on_inc: impl Fn(&mut WorkspacesView, &mut Context<WorkspacesView>) + 'static,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    h_flex()
        .w_full()
        .justify_between()
        .items_center()
        .child(div().text_caption().text_color(pal.text_primary).child(label))
        .child(
            h_flex()
                .gap_1()
                .items_center()
                .child(
                    Button::new((id, 0usize))
                        .outline()
                        .xsmall()
                        .label("−")
                        .disabled(!can_dec)
                        .on_click(cx.listener(move |v, _, _, cx| on_dec(v, cx))),
                )
                .child(
                    div()
                        .min_w(px(40.0))
                        .text_center()
                        .text_caption()
                        .text_color(pal.text_primary)
                        .child(value_label),
                )
                .child(
                    Button::new((id, 1usize))
                        .outline()
                        .xsmall()
                        .label("+")
                        .disabled(!can_inc)
                        .on_click(cx.listener(move |v, _, _, cx| on_inc(v, cx))),
                ),
        )
}

fn workspace_general_section(
    view: &WorkspacesView,
    profile: &openlogi_workspaces_core::profile::WorkspaceProfile,
    is_edit: bool,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let opts = &profile.options;
    let icon_grid = h_flex().flex_wrap().gap_1().children(
        ActionRingIcon::ALL
            .into_iter()
            .enumerate()
            .map(|(index, icon)| {
                let selected = profile.icon == icon;
                Button::new(("ws-prof-icon", index))
                    .size(px(26.0))
                    .rounded(px(6.0))
                    .selected(selected)
                    .icon(Icon::empty().path(icon.asset_path()).text_color(pal.text_muted))
                    .tooltip(rust_i18n::t!(icon.translation_key()))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.mutate_draft(|p| p.icon = icon, cx);
                    }))
            }),
    );

    section_card(tr!("workspaces.inspector.section_general"), pal)
        .child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("workspaces.inspector.name_label")),
        )
        .child(
            Input::new(&view.name_input)
                .xsmall()
                .disabled(!is_edit),
        )
        .child(
            div()
                .pt_1()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("workspaces.inspector.icon_label")),
        )
        .child(icon_grid)
        .child(
            div()
                .pt_1()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("workspaces.inspector.notes_label")),
        )
        .child(
            Input::new(&view.notes_input)
                .xsmall()
                .disabled(!is_edit),
        )
        .child(option_row(
            tr!("workspaces.inspector.show_in_switcher"),
            opts.show_in_switcher,
            is_edit,
            "ws-opt-switcher",
            cx.listener(|v, _, _, cx| {
                v.mutate_draft(|p| p.options.show_in_switcher = !p.options.show_in_switcher, cx);
            }),
        ))
        .child(option_row(
            tr!("workspaces.inspector.show_in_menu_bar"),
            opts.show_in_menu_bar,
            is_edit,
            "ws-opt-menubar",
            cx.listener(|v, _, _, cx| {
                v.mutate_draft(|p| p.options.show_in_menu_bar = !p.options.show_in_menu_bar, cx);
            }),
        ))
}

#[expect(
    clippy::too_many_lines,
    reason = "renders the keyboard shortcut card and all per-workspace Run toggles in one section"
)]
fn workspace_run_section(
    view: &WorkspacesView,
    profile: &openlogi_workspaces_core::profile::WorkspaceProfile,
    is_edit: bool,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let opts = &profile.options;
    let hotkey_recording = view.hotkey_recorder.is_some();
    let hotkey_label: SharedString = if hotkey_recording {
        tr!("clipboard.hotkey_recording")
    } else if let Some(combo) = &opts.hotkey {
        SharedString::from(combo.rendered_label())
    } else {
        tr!("workspaces.inspector.hotkey_none")
    };
    let os_error = view
        .hotkey_errors
        .iter()
        .find(|e| e.target == WorkspaceHotkeyTarget::Profile(profile.id))
        .map(|e| e.message.clone());
    let conflict = view.hotkey_conflict.clone();
    let other_label = match opts.other_apps {
        OtherAppsPolicy::Leave => tr!("workspaces.inspector.policy_leave"),
        OtherAppsPolicy::Hide => tr!("workspaces.inspector.policy_hide"),
        OtherAppsPolicy::Quit => tr!("workspaces.inspector.policy_quit"),
    };
    let scope_label = match opts.default_scope {
        DefaultRestoreScope::AllDisplays => tr!("workspaces.inspector.scope_all_displays"),
        DefaultRestoreScope::DisplayUnderPointer => tr!("workspaces.inspector.scope_pointer"),
    };
    let stage_label = match opts.stage_manager {
        StageManagerMode::AllStages => tr!("workspaces.inspector.stage_all"),
        StageManagerMode::ActiveStageOnly => tr!("workspaces.inspector.stage_active_only"),
    };

    section_card(tr!("workspaces.inspector.section_run"), pal)
        .child(
            v_flex()
                .gap_1()
                .track_focus(&view.hotkey_focus)
                .child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .text_caption()
                                .child(tr!("workspaces.inspector.hotkey_title")),
                        )
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(4.0))
                                .bg(pal.control)
                                .text_caption()
                                .text_color(if opts.hotkey.is_some() || hotkey_recording {
                                    pal.text_primary
                                } else {
                                    pal.text_muted
                                })
                                .child(hotkey_label),
                        ),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .flex_wrap()
                        .child(
                            Button::new("opt-hk-record")
                                .outline()
                                .xsmall()
                                .label(tr!("actions.record_shortcut"))
                                .on_click(cx.listener(|v, _, window, cx| {
                                    v.start_hotkey_recording(window, cx);
                                })),
                        )
                        .child(
                            Button::new("opt-hk-suggest")
                                .outline()
                                .xsmall()
                                .label(tr!("workspaces.inspector.hotkey_suggest"))
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.suggest_profile_hotkey(cx);
                                })),
                        )
                        .when(opts.hotkey.is_some(), |r| {
                            r.child(
                                Button::new("opt-hk-clear")
                                    .ghost()
                                    .xsmall()
                                    .label(tr!("workspaces.inspector.hotkey_clear"))
                                    .on_click(cx.listener(|v, _, _, cx| {
                                        v.clear_profile_hotkey(cx);
                                    })),
                            )
                        }),
                )
                .when_some(conflict, |c, owner| {
                    c.child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgba(0xf59e_0bff))
                            .child(tr!("workspaces.inspector.hotkey_conflict", owner => owner)),
                    )
                })
                .when_some(os_error, |c, detail| {
                    c.child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgba(0xef44_44ff))
                            .child(tr!("workspaces.inspector.hotkey_os_error", detail => detail)),
                    )
                }),
        )
        .child(option_row(
            tr!("workspaces.inspector.opt_launch"),
            opts.launch_missing_apps,
            is_edit,
            "opt-launch",
            cx.listener(|v, _, _, cx| {
                v.mutate_draft(
                    |p| p.options.launch_missing_apps = !p.options.launch_missing_apps,
                    cx,
                );
            }),
        ))
        .child(option_row(
            tr!("workspaces.inspector.opt_spaces"),
            opts.restore_spaces,
            is_edit,
            "opt-spaces",
            cx.listener(|v, _, _, cx| {
                v.mutate_draft(|p| p.options.restore_spaces = !p.options.restore_spaces, cx);
            }),
        ))
        .child(option_row(
            tr!("workspaces.inspector.opt_space_order"),
            opts.restore_space_order,
            is_edit,
            "opt-space-order",
            cx.listener(|v, _, _, cx| {
                v.mutate_draft(
                    |p| p.options.restore_space_order = !p.options.restore_space_order,
                    cx,
                );
            }),
        ))
        .child(option_row(
            tr!("workspaces.inspector.opt_add_desktops"),
            opts.add_missing_desktops,
            is_edit,
            "opt-add-desktops",
            cx.listener(|v, _, _, cx| {
                v.mutate_draft(
                    |p| p.options.add_missing_desktops = !p.options.add_missing_desktops,
                    cx,
                );
            }),
        ))
        .child(option_row(
            tr!("workspaces.inspector.opt_full_screen"),
            opts.restore_full_screen,
            is_edit,
            "opt-fs",
            cx.listener(|v, _, _, cx| {
                v.mutate_draft(
                    |p| p.options.restore_full_screen = !p.options.restore_full_screen,
                    cx,
                );
            }),
        ))
        .child(option_row(
            tr!("workspaces.inspector.opt_minimized"),
            opts.restore_minimized,
            is_edit,
            "opt-minimized",
            cx.listener(|v, _, _, cx| {
                v.mutate_draft(|p| p.options.restore_minimized = !p.options.restore_minimized, cx);
            }),
        ))
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_caption()
                        .child(tr!("workspaces.inspector.other_apps")),
                )
                .child(
                    Button::new("opt-other-apps")
                        .outline()
                        .xsmall()
                        .label(other_label)
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.mutate_draft(
                                |p| {
                                    p.options.other_apps = match p.options.other_apps {
                                        OtherAppsPolicy::Leave => OtherAppsPolicy::Hide,
                                        OtherAppsPolicy::Hide => OtherAppsPolicy::Quit,
                                        OtherAppsPolicy::Quit => OtherAppsPolicy::Leave,
                                    };
                                },
                                cx,
                            );
                        })),
                ),
        )
        .when(opts.other_apps == OtherAppsPolicy::Quit, |c| {
            c.child(
                div()
                    .px_2()
                    .py_1()
                    .rounded(px(4.0))
                    .bg(rgba(0xf59e_0b22))
                    .text_size(px(10.5))
                    .text_color(rgba(0xfbbf_24ff))
                    .child(tr!("workspaces.inspector.policy_quit_warning")),
            )
        })
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_caption()
                        .child(tr!("workspaces.inspector.default_scope")),
                )
                .child(
                    Button::new("opt-default-scope")
                        .outline()
                        .xsmall()
                        .label(scope_label)
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.mutate_draft(
                                |p| {
                                    p.options.default_scope = match p.options.default_scope {
                                        DefaultRestoreScope::AllDisplays => {
                                            DefaultRestoreScope::DisplayUnderPointer
                                        }
                                        DefaultRestoreScope::DisplayUnderPointer => {
                                            DefaultRestoreScope::AllDisplays
                                        }
                                    };
                                },
                                cx,
                            );
                        })),
                ),
        )
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_caption()
                        .child(tr!("workspaces.inspector.stage_manager_mode")),
                )
                .child(
                    Button::new("opt-stage-mode")
                        .outline()
                        .xsmall()
                        .label(stage_label)
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.mutate_draft(
                                |p| {
                                    p.options.stage_manager = match p.options.stage_manager {
                                        StageManagerMode::AllStages => {
                                            StageManagerMode::ActiveStageOnly
                                        }
                                        StageManagerMode::ActiveStageOnly => {
                                            StageManagerMode::AllStages
                                        }
                                    };
                                },
                                cx,
                            );
                        })),
                ),
        )
}

fn workspace_layout_section(
    view: &WorkspacesView,
    _profile: &openlogi_workspaces_core::profile::WorkspaceProfile,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let gaps = view.effective_gaps(cx);
    let presets = [
        LayoutPreset::Halves,
        LayoutPreset::Thirds,
        LayoutPreset::TwoThirdsLeft,
        LayoutPreset::TwoThirdsRight,
        LayoutPreset::Quarters,
        LayoutPreset::FocusCenter,
    ];

    section_card(tr!("workspaces.inspector.section_layout"), pal)
        .child(inspector_stepper(
            "ws-gap-inner",
            tr!("workspaces.tools.gap_inner"),
            tr!("workspaces.common.points", value => gaps.inner_pt.to_string()).to_string(),
            gaps.inner_pt > 0,
            gaps.inner_pt < 64,
            move |v, cx| {
                let mut next = gaps;
                next.inner_pt = next.inner_pt.saturating_sub(2);
                v.mutate_draft(|p| p.editor.gaps = Some(next), cx);
            },
            move |v, cx| {
                let mut next = gaps;
                next.inner_pt = (next.inner_pt + 2).min(64);
                v.mutate_draft(|p| p.editor.gaps = Some(next), cx);
            },
            pal,
            cx,
        ))
        .child(inspector_stepper(
            "ws-gap-outer",
            tr!("workspaces.tools.gap_outer"),
            tr!("workspaces.common.points", value => gaps.outer_pt.to_string()).to_string(),
            gaps.outer_pt > 0,
            gaps.outer_pt < 64,
            move |v, cx| {
                let mut next = gaps;
                next.outer_pt = next.outer_pt.saturating_sub(2);
                v.mutate_draft(|p| p.editor.gaps = Some(next), cx);
            },
            move |v, cx| {
                let mut next = gaps;
                next.outer_pt = (next.outer_pt + 2).min(64);
                v.mutate_draft(|p| p.editor.gaps = Some(next), cx);
            },
            pal,
            cx,
        ))
        .child(
            div()
                .pt_1()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("workspaces.inspector.zone_layout_per_display")),
        )
        .child(h_flex().gap_1().flex_wrap().children(
            presets.into_iter().enumerate().map(|(pi, preset)| {
                Button::new(("ws-insp-zone", pi))
                    .outline()
                    .xsmall()
                    .label(layout_editor::preset_label(preset))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.apply_layout_preset_to_active_monitor(preset, cx);
                    }))
            }),
        ))
}

#[expect(
    clippy::too_many_lines,
    reason = "renders per-monitor grid, magnet, link, overlap, guides, and persistence controls in one inspector card"
)]
fn workspace_tools_section(
    view: &WorkspacesView,
    profile: &openlogi_workspaces_core::profile::WorkspaceProfile,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let displays = canvas::effective_displays(profile, &view.live_displays);
    let target_uuid = view
        .active_monitor_uuid_or_first()
        .unwrap_or_else(|| "MAIN".to_owned());
    let tools = view.effective_tools_for(&target_uuid, cx);
    let is_off = !tools.grid_enabled;
    let is_small = tools.grid_enabled && tools.grid.columns == 24 && tools.grid.rows == 12;
    let is_medium = tools.grid_enabled && tools.grid.columns == 12 && tools.grid.rows == 6;
    let is_large = tools.grid_enabled && tools.grid.columns == 6 && tools.grid.rows == 3;
    let is_custom = tools.grid_enabled && !is_small && !is_medium && !is_large;

    let du_off = target_uuid.clone();
    let du_s = target_uuid.clone();
    let du_m = target_uuid.clone();
    let du_l = target_uuid.clone();
    let du_cdec = target_uuid.clone();
    let du_cinc = target_uuid.clone();
    let du_rdec = target_uuid.clone();
    let du_rinc = target_uuid.clone();
    let du_lines = target_uuid.clone();
    let du_mag = target_uuid.clone();
    let du_mdec = target_uuid.clone();
    let du_minc = target_uuid.clone();
    let du_link = target_uuid.clone();
    let du_ovl = target_uuid.clone();
    let du_inside = target_uuid.clone();
    let du_zones = target_uuid.clone();
    let du_guides = target_uuid.clone();
    let du_save = target_uuid.clone();
    let tools_all = tools.clone();
    let tools_save = tools.clone();

    section_card(tr!("workspaces.inspector.section_canvas_tools"), pal)
        .when(displays.len() > 1, |card| {
            card.child(h_flex().gap_1().flex_wrap().children(
                displays.iter().enumerate().map(|(di, d)| {
                    let selected = d.uuid.eq_ignore_ascii_case(&target_uuid);
                    let du = d.uuid.clone();
                    Button::new(("ws-tools-mon", di))
                        .xsmall()
                        .when(selected, Button::primary)
                        .when(!selected, Button::outline)
                        .label(d.name.clone())
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.active_monitor_uuid = Some(du.clone());
                            cx.notify();
                        }))
                }),
            ))
        })
        .child(
            h_flex()
                .gap_1()
                .flex_wrap()
                .child(
                    Button::new("ws-tools-off")
                        .xsmall()
                        .when(is_off, Button::primary)
                        .when(!is_off, Button::outline)
                        .label(tr!("workspaces.tools.grid_off"))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.mutate_display_tools(&du_off, |t| t.grid_enabled = false, cx);
                        })),
                )
                .child(
                    Button::new("ws-tools-small")
                        .xsmall()
                        .when(is_small, Button::primary)
                        .when(!is_small, Button::outline)
                        .label(tr!("workspaces.tools.grid_small"))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.mutate_display_tools(
                                &du_s,
                                |t| {
                                    t.grid_enabled = true;
                                    t.grid = GridSpec {
                                        columns: 24,
                                        rows: 12,
                                        gap: t.grid.gap,
                                    };
                                },
                                cx,
                            );
                        })),
                )
                .child(
                    Button::new("ws-tools-medium")
                        .xsmall()
                        .when(is_medium, Button::primary)
                        .when(!is_medium, Button::outline)
                        .label(tr!("workspaces.tools.grid_medium"))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.mutate_display_tools(
                                &du_m,
                                |t| {
                                    t.grid_enabled = true;
                                    t.grid = GridSpec {
                                        columns: 12,
                                        rows: 6,
                                        gap: t.grid.gap,
                                    };
                                },
                                cx,
                            );
                        })),
                )
                .child(
                    Button::new("ws-tools-large")
                        .xsmall()
                        .when(is_large, Button::primary)
                        .when(!is_large, Button::outline)
                        .label(tr!("workspaces.tools.grid_large"))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.mutate_display_tools(
                                &du_l,
                                |t| {
                                    t.grid_enabled = true;
                                    t.grid = GridSpec {
                                        columns: 6,
                                        rows: 3,
                                        gap: t.grid.gap,
                                    };
                                },
                                cx,
                            );
                        })),
                )
                .when(is_custom, |row| {
                    row.child(
                        Button::new("ws-tools-custom")
                            .xsmall()
                            .primary()
                            .label(tools::grid_button_label(&tools)),
                    )
                }),
        )
        .child(inspector_stepper(
            "ws-tools-cols",
            tr!("workspaces.tools.columns"),
            tools.grid.columns.to_string(),
            tools.grid.columns > 1,
            tools.grid.columns < 64,
            move |v, cx| {
                v.mutate_display_tools(
                    &du_cdec,
                    |t| {
                        t.grid_enabled = true;
                        t.grid.columns = t.grid.columns.saturating_sub(1).max(1);
                    },
                    cx,
                );
            },
            move |v, cx| {
                v.mutate_display_tools(
                    &du_cinc,
                    |t| {
                        t.grid_enabled = true;
                        t.grid.columns = (t.grid.columns + 1).min(64);
                    },
                    cx,
                );
            },
            pal,
            cx,
        ))
        .child(inspector_stepper(
            "ws-tools-rows",
            tr!("workspaces.tools.rows"),
            tools.grid.rows.to_string(),
            tools.grid.rows > 1,
            tools.grid.rows < 64,
            move |v, cx| {
                v.mutate_display_tools(
                    &du_rdec,
                    |t| {
                        t.grid_enabled = true;
                        t.grid.rows = t.grid.rows.saturating_sub(1).max(1);
                    },
                    cx,
                );
            },
            move |v, cx| {
                v.mutate_display_tools(
                    &du_rinc,
                    |t| {
                        t.grid_enabled = true;
                        t.grid.rows = (t.grid.rows + 1).min(64);
                    },
                    cx,
                );
            },
            pal,
            cx,
        ))
        .child(option_row(
            tr!("workspaces.tools.show_grid_lines"),
            tools.show_grid_lines,
            true,
            "ws-tools-lines",
            cx.listener(move |v, _, _, cx| {
                v.mutate_display_tools(&du_lines, |t| t.show_grid_lines = !t.show_grid_lines, cx);
            }),
        ))
        .child(option_row(
            tr!("workspaces.tools.magnet"),
            tools.magnet_enabled,
            true,
            "ws-tools-mag",
            cx.listener(move |v, _, _, cx| {
                v.mutate_display_tools(&du_mag, |t| t.magnet_enabled = !t.magnet_enabled, cx);
            }),
        ))
        .child(inspector_stepper(
            "ws-tools-mag-pt",
            tr!("workspaces.tools.magnet_threshold"),
            tr!("workspaces.common.points", value => tools.magnet_threshold_pt.to_string()).to_string(),
            tools.magnet_threshold_pt > 2,
            tools.magnet_threshold_pt < 24,
            move |v, cx| {
                v.mutate_display_tools(
                    &du_mdec,
                    |t| t.magnet_threshold_pt = t.magnet_threshold_pt.saturating_sub(2).max(2),
                    cx,
                );
            },
            move |v, cx| {
                v.mutate_display_tools(
                    &du_minc,
                    |t| t.magnet_threshold_pt = (t.magnet_threshold_pt + 2).min(24),
                    cx,
                );
            },
            pal,
            cx,
        ))
        .child(option_row(
            tr!("workspaces.tools.link"),
            tools.link_enabled,
            true,
            "ws-tools-link",
            cx.listener(move |v, _, _, cx| {
                v.mutate_display_tools(&du_link, |t| t.link_enabled = !t.link_enabled, cx);
            }),
        ))
        .child(option_row(
            tr!("workspaces.tools.overlap_lock"),
            tools.overlap_lock,
            true,
            "ws-tools-ovl",
            cx.listener(move |v, _, _, cx| {
                v.mutate_display_tools(&du_ovl, |t| t.overlap_lock = !t.overlap_lock, cx);
            }),
        ))
        .child(option_row(
            tr!("workspaces.tools.keep_inside"),
            tools.keep_inside,
            true,
            "ws-tools-inside",
            cx.listener(move |v, _, _, cx| {
                v.mutate_display_tools(&du_inside, |t| t.keep_inside = !t.keep_inside, cx);
            }),
        ))
        .child(option_row(
            tr!("workspaces.tools.snap_to_zones"),
            tools.snap_to_zones,
            true,
            "ws-tools-zones",
            cx.listener(move |v, _, _, cx| {
                v.mutate_display_tools(&du_zones, |t| t.snap_to_zones = !t.snap_to_zones, cx);
            }),
        ))
        .child(option_row(
            tr!("workspaces.tools.show_guides"),
            tools.show_guides,
            true,
            "ws-tools-guides",
            cx.listener(move |v, _, _, cx| {
                v.mutate_display_tools(&du_guides, |t| t.show_guides = !t.show_guides, cx);
            }),
        ))
        .child(
            Button::new("ws-tools-save-def")
                .outline()
                .small()
                .w_full()
                .label(tr!("workspaces.tools.save_monitor_default"))
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.save_tools_as_monitor_default(&du_save, tools_save.clone(), cx);
                })),
        )
        .child(
            Button::new("ws-tools-apply-all")
                .outline()
                .small()
                .w_full()
                .label(tr!("workspaces.tools.apply_to_all_monitors"))
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.apply_tools_to_all_monitors(tools_all.clone(), cx);
                })),
        )
}

fn workspace_danger_section(
    profile: &openlogi_workspaces_core::profile::WorkspaceProfile,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let profile_id = profile.id;
    section_card(tr!("workspaces.inspector.section_danger"), pal).child(
        Button::new("ws-danger-delete")
            .danger()
            .small()
            .w_full()
            .label(tr!("workspaces.inspector.delete_workspace"))
            .on_click(cx.listener(move |v, _, window, cx| {
                v.delete_profile(profile_id, window, cx);
            })),
    )
}

fn option_row(
    label: impl Into<SharedString>,
    enabled: bool,
    _is_edit: bool,
    id: &'static str,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let label: SharedString = label.into();
    h_flex()
        .w_full()
        .justify_between()
        .items_center()
        .child(div().text_caption().child(label))
        .child(
            Button::new(id)
                .xsmall()
                .when(enabled, Button::primary)
                .when(!enabled, Button::outline)
                .label(if enabled {
                    tr!("workspaces.common.on")
                } else {
                    tr!("workspaces.common.off")
                })
                .on_click(on_click),
        )
}

fn render_apps_tab(
    view: &WorkspacesView,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let Some(profile) = view.active_profile() else {
        return div()
            .text_caption()
            .text_color(pal.text_muted)
            .child(tr!("workspaces.common.select_profile_first"))
            .into_any_element();
    };
    let is_edit = view.mode == StudioMode::Edit;
    let mut counts: BTreeMap<String, (usize, Option<String>, Option<uuid::Uuid>)> = BTreeMap::new();
    for w in &profile.windows {
        let entry = counts
            .entry(w.app.name.clone())
            .or_insert_with(|| (0, w.app.bundle_id.clone(), Some(w.id)));
        entry.0 += 1;
    }
    let mut col = v_flex().gap_1().child(
        div()
            .text_body()
            .child(tr!("workspaces.inspector.profile_apps", count => counts.len().to_string())),
    );
    for (ai, (name, (count, bid, first_win_id))) in counts.into_iter().enumerate() {
        let icon = view.icon_for_app(bid.as_deref(), &name).cloned();
        let row = h_flex()
            .id(("ws-insp-app-row", ai))
            .w_full()
            .px_2()
            .py_1()
            .rounded(px(6.0))
            .bg(pal.page)
            .border_1()
            .border_color(pal.border)
            .justify_between()
            .items_center()
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .when_some(icon, |r, p| {
                        r.child(img(p).w(px(15.0)).h(px(15.0)).rounded(px(3.0)))
                    })
                    .child(div().text_caption().child(name)),
            )
            .child(
                div()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child(tr!("workspaces.inspector.win_count", count => count.to_string())),
            );
        let row_el = if let Some(wid) = first_win_id {
            let app_ctx = view.menu_context_for(None, Some(wid), Some(profile.id), cx);
            let app_entries = menu::build(MenuTarget::WindowTile { window_id: wid }, &app_ctx);
            let app_weak = cx.entity().downgrade();
            row.context_menu(move |menu, window, cx| {
                populate_popup_menu(menu, &app_entries, app_weak.clone(), window, cx)
            })
            .into_any_element()
        } else {
            row.into_any_element()
        };
        col = col.child(row_el);
    }

    if is_edit {
        let mut running: BTreeMap<String, Option<String>> = BTreeMap::new();
        for lw in &view.live_windows {
            running
                .entry(lw.app.name.clone())
                .or_insert_with(|| lw.app.bundle_id.clone());
        }
        col = col.child(
            div()
                .pt_2()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("workspaces.inspector.add_from_running", count => running.len().to_string())),
        );
        for (idx, (app_name, bundle_id)) in running.into_iter().take(12).enumerate() {
            let name_for_btn = app_name.clone();
            col = col.child(
                h_flex()
                    .w_full()
                    .px_2()
                    .py_1()
                    .rounded(px(6.0))
                    .bg(pal.page)
                    .border_1()
                    .border_color(pal.border)
                    .justify_between()
                    .items_center()
                    .child(div().text_caption().child(app_name))
                    .child(
                        Button::new(("add-app", idx))
                            .outline()
                            .xsmall()
                            .label(tr!("workspaces.inspector.add_app"))
                            .on_click(cx.listener(move |v, _, _, cx| {
                                v.add_planned_window(
                                    name_for_btn.clone(),
                                    bundle_id.clone(),
                                    None,
                                    cx,
                                );
                            })),
                    ),
            );
        }
    }
    col.child(launch_order::render_launch_order(view, pal, cx))
        .into_any_element()
}

#[expect(
    clippy::too_many_lines,
    reason = "renders live accessibility, SkyLight status, connected displays, spaces, and open windows"
)]
fn render_live_tab(
    view: &WorkspacesView,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let mut col = v_flex()
        .gap_2()
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .child(div().text_body().child(tr!("workspaces.inspector.live_telemetry")))
                .child(
                    Button::new("live-refresh")
                        .outline()
                        .xsmall()
                        .label(tr!("workspaces.common.refresh"))
                        .on_click(cx.listener(|v, _, _, cx| v.refresh_from_agent(cx))),
                ),
        )
        .child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!(
                    "workspaces.inspector.accessibility",
                    state => if view.accessibility_granted {
                        tr!("workspaces.inspector.granted").to_string()
                    } else {
                        tr!("workspaces.inspector.denied").to_string()
                    }
                )),
        )
        .child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!(
                    "workspaces.inspector.skylight",
                    overall => format!("{:?}", view.skylight.overall),
                    reads => view.skylight.can_read_spaces.to_string(),
                    moves => view.skylight.can_move_windows.to_string()
                )),
        )
        .child(
            div()
                .pt_1()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("workspaces.inspector.connected_displays", count => view.live_displays.len().to_string())),
        );

    for (di, d) in view.live_displays.iter().enumerate() {
        let disp_uuid = d.uuid.clone();
        let disp_name = d.name.clone();
        col = col.child(
            h_flex()
                .w_full()
                .px_2()
                .py_1()
                .rounded(px(6.0))
                .bg(pal.page)
                .border_1()
                .border_color(pal.border)
                .justify_between()
                .items_center()
                .child(div().text_caption().truncate().child(format!(
                    "{} — {:.0}×{:.0}",
                    d.name, d.frame.width, d.frame.height
                )))
                .child(
                    Button::new(("cap-disp", di))
                        .outline()
                        .xsmall()
                        .label(tr!("workspaces.common.capture"))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.capture_with_selectors(
                                tr!("workspaces.inspector.display_named", name => disp_name.clone()).to_string(),
                                vec![openlogi_workspaces_core::wire::CaptureSelector::Monitor(
                                    disp_uuid.clone(),
                                )],
                                cx,
                            );
                        })),
                ),
        );
    }

    if !view.live_spaces.is_empty() {
        col = col.child(
            div()
                .pt_1()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("workspaces.inspector.live_spaces")),
        );
        for ds in &view.live_spaces {
            col = col.child(
                div()
                    .px_2()
                    .py_1()
                    .rounded(px(6.0))
                    .bg(pal.page)
                    .border_1()
                    .border_color(pal.border)
                    .text_caption()
                    .child(tr!(
                        "workspaces.inspector.spaces_active",
                        count => ds.spaces.len().to_string(),
                        active => ds.current_space_id.to_string()
                    )),
            );
        }
    }

    if !view.live_windows.is_empty() {
        col = col.child(
            div()
                .pt_1()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("workspaces.inspector.live_windows", count => view.live_windows.len().to_string())),
        );
        for lw in view.live_windows.iter().take(12) {
            let label = match &lw.title {
                Some(t) if !t.is_empty() => format!("{} — {}", lw.app.name, t),
                _ => lw.app.name.clone(),
            };
            col = col.child(
                div()
                    .px_2()
                    .py_1()
                    .rounded(px(6.0))
                    .bg(pal.page)
                    .border_1()
                    .border_color(pal.border)
                    .text_caption()
                    .truncate()
                    .child(label),
            );
        }
    }

    col.into_any_element()
}
