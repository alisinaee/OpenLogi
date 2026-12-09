//! Per-monitor Space & Desktop strip (`D1…Dn`, Full-Screen chips, `+`), draft Desktop
//! mutations (single owner), and drag-onto-chip drop handlers.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Window, div, img, prelude::FluentBuilder as _,
    px, rgba,
};
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::ContextMenuExt as _,
};
use openlogi_core::workspaces::{SizeTarget, WindowGaps, WindowSizePreset};
use openlogi_workspaces_core::menu::{self, MenuTarget};
use openlogi_workspaces_core::model::{AppRef, DisplayIdentity, Rect, SpacePlacement};
use openlogi_workspaces_core::placement;
use openlogi_workspaces_core::profile::{
    SavedSpaceKind, SpaceSnapshot, TitleMatch, WindowOrigin, WindowSnapshot, WorkspaceProfile,
};
use openlogi_workspaces_core::studio_map::DraftSession;
use uuid::Uuid;

use super::canvas::SpaceStripEntry;
use super::context_menu::populate_popup_menu;
use super::{SpaceSelection, StatusBanner, WorkspacesView, apply_frame_with_relative};
use crate::ui::theme::Palette;

/// Maximum Desktop Spaces permitted per display (matches Windows Manager `maxDesktopsPerDisplay`).
pub(super) const MAX_DESKTOPS_PER_DISPLAY: u32 = 16;

/// Error returned by draft Desktop mutation helpers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DesktopMutationError {
    /// Display already has [`MAX_DESKTOPS_PER_DISPLAY`] Desktops.
    MaxDesktopsReached(u32),
    /// Cannot delete the final remaining Desktop on a display.
    CannotDeleteLastDesktop,
}

/// Drag payload started from a canvas window tile so it can be dropped onto a Desktop chip.
#[derive(Clone, Debug)]
pub(super) struct DragWindowTile {
    pub(super) window_id: Uuid,
    pub(super) label: String,
}

/// Drag payload started from an App Picker row so it can be dropped onto a monitor or Desktop chip.
#[derive(Clone, Debug)]
pub(super) struct DragPickerApp {
    pub(super) name: String,
    pub(super) bundle_id: Option<String>,
    pub(super) path: Option<String>,
    pub(super) size_preset_id: Option<Uuid>,
}

/// Compact floating badge shown under the pointer while dragging a tile or picker app.
pub(super) struct DragBadge(pub(super) String);

impl Render for DragBadge {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2p5()
            .py_1()
            .rounded(px(6.0))
            .bg(rgba(0x1f23_3cf0))
            .border_1()
            .border_color(rgba(0x6c7a_f0ff))
            .text_size(px(11.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(gpui::white())
            .child(self.0.clone())
    }
}

/// Count numbered Desktops currently known on `display_uuid` (at least `1`).
#[must_use]
pub(super) fn desktop_count_for_display(profile: &WorkspaceProfile, display_uuid: &str) -> u32 {
    let from_spaces = profile
        .spaces
        .iter()
        .filter(|s| {
            s.display_uuid.eq_ignore_ascii_case(display_uuid) && s.kind == SavedSpaceKind::Desktop
        })
        .filter_map(|s| s.desktop_number)
        .max()
        .unwrap_or(1);
    let from_wins = profile
        .windows
        .iter()
        .filter(|w| w.display_uuid.eq_ignore_ascii_case(display_uuid))
        .filter_map(|w| match w.placement {
            SpacePlacement::Desktop { number } => Some(number),
            _ => None,
        })
        .max()
        .unwrap_or(1);
    from_spaces.max(from_wins)
}

fn ensure_desktops_materialized(profile: &mut WorkspaceProfile, display_uuid: &str, count: u32) {
    let mut existing: Vec<u32> = profile
        .spaces
        .iter()
        .filter(|s| {
            s.display_uuid.eq_ignore_ascii_case(display_uuid) && s.kind == SavedSpaceKind::Desktop
        })
        .filter_map(|s| s.desktop_number)
        .collect();
    for num in 1..=count {
        if !existing.contains(&num) {
            let next_pos = profile
                .spaces
                .iter()
                .filter(|s| s.display_uuid.eq_ignore_ascii_case(display_uuid))
                .map(|s| s.position)
                .max()
                .map_or(0, |m| m + 1);
            profile.spaces.push(SpaceSnapshot {
                display_uuid: display_uuid.to_owned(),
                position: next_pos,
                kind: SavedSpaceKind::Desktop,
                desktop_number: Some(num),
                full_screen_window_ids: Vec::new(),
            });
            existing.push(num);
        }
    }
}

/// Append a numbered Desktop on `display_uuid`, honoring [`MAX_DESKTOPS_PER_DISPLAY`].
pub(super) fn draft_append_desktop(
    profile: &mut WorkspaceProfile,
    display_uuid: &str,
) -> Result<u32, DesktopMutationError> {
    let count = desktop_count_for_display(profile, display_uuid);
    if count >= MAX_DESKTOPS_PER_DISPLAY {
        return Err(DesktopMutationError::MaxDesktopsReached(
            MAX_DESKTOPS_PER_DISPLAY,
        ));
    }
    ensure_desktops_materialized(profile, display_uuid, count);
    let next_num = count + 1;
    let next_pos = profile
        .spaces
        .iter()
        .filter(|s| s.display_uuid.eq_ignore_ascii_case(display_uuid))
        .map(|s| s.position)
        .max()
        .map_or(0, |m| m + 1);
    profile.spaces.push(SpaceSnapshot {
        display_uuid: display_uuid.to_owned(),
        position: next_pos,
        kind: SavedSpaceKind::Desktop,
        desktop_number: Some(next_num),
        full_screen_window_ids: Vec::new(),
    });
    Ok(next_num)
}

/// Swap Desktop `number` with `number + delta` (`-1` or `+1`), moving its windows with it.
pub(super) fn draft_move_desktop(
    profile: &mut WorkspaceProfile,
    display_uuid: &str,
    number: u32,
    delta: i8,
) -> bool {
    let count = desktop_count_for_display(profile, display_uuid);
    let target = match delta.cmp(&0) {
        std::cmp::Ordering::Less => number.saturating_sub(1),
        std::cmp::Ordering::Greater => number.saturating_add(1),
        std::cmp::Ordering::Equal => number,
    };
    if number < 1 || target < 1 || target > count || target == number {
        return false;
    }
    ensure_desktops_materialized(profile, display_uuid, count);
    let swap = |n: u32| -> u32 {
        if n == number {
            target
        } else if n == target {
            number
        } else {
            n
        }
    };
    for s in &mut profile.spaces {
        if s.display_uuid.eq_ignore_ascii_case(display_uuid)
            && let Some(n) = s.desktop_number
        {
            s.desktop_number = Some(swap(n));
        }
    }
    for w in &mut profile.windows {
        if w.display_uuid.eq_ignore_ascii_case(display_uuid)
            && let SpacePlacement::Desktop { number: wn } = w.placement
        {
            w.placement = SpacePlacement::Desktop { number: swap(wn) };
        }
    }
    true
}

/// Delete Desktop `number`, moving its windows to `number - 1` (or `1`), and refusing to delete the last Desktop.
pub(super) fn draft_delete_desktop(
    profile: &mut WorkspaceProfile,
    display_uuid: &str,
    number: u32,
) -> Result<u32, DesktopMutationError> {
    let count = desktop_count_for_display(profile, display_uuid);
    if count <= 1 {
        return Err(DesktopMutationError::CannotDeleteLastDesktop);
    }
    ensure_desktops_materialized(profile, display_uuid, count);
    let fallback = number.saturating_sub(1).max(1);
    profile.spaces.retain(|s| {
        !(s.display_uuid.eq_ignore_ascii_case(display_uuid)
            && s.kind == SavedSpaceKind::Desktop
            && s.desktop_number == Some(number))
    });
    for s in &mut profile.spaces {
        if s.display_uuid.eq_ignore_ascii_case(display_uuid)
            && s.kind == SavedSpaceKind::Desktop
            && let Some(n) = s.desktop_number
            && n > number
        {
            s.desktop_number = Some(n - 1);
        }
    }
    for w in &mut profile.windows {
        if w.display_uuid.eq_ignore_ascii_case(display_uuid)
            && let SpacePlacement::Desktop { number: wn } = w.placement
        {
            if wn == number {
                w.placement = SpacePlacement::Desktop { number: fallback };
            } else if wn > number {
                w.placement = SpacePlacement::Desktop { number: wn - 1 };
            }
        }
    }
    Ok(fallback)
}

/// Assign window `window_id` onto `display_uuid` at Desktop `number`.
pub(super) fn assign_window_to_desktop(
    profile: &mut WorkspaceProfile,
    window_id: Uuid,
    display_uuid: &str,
    number: u32,
) -> bool {
    let Some(win) = profile.windows.iter_mut().find(|w| w.id == window_id) else {
        return false;
    };
    display_uuid.clone_into(&mut win.display_uuid);
    win.is_full_screen = false;
    win.placement = SpacePlacement::Desktop { number };
    true
}

/// Add a planned window for `app_name` onto `(display_uuid, desktop_number)` inside `draft`.
#[expect(
    clippy::too_many_arguments,
    reason = "pure helper taking app descriptor, display/desktop target, size preset, gaps, and display fallback"
)]
pub(super) fn add_app_on_desktop_in_draft(
    draft: &mut DraftSession,
    app_name: String,
    bundle_id: Option<String>,
    path: Option<String>,
    display_uuid: &str,
    desktop_number: u32,
    size_preset_id: Option<Uuid>,
    presets: &[WindowSizePreset],
    gaps: WindowGaps,
    fallback_displays: &[DisplayIdentity],
) -> Uuid {
    let new_id = Uuid::new_v4();
    draft.apply(|profile| {
        let disp = profile
            .displays
            .iter()
            .find(|d| d.uuid.eq_ignore_ascii_case(display_uuid))
            .or_else(|| {
                fallback_displays
                    .iter()
                    .find(|d| d.uuid.eq_ignore_ascii_case(display_uuid))
            })
            .or_else(|| profile.displays.first())
            .or_else(|| fallback_displays.first())
            .cloned()
            .unwrap_or_else(|| DisplayIdentity {
                uuid: display_uuid.to_owned(),
                name: display_uuid.to_owned(),
                frame: Rect::new(0.0, 0.0, 1440.0, 900.0),
                visible_frame: Rect::new(0.0, 25.0, 1440.0, 875.0),
                vendor_id: 0,
                model_id: 0,
                serial: 0,
                is_main: true,
                is_built_in: true,
                scale: 2.0,
            });
        let target_desk = desktop_number.clamp(1, MAX_DESKTOPS_PER_DISPLAY);
        ensure_desktops_materialized(profile, &disp.uuid, target_desk);

        let default_frame = Rect::new(
            disp.visible_frame.x + disp.visible_frame.width * 0.1,
            disp.visible_frame.y + disp.visible_frame.height * 0.1,
            disp.visible_frame.width * 0.5,
            disp.visible_frame.height * 0.75,
        );
        let frame = if let Some(preset_id) = size_preset_id {
            placement::resolve_size(
                &SizeTarget::Preset(preset_id),
                presets,
                &[],
                disp.visible_frame,
                gaps,
                default_frame,
                None,
            )
        } else {
            default_frame
        };
        let index_in_app = u32::try_from(
            profile
                .windows
                .iter()
                .filter(|w| w.app.name == app_name)
                .count(),
        )
        .unwrap_or(u32::MAX);
        let z_index = u32::try_from(profile.windows.len()).unwrap_or(u32::MAX);
        let mut snap = WindowSnapshot {
            id: new_id,
            app: AppRef {
                bundle_id,
                name: app_name,
                path,
            },
            title: None,
            title_match: TitleMatch::Any,
            document_path: None,
            index_in_app,
            display_uuid: disp.uuid.clone(),
            frame,
            relative_frame: Rect::new(0.1, 0.1, 0.5, 0.75),
            placement: SpacePlacement::Desktop {
                number: target_desk,
            },
            is_full_screen: false,
            is_minimized: false,
            z_index,
            restore: true,
            origin: WindowOrigin::Planned,
            zone_name: None,
            stage: None,
            resize_limits: None,
            locked: false,
        };
        apply_frame_with_relative(&mut snap, frame, disp.visible_frame);
        profile.windows.push(snap);
    });
    new_id
}

impl WorkspacesView {
    pub(super) fn append_desktop_on_display(
        &mut self,
        display_uuid: String,
        cx: &mut Context<Self>,
    ) {
        let current_count = self
            .active_profile()
            .map_or(1, |p| desktop_count_for_display(p, &display_uuid));
        if current_count >= MAX_DESKTOPS_PER_DISPLAY {
            self.status_banner = Some(StatusBanner::MaxDesktopsReached(MAX_DESKTOPS_PER_DISPLAY));
            cx.notify();
            return;
        }
        let next_num = current_count + 1;
        let du = display_uuid.clone();
        self.mutate_draft(
            move |p| {
                let _ = draft_append_desktop(p, &du);
            },
            cx,
        );
        self.active_monitor_uuid = Some(display_uuid.clone());
        self.active_space_by_display
            .insert(display_uuid, SpaceSelection::Desktop(next_num));
        cx.notify();
    }

    pub(super) fn drop_tile_onto_desktop(
        &mut self,
        window_id: Uuid,
        display_uuid: String,
        number: u32,
        cx: &mut Context<Self>,
    ) {
        let du = display_uuid.clone();
        self.mutate_draft(
            move |p| {
                let _ = assign_window_to_desktop(p, window_id, &du, number);
            },
            cx,
        );
        self.active_monitor_uuid = Some(display_uuid.clone());
        self.active_space_by_display
            .insert(display_uuid, SpaceSelection::Desktop(number));
        cx.notify();
    }

    pub(super) fn drop_picker_app_onto_desktop(
        &mut self,
        drag: &DragPickerApp,
        display_uuid: String,
        number: u32,
        cx: &mut Context<Self>,
    ) {
        self.active_monitor_uuid = Some(display_uuid.clone());
        self.active_space_by_display
            .insert(display_uuid.clone(), SpaceSelection::Desktop(number));
        self.add_planned_app_target(
            drag.name.clone(),
            drag.bundle_id.clone(),
            drag.path.clone(),
            display_uuid,
            number,
            drag.size_preset_id,
            true,
            cx,
        );
    }
}

/// Render the bottom Space & Desktop strip for one monitor card (chips `D1…Dn`, Full Screen, `+`).
#[expect(
    clippy::too_many_arguments,
    reason = "composes Space chips, drag-drop handlers, context menus, and capped + Desktop trigger"
)]
#[expect(
    clippy::too_many_lines,
    reason = "one GPUI render or dispatch unit whose builder chain reads top to bottom; splitting it would scatter shared captures"
)]
pub(super) fn render_desktop_strip(
    view: &WorkspacesView,
    profile: &WorkspaceProfile,
    disp: &DisplayIdentity,
    disp_idx: usize,
    entries: &[SpaceStripEntry],
    active_sel: SpaceSelection,
    strip_h: f64,
    is_edit: bool,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> AnyElement {
    let desktop_count = desktop_count_for_display(profile, &disp.uuid);

    #[expect(
        clippy::cast_possible_truncation,
        reason = "strip height in points fits cleanly inside f32"
    )]
    let mut space_strip = h_flex()
        .w_full()
        .h(px(strip_h as f32))
        .px_1p5()
        .py_1()
        .gap_1()
        .items_center()
        .bg(rgba(0x1213_1aff))
        .border_t_1()
        .border_color(rgba(0x2325_31ff));

    for (ei, entry) in entries.iter().enumerate() {
        let sel = entry.selection;
        let active = active_sel == sel;
        let disp_key = disp.uuid.clone();
        let chip_id = ("ws-sp-chip", disp_idx * 100 + ei);

        let chip: AnyElement = match sel {
            SpaceSelection::Desktop(desk_num) => {
                let chip_ctx =
                    view.menu_context_for(Some(&disp.uuid), None, view.selected_profile_id, cx);
                let chip_entries = menu::build(
                    MenuTarget::DesktopChip {
                        display_uuid: disp.uuid.clone(),
                        number: desk_num,
                    },
                    &chip_ctx,
                );
                let chip_weak = cx.entity().downgrade();
                let drop_tile_disp = disp.uuid.clone();
                let drop_app_disp = disp.uuid.clone();
                let mut mini_box = div()
                    .id(chip_id)
                    .relative()
                    .flex_1()
                    .h_full()
                    .rounded(px(5.0))
                    .overflow_hidden()
                    .cursor_pointer()
                    .bg(if active {
                        rgba(0x1f23_3cff)
                    } else {
                        rgba(0x1718_22ff)
                    })
                    .border_1()
                    .border_color(if active {
                        rgba(0x6c7a_f0ff)
                    } else {
                        rgba(0x2a2c_38ff)
                    })
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.active_space_by_display.insert(disp_key.clone(), sel);
                        v.active_monitor_uuid = Some(disp_key.clone());
                        cx.notify();
                    }))
                    .on_drop(cx.listener(move |v, tile: &DragWindowTile, _, cx| {
                        v.drop_tile_onto_desktop(
                            tile.window_id,
                            drop_tile_disp.clone(),
                            desk_num,
                            cx,
                        );
                    }))
                    .on_drop(cx.listener(move |v, app: &DragPickerApp, _, cx| {
                        v.drop_picker_app_onto_desktop(app, drop_app_disp.clone(), desk_num, cx);
                    }));

                for (rx, ry, rw, rh, stroke) in &entry.desktop_windows {
                    #[expect(
                        clippy::cast_possible_truncation,
                        reason = "normalized 0..=1 mini-outline fractions fit cleanly in f32"
                    )]
                    let (frx, fry, frw, frh) = (*rx as f32, *ry as f32, *rw as f32, *rh as f32);
                    mini_box = mini_box.child(
                        div()
                            .absolute()
                            .left(gpui::relative(frx))
                            .top(gpui::relative(fry))
                            .w(gpui::relative(frw))
                            .h(gpui::relative(frh))
                            .rounded(px(2.0))
                            .border_1()
                            .border_color(*stroke),
                    );
                }

                mini_box
                    .child(
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .bg(rgba(0x0d0e_14d0))
                                    .text_size(px(10.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(if active {
                                        gpui::white()
                                    } else {
                                        pal.text_muted
                                    })
                                    .child(entry.label.clone()),
                            ),
                    )
                    .context_menu(move |menu, window, cx| {
                        populate_popup_menu(menu, &chip_entries, &chip_weak, window, cx)
                    })
                    .into_any_element()
            }
            SpaceSelection::FullScreen(_) => {
                let icon_path = view
                    .icon_for_app(entry.icon_bundle.as_deref(), &entry.icon_app)
                    .cloned();
                div()
                    .id(chip_id)
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .px_1p5()
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .bg(if active {
                        rgba(0x1f23_3cff)
                    } else {
                        rgba(0x1718_22ff)
                    })
                    .border_1()
                    .border_color(if active {
                        rgba(0x6c7a_f0ff)
                    } else {
                        rgba(0x2a2c_38ff)
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.active_space_by_display.insert(disp_key.clone(), sel);
                        v.active_monitor_uuid = Some(disp_key.clone());
                        cx.notify();
                    }))
                    .when_some(icon_path, |el, path| {
                        el.child(
                            img(path)
                                .w(px(13.0))
                                .h(px(13.0))
                                .rounded(px(3.0))
                                .flex_shrink_0(),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(10.0))
                            .font_weight(if active {
                                gpui::FontWeight::SEMIBOLD
                            } else {
                                gpui::FontWeight::MEDIUM
                            })
                            .text_color(if active {
                                gpui::white()
                            } else {
                                pal.text_muted
                            })
                            .truncate()
                            .child(entry.label.clone()),
                    )
                    .into_any_element()
            }
        };
        space_strip = space_strip.child(chip);
    }

    if is_edit {
        let add_disp = disp.uuid.clone();
        let can_add = desktop_count < MAX_DESKTOPS_PER_DISPLAY;
        space_strip = space_strip.child(
            Button::new(("ws-sp-add", disp_idx))
                .ghost()
                .xsmall()
                .label("+")
                .disabled(!can_add)
                .tooltip(if can_add {
                    tr!("workspaces.desktop.add_tooltip")
                } else {
                    tr!("workspaces.desktop.max_reached", max => MAX_DESKTOPS_PER_DISPLAY.to_string())
                })
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.append_desktop_on_display(add_disp.clone(), cx);
                })),
        );
    }

    space_strip.into_any_element()
}

#[cfg(test)]
mod tests {
    use openlogi_core::workspaces::{PRESET_LEFT_HALF_ID, WindowGaps, default_window_size_presets};
    use openlogi_workspaces_core::model::{AppRef, DisplayIdentity, Rect, SpacePlacement};
    use openlogi_workspaces_core::profile::{
        TitleMatch, WindowOrigin, WindowSnapshot, WorkspaceProfile,
    };
    use openlogi_workspaces_core::studio_map::DraftSession;
    use uuid::Uuid;

    use super::{
        DesktopMutationError, MAX_DESKTOPS_PER_DISPLAY, add_app_on_desktop_in_draft,
        desktop_count_for_display, draft_append_desktop, draft_delete_desktop, draft_move_desktop,
    };

    fn sample_window(id: u128, desktop: u32) -> WindowSnapshot {
        WindowSnapshot {
            id: Uuid::from_u128(id),
            app: AppRef::new(Some("com.apple.Safari"), "Safari"),
            title: None,
            title_match: TitleMatch::Any,
            document_path: None,
            index_in_app: 0,
            display_uuid: "MAIN".to_owned(),
            frame: Rect::new(0.0, 25.0, 600.0, 600.0),
            relative_frame: Rect::new(0.0, 0.0, 0.5, 0.7),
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
    fn draft_desktop_append_respects_cap_16() {
        let mut profile = WorkspaceProfile::new(Uuid::from_u128(1), "Work", "MAIN", 0);
        for expected in 2..=MAX_DESKTOPS_PER_DISPLAY {
            let added = draft_append_desktop(&mut profile, "MAIN").expect("append under cap");
            assert_eq!(added, expected);
        }
        assert_eq!(
            draft_append_desktop(&mut profile, "MAIN"),
            Err(DesktopMutationError::MaxDesktopsReached(
                MAX_DESKTOPS_PER_DISPLAY
            ))
        );
    }

    #[test]
    fn draft_desktop_move_swaps_windows_and_respects_bounds() {
        let mut profile = WorkspaceProfile::new(Uuid::from_u128(2), "Move", "MAIN", 0);
        draft_append_desktop(&mut profile, "MAIN").expect("D2");
        profile.windows.push(sample_window(10, 1));
        profile.windows.push(sample_window(11, 2));

        assert!(!draft_move_desktop(&mut profile, "MAIN", 1, -1));
        assert!(!draft_move_desktop(&mut profile, "MAIN", 2, 1));
        assert!(draft_move_desktop(&mut profile, "MAIN", 1, 1));
        assert_eq!(
            profile.windows[0].placement,
            SpacePlacement::Desktop { number: 2 }
        );
        assert_eq!(
            profile.windows[1].placement,
            SpacePlacement::Desktop { number: 1 }
        );
    }

    #[test]
    fn draft_desktop_delete_moves_windows_to_previous_and_refuses_last() {
        let mut profile = WorkspaceProfile::new(Uuid::from_u128(3), "Del", "MAIN", 0);
        assert_eq!(
            draft_delete_desktop(&mut profile, "MAIN", 1),
            Err(DesktopMutationError::CannotDeleteLastDesktop)
        );
        draft_append_desktop(&mut profile, "MAIN").expect("D2");
        draft_append_desktop(&mut profile, "MAIN").expect("D3");
        profile.windows.push(sample_window(20, 2));
        profile.windows.push(sample_window(21, 3));

        let next_sel = draft_delete_desktop(&mut profile, "MAIN", 2).expect("delete D2");
        assert_eq!(next_sel, 1);
        assert_eq!(desktop_count_for_display(&profile, "MAIN"), 2);
        assert_eq!(
            profile.windows[0].placement,
            SpacePlacement::Desktop { number: 1 }
        );
        assert_eq!(
            profile.windows[1].placement,
            SpacePlacement::Desktop { number: 2 }
        );
    }

    #[test]
    fn drop_picker_app_onto_desktop_chip_sets_desktop_placement() {
        let mut profile = WorkspaceProfile::new(Uuid::from_u128(4), "Drop", "MAIN", 0);
        profile.displays.push(DisplayIdentity {
            uuid: "MAIN".to_owned(),
            name: "Main".to_owned(),
            frame: Rect::new(0.0, 0.0, 1440.0, 900.0),
            visible_frame: Rect::new(0.0, 25.0, 1440.0, 875.0),
            vendor_id: 0,
            model_id: 0,
            serial: 0,
            is_main: true,
            is_built_in: true,
            scale: 2.0,
        });
        draft_append_desktop(&mut profile, "MAIN").expect("D2");
        let mut draft = DraftSession::new(profile);
        let new_id = add_app_on_desktop_in_draft(
            &mut draft,
            "Notes".to_owned(),
            Some("com.apple.Notes".to_owned()),
            None,
            "MAIN",
            2,
            Some(PRESET_LEFT_HALF_ID),
            &default_window_size_presets(),
            WindowGaps::default(),
            &[],
        );
        let win = draft
            .working()
            .windows
            .iter()
            .find(|w| w.id == new_id)
            .expect("inserted window");
        assert_eq!(win.placement, SpacePlacement::Desktop { number: 2 });
    }
}
