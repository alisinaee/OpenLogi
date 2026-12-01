//! Per-monitor Grid & Canvas Tools popover opened from a monitor header or floating Edit pill.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px, rgba,
};
use gpui_component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use openlogi_core::workspaces::GridSpec;
use openlogi_workspaces_core::model::DisplayIdentity;

use super::WorkspacesView;
use crate::ui::theme::{Palette, Typography as _};

#[expect(
    clippy::too_many_lines,
    reason = "renders all per-monitor grid presets, steppers, tool toggles, and default persistence actions in one cohesive popover"
)]
pub(super) fn render_grid_popover(
    view: &WorkspacesView,
    displays: &[DisplayIdentity],
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> Option<AnyElement> {
    let disp_uuid = view.grid_popover_display.as_ref()?.clone();
    let disp_name = displays
        .iter()
        .find(|d| d.uuid.eq_ignore_ascii_case(&disp_uuid))
        .map_or_else(|| disp_uuid.clone(), |d| d.name.clone());
    let tools = view.effective_tools_for(&disp_uuid, cx);

    let is_off = !tools.grid_enabled;
    let is_small = tools.grid_enabled && tools.grid.columns == 24 && tools.grid.rows == 12;
    let is_medium = tools.grid_enabled && tools.grid.columns == 12 && tools.grid.rows == 6;
    let is_large = tools.grid_enabled && tools.grid.columns == 6 && tools.grid.rows == 3;
    let is_custom = tools.grid_enabled && !is_small && !is_medium && !is_large;

    let preset_btn = |id: &'static str, label: gpui::SharedString, active: bool| {
        Button::new(id)
            .xsmall()
            .label(label)
            .when(active, Button::primary)
            .when(!active, Button::outline)
    };

    let toggle_row = |id: &'static str,
                      label: gpui::SharedString,
                      tooltip: gpui::SharedString,
                      checked: bool| {
        h_flex()
            .id(id)
            .w_full()
            .px_2()
            .py_1()
            .rounded(px(6.0))
            .justify_between()
            .items_center()
            .cursor_pointer()
            .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tooltip.clone()).build(window, cx))
            .hover(|el| el.bg(rgba(0x5c6b_f022)))
            .child(
                div()
                    .text_caption()
                    .text_color(pal.text_primary)
                    .child(label),
            )
            .child(
                div()
                    .px_1p5()
                    .py_0p5()
                    .rounded(px(4.0))
                    .bg(if checked {
                        rgba(0x5c6b_f040)
                    } else {
                        rgba(0x2325_31ff)
                    })
                    .text_size(px(10.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(if checked {
                        rgba(0x9ea8_ffff).into()
                    } else {
                        pal.text_muted
                    })
                    .child(if checked { "✓" } else { "—" }),
            )
    };

    let du_presets = disp_uuid.clone();
    let du_s = disp_uuid.clone();
    let du_m = disp_uuid.clone();
    let du_l = disp_uuid.clone();
    let du_col_dec = disp_uuid.clone();
    let du_col_inc = disp_uuid.clone();
    let du_row_dec = disp_uuid.clone();
    let du_row_inc = disp_uuid.clone();
    let du_lines = disp_uuid.clone();
    let du_mag = disp_uuid.clone();
    let du_mag_dec = disp_uuid.clone();
    let du_mag_inc = disp_uuid.clone();
    let du_link = disp_uuid.clone();
    let du_overlap = disp_uuid.clone();
    let du_inside = disp_uuid.clone();
    let du_zones = disp_uuid.clone();
    let du_guides = disp_uuid.clone();
    let du_save = disp_uuid.clone();

    let tools_all = tools.clone();
    let tools_save = tools.clone();

    let popover = v_flex()
        .id("ws-grid-popover")
        .w(px(300.0))
        .p_3()
        .gap_2()
        .rounded(px(12.0))
        .bg(rgba(0x191a_22fa))
        .border_1()
        .border_color(rgba(0x3a3d_4fff))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_body()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .truncate()
                        .child(tr!("workspaces.tools.popover_title", display => disp_name)),
                )
                .child(
                    Button::new("ws-grid-pop-close")
                        .ghost()
                        .xsmall()
                        .label("×")
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.grid_popover_display = None;
                            cx.notify();
                        })),
                ),
        )
        .child(
            h_flex()
                .gap_1()
                .flex_wrap()
                .child(
                    preset_btn("ws-gp-off", tr!("workspaces.tools.grid_off"), is_off).on_click(
                        cx.listener(move |v, _, _, cx| {
                            v.mutate_display_tools(&du_presets, |t| t.grid_enabled = false, cx);
                        }),
                    ),
                )
                .child(
                    preset_btn(
                        "ws-gp-small",
                        tr!("workspaces.tools.grid_small"),
                        is_small,
                    )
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
                    preset_btn(
                        "ws-gp-medium",
                        tr!("workspaces.tools.grid_medium"),
                        is_medium,
                    )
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
                    preset_btn(
                        "ws-gp-large",
                        tr!("workspaces.tools.grid_large"),
                        is_large,
                    )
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
                    row.child(preset_btn(
                        "ws-gp-custom",
                        tr!("workspaces.tools.grid_custom"),
                        true,
                    ))
                }),
        )
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(tr!("workspaces.tools.columns")),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(
                            Button::new("ws-gp-col-dec")
                                .outline()
                                .xsmall()
                                .label("−")
                                .disabled(tools.grid.columns <= 1)
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    v.mutate_display_tools(
                                        &du_col_dec,
                                        |t| {
                                            t.grid_enabled = true;
                                            t.grid.columns = t.grid.columns.saturating_sub(1).max(1);
                                        },
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            div()
                                .min_w(px(30.0))
                                .text_center()
                                .text_caption()
                                .text_color(pal.text_primary)
                                .child(tools.grid.columns.to_string()),
                        )
                        .child(
                            Button::new("ws-gp-col-inc")
                                .outline()
                                .xsmall()
                                .label("+")
                                .disabled(tools.grid.columns >= 64)
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    v.mutate_display_tools(
                                        &du_col_inc,
                                        |t| {
                                            t.grid_enabled = true;
                                            t.grid.columns = (t.grid.columns + 1).min(64);
                                        },
                                        cx,
                                    );
                                })),
                        ),
                ),
        )
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(tr!("workspaces.tools.rows")),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(
                            Button::new("ws-gp-row-dec")
                                .outline()
                                .xsmall()
                                .label("−")
                                .disabled(tools.grid.rows <= 1)
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    v.mutate_display_tools(
                                        &du_row_dec,
                                        |t| {
                                            t.grid_enabled = true;
                                            t.grid.rows = t.grid.rows.saturating_sub(1).max(1);
                                        },
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            div()
                                .min_w(px(30.0))
                                .text_center()
                                .text_caption()
                                .text_color(pal.text_primary)
                                .child(tools.grid.rows.to_string()),
                        )
                        .child(
                            Button::new("ws-gp-row-inc")
                                .outline()
                                .xsmall()
                                .label("+")
                                .disabled(tools.grid.rows >= 64)
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    v.mutate_display_tools(
                                        &du_row_inc,
                                        |t| {
                                            t.grid_enabled = true;
                                            t.grid.rows = (t.grid.rows + 1).min(64);
                                        },
                                        cx,
                                    );
                                })),
                        ),
                ),
        )
        .child(
            toggle_row(
                "ws-gp-show-lines",
                tr!("workspaces.tools.show_grid_lines"),
                tr!("workspaces.tools.show_grid_lines_tip"),
                tools.show_grid_lines,
            )
            .on_click(cx.listener(move |v, _, _, cx| {
                v.mutate_display_tools(&du_lines, |t| t.show_grid_lines = !t.show_grid_lines, cx);
            })),
        )
        .child(
            toggle_row(
                "ws-gp-magnet",
                tr!("workspaces.tools.magnet"),
                tr!("workspaces.tools.magnet_tip"),
                tools.magnet_enabled,
            )
            .on_click(cx.listener(move |v, _, _, cx| {
                v.mutate_display_tools(&du_mag, |t| t.magnet_enabled = !t.magnet_enabled, cx);
            })),
        )
        .child(
            h_flex()
                .w_full()
                .px_2()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(tr!("workspaces.tools.magnet_threshold")),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(
                            Button::new("ws-gp-mag-dec")
                                .outline()
                                .xsmall()
                                .label("−")
                                .disabled(tools.magnet_threshold_pt <= 2)
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    v.mutate_display_tools(
                                        &du_mag_dec,
                                        |t| {
                                            t.magnet_threshold_pt =
                                                t.magnet_threshold_pt.saturating_sub(2).max(2);
                                        },
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            div()
                                .min_w(px(40.0))
                                .text_center()
                                .text_caption()
                                .text_color(pal.text_primary)
                                .child(tr!(
                                    "workspaces.common.points",
                                    value => tools.magnet_threshold_pt.to_string()
                                )),
                        )
                        .child(
                            Button::new("ws-gp-mag-inc")
                                .outline()
                                .xsmall()
                                .label("+")
                                .disabled(tools.magnet_threshold_pt >= 24)
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    v.mutate_display_tools(
                                        &du_mag_inc,
                                        |t| {
                                            t.magnet_threshold_pt =
                                                (t.magnet_threshold_pt + 2).min(24);
                                        },
                                        cx,
                                    );
                                })),
                        ),
                ),
        )
        .child(
            toggle_row(
                "ws-gp-link",
                tr!("workspaces.tools.link"),
                tr!("workspaces.tools.link_tip"),
                tools.link_enabled,
            )
            .on_click(cx.listener(move |v, _, _, cx| {
                v.mutate_display_tools(&du_link, |t| t.link_enabled = !t.link_enabled, cx);
            })),
        )
        .child(
            toggle_row(
                "ws-gp-overlap",
                tr!("workspaces.tools.overlap_lock"),
                tr!("workspaces.tools.overlap_lock_tip"),
                tools.overlap_lock,
            )
            .on_click(cx.listener(move |v, _, _, cx| {
                v.mutate_display_tools(&du_overlap, |t| t.overlap_lock = !t.overlap_lock, cx);
            })),
        )
        .child(
            toggle_row(
                "ws-gp-inside",
                tr!("workspaces.tools.keep_inside"),
                tr!("workspaces.tools.keep_inside_tip"),
                tools.keep_inside,
            )
            .on_click(cx.listener(move |v, _, _, cx| {
                v.mutate_display_tools(&du_inside, |t| t.keep_inside = !t.keep_inside, cx);
            })),
        )
        .child(
            toggle_row(
                "ws-gp-zones",
                tr!("workspaces.tools.snap_to_zones"),
                tr!("workspaces.tools.snap_to_zones_tip"),
                tools.snap_to_zones,
            )
            .on_click(cx.listener(move |v, _, _, cx| {
                v.mutate_display_tools(&du_zones, |t| t.snap_to_zones = !t.snap_to_zones, cx);
            })),
        )
        .child(
            toggle_row(
                "ws-gp-guides",
                tr!("workspaces.tools.show_guides"),
                tr!("workspaces.tools.show_guides_tip"),
                tools.show_guides,
            )
            .on_click(cx.listener(move |v, _, _, cx| {
                v.mutate_display_tools(&du_guides, |t| t.show_guides = !t.show_guides, cx);
            })),
        )
        .child(
            v_flex()
                .pt_1()
                .gap_1()
                .border_t_1()
                .border_color(pal.border)
                .child(
                    Button::new("ws-gp-apply-all")
                        .outline()
                        .small()
                        .w_full()
                        .label(tr!("workspaces.tools.apply_to_all_monitors"))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.apply_tools_to_all_monitors(tools_all.clone(), cx);
                        })),
                )
                .child(
                    Button::new("ws-gp-save-default")
                        .primary()
                        .small()
                        .w_full()
                        .label(tr!("workspaces.tools.save_monitor_default"))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.save_tools_as_monitor_default(&du_save, tools_save.clone(), cx);
                        })),
                ),
        );

    Some(
        div()
            .absolute()
            .top(px(52.0))
            .right(px(16.0))
            .child(popover)
            .into_any_element(),
    )
}
