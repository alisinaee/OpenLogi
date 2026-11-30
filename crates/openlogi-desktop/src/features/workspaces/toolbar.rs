//! Unified Workspace Studio top toolbar (`View | Edit | Layouts` + mode-aware actions).

use gpui::{Context, IntoElement, ParentElement as _, Styled as _, prelude::FluentBuilder as _};
use gpui_component::{
    IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
};
use openlogi_workspaces_core::studio_map::DraftSession;

use super::{StudioMode, WorkspacesView};
use crate::ui::theme::Palette;

pub(super) fn render_toolbar(
    view: &WorkspacesView,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let is_view = view.mode == StudioMode::View;
    let is_edit = view.mode == StudioMode::Edit;
    let is_layouts = view.mode == StudioMode::Layouts;
    let has_profile = view.selected_profile_id.is_some();
    let is_dirty = view.draft.as_ref().is_some_and(DraftSession::is_dirty);

    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .px_3()
        .py_2()
        .gap_2()
        .border_b_1()
        .border_color(pal.border)
        .bg(pal.panel)
        .child(
            h_flex()
                .gap_1()
                .items_center()
                .child(
                    Button::new("studio-toggle-sidebar")
                        .small()
                        .ghost()
                        .label(if view.sidebar_shown {
                            "Hide List"
                        } else {
                            "Show List"
                        })
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.sidebar_shown = !v.sidebar_shown;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("studio-mode-view")
                        .small()
                        .label("View")
                        .when(is_view, Button::primary)
                        .when(!is_view, Button::ghost)
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.mode = StudioMode::View;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("studio-mode-edit")
                        .small()
                        .label(if is_dirty { "Edit •" } else { "Edit" })
                        .when(is_edit, Button::primary)
                        .when(!is_edit, Button::ghost)
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.enter_edit_mode(cx);
                        })),
                )
                .child(
                    Button::new("studio-mode-layouts")
                        .small()
                        .label("Layouts")
                        .when(is_layouts, Button::primary)
                        .when(!is_layouts, Button::ghost)
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.mode = StudioMode::Layouts;
                            cx.notify();
                        })),
                ),
        )
        .child(
            h_flex()
                .gap_1()
                .items_center()
                .when(is_edit, |row| {
                    row.child(
                        Button::new("studio-undo")
                            .outline()
                            .small()
                            .label("Undo")
                            .on_click(cx.listener(|v, _, _, cx| v.undo_edit(cx))),
                    )
                    .child(
                        Button::new("studio-redo")
                            .outline()
                            .small()
                            .label("Redo")
                            .on_click(cx.listener(|v, _, _, cx| v.redo_edit(cx))),
                    )
                    .child(
                        Button::new("studio-autolayout")
                            .outline()
                            .small()
                            .label("Auto-Layout")
                            .on_click(cx.listener(|v, _, _, cx| v.auto_layout_active_display(cx))),
                    )
                    .child(
                        Button::new("studio-cancel-edit")
                            .ghost()
                            .small()
                            .label("Discard")
                            .on_click(cx.listener(|v, _, _, cx| v.discard_draft(cx))),
                    )
                    .child(
                        Button::new("studio-save")
                            .primary()
                            .small()
                            .label("Save")
                            .on_click(cx.listener(|v, _, _, cx| v.save_draft(cx))),
                    )
                })
                .when(is_view, |row| {
                    row.child(
                        Button::new("studio-capture")
                            .outline()
                            .small()
                            .label("Capture All")
                            .on_click(cx.listener(|v, _, _, cx| v.capture_current(cx))),
                    )
                    .child(
                        Button::new("studio-capture-app")
                            .outline()
                            .small()
                            .label("Capture App")
                            .on_click(cx.listener(|v, _, _, cx| v.capture_active_app(cx))),
                    )
                    .when(has_profile, |r| {
                        r.child(
                            Button::new("studio-compare")
                                .outline()
                                .small()
                                .label("Compare")
                                .on_click(cx.listener(|v, _, _, cx| v.verify_selected(cx))),
                        )
                        .child(
                            Button::new("studio-preview")
                                .outline()
                                .small()
                                .label("Preview")
                                .on_click(cx.listener(|v, _, _, cx| v.preview_selected(cx))),
                        )
                        .child(
                            Button::new("studio-run")
                                .primary()
                                .small()
                                .label("Run")
                                .on_click(cx.listener(|v, _, _, cx| v.run_selected(cx))),
                        )
                    })
                })
                .child(
                    Button::new("studio-toggle-inspector")
                        .ghost()
                        .small()
                        .label(if view.inspector_shown {
                            "Hide Details"
                        } else {
                            "Details"
                        })
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.inspector_shown = !v.inspector_shown;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("workspaces-open-settings")
                        .ghost()
                        .small()
                        .icon(IconName::Settings)
                        .on_click(|_, _, cx| crate::windows::settings::open(cx)),
                ),
        )
}
