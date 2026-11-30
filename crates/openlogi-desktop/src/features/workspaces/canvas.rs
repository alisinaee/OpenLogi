//! Interactive multi-display Workspace Studio canvas modeled on Windows Manager:
//! - Proportional monitor cards with INSIDE header (`★ Display · Desktop 1`)
//!   and INSIDE bottom Space Strip (`D1`, `D2`, …, `FS`, `All`), defaulting to `D1`
//! - Color-coded translucent window tiles clipped strictly inside their display
//! - Direct mouse drag-to-move and corner/edge resize handles in Edit mode
//! - Floating bottom-left Edit hint pill and bottom-right Zoom pill
//! - Step-by-step Restore Preview view when Preview is active

use std::collections::BTreeSet;

use gpui::{
    Context, Hsla, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
    div, prelude::FluentBuilder as _, px, rgba,
};
use gpui_component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use openlogi_workspaces_core::model::{DisplayIdentity, Rect, SpacePlacement};
use openlogi_workspaces_core::profile::{WindowSnapshot, WorkspaceProfile};
use openlogi_workspaces_core::restore::RestorePlan;
use openlogi_workspaces_core::wire::{WindowCompareStatus, WorkspaceCompareReport};
use uuid::Uuid;

use super::{StudioMode, TileDragKind, WorkspacesView};
use crate::ui::theme::{Palette, Typography as _};

/// Sentinel value in `active_space_by_display` meaning "show every Space on this display".
pub(super) const SPACE_FILTER_ALL: u32 = 0;
/// Sentinel value meaning "show only Full Screen windows on this display".
pub(super) const SPACE_FILTER_FULLSCREEN: u32 = u32::MAX;

pub(super) fn render_canvas(
    view: &WorkspacesView,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    if let Some(plan) = view.preview_plan.as_ref() {
        return render_preview_plan(plan, pal, cx).into_any_element();
    }

    let Some(profile) = view.active_profile() else {
        return render_empty_canvas(pal, cx).into_any_element();
    };

    let displays = effective_displays(profile, &view.live_displays);
    let is_edit = view.mode == StudioMode::Edit;

    // Fit displays side-by-side cleanly inside the central viewport at the user's zoom.
    let mut monitors_row = h_flex()
        .gap_4()
        .items_start()
        .justify_center()
        .flex_wrap()
        .w_full();

    // Base monitor card width scales cleanly with display count and zoom.
    let base_card_w = match displays.len() {
        0 | 1 => 680.0,
        2 => 440.0,
        _ => 340.0,
    } * view.zoom;

    for (disp_idx, disp) in displays.iter().enumerate() {
        let disp_windows: Vec<&WindowSnapshot> = profile
            .windows
            .iter()
            .filter(|w| w.display_uuid.eq_ignore_ascii_case(&disp.uuid))
            .collect();

        // Collect desktop numbers present on this display.
        let mut desktops: BTreeSet<u32> = BTreeSet::new();
        let mut has_fs = false;
        for w in &disp_windows {
            match w.placement {
                SpacePlacement::Desktop { number } => {
                    desktops.insert(number);
                }
                SpacePlacement::FullScreen { .. } => {
                    has_fs = true;
                }
                _ => {}
            }
        }
        if desktops.is_empty() {
            desktops.insert(1);
        }

        // Default to Desktop 1 (like Windows Manager) if it has windows; otherwise All.
        let default_filter = if disp_windows.iter().any(|w| {
            matches!(
                w.placement,
                SpacePlacement::Desktop { number: 1 } | SpacePlacement::AllDesktops
            )
        }) {
            1
        } else {
            SPACE_FILTER_ALL
        };
        let active_filter = view
            .active_space_by_display
            .get(&disp.uuid)
            .copied()
            .unwrap_or(default_filter);

        let visible_windows: Vec<&WindowSnapshot> = disp_windows
            .iter()
            .copied()
            .filter(|w| matches_space_filter(w.placement, active_filter))
            .collect();

        let aspect = if disp.frame.width > 0.0 && disp.frame.height > 0.0 {
            (disp.frame.height / disp.frame.width).clamp(0.45, 0.95)
        } else {
            0.625
        };
        let inner_w = base_card_w;
        let inner_h = (inner_w * aspect).max(170.0);
        let px_per_pt = inner_w / disp.frame.width.max(1.0);
        let disp_vis = disp.visible_frame;
        let disp_frame = disp.frame;

        let active_space_label = match active_filter {
            SPACE_FILTER_ALL => "All Spaces".to_owned(),
            SPACE_FILTER_FULLSCREEN => "Full Screen".to_owned(),
            n => format!("Desktop {n}"),
        };

        let is_primary = disp.is_main || disp_idx == 0;
        let header_title = if is_primary {
            format!("★ {} · {}", disp.name, active_space_label)
        } else {
            format!("{} · {}", disp.name, active_space_label)
        };

        // Center display viewport holding strictly clipped proportional window tiles.
        let mut viewport = div()
            .relative()
            .w(px(inner_w as f32))
            .h(px(inner_h as f32))
            .bg(rgba(0x0d0d_12ff))
            .overflow_hidden();

        if visible_windows.is_empty() {
            viewport = viewport.flex().items_center().justify_center().child(
                div()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child("No windows on this Space"),
            );
        } else {
            for win in &visible_windows {
                let win_id = win.id;
                let selected = view.selected_window_id == Some(win_id);
                let rel_x = ((win.frame.x - disp_frame.x) * px_per_pt)
                    .clamp(0.0, (inner_w - 48.0).max(0.0));
                let rel_y = ((win.frame.y - disp_frame.y) * px_per_pt)
                    .clamp(0.0, (inner_h - 32.0).max(0.0));
                let tile_w = (win.frame.width * px_per_pt).clamp(64.0, (inner_w - rel_x).max(64.0));
                let tile_h =
                    (win.frame.height * px_per_pt).clamp(36.0, (inner_h - rel_y).max(36.0));

                let (fill_color, stroke_color) = tile_palette_for_window(
                    &win.app.name,
                    compare_status_for(view.compare.as_ref(), win_id),
                    selected,
                );
                let badge = space_badge(win.placement);

                let mut tile = div()
                    .id(("ws-tile", win_id.as_u128() as usize))
                    .absolute()
                    .left(px(rel_x as f32))
                    .top(px(rel_y as f32))
                    .w(px(tile_w as f32))
                    .h(px(tile_h as f32))
                    .rounded(px(6.0))
                    .border_2()
                    .border_color(stroke_color)
                    .bg(fill_color)
                    .p_1p5()
                    .cursor_pointer()
                    .overflow_hidden()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            v.begin_tile_drag(
                                win_id,
                                TileDragKind::Move,
                                ev.position,
                                disp_vis,
                                px_per_pt,
                                cx,
                            );
                        }),
                    )
                    .child(
                        v_flex()
                            .gap_0p5()
                            .w_full()
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_caption()
                                            .text_color(pal.text_primary)
                                            .truncate()
                                            .child(win.app.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .px_1()
                                            .rounded(px(3.0))
                                            .bg(rgba(0x0000_0055))
                                            .text_caption()
                                            .text_color(pal.text_muted)
                                            .child(badge),
                                    ),
                            )
                            .when_some(win.title.clone(), |col, t| {
                                col.when(tile_h >= 48.0, |c| {
                                    c.child(
                                        div()
                                            .text_caption()
                                            .text_color(pal.text_muted)
                                            .truncate()
                                            .child(t),
                                    )
                                })
                            }),
                    );

                // Direct mouse resize handles on the selected tile in Edit mode.
                if is_edit && selected {
                    let handle_color: Hsla = rgba(0xffff_ffff).into();
                    let handle_border: Hsla = rgba(0x5566_e6ff).into();
                    // Right edge handle
                    tile = tile.child(
                        div()
                            .id(("ws-rh-r", win_id.as_u128() as usize))
                            .absolute()
                            .right(px(0.0))
                            .top(px(((tile_h - 14.0) * 0.5).max(2.0) as f32))
                            .w(px(7.0))
                            .h(px(14.0))
                            .rounded(px(2.0))
                            .bg(handle_color)
                            .border_1()
                            .border_color(handle_border)
                            .cursor_ew_resize()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    v.begin_tile_drag(
                                        win_id,
                                        TileDragKind::ResizeRight,
                                        ev.position,
                                        disp_vis,
                                        px_per_pt,
                                        cx,
                                    );
                                }),
                            ),
                    );
                    // Bottom edge handle
                    tile = tile.child(
                        div()
                            .id(("ws-rh-b", win_id.as_u128() as usize))
                            .absolute()
                            .bottom(px(0.0))
                            .left(px(((tile_w - 14.0) * 0.5).max(2.0) as f32))
                            .w(px(14.0))
                            .h(px(7.0))
                            .rounded(px(2.0))
                            .bg(handle_color)
                            .border_1()
                            .border_color(handle_border)
                            .cursor_ns_resize()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    v.begin_tile_drag(
                                        win_id,
                                        TileDragKind::ResizeBottom,
                                        ev.position,
                                        disp_vis,
                                        px_per_pt,
                                        cx,
                                    );
                                }),
                            ),
                    );
                    // Bottom-right corner handle
                    tile = tile.child(
                        div()
                            .id(("ws-rh-br", win_id.as_u128() as usize))
                            .absolute()
                            .right(px(0.0))
                            .bottom(px(0.0))
                            .w(px(10.0))
                            .h(px(10.0))
                            .rounded(px(2.0))
                            .bg(handle_color)
                            .border_1()
                            .border_color(handle_border)
                            .cursor_nwse_resize()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    v.begin_tile_drag(
                                        win_id,
                                        TileDragKind::ResizeBottomRight,
                                        ev.position,
                                        disp_vis,
                                        px_per_pt,
                                        cx,
                                    );
                                }),
                            ),
                    );
                }

                viewport = viewport.child(tile);
            }
        }

        // Bottom Space Strip INSIDE the monitor frame (matching Windows Manager).
        let mut space_strip = h_flex()
            .w_full()
            .px_2()
            .py_1p5()
            .gap_1()
            .bg(rgba(0x1414_1aff))
            .border_t_1()
            .border_color(pal.border);

        for desk_num in &desktops {
            let d_num = *desk_num;
            let count = disp_windows
                .iter()
                .filter(|w| {
                    matches!(
                        w.placement,
                        SpacePlacement::Desktop { number } if number == d_num
                    )
                })
                .count();
            let active = active_filter == d_num;
            let disp_key = disp.uuid.clone();
            space_strip = space_strip.child(space_chip(
                ("sp-d", disp_idx * 100 + d_num as usize),
                format!("D{d_num} ({count})"),
                active,
                pal,
                cx.listener(move |v, _, _, cx| {
                    v.active_space_by_display.insert(disp_key.clone(), d_num);
                    cx.notify();
                }),
            ));
        }
        if has_fs {
            let count = disp_windows
                .iter()
                .filter(|w| matches!(w.placement, SpacePlacement::FullScreen { .. }))
                .count();
            let active = active_filter == SPACE_FILTER_FULLSCREEN;
            let disp_key = disp.uuid.clone();
            space_strip = space_strip.child(space_chip(
                ("sp-fs", disp_idx),
                format!("FS ({count})"),
                active,
                pal,
                cx.listener(move |v, _, _, cx| {
                    v.active_space_by_display
                        .insert(disp_key.clone(), SPACE_FILTER_FULLSCREEN);
                    cx.notify();
                }),
            ));
        }
        {
            let active = active_filter == SPACE_FILTER_ALL;
            let disp_key = disp.uuid.clone();
            space_strip = space_strip.child(space_chip(
                ("sp-all", disp_idx),
                format!("All ({})", disp_windows.len()),
                active,
                pal,
                cx.listener(move |v, _, _, cx| {
                    v.active_space_by_display
                        .insert(disp_key.clone(), SPACE_FILTER_ALL);
                    cx.notify();
                }),
            ));
        }

        // Complete monitor frame card.
        let monitor_card = v_flex()
            .rounded(px(10.0))
            .overflow_hidden()
            .border_2()
            .border_color(if is_primary {
                rgba(0x5e6c_e6ff).into()
            } else {
                pal.border
            })
            .bg(rgba(0x1111_16ff))
            .child(
                h_flex()
                    .w_full()
                    .px_2p5()
                    .py_1p5()
                    .justify_between()
                    .items_center()
                    .bg(if is_primary {
                        rgba(0x1819_26ff)
                    } else {
                        rgba(0x1515_1cff)
                    })
                    .border_b_1()
                    .border_color(pal.border)
                    .child(
                        div()
                            .text_caption()
                            .text_color(pal.text_primary)
                            .child(header_title),
                    )
                    .child(
                        div()
                            .text_caption()
                            .text_color(pal.text_muted)
                            .child(format!("{:.0}×{:.0}", disp.frame.width, disp.frame.height)),
                    ),
            )
            .child(viewport)
            .child(space_strip);

        monitors_row = monitors_row.child(monitor_card);
    }

    // Outer spatial canvas with mouse move/up handlers for smooth dragging and floating pills.
    div()
        .id("ws-canvas-surface")
        .relative()
        .flex_1()
        .size_full()
        .min_h_0()
        .bg(rgba(0x0b0b_0eff))
        .on_mouse_move(cx.listener(|v, ev: &MouseMoveEvent, _, cx| {
            if v.active_drag.is_some() {
                v.update_tile_drag(ev.position, cx);
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|v, _: &MouseUpEvent, _, cx| {
                v.finish_tile_drag(cx);
            }),
        )
        .child(
            div()
                .id("ws-canvas-scroll")
                .size_full()
                .overflow_y_scroll()
                .p_4()
                .pb_12()
                .child(monitors_row),
        )
        // Bottom-left Edit hint pill (matching Windows Manager)
        .when(is_edit, |root| {
            root.child(
                div()
                    .absolute()
                    .left(px(12.0))
                    .bottom(px(12.0))
                    .px_3()
                    .py_1()
                    .rounded(px(999.0))
                    .bg(rgba(0x1e1e_24ee))
                    .border_1()
                    .border_color(rgba(0x3232_3aff))
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child("Drag tiles to move, corner/edge handles to resize"),
            )
        })
        // Bottom-right Zoom pill (matching Windows Manager)
        .child(
            h_flex()
                .absolute()
                .right(px(12.0))
                .bottom(px(12.0))
                .px_2()
                .py_1()
                .gap_1()
                .items_center()
                .rounded(px(999.0))
                .bg(rgba(0x1e1e_24ee))
                .border_1()
                .border_color(rgba(0x3232_3aff))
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
                        .min_w(px(40.0))
                        .text_center()
                        .text_caption()
                        .text_color(pal.text_primary)
                        .child(format!("{:.0}%", view.zoom * 100.0)),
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
                ),
        )
        .into_any_element()
}

fn space_chip(
    id: (&'static str, usize),
    label: String,
    active: bool,
    pal: &Palette,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex_1()
        .px_2()
        .py_1()
        .rounded(px(5.0))
        .border_1()
        .border_color(if active {
            rgba(0x6c7a_f0ff).into()
        } else {
            pal.border
        })
        .bg(if active {
            rgba(0x2528_42ff)
        } else {
            rgba(0x1c1c_22ff)
        })
        .cursor_pointer()
        .text_center()
        .text_caption()
        .text_color(if active {
            pal.text_primary
        } else {
            pal.text_muted
        })
        .child(label)
        .on_click(on_click)
}

fn tile_palette_for_window(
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
    let hash = app_name.bytes().fold(0usize, |acc, b| {
        acc.wrapping_mul(31).wrapping_add(b as usize)
    });
    let palette: [(u32, u32); 6] = [
        (0x1e25_47dd, 0x6373_e8ff), // Indigo (Finder / Code)
        (0x1d4b_4add, 0x38b2_acff), // Teal (Notes / Terminal)
        (0x2d1f_4add, 0x9f7a_eaff), // Violet
        (0x193d_2cdd, 0x34d3_99ff), // Emerald
        (0x4230_18dd, 0xf59e_0bff), // Amber
        (0x421d_2cdd, 0xf472_b6ff), // Rose
    ];
    let (fill, stroke) = palette[hash % palette.len()];
    if selected {
        (rgba(fill).into(), rgba(0xffff_ffff).into())
    } else {
        (rgba(fill).into(), rgba(stroke).into())
    }
}

fn render_preview_plan(
    plan: &RestorePlan,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let mut rows = v_flex().gap_1().w_full();
    for (idx, step) in plan.steps.iter().enumerate() {
        rows = rows.child(
            h_flex()
                .w_full()
                .px_3()
                .py_1p5()
                .rounded(px(6.0))
                .bg(pal.panel)
                .border_1()
                .border_color(pal.border)
                .gap_2()
                .items_center()
                .child(
                    div()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(format!("{:02}", idx + 1)),
                )
                .child(div().text_caption().child(format!("{step:?}"))),
        );
    }

    v_flex()
        .flex_1()
        .size_full()
        .p_4()
        .gap_3()
        .bg(pal.page)
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .child(
                    v_flex()
                        .gap_0p5()
                        .child(div().text_body().child("Restore Preview"))
                        .child(
                            div()
                                .text_caption()
                                .text_color(pal.text_muted)
                                .child(format!(
                                    "{} planned step(s) — nothing is changed until you press Run.",
                                    plan.steps.len()
                                )),
                        ),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("ws-preview-close")
                                .ghost()
                                .small()
                                .label("Close")
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.preview_plan = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("ws-preview-run")
                                .primary()
                                .small()
                                .label("Run Now")
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.preview_plan = None;
                                    v.run_selected(cx);
                                })),
                        ),
                ),
        )
        .child(
            div()
                .id("ws-preview-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(rows),
        )
}

fn render_empty_canvas(pal: &Palette, cx: &mut Context<WorkspacesView>) -> impl IntoElement {
    v_flex()
        .flex_1()
        .size_full()
        .items_center()
        .justify_center()
        .gap_3()
        .bg(rgba(0x0b0b_0eff))
        .child(div().text_body().child("No Workspace Profile Selected"))
        .child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child("Capture your current Mac displays, create a new profile, or import from Windows Manager."),
        )
        .child(
            h_flex()
                .gap_2()
                .child(
                    Button::new("ws-empty-capture")
                        .primary()
                        .small()
                        .label("Capture Current Desktop")
                        .on_click(cx.listener(|v, _, _, cx| v.capture_current(cx))),
                )
                .child(
                    Button::new("ws-empty-import")
                        .outline()
                        .small()
                        .label("Import Windows Manager")
                        .on_click(cx.listener(|v, _, _, cx| v.import_legacy(cx))),
                ),
        )
}

fn effective_displays(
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
        name: "Primary Display".to_owned(),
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

fn matches_space_filter(placement: SpacePlacement, filter: u32) -> bool {
    match filter {
        SPACE_FILTER_ALL => true,
        SPACE_FILTER_FULLSCREEN => matches!(placement, SpacePlacement::FullScreen { .. }),
        n => {
            matches!(
                placement,
                SpacePlacement::Desktop { number } if number == n
            ) || matches!(placement, SpacePlacement::AllDesktops)
        }
    }
}

fn space_badge(placement: SpacePlacement) -> String {
    match placement {
        SpacePlacement::Desktop { number } => format!("D{number}"),
        SpacePlacement::FullScreen { .. } => "FS".to_owned(),
        SpacePlacement::AllDesktops => "All".to_owned(),
        SpacePlacement::Unknown => "?".to_owned(),
    }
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
