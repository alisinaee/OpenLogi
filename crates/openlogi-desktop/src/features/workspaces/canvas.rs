//! Multi-monitor Workspace Studio canvas with per-display Space Strip filtering,
//! readable window tiles, Compare badges, Restore Preview overlay, and Zoom cluster.

use std::collections::BTreeSet;

use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px, rgba,
};
use gpui_component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use openlogi_workspaces_core::model::SpacePlacement;
use openlogi_workspaces_core::profile::WindowSnapshot;
use openlogi_workspaces_core::studio_map::CanvasViewport;
use openlogi_workspaces_core::wire::WindowCompareStatus;

use super::WorkspacesView;
use crate::ui::theme::{Palette, Typography as _};

/// Filter value `0` means "All Spaces" on that display; `1..` means Desktop N;
/// `u32::MAX` means Full-Screen Spaces.
pub(super) const SPACE_FILTER_ALL: u32 = 0;
pub(super) const SPACE_FILTER_FULLSCREEN: u32 = u32::MAX;

pub(super) fn render_canvas(
    view: &WorkspacesView,
    pal: &Palette,
    canvas_w: f64,
    canvas_h: f64,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let Some(profile) = view.active_profile() else {
        return v_flex()
            .flex_1()
            .h_full()
            .items_center()
            .justify_center()
            .gap_3()
            .bg(pal.page)
            .child(div().text_heading().child("Workspace Studio"))
            .child(
                div()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child("Capture your current desktop or import from Windows Manager to begin."),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("empty-capture")
                            .primary()
                            .small()
                            .label("Capture Current Workspace")
                            .on_click(cx.listener(|v, _, _, cx| v.capture_current(cx))),
                    )
                    .child(
                        Button::new("empty-import")
                            .outline()
                            .small()
                            .label("Import from Windows Manager")
                            .on_click(cx.listener(|v, _, _, cx| v.import_legacy(cx))),
                    ),
            )
            .into_any_element();
    };

    // If Restore Preview panel is open, show the step-by-step plan clearly.
    if let Some(plan) = view.preview_plan.as_ref() {
        let mut steps_col = v_flex().gap_1().w_full();
        for (idx, step) in plan.steps.iter().take(24).enumerate() {
            steps_col = steps_col.child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_1()
                    .rounded(px(6.0))
                    .bg(pal.panel)
                    .border_1()
                    .border_color(pal.border)
                    .gap_2()
                    .child(
                        div()
                            .text_caption()
                            .text_color(pal.text_muted)
                            .child(format!("{}.", idx + 1)),
                    )
                    .child(div().text_caption().child(format!("{step:?}"))),
            );
        }
        return v_flex()
            .flex_1()
            .h_full()
            .p_5()
            .gap_3()
            .bg(pal.page)
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_heading()
                                    .child(format!("Restore Preview: {}", plan.profile_name)),
                            )
                            .child(
                                div()
                                    .text_caption()
                                    .text_color(pal.text_muted)
                                    .child(format!(
                                        "{} planned step(s) • {} warning(s) • {} unmatched",
                                        plan.steps.len(),
                                        plan.warnings.len(),
                                        plan.unmatched_snapshots.len()
                                    )),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("preview-close")
                                    .outline()
                                    .small()
                                    .label("Back to Map")
                                    .on_click(cx.listener(|v, _, _, cx| {
                                        v.preview_plan = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("preview-run-now")
                                    .primary()
                                    .small()
                                    .label("Run Restore Now")
                                    .on_click(cx.listener(|v, _, _, cx| {
                                        v.preview_plan = None;
                                        v.run_selected(cx);
                                    })),
                            ),
                    ),
            )
            .child(steps_col)
            .into_any_element();
    }

    let displays = if profile.displays.is_empty() {
        &view.live_displays
    } else {
        &profile.displays
    };

    // Per-display Space Strip bar at the top of the canvas so users can isolate any Desktop cleanly.
    let mut space_strip_bar = h_flex()
        .w_full()
        .px_4()
        .py_2()
        .gap_3()
        .flex_wrap()
        .items_center()
        .border_b_1()
        .border_color(pal.border)
        .bg(pal.panel);

    for (d_idx, disp) in displays.iter().enumerate() {
        let disp_uuid = disp.uuid.clone();
        let active_filter = view
            .active_space_by_display
            .get(&disp_uuid)
            .copied()
            .unwrap_or(SPACE_FILTER_ALL);

        let mut desktop_nums: BTreeSet<u32> = BTreeSet::new();
        let mut has_fullscreen = false;
        let mut total_on_disp = 0_usize;
        for w in &profile.windows {
            if w.display_uuid.eq_ignore_ascii_case(&disp_uuid) {
                total_on_disp += 1;
                match w.placement {
                    SpacePlacement::Desktop { number } => {
                        desktop_nums.insert(number);
                    }
                    SpacePlacement::FullScreen { .. } => {
                        has_fullscreen = true;
                    }
                    SpacePlacement::AllDesktops | SpacePlacement::Unknown => {}
                }
            }
        }

        let mut disp_pills = h_flex().gap_1().items_center().child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(format!("{}:", disp.name)),
        );

        let uuid_all = disp_uuid.clone();
        disp_pills = disp_pills.child(
            Button::new(("sp-all", d_idx))
                .xsmall()
                .label(format!("All ({total_on_disp})"))
                .when(active_filter == SPACE_FILTER_ALL, Button::primary)
                .when(active_filter != SPACE_FILTER_ALL, Button::outline)
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.active_space_by_display
                        .insert(uuid_all.clone(), SPACE_FILTER_ALL);
                    cx.notify();
                })),
        );

        for num in desktop_nums {
            let uuid_d = disp_uuid.clone();
            let count = profile
                .windows
                .iter()
                .filter(|w| {
                    w.display_uuid.eq_ignore_ascii_case(&disp_uuid)
                        && matches!(w.placement, SpacePlacement::Desktop { number } if number == num)
                })
                .count();
            disp_pills = disp_pills.child(
                Button::new(("sp-desk", d_idx * 100 + usize::try_from(num).unwrap_or(0)))
                    .xsmall()
                    .label(format!("D{num} ({count})"))
                    .when(active_filter == num, Button::primary)
                    .when(active_filter != num, Button::outline)
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.active_space_by_display.insert(uuid_d.clone(), num);
                        cx.notify();
                    })),
            );
        }

        if has_fullscreen {
            let uuid_fs = disp_uuid.clone();
            disp_pills = disp_pills.child(
                Button::new(("sp-fs", d_idx))
                    .xsmall()
                    .label("Full Screen")
                    .when(active_filter == SPACE_FILTER_FULLSCREEN, Button::primary)
                    .when(active_filter != SPACE_FILTER_FULLSCREEN, Button::outline)
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.active_space_by_display
                            .insert(uuid_fs.clone(), SPACE_FILTER_FULLSCREEN);
                        cx.notify();
                    })),
            );
        }

        space_strip_bar = space_strip_bar.child(disp_pills);
    }

    // Dynamic stage sized to the real available canvas area + user zoom factor.
    let stage_w = (canvas_w - 32.0).max(380.0);
    let stage_h = (canvas_h - 140.0).max(320.0);
    let mut vp = CanvasViewport::fit_displays(displays, stage_w, stage_h, 28.0);
    vp.scale = (vp.scale * view.zoom).clamp(0.05, 1.5);

    let mut stage = div()
        .relative()
        .w(px(stage_w as f32))
        .h(px(stage_h as f32))
        .rounded(px(12.0))
        .border_1()
        .border_color(pal.border)
        .bg(pal.page)
        .overflow_hidden();

    for disp in displays {
        let r = vp.rect_to_canvas(disp.frame);
        stage = stage.child(
            div()
                .absolute()
                .left(px(r.x as f32))
                .top(px(r.y as f32))
                .w(px((r.width as f32).max(80.0)))
                .h(px((r.height as f32).max(60.0)))
                .rounded(px(8.0))
                .border_1()
                .border_color(pal.border)
                .bg(pal.panel)
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(format!(
                            "{} ({:.0}×{:.0})",
                            disp.name, disp.frame.width, disp.frame.height
                        )),
                ),
        );
    }

    // Render windows back-to-front filtered by each display's active Space Strip selection.
    let mut ordered_windows: Vec<&WindowSnapshot> = profile
        .windows
        .iter()
        .filter(|w| {
            let filter = view
                .active_space_by_display
                .get(&w.display_uuid)
                .copied()
                .unwrap_or(SPACE_FILTER_ALL);
            match filter {
                SPACE_FILTER_ALL => true,
                SPACE_FILTER_FULLSCREEN => matches!(w.placement, SpacePlacement::FullScreen { .. }),
                desktop_num => {
                    matches!(
                        w.placement,
                        SpacePlacement::Desktop { number } if number == desktop_num
                    ) || matches!(w.placement, SpacePlacement::AllDesktops)
                }
            }
        })
        .collect();
    ordered_windows.sort_by_key(|w| std::cmp::Reverse(w.z_index));

    for win in ordered_windows {
        let r = vp.rect_to_canvas(win.frame);
        let win_id = win.id;
        let selected = view.selected_window_id == Some(win_id);
        let compare_status = view
            .compare
            .as_ref()
            .and_then(|c| c.windows.iter().find(|e| e.snapshot_id == win_id))
            .map(|e| e.status);
        let space_tag = match win.placement {
            SpacePlacement::Desktop { number } => format!("D{number}"),
            SpacePlacement::FullScreen { .. } => "FS".to_owned(),
            SpacePlacement::AllDesktops => "All".to_owned(),
            SpacePlacement::Unknown => "?".to_owned(),
        };
        let (badge_text, badge_color) = match compare_status {
            Some(WindowCompareStatus::Matched) => (Some("OK"), rgba(0x22c5_5eff)),
            Some(WindowCompareStatus::Moved) => (Some("Moved"), rgba(0xf59e_0bff)),
            Some(WindowCompareStatus::Missing) => (Some("Missing"), rgba(0xef44_44ff)),
            Some(WindowCompareStatus::MissingDesktop) => (Some("No Space"), rgba(0xef44_44ff)),
            None => (None, rgba(0x0000_0000)),
        };

        let tile_bg = if !win.restore {
            pal.panel
        } else if selected {
            pal.control
        } else {
            pal.page
        };

        let title_preview = win.title.as_deref().filter(|t| !t.is_empty()).map(|t| {
            if t.chars().count() > 26 {
                let s: String = t.chars().take(25).collect();
                format!("{s}…")
            } else {
                t.to_owned()
            }
        });

        stage = stage.child(
            div()
                .id(("ws-tile", win_id.as_u128() as usize))
                .absolute()
                .left(px(r.x as f32))
                .top(px(r.y as f32))
                .w(px((r.width as f32).max(76.0)))
                .h(px((r.height as f32).max(40.0)))
                .rounded(px(7.0))
                .border_2()
                .border_color(if selected {
                    rgba(0x3b82_f6ff).into()
                } else {
                    pal.border
                })
                .bg(tile_bg)
                .p_1p5()
                .cursor_pointer()
                .overflow_hidden()
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.selected_window_id = Some(win_id);
                    v.inspector_shown = true;
                    cx.notify();
                }))
                .child(
                    v_flex()
                        .gap_0p5()
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .gap_1()
                                .child(div().text_caption().child(win.app.name.clone()))
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_caption()
                                                .text_color(pal.text_muted)
                                                .child(space_tag),
                                        )
                                        .when_some(badge_text, |row, txt| {
                                            row.child(
                                                div()
                                                    .text_caption()
                                                    .text_color(badge_color)
                                                    .child(txt),
                                            )
                                        }),
                                ),
                        )
                        .when_some(title_preview, |col, t| {
                            col.child(div().text_caption().text_color(pal.text_muted).child(t))
                        }),
                ),
        );
    }

    // Zoom controls pinned bottom-right.
    let zoom_pct = (view.zoom * 100.0).round() as i32;
    stage = stage.child(
        h_flex()
            .absolute()
            .right_3()
            .bottom_3()
            .gap_1()
            .p_1()
            .rounded(px(8.0))
            .border_1()
            .border_color(pal.border)
            .bg(pal.panel)
            .child(
                Button::new("zoom-out")
                    .ghost()
                    .xsmall()
                    .label("-")
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.zoom = (v.zoom - 0.15).clamp(0.4, 2.5);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("zoom-fit")
                    .ghost()
                    .xsmall()
                    .label(format!("{zoom_pct}%"))
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.zoom = 1.0;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("zoom-in")
                    .ghost()
                    .xsmall()
                    .label("+")
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.zoom = (v.zoom + 0.15).clamp(0.4, 2.5);
                        cx.notify();
                    })),
            ),
    );

    v_flex()
        .flex_1()
        .h_full()
        .child(space_strip_bar)
        .child(
            v_flex()
                .flex_1()
                .w_full()
                .items_center()
                .justify_center()
                .p_3()
                .child(stage),
        )
        .into_any_element()
}
