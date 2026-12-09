//! Restore preview dialog: lists what Run would do, without changing anything.
//! Escape and a backdrop click close it through `dismiss_overlay`.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, rgba,
};
use gpui_kit::component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use openlogi_workspaces_core::profile::{OtherAppsPolicy, WorkspaceProfile};
use openlogi_workspaces_core::restore::{RestorePlan, RestoreStep};
use uuid::Uuid;

use super::WorkspacesView;
use crate::ui::theme::{Palette, Typography as _};

#[expect(
    clippy::too_many_lines,
    reason = "composes the step list, warnings, unmatched windows, and the card with its buttons"
)]
/// Render the preview modal over the Studio.
pub(super) fn render_preview_modal(
    view: &WorkspacesView,
    plan: &RestorePlan,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> AnyElement {
    let profile = view.loaded_profile.as_ref();

    let mut steps = v_flex().w_full().gap_1();
    if plan.steps.is_empty() {
        steps = steps.child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("workspaces.preview.nothing_to_do")),
        );
    }
    for (idx, step) in plan.steps.iter().enumerate() {
        steps = steps.child(
            h_flex()
                .w_full()
                .px_3()
                .py_1p5()
                .gap_2()
                .items_center()
                .rounded(px(6.0))
                .bg(pal.page)
                .border_1()
                .border_color(pal.border)
                .child(
                    div()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(format!("{:02}", idx + 1)),
                )
                .child(div().text_caption().child(describe_step(step, profile))),
        );
    }

    let mut body = v_flex().w_full().gap_3().child(steps);
    if !plan.warnings.is_empty() {
        let mut warnings = v_flex().gap_0p5();
        for warning in &plan.warnings {
            warnings = warnings.child(
                div()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child(format!("• {warning}")),
            );
        }
        body = body.child(warnings);
    }
    if !plan.unmatched_snapshots.is_empty() {
        let mut unmatched = v_flex().gap_0p5().child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("workspaces.preview.not_running")),
        );
        for id in &plan.unmatched_snapshots {
            unmatched = unmatched.child(
                div()
                    .text_caption()
                    .child(format!("• {}", window_label(profile, *id))),
            );
        }
        body = body.child(unmatched);
    }

    let card = v_flex()
        .w(px(520.0))
        .p_5()
        .gap_3()
        .rounded(px(14.0))
        .bg(rgba(0x1819_22fc))
        .border_1()
        .border_color(rgba(0x3638_48ff))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            v_flex()
                .gap_1()
                .child(
                    div()
                        .text_size(px(15.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(tr!("workspaces.preview.title", name => plan.profile_name.clone())),
                )
                .child(div().text_caption().text_color(pal.text_muted).child(tr!(
                    "workspaces.preview.steps",
                    count => plan.steps.len().to_string()
                ))),
        )
        .child(
            div()
                .id("ws-preview-scroll")
                .max_h(px(420.0))
                .overflow_y_scroll()
                .child(body),
        )
        .child(
            h_flex()
                .w_full()
                .justify_end()
                .gap_2()
                .pt_1()
                .child(
                    Button::new("ws-preview-cancel")
                        .outline()
                        .small()
                        .label(tr!("workspaces.common.cancel"))
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.preview_plan = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("ws-preview-run")
                        .primary()
                        .small()
                        .label(tr!("workspaces.common.run"))
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.preview_plan = None;
                            v.run_selected(cx);
                        })),
                ),
        );

    div()
        .id("ws-preview-modal-backdrop")
        .absolute()
        .inset_0()
        .bg(rgba(0x0000_0099))
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|v, _, _, cx| {
                v.preview_plan = None;
                cx.notify();
            }),
        )
        .child(card)
        .into_any_element()
}

/// A one-line, human-readable description of a restore step.
#[expect(
    clippy::too_many_lines,
    reason = "one GPUI render or dispatch unit whose builder chain reads top to bottom; splitting it would scatter shared captures"
)]
fn describe_step(step: &RestoreStep, profile: Option<&WorkspaceProfile>) -> String {
    match step {
        RestoreStep::AddDesktops {
            display_uuid,
            count,
        } => {
            let display = display_label(profile, display_uuid);
            if *count == 1 {
                tr!("workspaces.preview.add_desktops_singular", count => count.to_string(), display => display).to_string()
            } else {
                tr!("workspaces.preview.add_desktops_plural", count => count.to_string(), display => display).to_string()
            }
        }
        RestoreStep::LaunchApp { app, min_windows } => {
            let name = &app.name;
            if *min_windows > 0 {
                if *min_windows == 1 {
                    tr!("workspaces.preview.launch_wait_singular", name => name.clone(), count => min_windows.to_string()).to_string()
                } else {
                    tr!("workspaces.preview.launch_wait_plural", name => name.clone(), count => min_windows.to_string()).to_string()
                }
            } else {
                tr!("workspaces.preview.launch", name => name.clone()).to_string()
            }
        }
        RestoreStep::HandleOtherApp { app, policy } => {
            let name = &app.name;
            match policy {
                OtherAppsPolicy::Hide => {
                    tr!("workspaces.preview.hide", name => name.clone()).to_string()
                }
                OtherAppsPolicy::Quit => {
                    tr!("workspaces.preview.quit", name => name.clone()).to_string()
                }
                OtherAppsPolicy::Leave => {
                    tr!("workspaces.preview.leave_open", name => name.clone()).to_string()
                }
            }
        }
        RestoreStep::MoveWindowToSpace { snapshot_id, .. } => {
            tr!("workspaces.preview.move_to_space", name => window_label(profile, *snapshot_id))
                .to_string()
        }
        RestoreStep::PlaceWindow {
            snapshot_id,
            target_frame,
            unminimize,
            ..
        } => {
            let label = window_label(profile, *snapshot_id);
            let (x, y) = (target_frame.x, target_frame.y);
            let (w, h) = (target_frame.width, target_frame.height);
            let suffix = if *unminimize {
                tr!("workspaces.preview.unminimized").to_string()
            } else {
                String::new()
            };
            tr!(
                "workspaces.preview.place",
                label => label.clone(),
                x => format!("{x:.0}"),
                y => format!("{y:.0}"),
                width => format!("{w:.0}"),
                height => format!("{h:.0}"),
                suffix => suffix
            )
            .to_string()
        }
        RestoreStep::SetFullScreen {
            snapshot_id,
            full_screen,
            ..
        } => {
            let label = window_label(profile, *snapshot_id);
            if *full_screen {
                tr!("workspaces.preview.enter_full_screen", label => label.clone()).to_string()
            } else {
                tr!("workspaces.preview.exit_full_screen", label => label.clone()).to_string()
            }
        }
        RestoreStep::RaiseWindow { window_id, .. } => {
            tr!("workspaces.preview.raise_window", window => window_id.to_string()).to_string()
        }
        RestoreStep::ActivateStageWindow {
            snapshot_id,
            target_frame,
            stage_group,
            ..
        } => {
            let label = window_label(profile, *snapshot_id);
            tr!(
                "workspaces.preview.activate_stage_window",
                group => stage_group.to_string(),
                label => label,
                x => format!("{:.0}", target_frame.x),
                y => format!("{:.0}", target_frame.y),
                width => format!("{:.0}", target_frame.width),
                height => format!("{:.0}", target_frame.height)
            )
            .to_string()
        }
    }
}

fn display_label(profile: Option<&WorkspaceProfile>, uuid: &str) -> String {
    profile
        .and_then(|p| p.displays.iter().find(|d| d.uuid == uuid))
        .map_or_else(|| uuid.to_owned(), |d| d.name.clone())
}

/// `App "Title"` for a saved window, or the app name alone without a title.
fn window_label(profile: Option<&WorkspaceProfile>, id: Uuid) -> String {
    profile
        .and_then(|p| p.windows.iter().find(|w| w.id == id))
        .map_or_else(
            || tr!("workspaces.preview.saved_window").to_string(),
            |w| match w.title.as_deref() {
                Some(title) if !title.is_empty() => format!("{} \"{title}\"", w.app.name),
                _ => w.app.name.clone(),
            },
        )
}
