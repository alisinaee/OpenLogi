//! Left collapsible profile list sidebar with Duplicate, Delete + Undo, and Legacy Import.

use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use openlogi_workspaces_core::studio_map::DraftSession;

use super::WorkspacesView;
use crate::ui::theme::{Palette, Typography as _};

pub(super) fn render_sidebar(
    view: &WorkspacesView,
    pal: &Palette,
    width: f32,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let is_dirty = view.draft.as_ref().is_some_and(DraftSession::is_dirty);
    let mut list = v_flex().gap_1().w_full().flex_1();

    if view.profiles.is_empty() {
        list = list.child(
            v_flex()
                .p_3()
                .gap_2()
                .rounded(px(8.0))
                .border_1()
                .border_color(pal.border)
                .bg(pal.page)
                .child(div().text_body().child("No profiles yet"))
                .child(
                    div()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child("Capture your current desktop or import from Windows Manager."),
                ),
        );
    } else {
        for prof in &view.profiles {
            let id = prof.id;
            let selected = view.selected_profile_id == Some(id);
            let title = if selected && is_dirty {
                format!("{} •", prof.name)
            } else {
                prof.name.clone()
            };
            list = list.child(
                div()
                    .id(("ws-profile-row", id.as_u128() as usize))
                    .px_3()
                    .py_2()
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(if selected { pal.control } else { pal.page })
                    .border_1()
                    .border_color(if selected {
                        pal.text_primary
                    } else {
                        pal.border
                    })
                    .on_click(cx.listener(move |v, _, _, cx| v.select_profile(id, cx)))
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(div().text_body().child(title))
                                    .child(
                                        div()
                                            .text_caption()
                                            .text_color(pal.text_muted)
                                            .child(format!("{}w", prof.window_count)),
                                    ),
                            )
                            .when(selected, |col| {
                                col.child(
                                    h_flex()
                                        .gap_1()
                                        .pt_1()
                                        .child(
                                            Button::new(("ws-dup", id.as_u128() as usize))
                                                .outline()
                                                .xsmall()
                                                .label("Duplicate")
                                                .on_click(cx.listener(move |v, _, _, cx| {
                                                    v.duplicate_selected(cx);
                                                })),
                                        )
                                        .child(
                                            Button::new(("ws-del", id.as_u128() as usize))
                                                .ghost()
                                                .xsmall()
                                                .label("Delete")
                                                .on_click(cx.listener(move |v, _, _, cx| {
                                                    v.delete_profile(id, cx);
                                                })),
                                        ),
                                )
                            }),
                    ),
            );
        }
    }

    v_flex()
        .w(px(width))
        .h_full()
        .p_3()
        .gap_2()
        .border_r_1()
        .border_color(pal.border)
        .bg(pal.panel)
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(format!("PROFILES ({})", view.profiles.len())),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new("ws-new-blank")
                                .outline()
                                .xsmall()
                                .label("+ New")
                                .on_click(cx.listener(|v, _, _, cx| v.create_blank_profile(cx))),
                        )
                        .child(
                            Button::new("ws-refresh")
                                .ghost()
                                .xsmall()
                                .label("Refresh")
                                .on_click(cx.listener(|v, _, _, cx| v.refresh_from_agent(cx))),
                        ),
                ),
        )
        .when_some(view.last_deleted_id, |col, deleted_id| {
            col.child(
                h_flex()
                    .w_full()
                    .px_2()
                    .py_1()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(pal.border)
                    .bg(pal.control)
                    .justify_between()
                    .items_center()
                    .child(div().text_caption().child("Moved to Trash"))
                    .child(
                        Button::new("ws-undo-delete")
                            .outline()
                            .xsmall()
                            .label("Undo")
                            .on_click(cx.listener(move |v, _, _, cx| {
                                v.undo_delete(deleted_id, cx);
                            })),
                    ),
            )
        })
        .child(
            div()
                .id("ws-sidebar-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(list),
        )
        .child(
            v_flex()
                .gap_1()
                .pt_2()
                .border_t_1()
                .border_color(pal.border)
                .child(
                    Button::new("ws-import-legacy")
                        .outline()
                        .small()
                        .w_full()
                        .label("Import Windows Manager")
                        .on_click(cx.listener(|v, _, _, cx| v.import_legacy(cx))),
                ),
        )
}
