//! Interactive multi-display Workspace Studio canvas built for full visual and
//! behavioral parity with Windows Manager:
//! - True physical desk monitor arrangement (landscape, stacked, and tall portrait monitors)
//! - `WindowTileView` fidelity: amber terminal / indigo & teal app tints, top-left icon + title,
//!   large centered macOS app icon, `Full screen` capsule, and 8 draggable circular resize handles
//! - `SpaceStripView` fidelity: Mission Control ordered chips with miniature colored window
//!   outlines inside Desktop chips (`D1`, `D2`, …) and individual `[icon] AppName` chips for every
//!   Full-Screen Space
//! - Floating top-center Edit toolbar pill (`Monitor ⌄ | Grid | # | Snap | Link | Lock | ••• | +`)
//! - Bottom status bar (`No place on a Space` chips + Zoom pill)

use std::collections::{BTreeMap, BTreeSet};

use gpui::{
    AnyElement, Context, Hsla, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
    div, img, prelude::FluentBuilder as _, px, rgba,
};
use gpui_component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    menu::{ContextMenuExt as _, DropdownMenu as _},
    v_flex,
};
use openlogi_workspaces_core::canvas_tools::GuideOrientation;
use openlogi_workspaces_core::menu::{self, MenuTarget};
use openlogi_workspaces_core::model::{DisplayIdentity, Rect, SpacePlacement};
use openlogi_workspaces_core::profile::{SavedSpaceKind, WindowSnapshot, WorkspaceProfile};
use openlogi_workspaces_core::wire::{WindowCompareStatus, WorkspaceCompareReport};
use uuid::Uuid;

use super::context_menu::populate_popup_menu;

use super::installed_apps::InstalledApp;
use super::tools::grid_button_label;
use super::{SpaceSelection, StudioMode, TileDragKind, WorkspacesView};
use crate::ui::theme::{Palette, Typography as _};

const MONITOR_HEADER_H: f64 = 26.0;
const SPACE_STRIP_H: f64 = 38.0;

#[derive(Clone, Debug)]
struct SpaceStripEntry {
    position: u32,
    selection: SpaceSelection,
    label: String,
    icon_bundle: Option<String>,
    icon_app: String,
    desktop_windows: Vec<(f64, f64, f64, f64, Hsla)>,
}

#[derive(Clone, Copy, Debug)]
struct PlacedMonitor {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[expect(
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    reason = "composes physical desk layout, monitor cards, floating edit pill, and bottom status bar in f32 UI pixels"
)]
pub(super) fn render_canvas(
    view: &WorkspacesView,
    pal: &Palette,
    canvas_w: f64,
    canvas_h: f64,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let Some(profile) = view.active_profile() else {
        return render_empty_canvas(pal, cx).into_any_element();
    };

    let displays = effective_displays(profile, &view.live_displays);
    let is_edit = view.mode == StudioMode::Edit;
    let stage_manager = profile.stage_manager_on == Some(true);

    // Reserve room for the floating Edit pill at top and bottom status bar.
    let top_reserve = if is_edit { 58.0 } else { 20.0 };
    let avail_w = (canvas_w - 48.0).max(320.0);
    let avail_h = (canvas_h - top_reserve - 60.0).max(240.0);
    let (placed, stage_w, stage_h) =
        compute_physical_desk_layout(&displays, avail_w, avail_h, view.zoom);

    let active_mon_uuid = view
        .active_monitor_uuid
        .as_deref()
        .filter(|u| displays.iter().any(|d| d.uuid.eq_ignore_ascii_case(u)))
        .or_else(|| displays.first().map(|d| d.uuid.as_str()))
        .unwrap_or("");

    let mut desk_stage = div()
        .relative()
        .w(px(stage_w as f32))
        .h(px(stage_h as f32))
        .mx_auto();

    for (disp_idx, (disp, rect)) in displays.iter().zip(placed.iter()).enumerate() {
        let disp_windows: Vec<&WindowSnapshot> = profile
            .windows
            .iter()
            .filter(|w| w.display_uuid.eq_ignore_ascii_case(&disp.uuid))
            .collect();

        let entries = build_space_strip_entries(profile, disp, &disp_windows);
        let active_sel = view
            .active_space_by_display
            .get(&disp.uuid)
            .copied()
            .unwrap_or_else(|| default_space_selection(&entries, &disp_windows));

        let visible_windows: Vec<&WindowSnapshot> = disp_windows
            .iter()
            .copied()
            .filter(|w| matches_space_selection(w, active_sel))
            .collect();

        let inner_w = (rect.w - 2.0).max(120.0);
        let inner_h = (rect.h - MONITOR_HEADER_H - SPACE_STRIP_H - 2.0).max(76.0);
        let px_per_pt_x = inner_w / disp.frame.width.max(1.0);
        let px_per_pt_y = inner_h / disp.frame.height.max(1.0);
        let px_per_pt = px_per_pt_x.min(px_per_pt_y).max(0.01);
        let disp_vis = disp.visible_frame;
        let disp_frame = disp.frame;
        let disp_uuid_click = disp.uuid.clone();
        let is_active_mon = is_edit && disp.uuid.eq_ignore_ascii_case(active_mon_uuid);
        let mon_tools = view.effective_tools_for(&disp.uuid, cx);

        let active_space_label = match active_sel {
            SpaceSelection::Desktop(n) => tr!("workspaces.common.desktop", number => n.to_string()),
            SpaceSelection::FullScreen(pos) => {
                let fs_name = entries
                    .iter()
                    .find(|e| e.selection == SpaceSelection::FullScreen(pos))
                    .map_or_else(
                        || tr!("workspaces.canvas.full_screen").to_string(),
                        |e| e.label.clone(),
                    );
                tr!("workspaces.canvas.full_screen_named", name => fs_name.clone())
            }
        };

        let disp_stage = view
            .live_stage
            .iter()
            .find(|s| s.display_uuid.eq_ignore_ascii_case(&disp.uuid));
        let stage_on = stage_manager || disp_stage.is_some_and(|s| s.enabled);
        let strip_edge = disp_stage.map_or(
            openlogi_workspaces_core::stage_manager::StripEdge::Left,
            |s| s.strip_edge,
        );
        let strip_groups = if stage_on {
            openlogi_workspaces_core::stage_manager::build_stage_strip_groups(
                &profile.windows,
                &disp.uuid,
            )
        } else {
            Vec::new()
        };

        let header_parts = if disp.is_main {
            format!("★ {} · {}", disp.name, active_space_label)
        } else {
            format!("{} · {}", disp.name, active_space_label)
        };

        // Display viewport with optional grid lines, proportional window tiles, and monitor menu.
        let vp_ctx = view.menu_context_for(
            Some(&disp.uuid),
            None,
            view.selected_profile_id,
            cx,
        );
        let vp_entries = menu::build(
            MenuTarget::Monitor {
                display_uuid: disp.uuid.clone(),
            },
            &vp_ctx,
        );
        let vp_weak = cx.entity().downgrade();
        let mut viewport = div()
            .id(("ws-mon-vp", disp_idx))
            .relative()
            .w(px(inner_w as f32))
            .h(px(inner_h as f32))
            .bg(rgba(0x0d0e_14ff))
            .overflow_hidden();

        // Per-monitor Edit-mode grid overlay.
        if is_edit && mon_tools.grid_enabled && mon_tools.show_grid_lines {
            let cols = mon_tools.grid.columns.clamp(1, 64);
            let rows = mon_tools.grid.rows.clamp(1, 64);
            for c in 1..cols {
                let gx = (inner_w * f64::from(c)) / f64::from(cols);
                viewport = viewport.child(
                    div()
                        .absolute()
                        .left(px(gx as f32))
                        .top(px(0.0))
                        .w(px(1.0))
                        .h_full()
                        .bg(rgba(0xffff_ff0d)),
                );
            }
            for r in 1..rows {
                let gy = (inner_h * f64::from(r)) / f64::from(rows);
                viewport = viewport.child(
                    div()
                        .absolute()
                        .left(px(0.0))
                        .top(px(gy as f32))
                        .w_full()
                        .h(px(1.0))
                        .bg(rgba(0xffff_ff0d)),
                );
            }
        }

        if visible_windows.is_empty() {
            viewport = viewport.flex().items_center().justify_center().child(
                div()
                    .text_size(px(11.0))
                    .text_color(pal.text_muted)
                    .child(tr!("workspaces.canvas.no_windows_on_space")),
            );
        } else {
            for win in &visible_windows {
                viewport = viewport.child(render_window_tile(
                    view,
                    win,
                    disp_frame,
                    disp_vis,
                    &disp.uuid,
                    inner_w,
                    inner_h,
                    px_per_pt_x,
                    px_per_pt_y,
                    px_per_pt,
                    is_edit,
                    pal,
                    cx,
                ));
            }
        }

        if is_edit
            && let Some(drag) = view.active_drag.as_ref()
            && drag.display_uuid.eq_ignore_ascii_case(&disp.uuid)
        {
            for (gid, ghost_rect) in &drag.active_ghosts {
                let rx = ((ghost_rect.x - disp_frame.x) * px_per_pt_x).clamp(0.0, inner_w);
                let ry = ((ghost_rect.y - disp_frame.y) * px_per_pt_y).clamp(0.0, inner_h);
                let gw = (ghost_rect.width * px_per_pt_x).clamp(0.0, (inner_w - rx).max(0.0));
                let gh = (ghost_rect.height * px_per_pt_y).clamp(0.0, (inner_h - ry).max(0.0));
                if gw >= 2.0 && gh >= 2.0 {
                    viewport = viewport.child(
                        div()
                            .id(("ws-drag-ghost", gid.as_u128() as usize))
                            .absolute()
                            .left(px(rx as f32))
                            .top(px(ry as f32))
                            .w(px(gw as f32))
                            .h(px(gh as f32))
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(rgba(0x7c8b_ffff))
                            .bg(rgba(0x5c6b_f024)),
                    );
                }
            }
            if mon_tools.show_guides {
                for guide in &drag.active_guides {
                    match guide.orientation {
                        GuideOrientation::Vertical => {
                            let gx = ((guide.position - disp_frame.x) * px_per_pt_x)
                                .clamp(0.0, (inner_w - 1.5).max(0.0));
                            let gy0 =
                                ((guide.start - disp_frame.y) * px_per_pt_y).clamp(0.0, inner_h);
                            let gy1 =
                                ((guide.end - disp_frame.y) * px_per_pt_y).clamp(gy0, inner_h);
                            let gh = (gy1 - gy0).max(2.0);
                            viewport = viewport.child(
                                div()
                                    .absolute()
                                    .left(px(gx as f32))
                                    .top(px(gy0 as f32))
                                    .w(px(1.5))
                                    .h(px(gh as f32))
                                    .bg(rgba(0x60a5_faff)),
                            );
                        }
                        GuideOrientation::Horizontal => {
                            let gy = ((guide.position - disp_frame.y) * px_per_pt_y)
                                .clamp(0.0, (inner_h - 1.5).max(0.0));
                            let gx0 =
                                ((guide.start - disp_frame.x) * px_per_pt_x).clamp(0.0, inner_w);
                            let gx1 =
                                ((guide.end - disp_frame.x) * px_per_pt_x).clamp(gx0, inner_w);
                            let gw = (gx1 - gx0).max(2.0);
                            viewport = viewport.child(
                                div()
                                    .absolute()
                                    .left(px(gx0 as f32))
                                    .top(px(gy as f32))
                                    .w(px(gw as f32))
                                    .h(px(1.5))
                                    .bg(rgba(0x60a5_faff)),
                            );
                        }
                    }
                }
            }
        }

        if !strip_groups.is_empty() {
            let is_left = strip_edge == openlogi_workspaces_core::stage_manager::StripEdge::Left;
            viewport = viewport.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .when(is_left, |d| d.left_0())
                    .when(!is_left, |d| d.right_0())
                    .child(super::stage_strip::StageStripCard::new(
                        strip_groups,
                        strip_edge,
                    )),
            );
        }

        // Bottom Space Strip INSIDE the monitor card (matching SpaceStripView.swift).
        let mut space_strip = h_flex()
            .w_full()
            .h(px(SPACE_STRIP_H as f32))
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
                    // Miniature colored outline rectangles of every window on this Desktop + centered `D1` pill!
                    let chip_ctx = view.menu_context_for(
                        Some(&disp.uuid),
                        None,
                        view.selected_profile_id,
                        cx,
                    );
                    let chip_entries = menu::build(
                        MenuTarget::DesktopChip {
                            display_uuid: disp.uuid.clone(),
                            number: desk_num,
                        },
                        &chip_ctx,
                    );
                    let chip_weak = cx.entity().downgrade();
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
                        }));

                    for (rx, ry, rw, rh, stroke) in &entry.desktop_windows {
                        mini_box = mini_box.child(
                            div()
                                .absolute()
                                .left(gpui::relative(*rx as f32))
                                .top(gpui::relative(*ry as f32))
                                .w(gpui::relative(*rw as f32))
                                .h(gpui::relative(*rh as f32))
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
                            populate_popup_menu(menu, &chip_entries, chip_weak.clone(), window, cx)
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

        // Complete monitor frame positioned at exact physical desk coordinates.
        let monitor_card = v_flex()
            .id(("ws-mon-card", disp_idx))
            .absolute()
            .left(px(rect.x as f32))
            .top(px(rect.y as f32))
            .w(px(rect.w as f32))
            .h(px(rect.h as f32))
            .rounded(px(10.0))
            .overflow_hidden()
            .border_1()
            .border_color(if is_active_mon {
                rgba(0x6b7b_f5ff)
            } else if disp.is_main {
                rgba(0x3a3e_58ff)
            } else {
                rgba(0x2b2d_3aff)
            })
            .bg(rgba(0x1011_17ff))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, _, _, cx| {
                    v.close_popovers();
                    v.active_monitor_uuid = Some(disp_uuid_click.clone());
                    cx.notify();
                }),
            )
            .child({
                let hdr_ctx = view.menu_context_for(
                    Some(&disp.uuid),
                    None,
                    view.selected_profile_id,
                    cx,
                );
                let hdr_entries = menu::build(
                    MenuTarget::Monitor {
                        display_uuid: disp.uuid.clone(),
                    },
                    &hdr_ctx,
                );
                let hdr_weak = cx.entity().downgrade();
                h_flex()
                    .id(("ws-mon-hdr", disp_idx))
                    .w_full()
                    .h(px(MONITOR_HEADER_H as f32))
                    .px_2p5()
                    .justify_between()
                    .items_center()
                    .bg(if is_active_mon {
                        rgba(0x191b_2aff)
                    } else {
                        rgba(0x1516_1eff)
                    })
                    .border_b_1()
                    .border_color(rgba(0x2325_31ff))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(10.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(pal.text_primary)
                            .truncate()
                            .child(header_parts),
                    )
                    .when(is_edit, |hdr| {
                        let grid_active = mon_tools.grid_enabled;
                        let mag_active = mon_tools.magnet_enabled;
                        let link_active = mon_tools.link_enabled;
                        let ovl_active = mon_tools.overlap_lock;
                        let du_grid = disp.uuid.clone();
                        let du_mag = disp.uuid.clone();
                        let du_link = disp.uuid.clone();
                        let du_ovl = disp.uuid.clone();
                        hdr.child(
                            h_flex()
                                .gap_0p5()
                                .items_center()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .child(
                                    gpui_component::button::Button::new(("hdr-grid", disp_idx))
                                        .xsmall()
                                        .when(grid_active, gpui_component::button::Button::primary)
                                        .when(!grid_active, gpui_component::button::Button::ghost)
                                        .label(grid_button_label(&mon_tools))
                                        .tooltip(tr!("workspaces.tools.header_grid_tip"))
                                        .on_click(cx.listener(move |v, _, _, cx| {
                                            let already_open = v
                                                .grid_popover_display
                                                .as_deref()
                                                .is_some_and(|u| u.eq_ignore_ascii_case(&du_grid));
                                            v.close_popovers();
                                            if !already_open {
                                                v.grid_popover_display = Some(du_grid.clone());
                                            }
                                            v.active_monitor_uuid = Some(du_grid.clone());
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    gpui_component::button::Button::new(("hdr-mag", disp_idx))
                                        .xsmall()
                                        .when(mag_active, gpui_component::button::Button::primary)
                                        .when(!mag_active, gpui_component::button::Button::ghost)
                                        .label(tr!("workspaces.tools.magnet_short"))
                                        .tooltip(tr!("workspaces.tools.magnet_tip"))
                                        .on_click(cx.listener(move |v, _, _, cx| {
                                            v.mutate_display_tools(
                                                &du_mag,
                                                |t| t.magnet_enabled = !t.magnet_enabled,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    gpui_component::button::Button::new(("hdr-link", disp_idx))
                                        .xsmall()
                                        .when(link_active, gpui_component::button::Button::primary)
                                        .when(!link_active, gpui_component::button::Button::ghost)
                                        .label(tr!("workspaces.tools.link_short"))
                                        .tooltip(tr!("workspaces.tools.link_tip"))
                                        .on_click(cx.listener(move |v, _, _, cx| {
                                            v.mutate_display_tools(
                                                &du_link,
                                                |t| t.link_enabled = !t.link_enabled,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    gpui_component::button::Button::new(("hdr-ovl", disp_idx))
                                        .xsmall()
                                        .when(ovl_active, gpui_component::button::Button::primary)
                                        .when(!ovl_active, gpui_component::button::Button::ghost)
                                        .label(tr!("workspaces.tools.overlap_short"))
                                        .tooltip(tr!("workspaces.tools.overlap_lock_tip"))
                                        .on_click(cx.listener(move |v, _, _, cx| {
                                            v.mutate_display_tools(
                                                &du_ovl,
                                                |t| t.overlap_lock = !t.overlap_lock,
                                                cx,
                                            );
                                        })),
                                ),
                        )
                    })
                    .when(stage_on, |hdr| {
                        let edge_str = match strip_edge {
                            openlogi_workspaces_core::stage_manager::StripEdge::Left => "Left",
                            openlogi_workspaces_core::stage_manager::StripEdge::Right => "Right",
                        };
                        let inset = disp_stage.map_or(112.0, |s| s.inset_pt);
                        let mc_note = tr!("workspaces.canvas.stage_add_desktop_unavailable");
                        let tip = format!("{edge_str} strip ({inset:.0} pt) · {mc_note}");
                        hdr.child(
                            gpui_component::button::Button::new(("stage-chip", disp_idx))
                                .xsmall()
                                .ghost()
                                .label(tr!("workspaces.canvas.stage_manager_chip"))
                                .tooltip(tip),
                        )
                    })
                    .context_menu(move |menu, window, cx| {
                        populate_popup_menu(menu, &hdr_entries, hdr_weak.clone(), window, cx)
                    })
            })
            .child(viewport.context_menu(move |menu, window, cx| {
                populate_popup_menu(menu, &vp_entries, vp_weak.clone(), window, cx)
            }))
            .child(space_strip);

        desk_stage = desk_stage.child(monitor_card);
    }

    // Collect unplaced windows (`SpacePlacement::Unknown`) for the bottom status bar.
    let unplaced: Vec<&WindowSnapshot> = profile
        .windows
        .iter()
        .filter(|w| matches!(w.placement, SpacePlacement::Unknown))
        .collect();

    let bottom_bar = render_bottom_status_bar(view, &unplaced, is_edit, pal, cx);

    let bg_ctx = view.menu_context_for(
        Some(active_mon_uuid),
        view.selected_window_id,
        view.selected_profile_id,
        cx,
    );
    let bg_entries = menu::build(MenuTarget::CanvasBackground, &bg_ctx);
    let bg_weak = cx.entity().downgrade();

    v_flex()
        .id("ws-canvas-root")
        .flex_1()
        .size_full()
        .min_h_0()
        .bg(rgba(0x090a_0eff))
        .child(
            div()
                .id("ws-canvas-surface")
                .relative()
                .flex_1()
                .w_full()
                .min_h_0()
                .on_mouse_move(cx.listener(|v, ev: &MouseMoveEvent, _, cx| {
                    if v.active_drag.is_none() {
                        return;
                    }
                    // The button was released outside the surface, so no mouse-up arrived here.
                    if ev.pressed_button == Some(MouseButton::Left) {
                        v.update_tile_drag(ev.position, ev.modifiers.alt, cx);
                    } else {
                        v.finish_tile_drag(cx);
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|v, _: &MouseUpEvent, _, cx| {
                        v.finish_tile_drag(cx);
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|v, _: &MouseUpEvent, _, cx| {
                        v.finish_tile_drag(cx);
                    }),
                )
                .child(
                    div()
                        .id("ws-canvas-scroll")
                        .size_full()
                        .overflow_scroll()
                        .pt(px(top_reserve as f32))
                        .px_4()
                        .pb_4()
                        .child(desk_stage),
                )
                .when(is_edit, |surface| {
                    surface.child(render_floating_edit_pill(
                        view,
                        &displays,
                        active_mon_uuid,
                        pal,
                        cx,
                    ))
                })
                .when_some(
                    super::grid_popover::render_grid_popover(view, &displays, pal, cx),
                    |surface, pop| surface.child(pop),
                )
                .context_menu(move |menu, window, cx| {
                    populate_popup_menu(menu, &bg_entries, bg_weak.clone(), window, cx)
                }),
        )
        .child(bottom_bar)
        .into_any_element()
}

#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    reason = "renders full WindowTileView with AppTint, real app icon, title, fullscreen capsule, and 8 resize handles"
)]
fn render_window_tile(
    view: &WorkspacesView,
    win: &WindowSnapshot,
    disp_frame: Rect,
    disp_vis: Rect,
    disp_uuid: &str,
    inner_w: f64,
    inner_h: f64,
    px_per_pt_x: f64,
    px_per_pt_y: f64,
    px_per_pt: f64,
    is_edit: bool,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> AnyElement {
    let win_id = win.id;
    let selected = view.selected_window_id == Some(win_id);
    let is_fs = win.is_full_screen || matches!(win.placement, SpacePlacement::FullScreen { .. });

    let (rel_x, rel_y, tile_w, tile_h) = if is_fs {
        let pad_x = 6.0_f64.min(inner_w * 0.04);
        let pad_y = 4.0_f64.min(inner_h * 0.04);
        (
            pad_x,
            pad_y,
            (inner_w - pad_x * 2.0).max(48.0),
            (inner_h - pad_y * 2.0).max(36.0),
        )
    } else {
        let rx = ((win.frame.x - disp_frame.x) * px_per_pt_x).clamp(0.0, (inner_w - 48.0).max(0.0));
        let ry = ((win.frame.y - disp_frame.y) * px_per_pt_y).clamp(0.0, (inner_h - 32.0).max(0.0));
        let tw = (win.frame.width * px_per_pt_x).clamp(52.0, (inner_w - rx).max(52.0));
        let th = (win.frame.height * px_per_pt_y).clamp(32.0, (inner_h - ry).max(32.0));
        (rx, ry, tw, th)
    };

    let (fill_color, stroke_color) = app_tint_colors(
        win.app.bundle_id.as_deref(),
        &win.app.name,
        compare_status_for(view.compare.as_ref(), win_id),
        selected,
    );
    let icon_path = view
        .icon_for_app(win.app.bundle_id.as_deref(), &win.app.name)
        .cloned();
    let show_center_icon = tile_h >= 78.0 && tile_w >= 54.0;
    let center_icon_size = (tile_w.min(tile_h) * 0.42).clamp(28.0, 68.0);
    let disp_uuid_owned = disp_uuid.to_owned();

    // Inner clipped card body so the 8 circular handles sit cleanly ON the selection border.
    let mut inner_body = div()
        .relative()
        .size_full()
        .rounded(px(6.0))
        .bg(fill_color)
        .border(px(if selected && is_edit {
            2.5
        } else if is_fs {
            1.75
        } else {
            1.25
        }))
        .border_color(stroke_color)
        .overflow_hidden()
        .p_1p5()
        .child(
            v_flex()
                .gap_0()
                .w_full()
                .child(
                    h_flex()
                        .items_center()
                        .gap_1()
                        .child(icon_path.clone().map_or_else(
                            || {
                                div()
                                    .w(px(13.0))
                                    .h(px(13.0))
                                    .rounded(px(3.0))
                                    .bg(stroke_color.opacity(0.35))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(8.5))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(gpui::white())
                                    .child(app_initial(&win.app.name))
                                    .into_any_element()
                            },
                            |p| {
                                img(p)
                                    .w(px(14.0))
                                    .h(px(14.0))
                                    .rounded(px(3.0))
                                    .flex_shrink_0()
                                    .into_any_element()
                            },
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(11.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(gpui::white())
                                .truncate()
                                .child(win.app.name.clone()),
                        )
                        .when(win.locked, |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .px_1()
                                    .rounded(px(3.0))
                                    .bg(rgba(0xf59e_0b33))
                                    .text_size(px(8.5))
                                    .text_color(rgba(0xfbbf_24ff))
                                    .child(tr!("workspaces.tools.locked_short")),
                            )
                        })
                        .when(win.stage.is_some_and(|s| !s.is_active), |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .px_1()
                                    .rounded(px(3.0))
                                    .bg(rgba(0x0000_0055))
                                    .text_size(px(8.5))
                                    .text_color(gpui::white())
                                    .child(tr!("workspaces.canvas.strip_stage_short")),
                            )
                        }),
                )
                .when_some(win.title.clone(), |col, title| {
                    col.when(tile_h >= 44.0, |c| {
                        c.child(
                            div()
                                .pl(px(18.0))
                                .text_size(px(9.5))
                                .text_color(gpui::white().opacity(0.68))
                                .truncate()
                                .child(title),
                        )
                    })
                }),
        );

    // Large centered real macOS app icon (matches WindowTileView.swift).
    if show_center_icon {
        let icon_el: AnyElement = if let Some(path) = icon_path {
            img(path)
                .w(px(center_icon_size as f32))
                .h(px(center_icon_size as f32))
                .rounded(px((center_icon_size * 0.22) as f32))
                .into_any_element()
        } else {
            div()
                .w(px(center_icon_size as f32))
                .h(px(center_icon_size as f32))
                .rounded(px((center_icon_size * 0.24) as f32))
                .bg(rgba(0x0000_0055))
                .border_1()
                .border_color(stroke_color.opacity(0.6))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px((center_icon_size * 0.48) as f32))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(gpui::white().opacity(0.9))
                .child(app_initial(&win.app.name))
                .into_any_element()
        };
        inner_body = inner_body.child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .p_1p5()
                        .rounded(px(12.0))
                        .bg(rgba(0x0000_0036))
                        .child(icon_el),
                ),
        );
    }

    // Bottom-left `Full screen` label (matches Claude / Code in screenshot).
    if is_fs {
        inner_body = inner_body.child(
            div()
                .absolute()
                .left(px(8.0))
                .bottom(px(6.0))
                .text_size(px(10.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(gpui::white().opacity(0.85))
                .child(tr!("workspaces.canvas.full_screen")),
        );
    }

    let mut tile = div()
        .id(("ws-tile", win_id.as_u128() as usize))
        .absolute()
        .left(px(rel_x as f32))
        .top(px(rel_y as f32))
        .w(px(tile_w as f32))
        .h(px(tile_h as f32))
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                v.begin_tile_drag(
                    win_id,
                    TileDragKind::Move,
                    ev.position,
                    &disp_uuid_owned,
                    disp_vis,
                    px_per_pt,
                    cx,
                );
            }),
        )
        .child(inner_body);

    // All 8 white circular resize handles on the selected non-FS unlocked tile in Edit mode!
    if is_edit && selected && !win.locked && !is_fs {
        let handles: [(&'static str, TileDragKind, f64, f64); 8] = [
            ("nw", TileDragKind::ResizeNW, -4.5, -4.5),
            ("n", TileDragKind::ResizeN, tile_w * 0.5 - 4.5, -4.5),
            ("ne", TileDragKind::ResizeNE, tile_w - 4.5, -4.5),
            ("e", TileDragKind::ResizeE, tile_w - 4.5, tile_h * 0.5 - 4.5),
            ("se", TileDragKind::ResizeSE, tile_w - 4.5, tile_h - 4.5),
            ("s", TileDragKind::ResizeS, tile_w * 0.5 - 4.5, tile_h - 4.5),
            ("sw", TileDragKind::ResizeSW, -4.5, tile_h - 4.5),
            ("w", TileDragKind::ResizeW, -4.5, tile_h * 0.5 - 4.5),
        ];
        for (idx, (_tag, kind, hx, hy)) in handles.into_iter().enumerate() {
            let d_uuid = disp_uuid.to_owned();
            let mut h = div()
                .id(("ws-rh", win_id.as_u128() as usize ^ (idx * 31337)))
                .absolute()
                .left(px(hx as f32))
                .top(px(hy as f32))
                .w(px(9.0))
                .h(px(9.0))
                .rounded(px(999.0))
                .bg(gpui::white())
                .border_1()
                .border_color(rgba(0x5c6b_f0ff))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        v.begin_tile_drag(
                            win_id,
                            kind,
                            ev.position,
                            &d_uuid,
                            disp_vis,
                            px_per_pt,
                            cx,
                        );
                    }),
                );
            h = match kind {
                TileDragKind::ResizeN | TileDragKind::ResizeS => h.cursor_ns_resize(),
                TileDragKind::ResizeE | TileDragKind::ResizeW => h.cursor_ew_resize(),
                TileDragKind::ResizeNW | TileDragKind::ResizeSE => h.cursor_nwse_resize(),
                TileDragKind::ResizeNE | TileDragKind::ResizeSW => h.cursor_nesw_resize(),
                TileDragKind::Move => h.cursor_move(),
            };
            tile = tile.child(h);
        }
    }

    let _ = pal;
    view.attach_tile_menu(tile, win_id, disp_uuid.to_owned(), cx)
        .into_any_element()
}

/// Top-center floating Edit toolbar pill modeled pixel-for-pixel on Windows Manager:
/// `[ Active Monitor ⌄ | Grid | # | Snap | Link | Lock | ••• (Sync / Layout / Auto layout) | + ]`
#[expect(
    clippy::too_many_lines,
    reason = "composes floating edit pill with monitor selector, grid/snap/link/lock toggles, overflow menu, and add-app menu"
)]
fn render_floating_edit_pill(
    view: &WorkspacesView,
    displays: &[DisplayIdentity],
    active_mon_uuid: &str,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> AnyElement {
    let active_mon_name = displays
        .iter()
        .find(|d| d.uuid.eq_ignore_ascii_case(active_mon_uuid))
        .map_or_else(
            || tr!("workspaces.canvas.display").to_string(),
            |d| d.name.clone(),
        );
    let mon_tools = view.effective_tools_for(active_mon_uuid, cx);
    let mon_uuid_grid = active_mon_uuid.to_owned();
    let mon_uuid_pop = active_mon_uuid.to_owned();
    let mon_uuid_mag = active_mon_uuid.to_owned();
    let mon_uuid_link = active_mon_uuid.to_owned();
    let mon_uuid_ovl = active_mon_uuid.to_owned();

    let tool_btn = |id: &'static str, label: String, active: bool, warn: bool| {
        div()
            .id(id)
            .px_2()
            .py_1()
            .rounded(px(999.0))
            .cursor_pointer()
            .bg(if active {
                if warn {
                    rgba(0xf59e_0b33)
                } else {
                    rgba(0x5c6b_f040)
                }
            } else {
                rgba(0x0000_0000)
            })
            .hover(|el| {
                el.bg(if active {
                    rgba(0x5c6b_f055)
                } else {
                    rgba(0x2a2c_38ff)
                })
            })
            .text_size(px(11.5))
            .font_weight(if active {
                gpui::FontWeight::SEMIBOLD
            } else {
                gpui::FontWeight::MEDIUM
            })
            .text_color(if active {
                if warn {
                    rgba(0xfbbf_24ff).into()
                } else {
                    rgba(0x9ea8_ffff).into()
                }
            } else {
                pal.text_muted
            })
            .child(label)
    };

    let sep = || div().w(px(1.0)).h(px(16.0)).bg(rgba(0x3234_40ff));

    let more_ctx = view.menu_context_for(
        Some(active_mon_uuid),
        view.selected_window_id,
        view.selected_profile_id,
        cx,
    );
    let more_entries = menu::build(
        MenuTarget::Monitor {
            display_uuid: active_mon_uuid.to_owned(),
        },
        &more_ctx,
    );
    let more_weak = cx.entity().downgrade();

    let pill = h_flex()
        .px_2()
        .py_1()
        .gap_1()
        .items_center()
        .rounded(px(999.0))
        .bg(rgba(0x1b1c_24f4))
        .border_1()
        .border_color(rgba(0x3436_44ff))
        // Monitor picker trigger
        .child(
            div()
                .id("ws-pill-monitor")
                .px_2p5()
                .py_1()
                .rounded(px(999.0))
                .cursor_pointer()
                .bg(rgba(0x2528_3cff))
                .hover(|el| el.bg(rgba(0x2f33_4dff)))
                .text_size(px(11.5))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgba(0x9ea8_ffff))
                .child(format!("{active_mon_name} ⌄"))
                .on_click(cx.listener(|v, _, _, cx| {
                    let next = !v.show_monitor_menu;
                    v.close_popovers();
                    v.show_monitor_menu = next;
                    cx.notify();
                })),
        )
        .child(sep())
        // Grid toggle
        .child(
            tool_btn("ws-pill-grid", "⊞".to_owned(), mon_tools.grid_enabled, false)
                .tooltip(|window, cx| {
                    gpui_component::tooltip::Tooltip::new(tr!("workspaces.tools.grid_tip"))
                        .build(window, cx)
                })
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.mutate_display_tools(&mon_uuid_grid, |t| t.grid_enabled = !t.grid_enabled, cx);
                })),
        )
        // Grid size / tools popover
        .child(
            tool_btn(
                "ws-pill-grid-size",
                grid_button_label(&mon_tools),
                view.grid_popover_display
                    .as_deref()
                    .is_some_and(|u| u.eq_ignore_ascii_case(&mon_uuid_pop)),
                false,
            )
            .tooltip(|window, cx| {
                gpui_component::tooltip::Tooltip::new(tr!("workspaces.tools.header_grid_tip"))
                    .build(window, cx)
            })
            .on_click(cx.listener(move |v, _, _, cx| {
                let already_open = v
                    .grid_popover_display
                    .as_deref()
                    .is_some_and(|u| u.eq_ignore_ascii_case(&mon_uuid_pop));
                v.close_popovers();
                if !already_open {
                    v.grid_popover_display = Some(mon_uuid_pop.clone());
                }
                cx.notify();
            })),
        )
        // Magnetic snap toggle
        .child(
            tool_btn(
                "ws-pill-snap",
                tr!("workspaces.canvas.snap").to_string(),
                mon_tools.magnet_enabled,
                false,
            )
            .tooltip(|window, cx| {
                gpui_component::tooltip::Tooltip::new(tr!("workspaces.tools.magnet_tip"))
                    .build(window, cx)
            })
            .on_click(cx.listener(move |v, _, _, cx| {
                v.mutate_display_tools(&mon_uuid_mag, |t| t.magnet_enabled = !t.magnet_enabled, cx);
            })),
        )
        // Linked resize toggle
        .child(
            tool_btn(
                "ws-pill-link",
                tr!("workspaces.canvas.link").to_string(),
                mon_tools.link_enabled,
                false,
            )
            .tooltip(|window, cx| {
                gpui_component::tooltip::Tooltip::new(tr!("workspaces.tools.link_tip"))
                    .build(window, cx)
            })
            .on_click(cx.listener(move |v, _, _, cx| {
                v.mutate_display_tools(&mon_uuid_link, |t| t.link_enabled = !t.link_enabled, cx);
            })),
        )
        // Overlap lock toggle
        .child(
            tool_btn(
                "ws-pill-overlap",
                tr!("workspaces.tools.overlap_lock").to_string(),
                mon_tools.overlap_lock,
                false,
            )
            .tooltip(|window, cx| {
                gpui_component::tooltip::Tooltip::new(tr!("workspaces.tools.overlap_lock_tip"))
                    .build(window, cx)
            })
            .on_click(cx.listener(move |v, _, _, cx| {
                v.mutate_display_tools(&mon_uuid_ovl, |t| t.overlap_lock = !t.overlap_lock, cx);
            })),
        )
        .child(sep())
        // Overflow actions menu (single Monitor menu model)
        .child(
            Button::new("ws-pill-more")
                .ghost()
                .xsmall()
                .label("•••")
                .dropdown_menu(move |menu, window, cx| {
                    populate_popup_menu(menu, &more_entries, more_weak.clone(), window, cx)
                }),
        )
        // Add app button (+)
        .child(
            tool_btn("ws-pill-add", "+".to_owned(), view.show_add_app_menu, false).on_click(
                cx.listener(|v, _, _, cx| v.toggle_add_app_menu(cx)),
            ),
        );

    let pop_row = |id: (&'static str, usize), label: String| {
        div()
            .id(id)
            .w_full()
            .px_2p5()
            .py_1()
            .rounded(px(6.0))
            .cursor_pointer()
            .hover(|el| el.bg(rgba(0x5c6b_f044)))
            .text_size(px(12.0))
            .text_color(pal.text_primary)
            .child(label)
    };

    v_flex()
        .absolute()
        .left_0()
        .right_0()
        .top(px(10.0))
        .items_center()
        .gap_1p5()
        .child(pill)
        // Monitor picker popover
        .when(view.show_monitor_menu, |col| {
            let mut pop = v_flex()
                .w(px(230.0))
                .p_1p5()
                .gap_0p5()
                .rounded(px(10.0))
                .bg(rgba(0x1c1d_25fa))
                .border_1()
                .border_color(rgba(0x3638_46ff));
            for (di, d) in displays.iter().enumerate() {
                let uuid = d.uuid.clone();
                let active = d.uuid.eq_ignore_ascii_case(active_mon_uuid);
                let label = if d.is_main {
                    format!("★ {} ({:.0}×{:.0})", d.name, d.frame.width, d.frame.height)
                } else {
                    format!("{} ({:.0}×{:.0})", d.name, d.frame.width, d.frame.height)
                };
                pop = pop.child(
                    pop_row(("ws-pick-mon", di), label)
                        .when(active, |el| el.bg(rgba(0x5c6b_f033)))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.active_monitor_uuid = Some(uuid.clone());
                            v.close_popovers();
                            cx.notify();
                        })),
                );
            }
            col.child(pop)
        })
        // `+` Quick Add Running App popover (adds directly to active monitor + Space!)
        .when(view.show_add_app_menu, |col| {
            let mut running: BTreeMap<String, Option<String>> = BTreeMap::new();
            for lw in &view.live_windows {
                running
                    .entry(lw.app.name.clone())
                    .or_insert_with(|| lw.app.bundle_id.clone());
            }
            let mut pop = v_flex()
                .id("ws-add-app-pop")
                .w(px(260.0))
                .max_h(px(420.0))
                .overflow_y_scroll()
                .p_1p5()
                .gap_0p5()
                .rounded(px(10.0))
                .bg(rgba(0x1c1d_25fa))
                .border_1()
                .border_color(rgba(0x3638_46ff))
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .text_size(px(10.5))
                        .text_color(pal.text_muted)
                        .child(tr!("workspaces.canvas.add_window_to", monitor => active_mon_name.clone())),
                )
                .child(
                    div()
                        .px_1()
                        .pb_1()
                        .child(Input::new(&view.add_app_search).small()),
                );
            let query = view.add_app_search.read(cx).value().trim().to_lowercase();
            if running.is_empty() {
                pop = pop.child(
                    div()
                        .px_2()
                        .py_1()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(tr!("workspaces.canvas.no_running_apps")),
                );
            } else {
                for (ai, (app_name, bundle_id)) in running.into_iter().enumerate() {
                    let icon = view
                        .icon_for_app(bundle_id.as_deref(), &app_name)
                        .cloned();
                    let name_click = app_name.clone();
                    pop = pop.child(
                        h_flex()
                            .id(("ws-quick-add", ai))
                            .w_full()
                            .px_2()
                            .py_1()
                            .gap_2()
                            .items_center()
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .hover(|el| el.bg(rgba(0x5c6b_f044)))
                            .on_click(cx.listener(move |v, _, _, cx| {
                                v.add_planned_window(name_click.clone(), bundle_id.clone(), None, cx);
                            }))
                            .when_some(icon, |r, p| {
                                r.child(img(p).w(px(16.0)).h(px(16.0)).rounded(px(3.0)))
                            })
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(pal.text_primary)
                                    .truncate()
                                    .child(app_name),
                            ),
                    );
                }
            }
            pop = pop.child(
                div()
                    .px_2()
                    .pt_2()
                    .pb_1()
                    .text_size(px(10.5))
                    .text_color(pal.text_muted)
                    .child(tr!("workspaces.canvas.installed")),
            );
            match view.installed_apps.as_ref() {
                None => {
                    pop = pop.child(
                        div()
                            .px_2()
                            .py_1()
                            .text_caption()
                            .text_color(pal.text_muted)
                            .child(tr!("workspaces.canvas.scanning_apps")),
                    );
                }
                Some(apps) => {
                    let matches: Vec<&InstalledApp> = apps
                        .iter()
                        .filter(|app| query.is_empty() || app.name.to_lowercase().contains(&query))
                        .collect();
                    if matches.is_empty() {
                        pop = pop.child(
                            div()
                                .px_2()
                                .py_1()
                                .text_caption()
                                .text_color(pal.text_muted)
                                .child(tr!("workspaces.canvas.no_installed_match")),
                        );
                    }
                    for (ii, app) in matches.iter().take(INSTALLED_LIST_LIMIT).enumerate() {
                        let name = app.name.clone();
                        let path = app.path.to_string_lossy().into_owned();
                        let bundle_id = app.bundle_id.clone();
                        pop = pop.child(
                            h_flex()
                                .id(("ws-installed-add", ii))
                                .w_full()
                                .px_2()
                                .py_1()
                                .rounded(px(6.0))
                                .cursor_pointer()
                                .hover(|el| el.bg(rgba(0x5c6b_f044)))
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    v.add_planned_window(
                                        name.clone(),
                                        bundle_id.clone(),
                                        Some(path.clone()),
                                        cx,
                                    );
                                }))
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(pal.text_primary)
                                        .truncate()
                                        .child(app.name.clone()),
                                ),
                        );
                    }
                    if matches.len() > INSTALLED_LIST_LIMIT {
                        pop = pop.child(
                            div()
                                .px_2()
                                .py_1()
                                .text_caption()
                                .text_color(pal.text_muted)
                                .child(tr!(
                                    "workspaces.canvas.more_items",
                                    count => (matches.len() - INSTALLED_LIST_LIMIT).to_string()
                                )),
                        );
                    }
                }
            }
            pop = pop.child(
                div().px_1().pt_1().child(
                    Button::new("ws-add-app-from-disk")
                        .outline()
                        .small()
                        .w_full()
                        .label(tr!("workspaces.canvas.add_from_disk"))
                        .on_click(cx.listener(|_, _, _, cx| WorkspacesView::pick_app_from_disk(cx))),
                ),
            );
            col.child(pop)
        })
        .into_any_element()
}

/// Cap on installed-app rows shown in the Add App popover; the search narrows the rest.
const INSTALLED_LIST_LIMIT: usize = 60;

/// Bottom status bar matching Windows Manager:
/// Left: `⊞ No place on a Space: [icon] "Title"` chips (or concise tip)
/// Right: Zoom pill `( − 100% + Fit )`
#[expect(
    clippy::too_many_lines,
    reason = "composes unplaced-window chips and zoom controls in one status bar"
)]
fn render_bottom_status_bar(
    view: &WorkspacesView,
    unplaced: &[&WindowSnapshot],
    is_edit: bool,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> AnyElement {
    let mut left_strip = h_flex()
        .flex_1()
        .min_w_0()
        .gap_1p5()
        .items_center()
        .overflow_hidden();

    if unplaced.is_empty() {
        left_strip = left_strip.child(div().text_size(px(11.0)).text_color(pal.text_muted).child(
            if is_edit {
                tr!("workspaces.canvas.hint_drag")
            } else {
                tr!("workspaces.canvas.hint_inspect")
            },
        ));
    } else {
        left_strip = left_strip.child(
            div()
                .text_size(px(11.0))
                .text_color(pal.text_muted)
                .child(tr!("workspaces.canvas.unplaced")),
        );
        for (ui, w) in unplaced.iter().take(5).enumerate() {
            let wid = w.id;
            let icon = view
                .icon_for_app(w.app.bundle_id.as_deref(), &w.app.name)
                .cloned();
            let chip_label = match &w.title {
                Some(t) if !t.is_empty() => format!("{} \"{}\"", w.app.name, t),
                _ => w.app.name.clone(),
            };
            left_strip = left_strip.child(
                h_flex()
                    .id(("ws-unplaced", ui))
                    .px_2()
                    .py_0p5()
                    .gap_1()
                    .items_center()
                    .rounded(px(5.0))
                    .bg(rgba(0x1638_38cc))
                    .border_1()
                    .border_color(rgba(0x2fa8_a0aa))
                    .cursor_pointer()
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.assign_window_to_desktop_1(wid, cx);
                    }))
                    .when_some(icon, |r, p| {
                        r.child(img(p).w(px(12.0)).h(px(12.0)).rounded(px(2.0)))
                    })
                    .child(
                        div()
                            .max_w(px(180.0))
                            .text_size(px(10.5))
                            .text_color(gpui::white().opacity(0.9))
                            .truncate()
                            .child(chip_label),
                    ),
            );
        }
    }

    let zoom_pill = h_flex()
        .px_2()
        .py_0p5()
        .gap_1()
        .items_center()
        .rounded(px(999.0))
        .bg(rgba(0x1c1d_25ff))
        .border_1()
        .border_color(rgba(0x3234_40ff))
        .child(
            Button::new("ws-zoom-out")
                .ghost()
                .xsmall()
                .label("−")
                .on_click(cx.listener(|v, _, _, cx| {
                    v.zoom = (v.zoom - 0.15).clamp(0.5, 2.0);
                    cx.notify();
                })),
        )
        .child(
            div()
                .id("ws-zoom-reset")
                .min_w(px(40.0))
                .text_center()
                .cursor_pointer()
                .text_size(px(11.0))
                .text_color(pal.text_primary)
                .child(format!("{:.0}%", view.zoom * 100.0))
                .on_click(cx.listener(|v, _, _, cx| {
                    v.zoom = 1.0;
                    cx.notify();
                })),
        )
        .child(
            Button::new("ws-zoom-in")
                .ghost()
                .xsmall()
                .label("+")
                .on_click(cx.listener(|v, _, _, cx| {
                    v.zoom = (v.zoom + 0.15).clamp(0.5, 2.0);
                    cx.notify();
                })),
        );

    h_flex()
        .w_full()
        .h(px(36.0))
        .px_3()
        .gap_2()
        .items_center()
        .justify_between()
        .bg(rgba(0x1112_18ff))
        .border_t_1()
        .border_color(pal.border)
        .child(left_strip)
        .when(view.show_legend, |bar| {
            bar.child(
                div()
                    .px_2()
                    .py_0p5()
                    .rounded(px(4.0))
                    .bg(rgba(0x1c1d_25ff))
                    .text_size(px(10.0))
                    .text_color(pal.text_muted)
                    .child(tr!("workspaces.menu.legend_summary")),
            )
        })
        .child(zoom_pill)
        .into_any_element()
}

/// Compute exact physical desk coordinates for every monitor (landscape, stacked,
/// and vertical/portrait monitors), matching `ProfileMapLayout.swift`.
fn compute_physical_desk_layout(
    displays: &[DisplayIdentity],
    avail_w: f64,
    avail_h: f64,
    zoom: f64,
) -> (Vec<PlacedMonitor>, f64, f64) {
    const HALF_GAP: f64 = 7.0;
    const TOUCH_TOL: f64 = 6.0;
    if displays.is_empty() {
        return (Vec::new(), avail_w, avail_h);
    }
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for d in displays {
        min_x = min_x.min(d.frame.x);
        min_y = min_y.min(d.frame.y);
        max_x = max_x.max(d.frame.x + d.frame.width);
        max_y = max_y.max(d.frame.y + d.frame.height);
    }
    let union_w = (max_x - min_x).max(1.0);
    let union_h = (max_y - min_y).max(1.0);
    let fit_scale = ((avail_w / union_w).min(avail_h / union_h)).clamp(0.08, 0.85);
    let scale = fit_scale * zoom.clamp(0.5, 2.0);

    let total_w = union_w * scale;
    let total_h = union_h * scale;
    let stage_w = total_w.max(avail_w);
    let stage_h = total_h.max(avail_h);
    let offset_x = ((stage_w - total_w) * 0.5).max(0.0);
    let offset_y = ((stage_h - total_h) * 0.5).max(0.0);

    let raw: Vec<PlacedMonitor> = displays
        .iter()
        .map(|d| PlacedMonitor {
            x: offset_x + (d.frame.x - min_x) * scale,
            y: offset_y + (d.frame.y - min_y) * scale,
            w: (d.frame.width * scale).max(150.0),
            h: (d.frame.height * scale).max(140.0),
        })
        .collect();

    // Inset edges that touch another monitor by 7px so adjacent monitors keep a clean 14px gap.
    let mut gapped = raw.clone();
    for (i, a) in raw.iter().enumerate() {
        let mut l = a.x;
        let mut t = a.y;
        let mut r = a.x + a.w;
        let mut b = a.y + a.h;
        for (j, other) in raw.iter().enumerate() {
            if i == j {
                continue;
            }
            let ol = other.x;
            let ot = other.y;
            let or = other.x + other.w;
            let ob = other.y + other.h;
            let y_overlap = (b.min(ob) - t.max(ot)) > 10.0;
            let x_overlap = (r.min(or) - l.max(ol)) > 10.0;
            if y_overlap && (r - ol).abs() <= TOUCH_TOL {
                r -= HALF_GAP;
            }
            if y_overlap && (l - or).abs() <= TOUCH_TOL {
                l += HALF_GAP;
            }
            if x_overlap && (b - ot).abs() <= TOUCH_TOL {
                b -= HALF_GAP;
            }
            if x_overlap && (t - ob).abs() <= TOUCH_TOL {
                t += HALF_GAP;
            }
        }
        gapped[i] = PlacedMonitor {
            x: l,
            y: t,
            w: (r - l).max(140.0),
            h: (b - t).max(130.0),
        };
    }

    (gapped, stage_w, stage_h)
}

/// Build the Space Strip entries for `disp` in exact Mission Control order,
/// producing miniature window outlines for Desktop chips (`D1`, `D2`, …) and
/// individual `[icon] AppName` chips for every Full-Screen Space!
fn build_space_strip_entries(
    profile: &WorkspaceProfile,
    disp: &DisplayIdentity,
    disp_windows: &[&WindowSnapshot],
) -> Vec<SpaceStripEntry> {
    let mut entries: Vec<SpaceStripEntry> = Vec::new();
    let mut seen_desktops: BTreeSet<u32> = BTreeSet::new();
    let mut seen_fs_pos: BTreeSet<u32> = BTreeSet::new();

    // First walk saved `profile.spaces` in Mission Control order.
    let mut saved_spaces: Vec<_> = profile
        .spaces
        .iter()
        .filter(|s| s.display_uuid.eq_ignore_ascii_case(&disp.uuid))
        .collect();
    saved_spaces.sort_by_key(|s| s.position);

    for sp in saved_spaces {
        match sp.kind {
            SavedSpaceKind::Desktop => {
                let num = sp.desktop_number.unwrap_or(1);
                if seen_desktops.insert(num) {
                    entries.push(SpaceStripEntry {
                        position: sp.position,
                        selection: SpaceSelection::Desktop(num),
                        label: format!("D{num}"),
                        icon_bundle: None,
                        icon_app: String::new(),
                        desktop_windows: desktop_mini_outlines(disp, disp_windows, num),
                    });
                }
            }
            SavedSpaceKind::FullScreen => {
                let fs_win = disp_windows.iter().copied().find(|w| {
                    matches!(w.placement, SpacePlacement::FullScreen { position } if position == sp.position)
                });
                if let Some(w) = fs_win
                    && seen_fs_pos.insert(sp.position)
                {
                    entries.push(SpaceStripEntry {
                        position: sp.position,
                        selection: SpaceSelection::FullScreen(sp.position),
                        label: w.app.name.clone(),
                        icon_bundle: w.app.bundle_id.clone(),
                        icon_app: w.app.name.clone(),
                        desktop_windows: Vec::new(),
                    });
                }
            }
            SavedSpaceKind::Other => {}
        }
    }

    // Add any Desktop or FullScreen spaces present on windows that weren't in `profile.spaces`.
    for w in disp_windows {
        match w.placement {
            SpacePlacement::Desktop { number } => {
                if seen_desktops.insert(number) {
                    entries.push(SpaceStripEntry {
                        position: number,
                        selection: SpaceSelection::Desktop(number),
                        label: format!("D{number}"),
                        icon_bundle: None,
                        icon_app: String::new(),
                        desktop_windows: desktop_mini_outlines(disp, disp_windows, number),
                    });
                }
            }
            SpacePlacement::FullScreen { position } => {
                if seen_fs_pos.insert(position) {
                    entries.push(SpaceStripEntry {
                        position,
                        selection: SpaceSelection::FullScreen(position),
                        label: w.app.name.clone(),
                        icon_bundle: w.app.bundle_id.clone(),
                        icon_app: w.app.name.clone(),
                        desktop_windows: Vec::new(),
                    });
                }
            }
            SpacePlacement::AllDesktops | SpacePlacement::Unknown => {}
        }
    }

    if entries.is_empty() {
        entries.push(SpaceStripEntry {
            position: 0,
            selection: SpaceSelection::Desktop(1),
            label: "D1".to_owned(),
            icon_bundle: None,
            icon_app: String::new(),
            desktop_windows: desktop_mini_outlines(disp, disp_windows, 1),
        });
    }

    entries.sort_by_key(|e| e.position);
    entries
}

fn desktop_mini_outlines(
    disp: &DisplayIdentity,
    disp_windows: &[&WindowSnapshot],
    desk_num: u32,
) -> Vec<(f64, f64, f64, f64, Hsla)> {
    let df = disp.frame;
    let dw = df.width.max(1.0);
    let dh = df.height.max(1.0);
    disp_windows
        .iter()
        .filter(|w| {
            matches!(w.placement, SpacePlacement::Desktop { number } if number == desk_num)
                || matches!(w.placement, SpacePlacement::AllDesktops)
        })
        .take(10)
        .map(|w| {
            let rx = ((w.frame.x - df.x) / dw).clamp(0.03, 0.85);
            let ry = ((w.frame.y - df.y) / dh).clamp(0.06, 0.78);
            let rw = (w.frame.width / dw).clamp(0.12, 1.0 - rx - 0.03);
            let rh = (w.frame.height / dh).clamp(0.16, 1.0 - ry - 0.06);
            let (_, stroke) = app_tint_colors(w.app.bundle_id.as_deref(), &w.app.name, None, false);
            (rx, ry, rw, rh, stroke.opacity(0.85))
        })
        .collect()
}

fn default_space_selection(
    entries: &[SpaceStripEntry],
    disp_windows: &[&WindowSnapshot],
) -> SpaceSelection {
    // Prefer a populated Desktop 1 first; if Desktop 1 is empty, pick the first populated
    // Full-Screen Space (matching Windows Manager showing Claude on Built-in and Code on PA248QV!).
    if disp_windows.iter().any(|w| {
        matches!(
            w.placement,
            SpacePlacement::Desktop { number: 1 } | SpacePlacement::AllDesktops
        )
    }) {
        return SpaceSelection::Desktop(1);
    }
    if let Some(first_fs) = entries
        .iter()
        .find(|e| matches!(e.selection, SpaceSelection::FullScreen(_)))
    {
        return first_fs.selection;
    }
    entries
        .first()
        .map_or(SpaceSelection::Desktop(1), |e| e.selection)
}

fn matches_space_selection(win: &WindowSnapshot, sel: SpaceSelection) -> bool {
    match sel {
        SpaceSelection::Desktop(n) => {
            matches!(win.placement, SpacePlacement::Desktop { number } if number == n)
                || matches!(win.placement, SpacePlacement::AllDesktops)
        }
        SpaceSelection::FullScreen(pos) => {
            matches!(win.placement, SpacePlacement::FullScreen { position } if position == pos)
        }
    }
}

/// Windows Manager `AppTint` palette:
/// - Terminal apps -> Warm Amber (`#f59e0b`)
/// - All other apps -> deterministic Indigo (`#6373e8`) or Teal (`#38b2ac`) via FNV-1a hash
pub(super) fn app_tint_colors(
    bundle_id: Option<&str>,
    app_name: &str,
    compare: Option<WindowCompareStatus>,
    selected: bool,
) -> (Hsla, Hsla) {
    if let Some(status) = compare {
        return match status {
            WindowCompareStatus::Matched => (rgba(0x1433_24dd).into(), rgba(0x22c5_5eff).into()),
            WindowCompareStatus::Moved => (rgba(0x3a2e_12dd).into(), rgba(0xf59e_0bff).into()),
            WindowCompareStatus::Missing | WindowCompareStatus::MissingDesktop => {
                (rgba(0x3b18_1cdd).into(), rgba(0xef44_44ff).into())
            }
        };
    }

    let (fill, stroke) = openlogi_ui::color::workspace_tile_tint(bundle_id, app_name);
    if selected {
        (fill, rgba(0x7c8c_ffff).into())
    } else {
        (fill, stroke)
    }
}

fn app_initial(name: &str) -> String {
    name.chars()
        .next()
        .map_or_else(|| "?".to_owned(), |c| c.to_ascii_uppercase().to_string())
}

fn render_empty_canvas(pal: &Palette, cx: &mut Context<WorkspacesView>) -> impl IntoElement {
    v_flex()
        .flex_1()
        .size_full()
        .items_center()
        .justify_center()
        .gap_3()
        .bg(rgba(0x090a_0eff))
        .child(
            div()
                .text_body()
                .child(tr!("workspaces.canvas.empty_title")),
        )
        .child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("workspaces.canvas.empty_body")),
        )
        .child(
            h_flex()
                .gap_2()
                .child(
                    Button::new("ws-empty-capture")
                        .primary()
                        .small()
                        .label(tr!("workspaces.canvas.empty_capture"))
                        .on_click(cx.listener(|v, _, _, cx| v.capture_current(cx))),
                )
                .child(
                    Button::new("ws-empty-import")
                        .outline()
                        .small()
                        .label(tr!("workspaces.canvas.empty_import"))
                        .on_click(cx.listener(|v, _, _, cx| v.import_legacy(cx))),
                ),
        )
}

pub(super) fn effective_displays(
    profile: &WorkspaceProfile,
    live: &[DisplayIdentity],
) -> Vec<DisplayIdentity> {
    if !profile.displays.is_empty() {
        return profile.displays.clone();
    }
    if !live.is_empty() {
        return live.to_vec();
    }
    vec![DisplayIdentity {
        uuid: "primary".to_owned(),
        name: "Built-in Retina Display".to_owned(),
        frame: Rect::new(0.0, 0.0, 1440.0, 900.0),
        visible_frame: Rect::new(0.0, 25.0, 1440.0, 875.0),
        scale: 2.0,
        is_main: true,
        vendor_id: 0,
        model_id: 0,
        serial: 0,
        is_built_in: true,
    }]
}

fn compare_status_for(
    report: Option<&WorkspaceCompareReport>,
    win_id: Uuid,
) -> Option<WindowCompareStatus> {
    report?
        .windows
        .iter()
        .find(|e| e.snapshot_id == win_id)
        .map(|e| e.status)
}
