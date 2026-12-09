//! Launch order editor for the Apps inspector tab. Edits the profile's
//! `LaunchPlan`: per-app enable, move up/down, post-launch delay, and the
//! sequential/parallel mode. Every edit goes through the draft so it undoes.

use std::collections::BTreeSet;

use gpui::{
    Context, IntoElement, ParentElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use openlogi_workspaces_core::profile::{LaunchItem, LaunchMode, LaunchPlan, WorkspaceProfile};

use super::{StudioMode, WorkspacesView};
use crate::ui::theme::{Palette, Typography as _};

/// Delay stepper increment in seconds.
const DELAY_STEP_SECS: f64 = 0.5;

/// The order apps launch in: the plan's explicit items first, then profile apps
/// the plan does not list, in profile order (matching `LaunchPlan` semantics).
pub(super) fn effective_launch_order(profile: &WorkspaceProfile) -> Vec<LaunchItem> {
    let mut items: Vec<LaunchItem> = profile
        .launch_plan
        .as_ref()
        .map(|plan| plan.items.clone())
        .unwrap_or_default();
    let mut seen: BTreeSet<String> = items.iter().map(LaunchItem::id).collect();
    for win in &profile.windows {
        if seen.insert(win.app.identity_key()) {
            items.push(LaunchItem::new(win.app.clone()));
        }
    }
    items
}

/// Materialize the effective order into the plan, then apply `edit` to it.
/// Once edited, the plan lists every app explicitly.
fn edit_launch_items(profile: &mut WorkspaceProfile, edit: impl FnOnce(&mut Vec<LaunchItem>)) {
    let mut items = effective_launch_order(profile);
    edit(&mut items);
    let mode = profile
        .launch_plan
        .as_ref()
        .map(|plan| plan.mode)
        .unwrap_or_default();
    profile.launch_plan = Some(LaunchPlan { mode, items });
}

fn toggle_launch_mode(profile: &mut WorkspaceProfile) {
    let plan = profile.launch_plan.get_or_insert_with(LaunchPlan::default);
    plan.mode = match plan.mode {
        LaunchMode::Sequential => LaunchMode::Parallel,
        LaunchMode::Parallel => LaunchMode::Sequential,
    };
}

fn toggle_enabled(items: &mut [LaunchItem], idx: usize) {
    if let Some(item) = items.get_mut(idx) {
        item.enabled = !item.enabled;
    }
}

fn move_item(items: &mut [LaunchItem], idx: usize, up: bool) {
    let target = if up {
        idx.checked_sub(1)
    } else {
        Some(idx + 1).filter(|next| *next < items.len())
    };
    if let (Some(target), true) = (target, idx < items.len()) {
        items.swap(idx, target);
    }
}

fn nudge_delay(items: &mut [LaunchItem], idx: usize, step: f64) {
    if let Some(item) = items.get_mut(idx) {
        // Snap to the stepper grid; `with_delay_after` clamps to 0..=60.
        let next = ((item.delay_after_secs() + step) * 2.0).round() / 2.0;
        *item = item.clone().with_delay_after(next);
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "renders the launch order header and one row of enable, reorder and delay controls per app"
)]
/// Render the launch order section. Controls appear only in Edit mode; View
/// mode shows the same order read-only.
pub(super) fn render_launch_order(
    view: &WorkspacesView,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let Some(profile) = view.active_profile() else {
        return div().into_any_element();
    };
    let is_edit = view.mode == StudioMode::Edit;
    let items = effective_launch_order(profile);
    let mode = profile
        .launch_plan
        .as_ref()
        .map(|plan| plan.mode)
        .unwrap_or_default();
    let last = items.len().saturating_sub(1);

    let mode_label = match mode {
        LaunchMode::Sequential => tr!("workspaces.launch.mode_sequential"),
        LaunchMode::Parallel => tr!("workspaces.launch.mode_parallel"),
    };
    let mut col = v_flex()
        .w_full()
        .pt_2()
        .gap_1p5()
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .child(div().text_body().child(tr!("workspaces.launch.title")))
                .child(
                    Button::new("launch-mode")
                        .outline()
                        .xsmall()
                        .label(mode_label)
                        .when(is_edit, |b| {
                            b.on_click(cx.listener(|v, _, _, cx| {
                                v.mutate_draft(toggle_launch_mode, cx);
                            }))
                        }),
                ),
        )
        .child(div().text_caption().text_color(pal.text_muted).child(
            if mode == LaunchMode::Sequential {
                tr!("workspaces.launch.sequential_desc")
            } else {
                tr!("workspaces.launch.parallel_desc")
            },
        ));

    if items.is_empty() {
        col = col.child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("workspaces.launch.empty")),
        );
    }

    for (idx, item) in items.iter().enumerate() {
        let enabled = item.enabled;
        let delay = item.delay_after_secs();
        let name = item.app.name.clone();
        let at_delay_min = delay <= 0.0;
        let at_delay_max = delay >= openlogi_workspaces_core::profile::LAUNCH_DELAY_MAX_SECS;

        col = col.child(
            v_flex()
                .w_full()
                .px_2()
                .py_1()
                .gap_1()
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
                            div()
                                .text_caption()
                                .when(!enabled, |d| d.text_color(pal.text_muted))
                                .child(format!("{}. {name}", idx + 1)),
                        )
                        .child(
                            Button::new(("launch-enable", idx))
                                .xsmall()
                                .when(enabled, Button::primary)
                                .when(!enabled, Button::outline)
                                .label(if enabled { tr!("workspaces.common.on") } else { tr!("workspaces.common.off") })
                                .when(is_edit, |b| {
                                    b.on_click(cx.listener(move |v, _, _, cx| {
                                        v.mutate_draft(
                                            move |p| {
                                                edit_launch_items(p, |items| {
                                                    toggle_enabled(items, idx);
                                                });
                                            },
                                            cx,
                                        );
                                    }))
                                }),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .items_center()
                        .child(
                            h_flex()
                                .gap_1()
                                .child(
                                    Button::new(("launch-up", idx))
                                        .outline()
                                        .xsmall()
                                        .label("↑")
                                        .disabled(!is_edit || idx == 0)
                                        .when(is_edit && idx > 0, |b| {
                                            b.on_click(cx.listener(move |v, _, _, cx| {
                                                v.mutate_draft(
                                                    move |p| {
                                                        edit_launch_items(p, |items| {
                                                            move_item(items, idx, true);
                                                        });
                                                    },
                                                    cx,
                                                );
                                            }))
                                        }),
                                )
                                .child(
                                    Button::new(("launch-down", idx))
                                        .outline()
                                        .xsmall()
                                        .label("↓")
                                        .disabled(!is_edit || idx == last)
                                        .when(is_edit && idx < last, |b| {
                                            b.on_click(cx.listener(move |v, _, _, cx| {
                                                v.mutate_draft(
                                                    move |p| {
                                                        edit_launch_items(p, |items| {
                                                            move_item(items, idx, false);
                                                        });
                                                    },
                                                    cx,
                                                );
                                            }))
                                        }),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .child(
                                    Button::new(("launch-delay-minus", idx))
                                        .outline()
                                        .xsmall()
                                        .label("−")
                                        .disabled(!is_edit || at_delay_min)
                                        .when(is_edit && !at_delay_min, |b| {
                                            b.on_click(cx.listener(move |v, _, _, cx| {
                                                v.mutate_draft(
                                                    move |p| {
                                                        edit_launch_items(p, |items| {
                                                            nudge_delay(
                                                                items,
                                                                idx,
                                                                -DELAY_STEP_SECS,
                                                            );
                                                        });
                                                    },
                                                    cx,
                                                );
                                            }))
                                        }),
                                )
                                .child(
                                    div()
                                        .min_w(px(46.0))
                                        .text_caption()
                                        .text_color(pal.text_muted)
                                        .child(tr!("workspaces.common.seconds", value => format!("{delay:.1}"))),
                                )
                                .child(
                                    Button::new(("launch-delay-plus", idx))
                                        .outline()
                                        .xsmall()
                                        .label("+")
                                        .disabled(!is_edit || at_delay_max)
                                        .when(is_edit && !at_delay_max, |b| {
                                            b.on_click(cx.listener(move |v, _, _, cx| {
                                                v.mutate_draft(
                                                    move |p| {
                                                        edit_launch_items(p, |items| {
                                                            nudge_delay(
                                                                items,
                                                                idx,
                                                                DELAY_STEP_SECS,
                                                            );
                                                        });
                                                    },
                                                    cx,
                                                );
                                            }))
                                        }),
                                ),
                        ),
                ),
        );
    }
    col.into_any_element()
}
