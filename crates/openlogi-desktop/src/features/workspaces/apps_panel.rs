//! Inspector → Apps list with search, By app / By display grouping, size & rule
//! chips, multi-select bulk actions, live verification dots, and Launch Only items.

use std::collections::{BTreeMap, BTreeSet};

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, Styled as _, div, img, prelude::FluentBuilder as _, px, rgba,
};
use gpui_kit::component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    menu::ContextMenuExt as _,
    v_flex,
};
use openlogi_core::workspaces::{WindowSizePreset, default_window_size_presets};
use openlogi_workspaces_core::menu::{self, MenuTarget};
use openlogi_workspaces_core::model::{DisplayIdentity, SpacePlacement};
use openlogi_workspaces_core::placement;
use openlogi_workspaces_core::profile::{LaunchItem, TitleMatch, WindowSnapshot};
use openlogi_workspaces_core::restore::LiveWindow;
use openlogi_workspaces_core::wire::{WindowCompareStatus, WorkspaceCompareReport};
use uuid::Uuid;

use super::context_menu::populate_popup_menu;
use super::{SpaceSelection, WorkspacesView, launch_order};
use crate::state::AppState;
use crate::ui::theme::{Palette, Typography as _};

/// Grouping mode for the Inspector Apps list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum AppsGroupMode {
    #[default]
    ByApp,
    ByDisplay,
}

/// Live match state dot rendered next to each window row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AppsVerifyDot {
    Matched,
    RunningNotMatched,
    NotRunning,
    Unknown,
}

/// Apps grouped by application name (`By app` mode).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct AppWindowGroup {
    pub(super) app_name: String,
    pub(super) bundle_id: Option<String>,
    pub(super) windows: Vec<WindowSnapshot>,
}

/// Apps grouped by display UUID (`By display` mode).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct DisplayWindowGroup {
    pub(super) display_uuid: String,
    pub(super) display_name: String,
    pub(super) desktops: Vec<(String, Vec<WindowSnapshot>)>,
}

fn matches_app_query(win: &WindowSnapshot, query: &str) -> bool {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return true;
    }
    win.app.name.to_ascii_lowercase().contains(&q)
        || win
            .app
            .bundle_id
            .as_deref()
            .is_some_and(|b| b.to_ascii_lowercase().contains(&q))
        || win
            .title
            .as_deref()
            .is_some_and(|t| t.to_ascii_lowercase().contains(&q))
}

/// Group profile windows by application name for `By app` mode.
#[must_use]
pub(super) fn group_windows_by_app(windows: &[WindowSnapshot], query: &str) -> Vec<AppWindowGroup> {
    let mut map: BTreeMap<String, AppWindowGroup> = BTreeMap::new();
    for w in windows {
        if !matches_app_query(w, query) {
            continue;
        }
        let key = w.app.name.to_ascii_lowercase();
        let entry = map.entry(key).or_insert_with(|| AppWindowGroup {
            app_name: w.app.name.clone(),
            bundle_id: w.app.bundle_id.clone(),
            windows: Vec::new(),
        });
        entry.windows.push(w.clone());
    }
    map.into_values().collect()
}

/// Group profile windows by Display -> Desktop/Space for `By display` mode.
#[must_use]
pub(super) fn group_windows_by_display(
    windows: &[WindowSnapshot],
    displays: &[DisplayIdentity],
    query: &str,
) -> Vec<DisplayWindowGroup> {
    let mut out = Vec::new();
    let mut seen_displays = BTreeSet::new();

    for d in displays {
        let matching: Vec<&WindowSnapshot> = windows
            .iter()
            .filter(|w| w.display_uuid.eq_ignore_ascii_case(&d.uuid) && matches_app_query(w, query))
            .collect();
        if matching.is_empty() {
            continue;
        }
        seen_displays.insert(d.uuid.to_ascii_lowercase());
        out.push(DisplayWindowGroup {
            display_uuid: d.uuid.clone(),
            display_name: d.name.clone(),
            desktops: bucket_by_space(&matching),
        });
    }

    let orphans: Vec<&WindowSnapshot> = windows
        .iter()
        .filter(|w| {
            !seen_displays.contains(&w.display_uuid.to_ascii_lowercase())
                && matches_app_query(w, query)
        })
        .collect();
    if !orphans.is_empty() {
        out.push(DisplayWindowGroup {
            display_uuid: String::new(),
            display_name: tr!("workspaces.inspector.unknown_space").to_string(),
            desktops: bucket_by_space(&orphans),
        });
    }
    out
}

fn bucket_by_space(wins: &[&WindowSnapshot]) -> Vec<(String, Vec<WindowSnapshot>)> {
    let mut map: BTreeMap<(u8, u32), (String, Vec<WindowSnapshot>)> = BTreeMap::new();
    for &w in wins {
        let (order, label) = match w.placement {
            SpacePlacement::Desktop { number } => ((0, number), format!("D{number}")),
            SpacePlacement::FullScreen { position } => ((1, position), format!("FS#{position}")),
            SpacePlacement::AllDesktops => {
                ((2, 0), tr!("workspaces.common.all_desktops").to_string())
            }
            SpacePlacement::Unknown => (
                (3, 0),
                tr!("workspaces.inspector.unknown_space").to_string(),
            ),
        };
        map.entry(order)
            .or_insert_with(|| (label, Vec::new()))
            .1
            .push(w.clone());
    }
    map.into_values().collect()
}

/// Derive a compact verify status dot from compare telemetry + live running windows.
#[must_use]
pub(super) fn map_verify_status(
    win: &WindowSnapshot,
    compare: Option<&WorkspaceCompareReport>,
    live_windows: &[LiveWindow],
) -> AppsVerifyDot {
    if let Some(report) = compare
        && let Some(entry) = report.windows.iter().find(|e| e.snapshot_id == win.id)
    {
        return match entry.status {
            WindowCompareStatus::Matched => AppsVerifyDot::Matched,
            WindowCompareStatus::Moved | WindowCompareStatus::MissingDesktop => {
                AppsVerifyDot::RunningNotMatched
            }
            WindowCompareStatus::Missing => AppsVerifyDot::NotRunning,
        };
    }
    let app_key = win.app.identity_key();
    let app_running = live_windows
        .iter()
        .any(|lw| lw.app.identity_key() == app_key);
    if app_running {
        AppsVerifyDot::RunningNotMatched
    } else if !live_windows.is_empty() {
        AppsVerifyDot::NotRunning
    } else {
        AppsVerifyDot::Unknown
    }
}

/// Resolve a compact human label for `win`'s frame against known `presets` or dimensions.
#[must_use]
pub(super) fn window_size_label(win: &WindowSnapshot, presets: &[WindowSizePreset]) -> String {
    if win.is_full_screen || matches!(win.placement, SpacePlacement::FullScreen { .. }) {
        return tr!("workspaces.canvas.full_screen").to_string();
    }
    if let Some(zn) = win.zone_name.as_ref().filter(|s| !s.is_empty()) {
        return zn.clone();
    }
    if let Some(title) = placement::matching_size_preset_title(win.relative_frame, presets) {
        return title.to_owned();
    }
    format!("{:.0}×{:.0}", win.frame.width, win.frame.height)
}

fn title_rule_chip(rule: &TitleMatch) -> String {
    match rule {
        TitleMatch::Any => tr!("workspaces.inspector.title_any").to_string(),
        TitleMatch::Contains(_) => tr!("workspaces.inspector.title_contains").to_string(),
        TitleMatch::Exact(_) => tr!("workspaces.inspector.title_exact").to_string(),
        TitleMatch::Regex(_) => tr!("workspaces.inspector.title_regex").to_string(),
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "renders the searchable, groupable, multi-selectable Apps list with Launch-only items and Launch Order"
)]
pub(super) fn render_apps_panel(
    view: &WorkspacesView,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> AnyElement {
    let Some(profile) = view.active_profile() else {
        return div()
            .text_caption()
            .text_color(pal.text_muted)
            .child(tr!("workspaces.common.select_profile_first"))
            .into_any_element();
    };
    let presets = AppState::try_global(cx).map_or_else(default_window_size_presets, |s| {
        s.read(cx).workspace_settings().size_presets.clone()
    });
    let displays = super::canvas::effective_displays(profile, &view.live_displays);
    let query = view.apps_search.read(cx).value().to_string();

    let app_groups = group_windows_by_app(&profile.windows, &query);
    let disp_groups = group_windows_by_display(&profile.windows, &displays, &query);
    let unique_apps = {
        let mut s = BTreeSet::new();
        for w in &profile.windows {
            s.insert(w.app.identity_key());
        }
        s.len()
    };

    let summary_text = tr!(
        "workspaces.apps.summary",
        apps => unique_apps.to_string(),
        windows => profile.windows.len().to_string(),
        displays => displays.len().to_string()
    )
    .to_string();

    let mut col = v_flex()
        .gap_2()
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_caption()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .truncate()
                        .child(summary_text),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new("apps-refresh-verify")
                                .ghost()
                                .xsmall()
                                .label(tr!("workspaces.common.refresh"))
                                .on_click(cx.listener(|v, _, _, cx| v.verify_selected(cx))),
                        )
                        .child(
                            Button::new("apps-add-btn")
                                .outline()
                                .xsmall()
                                .label(tr!("workspaces.apps.add_app"))
                                .on_click(cx.listener(|v, _, _, cx| {
                                    if v.mode != super::StudioMode::Edit {
                                        v.enter_edit_mode(cx);
                                    }
                                    v.toggle_add_app_menu(cx);
                                })),
                        ),
                ),
        )
        .child(Input::new(&view.apps_search).xsmall())
        .child(
            h_flex()
                .gap_1()
                .child(
                    Button::new("apps-grp-app")
                        .xsmall()
                        .flex_1()
                        .when(
                            view.apps_group_mode == AppsGroupMode::ByApp,
                            Button::primary,
                        )
                        .when(
                            view.apps_group_mode != AppsGroupMode::ByApp,
                            Button::outline,
                        )
                        .label(tr!("workspaces.apps.group_by_app"))
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.apps_group_mode = AppsGroupMode::ByApp;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("apps-grp-disp")
                        .xsmall()
                        .flex_1()
                        .when(
                            view.apps_group_mode == AppsGroupMode::ByDisplay,
                            Button::primary,
                        )
                        .when(
                            view.apps_group_mode != AppsGroupMode::ByDisplay,
                            Button::outline,
                        )
                        .label(tr!("workspaces.apps.group_by_display"))
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.apps_group_mode = AppsGroupMode::ByDisplay;
                            cx.notify();
                        })),
                ),
        );

    // Bulk action bar when 2+ windows are multi-selected via ⇧ / ⌘ click.
    if view.apps_selected_ids.len() > 1 {
        let sel_ids: Vec<Uuid> = view.apps_selected_ids.iter().copied().collect();
        let ids_rm = sel_ids.clone();
        let ids_rest = sel_ids.clone();
        let mut bulk = h_flex()
            .w_full()
            .p_1p5()
            .gap_1()
            .flex_wrap()
            .items_center()
            .rounded(px(6.0))
            .bg(rgba(0x2628_38ff))
            .border_1()
            .border_color(rgba(0x5c6b_f0ff))
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(pal.text_primary)
                    .child(
                        tr!("workspaces.apps.selected_count", count => sel_ids.len().to_string()),
                    ),
            )
            .child(
                Button::new("apps-bulk-restore")
                    .outline()
                    .xsmall()
                    .label(tr!("workspaces.apps.toggle_restore"))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        let ids = ids_rest.clone();
                        v.mutate_draft(
                            move |p| {
                                for w in &mut p.windows {
                                    if ids.contains(&w.id) {
                                        w.restore = !w.restore;
                                    }
                                }
                            },
                            cx,
                        );
                    })),
            )
            .child(
                Button::new("apps-bulk-remove")
                    .danger()
                    .xsmall()
                    .label(tr!("workspaces.common.delete"))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        let ids = ids_rm.clone();
                        v.apps_selected_ids.clear();
                        v.mutate_draft(move |p| p.windows.retain(|w| !ids.contains(&w.id)), cx);
                    })),
            );
        if displays.len() > 1 {
            for (di, d) in displays.iter().enumerate() {
                let target_uuid = d.uuid.clone();
                let ids_mv = sel_ids.clone();
                bulk = bulk.child(
                    Button::new(("apps-bulk-disp", di))
                        .outline()
                        .xsmall()
                        .label(format!("→ {}", d.name))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            let ids = ids_mv.clone();
                            let du = target_uuid.clone();
                            v.mutate_draft(
                                move |p| {
                                    for w in &mut p.windows {
                                        if ids.contains(&w.id) {
                                            w.display_uuid.clone_from(&du);
                                        }
                                    }
                                },
                                cx,
                            );
                        })),
                );
            }
        }
        col = col.child(bulk);
    }

    match view.apps_group_mode {
        AppsGroupMode::ByApp => {
            for (gi, grp) in app_groups.into_iter().enumerate() {
                let icon = view
                    .icon_for_app(grp.bundle_id.as_deref(), &grp.app_name)
                    .cloned();
                let mut card = v_flex()
                    .w_full()
                    .gap_1()
                    .p_1p5()
                    .rounded(px(6.0))
                    .bg(pal.page)
                    .border_1()
                    .border_color(pal.border)
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .when_some(icon, |r, p| {
                                        r.child(img(p).w(px(15.0)).h(px(15.0)).rounded(px(3.0)))
                                    })
                                    .child(
                                        div()
                                            .text_caption()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .child(grp.app_name.clone()),
                                    ),
                            )
                            .child(div().text_size(px(10.0)).text_color(pal.text_muted).child(
                                tr!(
                                    "workspaces.inspector.win_count",
                                    count => grp.windows.len().to_string()
                                ),
                            )),
                    );
                for (wi, win) in grp.windows.iter().enumerate() {
                    card = card.child(render_app_window_row(
                        view,
                        win,
                        gi * 100 + wi,
                        &presets,
                        pal,
                        cx,
                    ));
                }
                col = col.child(card);
            }
        }
        AppsGroupMode::ByDisplay => {
            for (di, dgrp) in disp_groups.into_iter().enumerate() {
                let mut d_col = v_flex()
                    .w_full()
                    .gap_1()
                    .p_1p5()
                    .rounded(px(6.0))
                    .bg(pal.page)
                    .border_1()
                    .border_color(pal.border)
                    .child(
                        div()
                            .text_caption()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(dgrp.display_name),
                    );
                for (si, (space_label, wins)) in dgrp.desktops.into_iter().enumerate() {
                    d_col = d_col.child(
                        div()
                            .pt_0p5()
                            .text_size(px(10.0))
                            .text_color(pal.text_muted)
                            .child(space_label),
                    );
                    for (wi, win) in wins.iter().enumerate() {
                        d_col = d_col.child(render_app_window_row(
                            view,
                            win,
                            di * 1000 + si * 50 + wi,
                            &presets,
                            pal,
                            cx,
                        ));
                    }
                }
                col = col.child(d_col);
            }
        }
    }

    // "Launch only (no window)" group at the end above Launch Order.
    let launch_only: Vec<&LaunchItem> = profile
        .launch_plan
        .as_ref()
        .map(|lp| lp.items.iter().filter(|i| i.without_windows).collect())
        .unwrap_or_default();
    if !launch_only.is_empty() {
        let mut lo_col = v_flex()
            .w_full()
            .gap_1()
            .p_1p5()
            .rounded(px(6.0))
            .bg(pal.page)
            .border_1()
            .border_color(pal.border)
            .child(
                div()
                    .text_caption()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(pal.text_muted)
                    .child(tr!("workspaces.apps.launch_only_group")),
            );
        for (li, item) in launch_only.into_iter().enumerate() {
            let icon = view
                .icon_for_app(item.app.bundle_id.as_deref(), &item.app.name)
                .cloned();
            lo_col = lo_col.child(
                h_flex()
                    .id(("ws-lo-row", li))
                    .gap_1p5()
                    .items_center()
                    .justify_between()
                    .when_some(icon, |r, p| {
                        r.child(img(p).w(px(14.0)).h(px(14.0)).rounded(px(3.0)))
                    })
                    .child(div().flex_1().text_caption().child(item.app.name.clone()))
                    .child(
                        div()
                            .px_1()
                            .rounded(px(3.0))
                            .bg(pal.control)
                            .text_size(px(9.5))
                            .text_color(pal.text_muted)
                            .child(tr!("workspaces.apps.badge_launch_only")),
                    ),
            );
        }
        col = col.child(lo_col);
    }

    col.child(launch_order::render_launch_order(view, pal, cx))
        .into_any_element()
}

#[expect(
    clippy::too_many_lines,
    reason = "one GPUI render or dispatch unit whose builder chain reads top to bottom; splitting it would scatter shared captures"
)]
fn render_app_window_row(
    view: &WorkspacesView,
    win: &WindowSnapshot,
    row_key: usize,
    presets: &[WindowSizePreset],
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> AnyElement {
    let win_id = win.id;
    let disp_uuid = win.display_uuid.clone();
    let space_sel = match win.placement {
        SpacePlacement::Desktop { number } => Some(SpaceSelection::Desktop(number)),
        SpacePlacement::FullScreen { position } => Some(SpaceSelection::FullScreen(position)),
        _ => None,
    };
    let selected =
        view.selected_window_id == Some(win_id) || view.apps_selected_ids.contains(&win_id);
    let dot = map_verify_status(win, view.compare.as_ref(), &view.live_windows);
    let dot_color = match dot {
        AppsVerifyDot::Matched => rgba(0x22c5_5eff),
        AppsVerifyDot::RunningNotMatched => rgba(0xf59e_0bff),
        AppsVerifyDot::NotRunning => rgba(0x6b72_80ff),
        AppsVerifyDot::Unknown => rgba(0x3f43_52ff),
    };
    let size_lbl = window_size_label(win, presets);
    let rule_lbl = title_rule_chip(&win.title_match);

    let row_ctx = view.menu_context_for(
        Some(&win.display_uuid),
        Some(win_id),
        view.selected_profile_id,
        cx,
    );
    let row_entries = menu::build(MenuTarget::WindowTile { window_id: win_id }, &row_ctx);
    let row_weak = cx.entity().downgrade();

    let badge = |text: String| {
        div()
            .px_1()
            .rounded(px(3.0))
            .bg(pal.control)
            .text_size(px(9.0))
            .text_color(pal.text_muted)
            .child(text)
    };

    v_flex()
        .id(("ws-apps-win", row_key))
        .w_full()
        .px_1p5()
        .py_1()
        .gap_0p5()
        .rounded(px(5.0))
        .cursor_pointer()
        .bg(if selected {
            rgba(0x5c6b_f028)
        } else {
            rgba(0x0000_0000)
        })
        .hover(|el| el.bg(rgba(0x5c6b_f01c)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                if ev.modifiers.shift || ev.modifiers.platform {
                    if !v.apps_selected_ids.insert(win_id) {
                        v.apps_selected_ids.remove(&win_id);
                    }
                } else {
                    v.apps_selected_ids.clear();
                    v.selected_window_id = Some(win_id);
                    v.active_monitor_uuid = Some(disp_uuid.clone());
                    if let Some(s) = space_sel {
                        v.active_space_by_display.insert(disp_uuid.clone(), s);
                    }
                    if ev.click_count >= 2 {
                        v.zoom = (v.zoom.max(1.25)).clamp(0.5, 2.0);
                    }
                }
                cx.notify();
            }),
        )
        .child(
            h_flex()
                .w_full()
                .gap_1()
                .items_center()
                .child(div().w(px(7.0)).h(px(7.0)).rounded(px(999.0)).bg(dot_color))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(11.0))
                        .text_color(pal.text_primary)
                        .truncate()
                        .child(
                            win.title
                                .clone()
                                .filter(|t| !t.is_empty())
                                .unwrap_or_else(|| win.app.name.clone()),
                        ),
                )
                .child(
                    Button::new(("ws-apps-chk", row_key))
                        .xsmall()
                        .when(win.restore, Button::primary)
                        .when(!win.restore, Button::ghost)
                        .label(if win.restore { "✓" } else { "—" })
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.mutate_draft(
                                move |p| {
                                    if let Some(w) = p.windows.iter_mut().find(|w| w.id == win_id) {
                                        w.restore = !w.restore;
                                    }
                                },
                                cx,
                            );
                        })),
                ),
        )
        .child(
            h_flex()
                .gap_1()
                .flex_wrap()
                .child(badge(size_lbl))
                .child(badge(rule_lbl))
                .when(win.is_full_screen, |r| {
                    r.child(badge(tr!("workspaces.canvas.full_screen").to_string()))
                })
                .when(win.is_minimized, |r| {
                    r.child(badge(tr!("workspaces.apps.badge_minimized").to_string()))
                })
                .when(!win.restore, |r| {
                    r.child(badge(tr!("workspaces.apps.badge_not_restored").to_string()))
                })
                .when(win.stage.is_some_and(|s| !s.is_active), |r| {
                    r.child(badge(
                        tr!("workspaces.canvas.strip_stage_short").to_string(),
                    ))
                })
                .when(win.locked, |r| {
                    r.child(badge(tr!("workspaces.tools.locked_short").to_string()))
                }),
        )
        .context_menu(move |menu, window, cx| {
            populate_popup_menu(menu, &row_entries, &row_weak, window, cx)
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use openlogi_workspaces_core::model::{AppRef, DisplayIdentity, Rect, SpacePlacement};
    use openlogi_workspaces_core::profile::{TitleMatch, WindowOrigin, WindowSnapshot};
    use openlogi_workspaces_core::restore::LiveWindow;
    use openlogi_workspaces_core::wire::{
        WindowCompareEntry, WindowCompareStatus, WorkspaceCompareReport,
    };
    use uuid::Uuid;

    use super::{AppsVerifyDot, group_windows_by_app, group_windows_by_display, map_verify_status};

    fn win(id: u128, app: &str, display: &str, desktop: u32) -> WindowSnapshot {
        WindowSnapshot {
            id: Uuid::from_u128(id),
            app: AppRef::new(Some(&format!("com.example.{app}")), app),
            title: Some(format!("{app} Doc")),
            title_match: TitleMatch::Any,
            document_path: None,
            index_in_app: 0,
            display_uuid: display.to_owned(),
            frame: Rect::new(0.0, 25.0, 600.0, 500.0),
            relative_frame: Rect::new(0.0, 0.0, 0.5, 0.5),
            placement: SpacePlacement::Desktop { number: desktop },
            is_full_screen: false,
            is_minimized: false,
            z_index: 0,
            restore: true,
            origin: WindowOrigin::Captured,
            zone_name: None,
            stage: None,
            resize_limits: None,
            locked: false,
        }
    }

    #[test]
    fn apps_grouping_by_app_and_by_display() {
        let windows = vec![
            win(1, "Safari", "DISP-1", 1),
            win(2, "Safari", "DISP-2", 2),
            win(3, "Notes", "DISP-1", 1),
        ];
        let displays = vec![
            DisplayIdentity {
                uuid: "DISP-1".to_owned(),
                name: "Main".to_owned(),
                frame: Rect::new(0.0, 0.0, 1440.0, 900.0),
                visible_frame: Rect::new(0.0, 25.0, 1440.0, 875.0),
                vendor_id: 0,
                model_id: 0,
                serial: 0,
                is_main: true,
                is_built_in: true,
                scale: 2.0,
            },
            DisplayIdentity {
                uuid: "DISP-2".to_owned(),
                name: "Studio".to_owned(),
                frame: Rect::new(1440.0, 0.0, 2560.0, 1440.0),
                visible_frame: Rect::new(1440.0, 25.0, 2560.0, 1415.0),
                vendor_id: 0,
                model_id: 0,
                serial: 0,
                is_main: false,
                is_built_in: false,
                scale: 2.0,
            },
        ];

        let by_app = group_windows_by_app(&windows, "");
        assert_eq!(by_app.len(), 2);
        assert_eq!(by_app[0].app_name, "Notes");
        assert_eq!(by_app[1].windows.len(), 2);

        let by_disp = group_windows_by_display(&windows, &displays, "saf");
        assert_eq!(by_disp.len(), 2);
        assert_eq!(by_disp[0].display_name, "Main");
        assert_eq!(by_disp[0].desktops[0].1.len(), 1);
    }

    #[test]
    fn verify_status_mapping_matches_live_and_compare_report() {
        let w1 = win(1, "Safari", "MAIN", 1);
        let w2 = win(2, "Notes", "MAIN", 1);
        let w3 = win(3, "Terminal", "MAIN", 1);

        let report = WorkspaceCompareReport {
            profile_id: Uuid::nil(),
            all_matched: false,
            windows: vec![
                WindowCompareEntry {
                    snapshot_id: w1.id,
                    live_window_id: Some(10),
                    status: WindowCompareStatus::Matched,
                    live_frame: None,
                    detail: None,
                },
                WindowCompareEntry {
                    snapshot_id: w2.id,
                    live_window_id: Some(11),
                    status: WindowCompareStatus::Moved,
                    live_frame: None,
                    detail: None,
                },
                WindowCompareEntry {
                    snapshot_id: w3.id,
                    live_window_id: None,
                    status: WindowCompareStatus::Missing,
                    live_frame: None,
                    detail: None,
                },
            ],
        };
        assert_eq!(
            map_verify_status(&w1, Some(&report), &[]),
            AppsVerifyDot::Matched
        );
        assert_eq!(
            map_verify_status(&w2, Some(&report), &[]),
            AppsVerifyDot::RunningNotMatched
        );
        assert_eq!(
            map_verify_status(&w3, Some(&report), &[]),
            AppsVerifyDot::NotRunning
        );

        let live = vec![LiveWindow {
            window_id: 99,
            pid: 50,
            app: AppRef::new(Some("com.example.Safari"), "Safari"),
            title: None,
            document_path: None,
            index_in_app: 0,
            frame: w1.frame,
            space_ids: vec![1],
            display_uuid: Some("MAIN".to_owned()),
            is_minimized: false,
            is_full_screen: false,
            is_on_screen: true,
            is_app_hidden: false,
            is_strip_thumbnail: false,
            is_in_stage_strip: false,
            stage: None,
            server_bounds: None,
        }];
        assert_eq!(
            map_verify_status(&w1, None, &live),
            AppsVerifyDot::RunningNotMatched
        );
        assert_eq!(
            map_verify_status(&w2, None, &live),
            AppsVerifyDot::NotRunning
        );
    }
}
