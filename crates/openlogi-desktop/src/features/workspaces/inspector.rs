//! 4-tab Details Inspector (`Selection | Options | Apps | Live`) with working
//! Edit-mode geometry, Space placement, title matching, and live SkyLight/Spaces telemetry.

use std::collections::BTreeMap;

use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, img, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use openlogi_workspaces_core::model::SpacePlacement;
use openlogi_workspaces_core::profile::{OtherAppsPolicy, TitleMatch};
use openlogi_workspaces_core::studio_map::validate_profile_draft;

use super::{InspectorTab, StudioMode, WorkspacesView, launch_order};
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
        .child(tab_btn("Sel", InspectorTab::Selection, tab, cx))
        .child(tab_btn("Options", InspectorTab::Options, tab, cx))
        .child(tab_btn("Apps", InspectorTab::Apps, tab, cx))
        .child(tab_btn("Live", InspectorTab::Live, tab, cx));

    let body = match tab {
        InspectorTab::Selection => render_selection_tab(view, pal, cx).into_any_element(),
        InspectorTab::Options => render_options_tab(view, pal, cx).into_any_element(),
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
    label: &'static str,
    target: InspectorTab,
    current: InspectorTab,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let active = target == current;
    Button::new(label)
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
            .child("Select a profile to inspect.")
            .into_any_element();
    };
    let Some(win_id) = view.selected_window_id else {
        let problems = validate_profile_draft(profile);
        return v_flex()
            .gap_2()
            .child(div().text_body().child(profile.name.clone()))
            .child(
                div()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child(format!(
                        "{} windows across {} display(s)",
                        profile.windows.len(),
                        profile.displays.len()
                    )),
            )
            .child(
                div()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child("Click any window tile on the map to inspect or edit it."),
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
            .child("Window not found.")
            .into_any_element();
    };

    let desktop_label = match win.placement {
        SpacePlacement::Desktop { number } => format!("Desktop {number}"),
        SpacePlacement::FullScreen { position } => format!("Full Screen #{position}"),
        SpacePlacement::AllDesktops => "All Desktops".to_owned(),
        SpacePlacement::Unknown => "Unknown Space".to_owned(),
    };
    let match_label = match &win.title_match {
        TitleMatch::Any => "Any title",
        TitleMatch::Exact(_) => "Exact title",
        TitleMatch::Contains(_) => "Contains",
        TitleMatch::Regex(_) => "Regex",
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
                .child(format!(
                    "Frame: {:.0}×{:.0} @ ({:.0}, {:.0})",
                    win.frame.width, win.frame.height, win.frame.x, win.frame.y
                )),
        )
        .child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(format!("Space: {desktop_label} • Match: {match_label}")),
        );

    if is_edit {
        col = col
            .child(
                div()
                    .pt_2()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child("QUICK SNAP FRAME"),
            )
            .child(
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .child(snap_btn("Left ½", (0.0, 0.0, 0.5, 1.0), cx))
                    .child(snap_btn("Right ½", (0.5, 0.0, 0.5, 1.0), cx))
                    .child(snap_btn("Full", (0.0, 0.0, 1.0, 1.0), cx))
                    .child(snap_btn("Top ½", (0.0, 0.0, 1.0, 0.5), cx))
                    .child(snap_btn("Bottom ½", (0.0, 0.5, 1.0, 0.5), cx))
                    .child(snap_btn("Center", (0.15, 0.1, 0.7, 0.8), cx)),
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
                        .child("DISPLAY"),
                )
                .child(row)
            })
            .child(
                div()
                    .pt_1()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child("DESKTOP & FLAGS"),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        Button::new("win-desk-prev")
                            .outline()
                            .xsmall()
                            .label("Desktop -")
                            .on_click(cx.listener(|v, _, _, cx| v.shift_selected_desktop(-1, cx))),
                    )
                    .child(
                        Button::new("win-desk-next")
                            .outline()
                            .xsmall()
                            .label("Desktop +")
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
                                "Restore: ON"
                            } else {
                                "Restore: OFF"
                            })
                            .on_click(cx.listener(|v, _, _, cx| v.toggle_selected_restore(cx))),
                    )
                    .child(
                        Button::new("win-toggle-fs")
                            .outline()
                            .xsmall()
                            .label(if win.is_full_screen {
                                "Full Screen: ON"
                            } else {
                                "Full Screen: OFF"
                            })
                            .on_click(cx.listener(|v, _, _, cx| v.toggle_selected_fullscreen(cx))),
                    )
                    .child(
                        Button::new("win-title-match")
                            .outline()
                            .xsmall()
                            .label(format!("Match: {match_label}"))
                            .on_click(cx.listener(|v, _, _, cx| v.cycle_selected_title_match(cx))),
                    ),
            )
            .child(
                Button::new("win-remove")
                    .ghost()
                    .small()
                    .label("Remove Window from Profile")
                    .on_click(cx.listener(|v, _, _, cx| v.remove_selected_window(cx))),
            );
    } else {
        col = col.child(
            Button::new("insp-enter-edit")
                .outline()
                .small()
                .label("Edit This Profile")
                .on_click(cx.listener(|v, _, _, cx| v.enter_edit_mode(cx))),
        );
    }

    col.into_any_element()
}

fn snap_btn(
    label: &'static str,
    frac: (f64, f64, f64, f64),
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    Button::new(label)
        .outline()
        .xsmall()
        .label(label)
        .on_click(cx.listener(move |v, _, _, cx| v.snap_selected_window_fraction(frac, cx)))
}

fn render_options_tab(
    view: &WorkspacesView,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let Some(profile) = view.active_profile() else {
        return div()
            .text_caption()
            .text_color(pal.text_muted)
            .child("Select a profile first.")
            .into_any_element();
    };
    let opts = &profile.options;
    let is_edit = view.mode == StudioMode::Edit;
    let other_label = match opts.other_apps {
        OtherAppsPolicy::Leave => "Leave open",
        OtherAppsPolicy::Hide => "Hide others",
        OtherAppsPolicy::Quit => "Quit others",
    };

    v_flex()
        .gap_2()
        .child(div().text_body().child("Restore Options"))
        .child(option_row(
            "Launch missing apps",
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
            "Restore Spaces",
            opts.restore_spaces,
            is_edit,
            "opt-spaces",
            cx.listener(|v, _, _, cx| {
                v.mutate_draft(|p| p.options.restore_spaces = !p.options.restore_spaces, cx);
            }),
        ))
        .child(option_row(
            "Restore Full Screen",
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
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .child(div().text_caption().child("Other apps"))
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
        .when(!is_edit, |col| {
            col.child(
                div()
                    .pt_2()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child("Switch to Edit mode to modify and save options."),
            )
        })
        .into_any_element()
}

fn option_row(
    label: &'static str,
    enabled: bool,
    is_edit: bool,
    id: &'static str,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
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
                .label(if enabled { "On" } else { "Off" })
                .when(is_edit, |b| b.on_click(on_click)),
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
            .child("Select a profile first.")
            .into_any_element();
    };
    let is_edit = view.mode == StudioMode::Edit;
    let mut counts: BTreeMap<String, (usize, Option<String>)> = BTreeMap::new();
    for w in &profile.windows {
        let entry = counts
            .entry(w.app.name.clone())
            .or_insert_with(|| (0, w.app.bundle_id.clone()));
        entry.0 += 1;
    }
    let mut col = v_flex().gap_1().child(
        div()
            .text_body()
            .child(format!("Profile Apps ({})", counts.len())),
    );
    for (name, (count, bid)) in counts {
        let icon = view.icon_for_app(bid.as_deref(), &name).cloned();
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
                        .child(format!("{count} win")),
                ),
        );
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
                .child(format!("ADD FROM RUNNING APPS ({})", running.len())),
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
                            .label("+ Add")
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
                .child(div().text_body().child("Live Mac Telemetry"))
                .child(
                    Button::new("live-refresh")
                        .outline()
                        .xsmall()
                        .label("Refresh")
                        .on_click(cx.listener(|v, _, _, cx| v.refresh_from_agent(cx))),
                ),
        )
        .child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(format!(
                    "Accessibility: {}",
                    if view.accessibility_granted {
                        "Granted"
                    } else {
                        "Denied"
                    }
                )),
        )
        .child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(format!(
                    "SkyLight: {:?} (read={}, move={})",
                    view.skylight.overall,
                    view.skylight.can_read_spaces,
                    view.skylight.can_move_windows
                )),
        )
        .child(
            div()
                .pt_1()
                .text_caption()
                .text_color(pal.text_muted)
                .child(format!("CONNECTED DISPLAYS ({})", view.live_displays.len())),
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
                        .label("Capture")
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.capture_with_selectors(
                                format!("Display: {disp_name}"),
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
                .child("LIVE SPACES"),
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
                    .child(format!(
                        "{} spaces (active #{})",
                        ds.spaces.len(),
                        ds.current_space_id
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
                .child(format!("LIVE WINDOWS ({})", view.live_windows.len())),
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
