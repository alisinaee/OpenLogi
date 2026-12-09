//! Studio context-menu adapter over [`openlogi_workspaces_core::menu`], single
//! command dispatcher (`dispatch_menu_command`), and Gallery preview widget [`StudioContextMenu`].

use std::collections::BTreeMap;

use gpui::{
    App, AppContext as _, ClipboardItem, Context, Focusable as _, IntoElement, ParentElement as _,
    RenderOnce, Styled as _, WeakEntity, Window, div, prelude::FluentBuilder as _, px, rgba,
};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::dialog::DialogButtonProps;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex};
use openlogi_core::workspaces::{
    CanvasTools, DesktopTarget, DisplayRole, SizeTarget, WindowGaps, WindowPlacement,
    WindowSizePreset, default_window_size_presets,
};
use openlogi_workspaces_core::arrange::{ArrangeWindow, layout_frames};
use openlogi_workspaces_core::canvas_tools::{CanvasTile, EditKind, TileEdit, apply_edit};
use openlogi_workspaces_core::menu::{
    self, MenuCommand, MenuContext, MenuDisplayInfo, MenuEntry, MenuProfileInfo, MenuShortcutInfo,
    MenuTarget, MenuWindowInfo, TitleMatchKind,
};
use openlogi_workspaces_core::model::SpacePlacement;
use openlogi_workspaces_core::placement;
use openlogi_workspaces_core::profile::{
    SavedSpaceKind, SavedStage, TitleMatch, WindowOrigin, WorkspaceProfile,
};
use openlogi_workspaces_core::restore::RestoreScope;
use openlogi_workspaces_core::shortcut::LaunchShortcutSummary;
use openlogi_workspaces_core::stage_manager::StageGeometry;
use openlogi_workspaces_core::studio_map::DraftSession;
use openlogi_workspaces_core::wire::WindowTarget;
use uuid::Uuid;

use super::{
    InspectorTab, SpaceSelection, StatusBanner, StudioMode, WorkspacesView,
    apply_frame_with_relative, canvas,
};
use crate::state::{AgentLink, AppState};
use crate::ui::theme::Typography as _;

#[expect(
    clippy::cast_possible_truncation,
    reason = "relative frame components in 0.0..=1.0 scaled by 1000.0 fit inside u16 milli bounds"
)]
fn to_milli(frac: f64) -> u16 {
    u16::try_from((frac * 1000.0).round() as i64)
        .unwrap_or(0)
        .min(1000)
}

/// Resolve a [`MenuEntry`] translation key and optional dynamic value into localized display text.
#[must_use]
pub(super) fn resolve_entry_label(entry: &MenuEntry) -> String {
    if entry.label_key.is_empty() {
        entry.dynamic_label.clone().unwrap_or_default()
    } else if let Some(dyn_val) = &entry.dynamic_label {
        let translated = rust_i18n::t!(entry.label_key);
        if translated.contains("%{number}") {
            translated.replace("%{number}", dyn_val)
        } else if translated.contains("%{name}") {
            translated.replace("%{name}", dyn_val)
        } else {
            format!("{translated} {dyn_val}")
        }
    } else {
        rust_i18n::t!(entry.label_key).into_owned()
    }
}

fn format_menu_item_label(entry: &MenuEntry) -> String {
    let mut text = resolve_entry_label(entry);
    if let Some(combo) = &entry.shortcut {
        text = format!("{text}   {}", combo.compact_macos_label());
    } else if let Some(hint) = &entry.key_hint {
        text = format!("{text}   {hint}");
    }
    text
}

/// Populate a `gpui-component` [`PopupMenu`] from shared core [`MenuEntry`] trees.
pub(super) fn populate_popup_menu(
    mut menu: PopupMenu,
    entries: &[MenuEntry],
    weak: &WeakEntity<WorkspacesView>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    for entry in entries {
        match &entry.command {
            MenuCommand::Separator => {
                menu = menu.separator();
            }
            MenuCommand::Submenu => {
                if entry.children.is_empty() {
                    continue;
                }
                let label = resolve_entry_label(entry);
                let children = entry.children.clone();
                let weak_sub = weak.clone();
                menu = menu.submenu(label, window, cx, move |sub, win, cx| {
                    populate_popup_menu(sub, &children, &weak_sub, win, cx)
                });
            }
            cmd => {
                let cmd_owned = cmd.clone();
                let weak_click = weak.clone();
                let label = format_menu_item_label(entry);
                let mut item = PopupMenuItem::new(label).disabled(!entry.enabled);
                if let Some(checked) = entry.checked {
                    item = item.checked(checked);
                }
                menu = menu.item(item.on_click(move |_, win, cx| {
                    let cmd = cmd_owned.clone();
                    let weak = weak_click.clone();
                    win.defer(cx, move |win, cx| {
                        let _ = weak.update(cx, |view, cx| {
                            view.dispatch_menu_command(cmd, win, cx);
                        });
                    });
                }));
            }
        }
    }
    menu
}

/// Pure helper: apply a named [`WindowSizePreset`] to `window_id` inside `draft`.
pub(super) fn apply_window_size_in_draft(
    draft: &mut DraftSession,
    window_id: Uuid,
    preset_id: Uuid,
    presets: &[WindowSizePreset],
    gaps: WindowGaps,
    stage: &[StageGeometry],
) -> bool {
    let mut applied = false;
    draft.apply(|profile| {
        let Some(win_idx) = profile.windows.iter().position(|w| w.id == window_id) else {
            return;
        };
        let disp_uuid = profile.windows[win_idx].display_uuid.clone();
        let Some(disp) = profile
            .displays
            .iter()
            .find(|d| d.uuid.eq_ignore_ascii_case(&disp_uuid))
            .or_else(|| profile.displays.first())
            .cloned()
        else {
            return;
        };
        let stage_geom = stage
            .iter()
            .find(|s| s.display_uuid.eq_ignore_ascii_case(&disp.uuid));
        let usable = placement::usable_frame(&disp, stage_geom);
        let win = &mut profile.windows[win_idx];
        let next = placement::resolve_size(
            &SizeTarget::Preset(preset_id),
            presets,
            &[],
            usable,
            gaps,
            win.frame,
            win.resize_limits.as_ref(),
        );
        apply_frame_with_relative(win, next, disp.visible_frame);
        win.zone_name = None;
        applied = true;
    });
    applied
}

impl WorkspacesView {
    /// Build a [`MenuContext`] snapshot for `menu::build` from current Studio & AppState state.
    #[expect(
        clippy::too_many_lines,
        reason = "one GPUI render or dispatch unit whose builder chain reads top to bottom; splitting it would scatter shared captures"
    )]
    pub(super) fn menu_context_for(
        &self,
        display_uuid: Option<&str>,
        window_id: Option<Uuid>,
        profile_id: Option<Uuid>,
        cx: &App,
    ) -> MenuContext {
        let profile = self.active_profile();
        let displays_raw = profile.map_or_else(
            || self.live_displays.clone(),
            |p| canvas::effective_displays(p, &self.live_displays),
        );

        let (size_presets, monitor_tools, default_tools) = AppState::try_global(cx).map_or_else(
            || {
                (
                    default_window_size_presets(),
                    BTreeMap::new(),
                    CanvasTools::default(),
                )
            },
            |st| {
                let ws = st.read(cx).workspace_settings();
                let mut tools = ws.monitor_tools.clone();
                if let Some(p) = profile {
                    for dt in &p.editor.per_display {
                        tools.insert(dt.display_uuid.clone(), dt.tools);
                    }
                }
                (ws.size_presets.clone(), tools, ws.canvas_defaults)
            },
        );

        let displays: Vec<MenuDisplayInfo> = displays_raw
            .iter()
            .map(|d| {
                let desktop_count = profile.map_or(1, |p| {
                    let from_spaces = p
                        .spaces
                        .iter()
                        .filter(|s| {
                            s.display_uuid.eq_ignore_ascii_case(&d.uuid)
                                && s.kind == SavedSpaceKind::Desktop
                        })
                        .filter_map(|s| s.desktop_number)
                        .max()
                        .unwrap_or(1);
                    let from_wins = p
                        .windows
                        .iter()
                        .filter(|w| w.display_uuid.eq_ignore_ascii_case(&d.uuid))
                        .filter_map(|w| match w.placement {
                            SpacePlacement::Desktop { number } => Some(number),
                            _ => None,
                        })
                        .max()
                        .unwrap_or(1);
                    from_spaces.max(from_wins)
                });
                MenuDisplayInfo {
                    uuid: d.uuid.clone(),
                    name: d.name.clone(),
                    desktop_count,
                }
            })
            .collect();

        let target_disp = display_uuid
            .map(str::to_owned)
            .or_else(|| self.active_monitor_uuid_or_first())
            .unwrap_or_else(|| "MAIN".to_owned());

        let active_tools = self.effective_tools_for(&target_disp, cx);
        let stage_manager_on = profile.is_some_and(|p| p.stage_manager_on == Some(true))
            || self.live_stage.iter().any(|s| s.enabled);

        let window = window_id
            .and_then(|wid| profile.and_then(|p| p.windows.iter().find(|w| w.id == wid)))
            .map(|w| {
                let max_z = profile.map_or(0, |p| {
                    p.windows.iter().map(|x| x.z_index).max().unwrap_or(0)
                });
                MenuWindowInfo {
                    id: w.id,
                    display_uuid: w.display_uuid.clone(),
                    desktop_number: match w.placement {
                        SpacePlacement::Desktop { number } => Some(number),
                        _ => None,
                    },
                    all_desktops: matches!(w.placement, SpacePlacement::AllDesktops),
                    is_full_screen: w.is_full_screen
                        || matches!(w.placement, SpacePlacement::FullScreen { .. }),
                    is_minimized: w.is_minimized,
                    restore: w.restore,
                    locked: w.locked,
                    title_match: w.title_match.clone(),
                    has_document_path: w.document_path.is_some(),
                    is_active_stage: w.stage.map(|s| s.is_active),
                    zone_name: w.zone_name.clone(),
                    matched_preset_id: None,
                    is_front: w.z_index == 0,
                    is_back: w.z_index >= max_z,
                }
            });

        let prof_info = profile_id.and_then(|pid| {
            self.profiles
                .iter()
                .find(|s| s.id == pid)
                .map(|s| MenuProfileInfo {
                    id: s.id,
                    name: s.name.clone(),
                    icon: s.icon,
                    hotkey: s.hotkey.clone(),
                    show_in_switcher: self
                        .loaded_profile
                        .as_ref()
                        .filter(|lp| lp.id == pid)
                        .is_none_or(|lp| lp.options.show_in_switcher),
                })
        });

        let workspaces: Vec<MenuProfileInfo> = self
            .profiles
            .iter()
            .map(|s| MenuProfileInfo {
                id: s.id,
                name: s.name.clone(),
                icon: s.icon,
                hotkey: s.hotkey.clone(),
                show_in_switcher: true,
            })
            .collect();

        MenuContext {
            displays,
            size_presets,
            zone_count: self.active_layout.zones.len(),
            stage_manager_on,
            monitor_tools,
            default_tools,
            window,
            profile: prof_info,
            workspaces,
            shortcut: None,
            pinned_setups: Vec::new(),
            pin_mode: false,
            can_paste_window: self.copied_window.is_some(),
            show_grid: active_tools.grid_enabled,
            show_legend: self.show_legend,
            can_live_undo: false,
            agent_connected: AppState::try_global(cx).is_some_and(|st| {
                !self.live_displays.is_empty()
                    || matches!(st.read(cx).agent_link(), AgentLink::Ready(_))
            }),
        }
    }

    pub(super) fn menu_context_for_shortcut(
        &self,
        sc: &LaunchShortcutSummary,
        cx: &App,
    ) -> MenuContext {
        let mut ctx = self.menu_context_for(None, None, None, cx);
        ctx.shortcut = Some(MenuShortcutInfo {
            id: sc.id,
            name: sc.name.clone(),
            hotkey: sc.hotkey.clone(),
            show_in_switcher: sc.show_in_switcher,
        });
        ctx
    }

    /// Single command dispatch entry point shared by all Studio context menus and ⌘K palette.
    pub(super) fn dispatch_menu_command(
        &mut self,
        cmd: MenuCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_popovers();
        match cmd {
            MenuCommand::SelectWindow(_)
            | MenuCommand::ZoomToWindow(_)
            | MenuCommand::ApplyWindowSize { .. }
            | MenuCommand::FitWindowToGrid(_)
            | MenuCommand::AssignWindowToZone { .. }
            | MenuCommand::MoveWindowToDisplay { .. }
            | MenuCommand::MoveWindowToDesktop { .. }
            | MenuCommand::MoveWindowToNewDesktop(_)
            | MenuCommand::ToggleWindowFullScreen(_)
            | MenuCommand::ToggleWindowMinimized(_)
            | MenuCommand::SetWindowStage { .. }
            | MenuCommand::ToggleWindowRestore(_)
            | MenuCommand::SetWindowTitleMatch { .. }
            | MenuCommand::BringWindowToFront(_)
            | MenuCommand::SendWindowToBack(_)
            | MenuCommand::DuplicateWindow(_)
            | MenuCommand::ToggleWindowLocked(_)
            | MenuCommand::ApplyTileToLiveWindow(_)
            | MenuCommand::RemoveWindow(_) => {
                self.dispatch_window_command(cmd, window, cx);
            }
            MenuCommand::FocusMonitor(_)
            | MenuCommand::ZoomToMonitor(_)
            | MenuCommand::AddAppOnMonitor(_)
            | MenuCommand::AddDesktopOnMonitor(_)
            | MenuCommand::SetMonitorGrid { .. }
            | MenuCommand::OpenCustomGrid(_)
            | MenuCommand::ToggleMonitorMagnet(_)
            | MenuCommand::ToggleMonitorLink(_)
            | MenuCommand::ToggleMonitorOverlap(_)
            | MenuCommand::ToggleMonitorSnapToZones(_)
            | MenuCommand::ApplyMonitorLayoutPreset { .. }
            | MenuCommand::AutoLayoutMonitor { .. }
            | MenuCommand::CaptureMonitorIntoWorkspace(_)
            | MenuCommand::RestoreOnlyMonitor(_)
            | MenuCommand::ClearMonitor(_)
            | MenuCommand::SelectDesktop { .. }
            | MenuCommand::RestoreOnlyDesktop { .. }
            | MenuCommand::AddAppOnDesktop { .. }
            | MenuCommand::MoveDesktop { .. }
            | MenuCommand::DeleteDesktop { .. } => {
                self.dispatch_monitor_desktop_command(cmd, cx);
            }
            MenuCommand::AddApp
            | MenuCommand::AddFolderOrFile
            | MenuCommand::PasteWindow
            | MenuCommand::SyncFromLive
            | MenuCommand::FitAll
            | MenuCommand::ActualSize
            | MenuCommand::ToggleShowGrid
            | MenuCommand::ToggleShowLegend
            | MenuCommand::RunProfile(_)
            | MenuCommand::RunProfileOnDisplay { .. }
            | MenuCommand::PreviewProfile(_)
            | MenuCommand::EditProfile(_)
            | MenuCommand::UpdateProfileFromLive(_)
            | MenuCommand::DuplicateProfile(_)
            | MenuCommand::RenameProfile(_)
            | MenuCommand::SetProfileHotkey(_)
            | MenuCommand::AssignProfileToMouse(_)
            | MenuCommand::SetProfileIcon { .. }
            | MenuCommand::ToggleProfileShowInSwitcher(_)
            | MenuCommand::ExportProfile(_)
            | MenuCommand::DeleteProfile(_)
            | MenuCommand::ApplySizeToFrontmost(_) => {
                self.dispatch_canvas_workspace_command(cmd, window, cx);
            }
            _ => {}
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "dispatches all window-tile menu commands cleanly into DraftSession or IPC"
    )]
    fn dispatch_window_command(
        &mut self,
        cmd: MenuCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let presets = AppState::try_global(cx).map_or_else(default_window_size_presets, |s| {
            s.read(cx).workspace_settings().size_presets.clone()
        });
        let gaps = self.effective_gaps(cx);
        let stage = self.live_stage.clone();

        match cmd {
            MenuCommand::SelectWindow(id) => {
                self.select_and_focus_window(id, cx);
            }
            MenuCommand::ZoomToWindow(id) => {
                self.select_and_focus_window(id, cx);
                self.zoom = (self.zoom.max(1.15)).clamp(0.5, 2.0);
                cx.notify();
            }
            MenuCommand::ApplyWindowSize {
                window_id,
                preset_id,
            } => {
                self.selected_window_id = Some(window_id);
                self.ensure_draft_open();
                if let Some(draft) = self.draft.as_mut() {
                    apply_window_size_in_draft(draft, window_id, preset_id, &presets, gaps, &stage);
                    cx.notify();
                }
            }
            MenuCommand::FitWindowToGrid(window_id) => {
                let disp_uuid = self
                    .active_profile()
                    .and_then(|p| p.windows.iter().find(|w| w.id == window_id))
                    .map(|w| w.display_uuid.clone());
                let Some(disp_uuid) = disp_uuid else {
                    return;
                };
                let mut tools = self.effective_tools_for(&disp_uuid, cx);
                tools.grid_enabled = true;
                self.mutate_draft(
                    move |p| {
                        let Some(disp) = p
                            .displays
                            .iter()
                            .find(|d| d.uuid.eq_ignore_ascii_case(&disp_uuid))
                            .cloned()
                        else {
                            return;
                        };
                        let stage_g = stage
                            .iter()
                            .find(|s| s.display_uuid.eq_ignore_ascii_case(&disp.uuid));
                        let usable = placement::usable_frame(&disp, stage_g);
                        let tiles: Vec<CanvasTile> = p
                            .windows
                            .iter()
                            .filter(|w| w.display_uuid.eq_ignore_ascii_case(&disp.uuid))
                            .map(|w| CanvasTile {
                                id: w.id,
                                rect: w.frame,
                                limits: w.resize_limits,
                                locked: false,
                            })
                            .collect();
                        let Some(curr) = tiles.iter().find(|t| t.id == window_id).map(|t| t.rect)
                        else {
                            return;
                        };
                        let res = apply_edit(
                            &TileEdit {
                                id: window_id,
                                proposed: curr,
                                kind: EditKind::Move,
                            },
                            &tiles,
                            usable,
                            &tools,
                            false,
                        );
                        for (tid, next_rect) in res.changed {
                            if let Some(w) = p.windows.iter_mut().find(|w| w.id == tid) {
                                apply_frame_with_relative(w, next_rect, disp.visible_frame);
                            }
                        }
                    },
                    cx,
                );
            }
            MenuCommand::AssignWindowToZone {
                window_id,
                zone_index,
            } => {
                let Some(zone) = self
                    .active_layout
                    .zones
                    .get(usize::from(zone_index))
                    .cloned()
                else {
                    return;
                };
                self.mutate_draft(
                    move |p| {
                        let Some(win_idx) = p.windows.iter().position(|w| w.id == window_id) else {
                            return;
                        };
                        let du = p.windows[win_idx].display_uuid.clone();
                        let Some(disp) = p
                            .displays
                            .iter()
                            .find(|d| d.uuid.eq_ignore_ascii_case(&du))
                            .cloned()
                        else {
                            return;
                        };
                        let stage_g = stage
                            .iter()
                            .find(|s| s.display_uuid.eq_ignore_ascii_case(&disp.uuid));
                        let usable = placement::usable_frame(&disp, stage_g);
                        let rect = placement::project_normalized_with_gaps(zone.rect, usable, gaps);
                        let w = &mut p.windows[win_idx];
                        apply_frame_with_relative(w, rect, disp.visible_frame);
                        w.zone_name = Some(
                            zone.label
                                .unwrap_or_else(|| format!("Zone {}", zone.index + 1)),
                        );
                    },
                    cx,
                );
            }
            MenuCommand::MoveWindowToDisplay {
                window_id,
                display_uuid,
            } => {
                self.selected_window_id = Some(window_id);
                self.move_selected_to_display(display_uuid, cx);
            }
            MenuCommand::MoveWindowToDesktop { window_id, desktop } => {
                self.mutate_draft(
                    move |p| {
                        if let Some(w) = p.windows.iter_mut().find(|w| w.id == window_id) {
                            w.is_full_screen = false;
                            w.placement = match desktop {
                                DesktopTarget::Number(number) => SpacePlacement::Desktop { number },
                                DesktopTarget::AllDesktops => SpacePlacement::AllDesktops,
                                DesktopTarget::Current => w.placement,
                            };
                        }
                    },
                    cx,
                );
            }
            MenuCommand::MoveWindowToNewDesktop(window_id) => {
                let mut next_desk: Option<(String, u32)> = None;
                let mut hit_max = false;
                self.mutate_draft(
                    |p| {
                        let Some(du) = p
                            .windows
                            .iter()
                            .find(|w| w.id == window_id)
                            .map(|w| w.display_uuid.clone())
                        else {
                            return;
                        };
                        match super::desktop_strip::draft_append_desktop(p, &du) {
                            Ok(next_n) => {
                                let _ = super::desktop_strip::assign_window_to_desktop(
                                    p, window_id, &du, next_n,
                                );
                                next_desk = Some((du, next_n));
                            }
                            Err(
                                super::desktop_strip::DesktopMutationError::MaxDesktopsReached(_),
                            ) => {
                                hit_max = true;
                            }
                            Err(_) => {}
                        }
                    },
                    cx,
                );
                if hit_max {
                    self.status_banner = Some(StatusBanner::MaxDesktopsReached(
                        super::desktop_strip::MAX_DESKTOPS_PER_DISPLAY,
                    ));
                    cx.notify();
                } else if let Some((du, n)) = next_desk {
                    self.active_space_by_display
                        .insert(du, SpaceSelection::Desktop(n));
                }
            }
            MenuCommand::ToggleWindowFullScreen(window_id) => {
                self.selected_window_id = Some(window_id);
                self.toggle_selected_fullscreen(cx);
            }
            MenuCommand::ToggleWindowMinimized(window_id) => {
                self.mutate_draft(
                    move |p| {
                        if let Some(w) = p.windows.iter_mut().find(|w| w.id == window_id) {
                            w.is_minimized = !w.is_minimized;
                        }
                    },
                    cx,
                );
            }
            MenuCommand::SetWindowStage { window_id, active } => {
                self.mutate_draft(
                    move |p| {
                        if let Some(w) = p.windows.iter_mut().find(|w| w.id == window_id) {
                            w.stage = Some(SavedStage {
                                group: u32::from(!active),
                                is_active: active,
                                is_heuristic: false,
                            });
                        }
                    },
                    cx,
                );
            }
            MenuCommand::ToggleWindowRestore(window_id) => {
                self.selected_window_id = Some(window_id);
                self.toggle_selected_restore(cx);
            }
            MenuCommand::SetWindowTitleMatch { window_id, rule } => {
                self.mutate_draft(
                    move |p| {
                        if let Some(w) = p.windows.iter_mut().find(|w| w.id == window_id) {
                            let sample = w.title.clone().unwrap_or_default();
                            w.title_match = match rule {
                                TitleMatchKind::Any => TitleMatch::Any,
                                TitleMatchKind::Contains => TitleMatch::Contains(sample),
                                TitleMatchKind::Exact => TitleMatch::Exact(sample),
                                TitleMatchKind::Regex => {
                                    TitleMatch::Regex(escape_regex_chars(&sample))
                                }
                                TitleMatchKind::DocumentPath => {
                                    let doc = w
                                        .document_path
                                        .as_deref()
                                        .and_then(|p| std::path::Path::new(p).file_name())
                                        .and_then(|n| n.to_str())
                                        .unwrap_or(&sample)
                                        .to_owned();
                                    TitleMatch::Contains(doc)
                                }
                            };
                        }
                    },
                    cx,
                );
            }
            MenuCommand::BringWindowToFront(window_id) => {
                self.mutate_draft(
                    move |p| {
                        for w in &mut p.windows {
                            if w.id == window_id {
                                w.z_index = 0;
                            } else {
                                w.z_index = w.z_index.saturating_add(1);
                            }
                        }
                    },
                    cx,
                );
            }
            MenuCommand::SendWindowToBack(window_id) => {
                self.mutate_draft(
                    move |p| {
                        let max_z = p.windows.iter().map(|w| w.z_index).max().unwrap_or(0);
                        if let Some(w) = p.windows.iter_mut().find(|w| w.id == window_id) {
                            w.z_index = max_z.saturating_add(1);
                        }
                    },
                    cx,
                );
            }
            MenuCommand::DuplicateWindow(window_id) => {
                let copy = self
                    .active_profile()
                    .and_then(|p| p.windows.iter().find(|w| w.id == window_id))
                    .cloned();
                let Some(mut cloned) = copy else {
                    return;
                };
                let new_id = Uuid::new_v4();
                cloned.id = new_id;
                cloned.frame.x += 24.0;
                cloned.frame.y += 24.0;
                cloned.origin = WindowOrigin::Planned;
                self.copied_window = Some(cloned.clone());
                self.mutate_draft(move |p| p.windows.push(cloned), cx);
                self.selected_window_id = Some(new_id);
            }
            MenuCommand::ToggleWindowLocked(window_id) => {
                self.selected_window_id = Some(window_id);
                self.toggle_selected_locked(cx);
            }
            MenuCommand::ApplyTileToLiveWindow(window_id) => {
                let placement_req = self
                    .active_profile()
                    .and_then(|p| p.windows.iter().find(|w| w.id == window_id))
                    .map(|w| {
                        let disp = DisplayRole::Specific {
                            uuid: w.display_uuid.clone(),
                            name: w.display_uuid.clone(),
                        };
                        let desk = match w.placement {
                            SpacePlacement::Desktop { number } => DesktopTarget::Number(number),
                            SpacePlacement::AllDesktops => DesktopTarget::AllDesktops,
                            _ => DesktopTarget::Current,
                        };
                        let x_milli = to_milli(w.relative_frame.x);
                        let y_milli = to_milli(w.relative_frame.y);
                        let w_milli = to_milli(w.relative_frame.width).clamp(50, 1000);
                        let h_milli = to_milli(w.relative_frame.height).clamp(50, 1000);
                        WindowPlacement {
                            display: disp,
                            desktop: desk,
                            size: SizeTarget::RelativeRect {
                                x_milli,
                                y_milli,
                                w_milli,
                                h_milli,
                            },
                        }
                    });
                if let Some(placement) = placement_req {
                    self.send_window_apply(WindowTarget::Frontmost, placement, cx);
                }
            }
            MenuCommand::RemoveWindow(window_id) => {
                let is_captured = self
                    .active_profile()
                    .and_then(|p| p.windows.iter().find(|w| w.id == window_id))
                    .is_some_and(|w| w.origin == WindowOrigin::Captured);
                if is_captured {
                    let entity = cx.entity();
                    window.open_alert_dialog(cx, move |alert, _, _| {
                        let ent_rm = entity.clone();
                        let ent_skip = entity.clone();
                        alert
                            .title(tr!("workspaces.menu.remove_captured_title"))
                            .description(tr!("workspaces.menu.remove_captured_body"))
                            .button_props(
                                DialogButtonProps::default()
                                    .ok_text(tr!("workspaces.menu.remove_from_workspace"))
                                    .ok_variant(ButtonVariant::Danger)
                                    .cancel_text(tr!("workspaces.menu.keep_skip_restore"))
                                    .show_cancel(true),
                            )
                            .on_ok(move |_, _, cx| {
                                ent_rm.update(cx, |v, cx| {
                                    v.selected_window_id = None;
                                    v.mutate_draft(
                                        move |p| p.windows.retain(|w| w.id != window_id),
                                        cx,
                                    );
                                });
                                true
                            })
                            .on_cancel(move |_, _, cx| {
                                ent_skip.update(cx, |v, cx| {
                                    v.mutate_draft(
                                        move |p| {
                                            if let Some(w) =
                                                p.windows.iter_mut().find(|w| w.id == window_id)
                                            {
                                                w.restore = false;
                                            }
                                        },
                                        cx,
                                    );
                                });
                                true
                            })
                    });
                } else {
                    if self.selected_window_id == Some(window_id) {
                        self.selected_window_id = None;
                    }
                    self.mutate_draft(move |p| p.windows.retain(|w| w.id != window_id), cx);
                }
            }
            _ => {}
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "dispatches all Monitor and Desktop chip menu commands through DraftSession and agent scope"
    )]
    fn dispatch_monitor_desktop_command(&mut self, cmd: MenuCommand, cx: &mut Context<Self>) {
        let gaps = self.effective_gaps(cx);
        let stage = self.live_stage.clone();
        match cmd {
            MenuCommand::FocusMonitor(du) => {
                self.active_monitor_uuid = Some(du);
                cx.notify();
            }
            MenuCommand::ZoomToMonitor(du) => {
                self.active_monitor_uuid = Some(du);
                self.zoom = (self.zoom.max(1.25)).clamp(0.5, 2.0);
                cx.notify();
            }
            MenuCommand::AddAppOnMonitor(du) => {
                self.active_monitor_uuid = Some(du);
                if self.mode != StudioMode::Edit {
                    self.enter_edit_mode(cx);
                }
                self.toggle_add_app_menu(cx);
            }
            MenuCommand::AddDesktopOnMonitor(du) => {
                self.append_desktop_on_display(du, cx);
            }
            MenuCommand::SetMonitorGrid { display_uuid, grid } => {
                self.mutate_display_tools(
                    &display_uuid,
                    move |t| {
                        if let Some((cols, rows)) = grid {
                            t.grid_enabled = true;
                            t.grid.columns = cols.clamp(1, 64);
                            t.grid.rows = rows.clamp(1, 64);
                        } else {
                            t.grid_enabled = false;
                        }
                    },
                    cx,
                );
            }
            MenuCommand::OpenCustomGrid(du) => {
                if self.mode != StudioMode::Edit {
                    self.enter_edit_mode(cx);
                }
                self.active_monitor_uuid = Some(du.clone());
                self.grid_popover_display = Some(du);
                cx.notify();
            }
            MenuCommand::ToggleMonitorMagnet(du) => {
                self.mutate_display_tools(&du, |t| t.magnet_enabled = !t.magnet_enabled, cx);
            }
            MenuCommand::ToggleMonitorLink(du) => {
                self.mutate_display_tools(&du, |t| t.link_enabled = !t.link_enabled, cx);
            }
            MenuCommand::ToggleMonitorOverlap(du) => {
                self.mutate_display_tools(&du, |t| t.overlap_lock = !t.overlap_lock, cx);
            }
            MenuCommand::ToggleMonitorSnapToZones(du) => {
                self.mutate_display_tools(&du, |t| t.snap_to_zones = !t.snap_to_zones, cx);
            }
            MenuCommand::ApplyMonitorLayoutPreset {
                display_uuid,
                preset,
            } => {
                self.active_monitor_uuid = Some(display_uuid);
                self.apply_layout_preset_to_active_monitor(preset, cx);
            }
            MenuCommand::AutoLayoutMonitor {
                display_uuid,
                preset,
            } => {
                let filters = self.active_space_by_display.clone();
                self.mutate_draft(
                    move |p| {
                        let Some(disp) = p
                            .displays
                            .iter()
                            .find(|d| d.uuid.eq_ignore_ascii_case(&display_uuid))
                            .cloned()
                        else {
                            return;
                        };
                        let filter = filters.get(&disp.uuid).copied();
                        let stage_g = stage
                            .iter()
                            .find(|s| s.display_uuid.eq_ignore_ascii_case(&disp.uuid));
                        let usable = placement::usable_frame(&disp, stage_g);
                        let eligible_ids: Vec<Uuid> = p
                            .windows
                            .iter()
                            .filter(|w| {
                                w.display_uuid.eq_ignore_ascii_case(&disp.uuid)
                                    && !w.locked
                                    && !matches!(w.placement, SpacePlacement::FullScreen { .. })
                                    && match filter {
                                        Some(SpaceSelection::Desktop(n)) => matches!(
                                            w.placement,
                                            SpacePlacement::Desktop { number } if number == n
                                        ),
                                        None => {
                                            matches!(w.placement, SpacePlacement::Desktop { .. })
                                        }
                                        Some(SpaceSelection::FullScreen(_)) => false,
                                    }
                            })
                            .map(|w| w.id)
                            .collect();
                        let inputs: Vec<ArrangeWindow> = eligible_ids
                            .iter()
                            .enumerate()
                            .filter_map(|(idx, sid)| {
                                let w = p.windows.iter().find(|w| w.id == *sid)?;
                                Some(ArrangeWindow {
                                    id: u32::try_from(idx).unwrap_or(0),
                                    pid: 0,
                                    frame: w.frame,
                                    min_size: w.resize_limits.and_then(|l| l.min_size),
                                    is_focused: idx == 0,
                                })
                            })
                            .collect();
                        for (k, next_rect) in layout_frames(preset, &inputs, usable, gaps) {
                            if let Some(&sid) =
                                eligible_ids.get(usize::try_from(k.window_id).unwrap_or(usize::MAX))
                                && let Some(win) = p.windows.iter_mut().find(|w| w.id == sid)
                            {
                                apply_frame_with_relative(win, next_rect, disp.visible_frame);
                            }
                        }
                    },
                    cx,
                );
                self.status_banner = Some(StatusBanner::AppliedAutoLayout);
                cx.notify();
            }
            MenuCommand::CaptureMonitorIntoWorkspace(du) => {
                let name = tr!(
                    "workspaces.profile.default_name",
                    number => (self.profiles.len() + 1).to_string()
                )
                .to_string();
                self.capture_with_selectors(
                    name,
                    vec![openlogi_workspaces_core::wire::CaptureSelector::Monitor(du)],
                    cx,
                );
            }
            MenuCommand::RestoreOnlyMonitor(du) => {
                if let Some(id) = self.selected_profile_id {
                    self.run_profile_scoped(
                        id,
                        RestoreScope {
                            monitors: vec![du],
                            desktops: Vec::new(),
                            apps: Vec::new(),
                        },
                        cx,
                    );
                }
            }
            MenuCommand::ClearMonitor(du) => {
                self.mutate_draft(
                    move |p| {
                        p.windows
                            .retain(|w| !w.display_uuid.eq_ignore_ascii_case(&du));
                    },
                    cx,
                );
            }
            MenuCommand::SelectDesktop {
                display_uuid,
                number,
            } => {
                self.active_monitor_uuid = Some(display_uuid.clone());
                self.active_space_by_display
                    .insert(display_uuid, SpaceSelection::Desktop(number));
                cx.notify();
            }
            MenuCommand::RestoreOnlyDesktop {
                display_uuid,
                number,
            } => {
                if let Some(id) = self.selected_profile_id {
                    self.run_profile_scoped(
                        id,
                        RestoreScope {
                            monitors: vec![display_uuid],
                            desktops: vec![number],
                            apps: Vec::new(),
                        },
                        cx,
                    );
                }
            }
            MenuCommand::AddAppOnDesktop {
                display_uuid,
                number,
            } => {
                self.active_monitor_uuid = Some(display_uuid.clone());
                self.active_space_by_display
                    .insert(display_uuid, SpaceSelection::Desktop(number));
                if self.mode != StudioMode::Edit {
                    self.enter_edit_mode(cx);
                }
                self.toggle_add_app_menu(cx);
            }
            MenuCommand::MoveDesktop {
                display_uuid,
                number,
                delta,
            } => {
                let target = if delta < 0 {
                    number.saturating_sub(1)
                } else {
                    number.saturating_add(1)
                };
                let du = display_uuid.clone();
                let mut moved = false;
                self.mutate_draft(
                    |p| {
                        moved = super::desktop_strip::draft_move_desktop(p, &du, number, delta);
                    },
                    cx,
                );
                if moved {
                    self.active_space_by_display
                        .insert(display_uuid, SpaceSelection::Desktop(target));
                }
            }
            MenuCommand::DeleteDesktop {
                display_uuid,
                number,
            } => {
                let du = display_uuid.clone();
                let mut fallback = None;
                self.mutate_draft(
                    |p| {
                        if let Ok(fb) = super::desktop_strip::draft_delete_desktop(p, &du, number) {
                            fallback = Some(fb);
                        }
                    },
                    cx,
                );
                if let Some(fb) = fallback {
                    self.active_space_by_display
                        .insert(display_uuid, SpaceSelection::Desktop(fb));
                }
            }
            _ => {}
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one GPUI render or dispatch unit whose builder chain reads top to bottom; splitting it would scatter shared captures"
    )]
    fn dispatch_canvas_workspace_command(
        &mut self,
        cmd: MenuCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match cmd {
            MenuCommand::AddApp => {
                if self.mode != StudioMode::Edit {
                    self.enter_edit_mode(cx);
                }
                self.toggle_add_app_menu(cx);
            }
            MenuCommand::AddFolderOrFile => {
                Self::pick_folder_or_file(cx);
            }
            MenuCommand::PasteWindow => {
                let Some(mut copied) = self.copied_window.clone() else {
                    return;
                };
                let new_id = Uuid::new_v4();
                copied.id = new_id;
                copied.frame.x += 24.0;
                copied.frame.y += 24.0;
                if let Some(du) = self.active_monitor_uuid_or_first() {
                    copied.display_uuid.clone_from(&du);
                    if let Some(SpaceSelection::Desktop(n)) =
                        self.active_space_by_display.get(&du).copied()
                    {
                        copied.placement = SpacePlacement::Desktop { number: n };
                    }
                }
                self.mutate_draft(move |p| p.windows.push(copied), cx);
                self.selected_window_id = Some(new_id);
            }
            MenuCommand::SyncFromLive => {
                if self.mode != StudioMode::Edit {
                    self.enter_edit_mode(cx);
                }
                self.sync_draft_from_live(cx);
            }
            MenuCommand::FitAll | MenuCommand::ActualSize => {
                self.zoom = 1.0;
                cx.notify();
            }
            MenuCommand::ToggleShowGrid => {
                self.toggle_active_monitor_grid(cx);
            }
            MenuCommand::ToggleShowLegend => {
                self.show_legend = !self.show_legend;
                cx.notify();
            }
            MenuCommand::RunProfile(id) => {
                self.run_profile_by_id(id, cx);
            }
            MenuCommand::RunProfileOnDisplay {
                profile_id,
                display_uuid,
            } => {
                self.run_profile_scoped(
                    profile_id,
                    RestoreScope {
                        monitors: vec![display_uuid],
                        desktops: Vec::new(),
                        apps: Vec::new(),
                    },
                    cx,
                );
            }
            MenuCommand::PreviewProfile(id) => {
                if self.selected_profile_id != Some(id) {
                    self.select_profile(id, cx);
                }
                self.preview_selected(cx);
            }
            MenuCommand::EditProfile(id) => {
                if self.selected_profile_id != Some(id) {
                    self.select_profile(id, cx);
                }
                self.enter_edit_mode(cx);
            }
            MenuCommand::UpdateProfileFromLive(id) => {
                if self.selected_profile_id != Some(id) {
                    self.select_profile(id, cx);
                }
                self.enter_edit_mode(cx);
                self.sync_draft_from_live(cx);
            }
            MenuCommand::DuplicateProfile(id) => {
                if self.selected_profile_id != Some(id) {
                    self.select_profile(id, cx);
                }
                self.duplicate_selected(cx);
            }
            MenuCommand::RenameProfile(id) => {
                if self.selected_profile_id != Some(id) {
                    self.select_profile(id, cx);
                }
                self.enter_edit_mode(cx);
                self.inspector_shown = true;
                self.inspector_tab = InspectorTab::Workspace;
                self.name_input.read(cx).focus_handle(cx).focus(window, cx);
                cx.notify();
            }
            MenuCommand::SetProfileHotkey(id) => {
                if self.selected_profile_id != Some(id) {
                    self.select_profile(id, cx);
                }
                self.inspector_shown = true;
                self.inspector_tab = InspectorTab::Workspace;
                self.start_hotkey_recording(window, cx);
            }
            // Both open the Devices page, where the binding is chosen.
            MenuCommand::AssignProfileToMouse(id) | MenuCommand::AssignShortcutToMouse(id) => {
                self.assign_profile_to_mouse(id, cx);
            }
            MenuCommand::SetProfileIcon { profile_id, icon } => {
                if self.selected_profile_id != Some(profile_id) {
                    self.select_profile(profile_id, cx);
                }
                self.mutate_draft(|p| p.icon = icon, cx);
            }
            MenuCommand::ToggleProfileShowInSwitcher(id) => {
                if self.selected_profile_id != Some(id) {
                    self.select_profile(id, cx);
                }
                self.mutate_draft(
                    |p| p.options.show_in_switcher = !p.options.show_in_switcher,
                    cx,
                );
            }
            MenuCommand::ExportProfile(id) => {
                let target = self.active_profile().filter(|p| p.id == id).cloned();
                if let Some(profile) = target
                    && let Ok(json) = serde_json::to_string_pretty(&profile)
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(json));
                    self.status_banner = Some(StatusBanner::ExportedClipboard);
                    cx.notify();
                }
            }
            MenuCommand::DeleteProfile(id) => {
                self.delete_profile(id, window, cx);
            }
            MenuCommand::RunShortcut(id) | MenuCommand::TestRunShortcut(id) => {
                self.run_shortcut_by_id(id, cx);
            }
            MenuCommand::EditShortcut(id) => {
                self.select_shortcut(id, cx);
            }
            MenuCommand::DuplicateShortcut(id) => {
                self.duplicate_shortcut_by_id(id, cx);
            }
            MenuCommand::RenameShortcut(id) => {
                self.select_shortcut(id, cx);
                self.shortcut_name_input
                    .read(cx)
                    .focus_handle(cx)
                    .focus(window, cx);
            }
            MenuCommand::SetShortcutHotkey(id) => {
                if self.selected_shortcut_id != Some(id) || self.mode != StudioMode::Shortcut {
                    self.select_shortcut(id, cx);
                }
                self.start_shortcut_hotkey_recording(window, cx);
            }
            MenuCommand::ToggleShortcutShowInSwitcher(id) => {
                self.toggle_shortcut_switcher(id, cx);
            }
            MenuCommand::ExportShortcut(id) => {
                self.export_shortcut_to_clipboard(id, cx);
            }
            MenuCommand::DeleteShortcut(id) => {
                self.delete_shortcut_by_id(id, cx);
            }
            MenuCommand::ApplySizeToFrontmost(preset_id) => {
                self.send_window_apply(
                    WindowTarget::Frontmost,
                    WindowPlacement {
                        display: DisplayRole::Current,
                        desktop: DesktopTarget::Current,
                        size: SizeTarget::Preset(preset_id),
                    },
                    cx,
                );
            }
            MenuCommand::LiveApplySize {
                pid,
                window_id,
                preset_id,
            } => {
                self.send_window_apply(
                    WindowTarget::Window { pid, window_id },
                    WindowPlacement {
                        display: DisplayRole::Current,
                        desktop: DesktopTarget::Current,
                        size: SizeTarget::Preset(preset_id),
                    },
                    cx,
                );
            }
            MenuCommand::LiveMoveToDisplay {
                pid,
                window_id,
                display_uuid,
            } => {
                self.send_window_apply(
                    WindowTarget::Window { pid, window_id },
                    WindowPlacement {
                        display: DisplayRole::Specific {
                            name: display_uuid.clone(),
                            uuid: display_uuid,
                        },
                        desktop: DesktopTarget::Current,
                        size: SizeTarget::KeepCurrent,
                    },
                    cx,
                );
            }
            MenuCommand::LiveMoveToDesktop {
                pid,
                window_id,
                desktop,
            } => {
                self.send_window_apply(
                    WindowTarget::Window { pid, window_id },
                    WindowPlacement {
                        display: DisplayRole::Current,
                        desktop,
                        size: SizeTarget::KeepCurrent,
                    },
                    cx,
                );
            }
            MenuCommand::LiveToggleFullScreen { pid, window_id } => {
                self.send_window_apply(
                    WindowTarget::Window { pid, window_id },
                    WindowPlacement {
                        display: DisplayRole::Current,
                        desktop: DesktopTarget::Current,
                        size: SizeTarget::Preset(openlogi_core::workspaces::PRESET_FULL_SCREEN_ID),
                    },
                    cx,
                );
            }
            MenuCommand::LiveMinimize { pid, window_id } => {
                let _ = (pid, window_id);
            }
            MenuCommand::LiveBringToActiveStage { pid, window_id } => {
                self.send_window_apply(
                    WindowTarget::Window { pid, window_id },
                    WindowPlacement {
                        display: DisplayRole::Current,
                        desktop: DesktopTarget::Current,
                        size: SizeTarget::KeepCurrent,
                    },
                    cx,
                );
            }
            MenuCommand::LiveArrangeDisplay {
                display_uuid,
                preset,
            } => {
                self.run_live_auto_layout(display_uuid, preset, cx);
            }
            MenuCommand::LiveAddToWorkspace {
                pid,
                window_id,
                profile_id,
            } => {
                if self.selected_profile_id != Some(profile_id) {
                    self.select_profile(profile_id, cx);
                }
                if let Some(lw) = self
                    .live_windows
                    .iter()
                    .find(|w| w.pid == pid && w.window_id == window_id)
                    .cloned()
                {
                    let name = lw.app.name;
                    let bid = lw.app.bundle_id;
                    self.enter_edit_mode(cx);
                    self.add_planned_window(name, bid, None, cx);
                }
            }
            _ => {}
        }
    }

    fn select_and_focus_window(&mut self, window_id: Uuid, cx: &mut Context<Self>) {
        self.selected_window_id = Some(window_id);
        if let Some((du, sel)) = self
            .active_profile()
            .and_then(|p| p.windows.iter().find(|w| w.id == window_id))
            .map(|w| {
                let sel = match w.placement {
                    SpacePlacement::Desktop { number } => Some(SpaceSelection::Desktop(number)),
                    SpacePlacement::FullScreen { position } => {
                        Some(SpaceSelection::FullScreen(position))
                    }
                    SpacePlacement::AllDesktops | SpacePlacement::Unknown => None,
                };
                (w.display_uuid.clone(), sel)
            })
        {
            self.active_monitor_uuid = Some(du.clone());
            if let Some(s) = sel {
                self.active_space_by_display.insert(du, s);
            }
        }
        cx.notify();
    }

    pub(super) fn assign_zone_by_number(&mut self, num: u16, cx: &mut Context<Self>) {
        let Some(win_id) = self.selected_window_id else {
            return;
        };
        let Some(idx) = num.checked_sub(1) else {
            return;
        };
        let Some(zone) = self.active_layout.zones.get(usize::from(idx)).cloned() else {
            return;
        };
        let gaps = self.effective_gaps(cx);
        let stage = self.live_stage.clone();
        self.mutate_draft(
            move |p| {
                let Some(win_idx) = p.windows.iter().position(|w| w.id == win_id) else {
                    return;
                };
                let du = p.windows[win_idx].display_uuid.clone();
                let Some(disp) = p
                    .displays
                    .iter()
                    .find(|d| d.uuid.eq_ignore_ascii_case(&du))
                    .cloned()
                else {
                    return;
                };
                let stage_g = stage
                    .iter()
                    .find(|s| s.display_uuid.eq_ignore_ascii_case(&disp.uuid));
                let usable = placement::usable_frame(&disp, stage_g);
                let rect = placement::project_normalized_with_gaps(zone.rect, usable, gaps);
                let w = &mut p.windows[win_idx];
                apply_frame_with_relative(w, rect, disp.visible_frame);
                w.zone_name = Some(
                    zone.label
                        .unwrap_or_else(|| format!("Zone {}", zone.index + 1)),
                );
            },
            cx,
        );
    }

    #[expect(
        clippy::similar_names,
        reason = "paired x/y (or one-per-control) bindings named for the axis or control they belong to"
    )]
    pub(super) fn nudge_selected_points(&mut self, dx_pt: f64, dy_pt: f64, cx: &mut Context<Self>) {
        let Some(win_id) = self.selected_window_id else {
            return;
        };
        self.mutate_draft(
            move |p| {
                let Some(win_idx) = p.windows.iter().position(|w| w.id == win_id) else {
                    return;
                };
                if p.windows[win_idx].locked {
                    return;
                }
                let du = p.windows[win_idx].display_uuid.clone();
                let Some(disp) = p
                    .displays
                    .iter()
                    .find(|d| d.uuid.eq_ignore_ascii_case(&du))
                    .cloned()
                else {
                    return;
                };
                let vis = disp.visible_frame;
                let w = &mut p.windows[win_idx];
                let mut next = w.frame;
                next.x = (next.x + dx_pt).clamp(vis.x, (vis.x + vis.width - next.width).max(vis.x));
                next.y =
                    (next.y + dy_pt).clamp(vis.y, (vis.y + vis.height - next.height).max(vis.y));
                apply_frame_with_relative(w, next, vis);
            },
            cx,
        );
    }

    #[expect(
        clippy::unused_self,
        reason = "a WorkspacesView action, dispatched like its siblings that use the view"
    )]
    pub(super) fn send_window_apply(
        &mut self,
        target: WindowTarget,
        placement_req: WindowPlacement,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |_, cx| {
            let _ = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().ok()?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .ok()?;
                        let _ = client
                            .workspace_window_apply(
                                tarpc::context::current(),
                                target,
                                placement_req,
                            )
                            .await;
                        Some(())
                    })
                })
                .await;
        })
        .detach();
    }

    pub(super) fn pick_folder_or_file(cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let picked = receiver
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .and_then(|paths| paths.into_iter().next());
            let Some(path) = picked else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("Finder")
                    .to_owned();
                let doc_str = path.to_string_lossy().into_owned();
                let is_app = path.extension().and_then(|e| e.to_str()) == Some("app");
                if is_app {
                    view.add_planned_window(name, None, Some(doc_str), cx);
                } else {
                    view.add_planned_window(
                        "Finder".to_owned(),
                        Some("com.apple.finder".to_owned()),
                        None,
                        cx,
                    );
                    if let Some(wid) = view.selected_window_id {
                        let title_copy = name;
                        view.mutate_draft(
                            move |p| {
                                if let Some(w) = p.windows.iter_mut().find(|w| w.id == wid) {
                                    w.title = Some(title_copy.clone());
                                    w.title_match = TitleMatch::Contains(title_copy);
                                    w.document_path = Some(doc_str);
                                }
                            },
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn attach_tile_menu(
        &self,
        el: gpui::Stateful<gpui::Div>,
        win_id: Uuid,
        disp_uuid: &str,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        use gpui_kit::component::menu::ContextMenuExt as _;
        let ctx_menu =
            self.menu_context_for(Some(disp_uuid), Some(win_id), self.selected_profile_id, cx);
        let entries = menu::build(MenuTarget::WindowTile { window_id: win_id }, &ctx_menu);
        let weak = cx.entity().downgrade();
        el.context_menu(move |menu, window, cx| {
            populate_popup_menu(menu, &entries, &weak, window, cx)
        })
    }
}

fn escape_regex_chars(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if matches!(
            ch,
            '\\' | '.' | '+' | '*' | '?' | '(' | ')' | '|' | '[' | ']' | '{' | '}' | '^' | '$'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn ensure_draft_impl<'a>(
    draft: &'a mut Option<DraftSession>,
    loaded: Option<&WorkspaceProfile>,
) -> Option<&'a mut DraftSession> {
    if draft.is_none()
        && let Some(p) = loaded
    {
        *draft = Some(DraftSession::new(p.clone()));
    }
    draft.as_mut()
}

impl WorkspacesView {
    fn ensure_draft_open(&mut self) {
        if self.draft.is_none()
            && let Some(p) = self.loaded_profile.clone()
        {
            self.pending_name_sync = Some(p.name.clone());
            self.pending_notes_sync = Some(p.notes.clone().unwrap_or_default());
        }
        let _ = ensure_draft_impl(&mut self.draft, self.loaded_profile.as_ref());
    }
}

/// Static gallery showcase widget rendering sample [`menu::build`] rows cleanly without `AppState`.
#[derive(IntoElement)]
pub(crate) struct StudioContextMenu {
    entries: Vec<MenuEntry>,
}

impl StudioContextMenu {
    /// Construct a gallery sample menu for a mock window tile.
    #[must_use]
    pub(crate) fn gallery_sample() -> Self {
        let win_id = Uuid::from_u128(1);
        let ctx = MenuContext {
            displays: vec![
                MenuDisplayInfo {
                    uuid: "MAIN".to_owned(),
                    name: "Built-in".to_owned(),
                    desktop_count: 2,
                },
                MenuDisplayInfo {
                    uuid: "EXT".to_owned(),
                    name: "Studio Display".to_owned(),
                    desktop_count: 2,
                },
            ],
            size_presets: default_window_size_presets(),
            zone_count: 3,
            stage_manager_on: false,
            window: Some(MenuWindowInfo {
                id: win_id,
                display_uuid: "MAIN".to_owned(),
                desktop_number: Some(1),
                all_desktops: false,
                is_full_screen: false,
                is_minimized: false,
                restore: true,
                locked: true,
                title_match: TitleMatch::Any,
                has_document_path: false,
                is_active_stage: Some(true),
                zone_name: None,
                matched_preset_id: None,
                is_front: true,
                is_back: false,
            }),
            agent_connected: true,
            ..MenuContext::default()
        };
        Self {
            entries: menu::build(MenuTarget::WindowTile { window_id: win_id }, &ctx),
        }
    }
}

impl RenderOnce for StudioContextMenu {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pal = crate::ui::theme::palette(cx);
        let mut col = v_flex()
            .w(px(230.0))
            .p_1p5()
            .gap_0p5()
            .rounded(px(8.0))
            .border_1()
            .border_color(pal.border)
            .bg(pal.panel);
        for entry in self.entries.into_iter().take(11) {
            if matches!(entry.command, MenuCommand::Separator) {
                col = col.child(div().w_full().h(px(1.0)).my_0p5().bg(pal.border));
                continue;
            }
            let is_sub = matches!(entry.command, MenuCommand::Submenu);
            let check = if entry.checked == Some(true) {
                "✓ "
            } else {
                ""
            };
            let suffix = if is_sub {
                "›".to_owned()
            } else {
                entry.key_hint.clone().unwrap_or_default()
            };
            col = col.child(
                h_flex()
                    .w_full()
                    .px_2()
                    .py_1()
                    .rounded(px(4.0))
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_caption()
                            .text_color(if entry.danger {
                                rgba(0xef44_44ff).into()
                            } else {
                                pal.text_primary
                            })
                            .child(format!("{check}{}", resolve_entry_label(&entry))),
                    )
                    .when(!suffix.is_empty(), |row| {
                        row.child(
                            div()
                                .text_size(px(10.0))
                                .text_color(pal.text_muted)
                                .child(suffix),
                        )
                    }),
            );
        }
        col
    }
}

#[cfg(test)]
mod tests {
    use openlogi_core::workspaces::{
        PRESET_RIGHT_HALF_ID, WindowGaps, default_window_size_presets,
    };
    use openlogi_workspaces_core::model::{AppRef, DisplayIdentity, Rect, SpacePlacement};
    use openlogi_workspaces_core::profile::{
        TitleMatch, WindowOrigin, WindowSnapshot, WorkspaceProfile,
    };
    use openlogi_workspaces_core::studio_map::DraftSession;
    use uuid::Uuid;

    use super::apply_window_size_in_draft;

    #[test]
    fn right_click_right_half_updates_draft_rect() {
        let mut profile = WorkspaceProfile::new(Uuid::from_u128(10), "Work", "MAIN", 0);
        let disp = DisplayIdentity {
            uuid: "MAIN".to_owned(),
            name: "Main".to_owned(),
            frame: Rect::new(0.0, 0.0, 1200.0, 800.0),
            visible_frame: Rect::new(0.0, 0.0, 1200.0, 800.0),
            vendor_id: 0,
            model_id: 0,
            serial: 0,
            is_main: true,
            is_built_in: true,
            scale: 2.0,
        };
        profile.displays.push(disp);
        let win_id = Uuid::from_u128(11);
        profile.windows.push(WindowSnapshot {
            id: win_id,
            app: AppRef::new(Some("com.apple.Safari"), "Safari"),
            title: None,
            title_match: TitleMatch::Any,
            document_path: None,
            index_in_app: 0,
            display_uuid: "MAIN".to_owned(),
            frame: Rect::new(0.0, 0.0, 600.0, 800.0),
            relative_frame: Rect::new(0.0, 0.0, 0.5, 1.0),
            placement: SpacePlacement::Desktop { number: 1 },
            is_full_screen: false,
            is_minimized: false,
            z_index: 0,
            restore: true,
            origin: WindowOrigin::Captured,
            zone_name: None,
            stage: None,
            resize_limits: None,
            locked: false,
        });

        let mut draft = DraftSession::new(profile);
        let applied = apply_window_size_in_draft(
            &mut draft,
            win_id,
            PRESET_RIGHT_HALF_ID,
            &default_window_size_presets(),
            WindowGaps::default(),
            &[],
        );
        assert!(applied);
        let moved = draft.working().windows[0].frame;
        assert!((moved.x - 600.0).abs() < 16.0);
        assert!((moved.width - 600.0).abs() < 16.0);
    }
}
