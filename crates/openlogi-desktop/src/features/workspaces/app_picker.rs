//! Unified App Picker component rendered both as the canvas `+` popover and the
//! Edit-mode left App Library panel (All · Running · Installed · In this workspace).

use std::collections::BTreeSet;

use gpui::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, img,
    prelude::FluentBuilder as _, px, rgba,
};
use gpui_kit::component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    v_flex,
};
use openlogi_core::workspaces::default_window_size_presets;
use openlogi_workspaces_core::model::{AppRef, DisplayIdentity};
use uuid::Uuid;

use super::desktop_strip::{DragBadge, DragPickerApp, desktop_count_for_display};
use super::{WorkspacesView, canvas};
use crate::state::AppState;
use crate::ui::theme::{Palette, Typography as _};

/// Source filter tabs inside the unified App Picker.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum AppPickerTab {
    #[default]
    All,
    Running,
    Installed,
    InWorkspace,
}

/// Normalized app row shown by [`render_app_picker`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PickerAppEntry {
    pub(super) name: String,
    pub(super) bundle_id: Option<String>,
    pub(super) path: Option<String>,
    pub(super) is_running: bool,
    pub(super) in_workspace: bool,
}

/// Dedup key of an app row: the owner's [`AppRef::identity_key`], so a picker
/// row and a live or saved window of the same app always agree.
fn identity_key(bundle_id: Option<&str>, name: &str) -> String {
    AppRef::new(bundle_id, name).identity_key()
}

fn matches_query(entry: &PickerAppEntry, query: &str) -> bool {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return true;
    }
    entry.name.to_ascii_lowercase().contains(&q)
        || entry
            .bundle_id
            .as_deref()
            .is_some_and(|b| b.to_ascii_lowercase().contains(&q))
}

/// Filter and deduplicate Running, Installed, and In-workspace apps across all tabs.
#[must_use]
pub(super) fn filter_picker_entries(
    tab: AppPickerTab,
    query: &str,
    running: &[PickerAppEntry],
    installed: &[PickerAppEntry],
    in_workspace: &[PickerAppEntry],
) -> Vec<PickerAppEntry> {
    let source: Vec<PickerAppEntry> = match tab {
        AppPickerTab::Running => running.to_vec(),
        AppPickerTab::Installed => installed.to_vec(),
        AppPickerTab::InWorkspace => in_workspace.to_vec(),
        AppPickerTab::All => {
            let mut merged = Vec::new();
            let mut seen = BTreeSet::new();
            for list in [running, in_workspace, installed] {
                for item in list {
                    let k = identity_key(item.bundle_id.as_deref(), &item.name);
                    if seen.insert(k) {
                        merged.push(item.clone());
                    }
                }
            }
            merged.sort_by(|a, b| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            });
            merged
        }
    };
    source
        .into_iter()
        .filter(|entry| matches_query(entry, query))
        .collect()
}

fn build_picker_sources(
    view: &WorkspacesView,
) -> (
    Vec<PickerAppEntry>,
    Vec<PickerAppEntry>,
    Vec<PickerAppEntry>,
) {
    let profile = view.active_profile();
    let mut in_ws_keys = BTreeSet::new();
    let mut in_workspace = Vec::new();
    if let Some(p) = profile {
        for w in &p.windows {
            let k = identity_key(w.app.bundle_id.as_deref(), &w.app.name);
            if in_ws_keys.insert(k) {
                in_workspace.push(PickerAppEntry {
                    name: w.app.name.clone(),
                    bundle_id: w.app.bundle_id.clone(),
                    path: w.app.path.clone(),
                    is_running: false,
                    in_workspace: true,
                });
            }
        }
    }

    let mut run_keys = BTreeSet::new();
    let mut running = Vec::new();
    for lw in &view.live_windows {
        let k = identity_key(lw.app.bundle_id.as_deref(), &lw.app.name);
        if run_keys.insert(k.clone()) {
            running.push(PickerAppEntry {
                name: lw.app.name.clone(),
                bundle_id: lw.app.bundle_id.clone(),
                path: lw.app.path.clone(),
                is_running: true,
                in_workspace: in_ws_keys.contains(&k),
            });
        }
    }

    let installed = view
        .installed_apps
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(|app| {
            let k = identity_key(app.bundle_id.as_deref(), &app.name);
            PickerAppEntry {
                name: app.name.clone(),
                bundle_id: app.bundle_id.clone(),
                path: Some(app.path.to_string_lossy().into_owned()),
                is_running: run_keys.contains(&k),
                in_workspace: in_ws_keys.contains(&k),
            }
        })
        .collect();

    (running, installed, in_workspace)
}

impl WorkspacesView {
    #[expect(
        clippy::too_many_arguments,
        reason = "places a planned app onto an explicit display/desktop/size and optionally keeps the picker open"
    )]
    pub(super) fn add_planned_app_target(
        &mut self,
        app_name: String,
        bundle_id: Option<String>,
        path: Option<String>,
        display_uuid: String,
        desktop_number: u32,
        size_preset_id: Option<Uuid>,
        keep_open: bool,
        cx: &mut Context<Self>,
    ) {
        if !keep_open {
            self.close_popovers();
        }
        let presets = AppState::try_global(cx).map_or_else(default_window_size_presets, |s| {
            s.read(cx).workspace_settings().size_presets.clone()
        });
        let gaps = self.effective_gaps(cx);
        let fallback_displays = self.live_displays.clone();
        if self.draft.is_none()
            && let Some(p) = self.loaded_profile.clone()
        {
            self.pending_name_sync = Some(p.name.clone());
            self.pending_notes_sync = Some(p.notes.clone().unwrap_or_default());
            self.draft = Some(openlogi_workspaces_core::studio_map::DraftSession::new(p));
        }
        let Some(draft) = self.draft.as_mut() else {
            return;
        };
        let new_id = super::desktop_strip::add_app_on_desktop_in_draft(
            draft,
            app_name,
            bundle_id.clone(),
            path,
            &display_uuid,
            desktop_number,
            size_preset_id,
            &presets,
            gaps,
            &fallback_displays,
        );
        self.selected_window_id = Some(new_id);
        self.active_monitor_uuid = Some(display_uuid.clone());
        self.active_space_by_display
            .insert(display_uuid, super::SpaceSelection::Desktop(desktop_number));
        if let Some(bid) = bundle_id {
            self.fetch_app_icons(vec![bid], cx);
        }
        cx.notify();
    }
}

/// Cap rendered installed rows cleanly without stalling scrolling; search narrows further.
const PICKER_ROW_LIMIT: usize = 80;

#[expect(
    clippy::too_many_lines,
    reason = "renders target header (Display/Desktop/Size), filter tabs, searchable icon rows, drag sources, and disk/folder pickers"
)]
pub(super) fn render_app_picker(
    view: &WorkspacesView,
    displays: &[DisplayIdentity],
    pal: &Palette,
    is_popover: bool,
    cx: &mut Context<WorkspacesView>,
) -> AnyElement {
    let target_disp = view
        .active_monitor_uuid_or_first()
        .or_else(|| displays.first().map(|d| d.uuid.clone()))
        .unwrap_or_else(|| "MAIN".to_owned());
    let target_disp_name = displays
        .iter()
        .find(|d| d.uuid.eq_ignore_ascii_case(&target_disp))
        .map_or_else(|| target_disp.clone(), |d| d.name.clone());
    let desktop_count = view
        .active_profile()
        .map_or(1, |p| desktop_count_for_display(p, &target_disp));
    let target_desktop = view
        .active_space_by_display
        .get(&target_disp)
        .copied()
        .and_then(|s| match s {
            super::SpaceSelection::Desktop(n) => Some(n),
            super::SpaceSelection::FullScreen(_) => None,
        })
        .unwrap_or(1)
        .clamp(1, desktop_count);

    let presets = AppState::try_global(cx).map_or_else(default_window_size_presets, |s| {
        s.read(cx).workspace_settings().size_presets.clone()
    });
    let active_preset_id = view.picker_size_preset_id;
    let active_preset_label = active_preset_id
        .and_then(|pid| presets.iter().find(|p| p.id == pid))
        .map_or_else(
            || tr!("workspaces.picker.size_default").to_string(),
            |p| p.title.clone(),
        );

    let (running, installed, in_workspace) = build_picker_sources(view);
    let query = view.add_app_search.read(cx).value().to_string();
    let entries =
        filter_picker_entries(view.picker_tab, &query, &running, &installed, &in_workspace);

    let tab_btn = |id: &'static str, label: gpui::SharedString, tab: AppPickerTab| {
        let active = view.picker_tab == tab;
        Button::new(id)
            .xsmall()
            .when(active, Button::primary)
            .when(!active, Button::ghost)
            .label(label)
            .on_click(cx.listener(move |v, _, _, cx| {
                v.picker_tab = tab;
                cx.notify();
            }))
    };

    let disp_list = displays.to_vec();
    let presets_cycle = presets.clone();

    let header = v_flex()
        .gap_1()
        .pb_1()
        .border_b_1()
        .border_color(pal.border)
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
                        .child(tr!("workspaces.picker.title")),
                )
                .when(is_popover, |row| {
                    row.child(
                        Button::new("ws-picker-close")
                            .ghost()
                            .xsmall()
                            .label("×")
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.show_add_app_menu = false;
                                cx.notify();
                            })),
                    )
                }),
        )
        .child(
            h_flex()
                .gap_1()
                .flex_wrap()
                .child(
                    Button::new("ws-pk-disp")
                        .outline()
                        .xsmall()
                        .label(target_disp_name)
                        .on_click(cx.listener(move |v, _, _, cx| {
                            if disp_list.len() > 1 {
                                let cur = v.active_monitor_uuid_or_first();
                                let idx = cur
                                    .as_deref()
                                    .and_then(|u| {
                                        disp_list
                                            .iter()
                                            .position(|d| d.uuid.eq_ignore_ascii_case(u))
                                    })
                                    .unwrap_or(0);
                                let next = &disp_list[(idx + 1) % disp_list.len()];
                                v.active_monitor_uuid = Some(next.uuid.clone());
                                cx.notify();
                            }
                        })),
                )
                .child({
                    let td = target_disp.clone();
                    Button::new("ws-pk-desk")
                        .outline()
                        .xsmall()
                        .label(format!("D{target_desktop}"))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            let next = if target_desktop >= desktop_count {
                                1
                            } else {
                                target_desktop + 1
                            };
                            v.active_space_by_display
                                .insert(td.clone(), super::SpaceSelection::Desktop(next));
                            cx.notify();
                        }))
                })
                .child(
                    Button::new("ws-pk-size")
                        .outline()
                        .xsmall()
                        .label(active_preset_label)
                        .on_click(cx.listener(move |v, _, _, cx| {
                            let menu_presets: Vec<Uuid> = presets_cycle
                                .iter()
                                .filter(|p| p.show_in_menus)
                                .map(|p| p.id)
                                .collect();
                            v.picker_size_preset_id = match v.picker_size_preset_id {
                                None => menu_presets.first().copied(),
                                Some(cur) => menu_presets
                                    .iter()
                                    .position(|&id| id == cur)
                                    .and_then(|i| menu_presets.get(i + 1).copied()),
                            };
                            cx.notify();
                        })),
                ),
        )
        .child(Input::new(&view.add_app_search).xsmall())
        .child(
            h_flex()
                .gap_0p5()
                .flex_wrap()
                .child(tab_btn(
                    "ws-pk-tab-all",
                    tr!("workspaces.picker.tab_all"),
                    AppPickerTab::All,
                ))
                .child(tab_btn(
                    "ws-pk-tab-run",
                    tr!("workspaces.picker.tab_running"),
                    AppPickerTab::Running,
                ))
                .child(tab_btn(
                    "ws-pk-tab-inst",
                    tr!("workspaces.picker.tab_installed"),
                    AppPickerTab::Installed,
                ))
                .child(tab_btn(
                    "ws-pk-tab-ws",
                    tr!("workspaces.picker.tab_in_workspace"),
                    AppPickerTab::InWorkspace,
                )),
        );

    let mut list = v_flex()
        .id("ws-picker-scroll")
        .flex_1()
        .min_h_0()
        .max_h(if is_popover { px(260.0) } else { px(560.0) })
        .overflow_y_scroll()
        .gap_0p5();

    if view.picker_tab == AppPickerTab::Installed && view.installed_apps.is_none() {
        list = list.child(
            div()
                .px_2()
                .py_2()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("workspaces.canvas.scanning_apps")),
        );
    } else if entries.is_empty() {
        list = list.child(
            div()
                .px_2()
                .py_2()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("workspaces.picker.no_matches")),
        );
    } else {
        for (idx, entry) in entries.iter().take(PICKER_ROW_LIMIT).enumerate() {
            let icon = view
                .icon_for_app(entry.bundle_id.as_deref(), &entry.name)
                .cloned();
            let app_name = entry.name.clone();
            let app_bid = entry.bundle_id.clone();
            let app_path = entry.path.clone();
            let disp_click = target_disp.clone();
            let size_click = active_preset_id;
            let drag_payload = DragPickerApp {
                name: entry.name.clone(),
                bundle_id: entry.bundle_id.clone(),
                path: entry.path.clone(),
                size_preset_id: active_preset_id,
            };
            let initial = canvas::app_initial(&entry.name);
            let (_, tint) =
                canvas::app_tint_colors(entry.bundle_id.as_deref(), &entry.name, None, false);

            list = list.child(
                h_flex()
                    .id(("ws-pk-item", idx))
                    .w_full()
                    .px_2()
                    .py_1()
                    .gap_1p5()
                    .items_center()
                    .justify_between()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .hover(|el| el.bg(rgba(0x5c6b_f036)))
                    .on_drag(drag_payload, |drag, _, _, cx| {
                        let label = drag.name.clone();
                        cx.new(|_| DragBadge(label))
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |v, ev: &gpui::MouseDownEvent, _, cx| {
                            let shift_held = ev.modifiers.shift;
                            v.add_planned_app_target(
                                app_name.clone(),
                                app_bid.clone(),
                                app_path.clone(),
                                disp_click.clone(),
                                target_desktop,
                                size_click,
                                shift_held,
                                cx,
                            );
                        }),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .min_w_0()
                            .flex_1()
                            .child(icon.map_or_else(
                                || {
                                    div()
                                        .w(px(16.0))
                                        .h(px(16.0))
                                        .rounded(px(4.0))
                                        .bg(tint.opacity(0.35))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(9.5))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(gpui::white())
                                        .child(initial)
                                        .into_any_element()
                                },
                                |p| {
                                    img(p)
                                        .w(px(16.0))
                                        .h(px(16.0))
                                        .rounded(px(4.0))
                                        .flex_shrink_0()
                                        .into_any_element()
                                },
                            ))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(pal.text_primary)
                                    .truncate()
                                    .child(entry.name.clone()),
                            ),
                    )
                    .when(entry.is_running || entry.in_workspace, |row| {
                        row.child(
                            div()
                                .px_1()
                                .rounded(px(3.0))
                                .bg(pal.control)
                                .text_size(px(9.5))
                                .text_color(pal.text_muted)
                                .child(if entry.is_running {
                                    tr!("workspaces.picker.badge_running")
                                } else {
                                    tr!("workspaces.picker.badge_added")
                                }),
                        )
                    }),
            );
        }
        if entries.len() > PICKER_ROW_LIMIT {
            list = list.child(
                div()
                    .px_2()
                    .py_1()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child(tr!(
                        "workspaces.canvas.more_items",
                        count => (entries.len() - PICKER_ROW_LIMIT).to_string()
                    )),
            );
        }
    }

    let footer = v_flex()
        .pt_1()
        .gap_1()
        .border_t_1()
        .border_color(pal.border)
        .child(
            div()
                .text_size(px(10.0))
                .text_color(pal.text_muted)
                .child(tr!("workspaces.picker.shift_hint")),
        )
        .child(
            h_flex()
                .gap_1()
                .child(
                    Button::new("ws-pk-folder")
                        .outline()
                        .xsmall()
                        .flex_1()
                        .label(tr!("workspaces.menu.add_folder_or_file"))
                        .on_click(
                            cx.listener(|_, _, _, cx| WorkspacesView::pick_folder_or_file(cx)),
                        ),
                )
                .child(
                    Button::new("ws-pk-disk")
                        .outline()
                        .xsmall()
                        .flex_1()
                        .label(tr!("workspaces.canvas.add_from_disk"))
                        .on_click(
                            cx.listener(|_, _, _, cx| WorkspacesView::pick_app_from_disk(cx)),
                        ),
                ),
        );

    let mut card = v_flex()
        .id(if is_popover {
            "ws-add-app-pop"
        } else {
            "ws-app-library-panel"
        })
        .gap_1p5()
        .child(header)
        .child(list)
        .child(footer);

    if is_popover {
        card = card
            .w(px(290.0))
            .p_2()
            .rounded(px(10.0))
            .bg(rgba(0x1c1d_25fa))
            .border_1()
            .border_color(rgba(0x3638_46ff))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
    } else {
        card = card
            .w(px(230.0))
            .h_full()
            .p_2p5()
            .border_r_1()
            .border_color(pal.border)
            .bg(rgba(0x1314_1aff));
    }
    card.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{AppPickerTab, PickerAppEntry, filter_picker_entries};

    fn entry(
        name: &str,
        bundle_id: Option<&str>,
        is_running: bool,
        in_workspace: bool,
    ) -> PickerAppEntry {
        PickerAppEntry {
            name: name.to_owned(),
            bundle_id: bundle_id.map(str::to_owned),
            path: None,
            is_running,
            in_workspace,
        }
    }

    #[test]
    fn picker_search_filters_across_running_and_installed() {
        let running = vec![
            entry("Safari", Some("com.apple.Safari"), true, false),
            entry("Terminal", Some("com.apple.Terminal"), true, false),
        ];
        let installed = vec![
            entry("Notes", Some("com.apple.Notes"), false, false),
            entry("Safari", Some("com.apple.Safari"), true, false),
            entry(
                "Visual Studio Code",
                Some("com.microsoft.VSCode"),
                false,
                false,
            ),
        ];

        // Running tab MUST honor query (fixes old canvas.rs:1059 bug).
        let run_match =
            filter_picker_entries(AppPickerTab::Running, "saf", &running, &installed, &[]);
        assert_eq!(run_match.len(), 1);
        assert_eq!(run_match[0].name, "Safari");

        // Bundle ID search also matches across Installed.
        let code_match = filter_picker_entries(
            AppPickerTab::Installed,
            "microsoft",
            &running,
            &installed,
            &[],
        );
        assert_eq!(code_match.len(), 1);
        assert_eq!(code_match[0].name, "Visual Studio Code");

        // All deduplicates Safari across Running + Installed.
        let all_match = filter_picker_entries(AppPickerTab::All, "", &running, &installed, &[]);
        assert_eq!(all_match.len(), 4);
    }
}
