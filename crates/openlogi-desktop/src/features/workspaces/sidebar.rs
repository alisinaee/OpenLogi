//! Left collapsible profile list sidebar modeled on Windows Manager:
//! - Profile rows with icon, name, `N windows · M monitors` subtitle, and inline actions
//! - Undo Trash recovery banner
//! - Bottom-pinned `+ New Profile ⌄` popover (Capture Current / Capture App / New Blank / Import Legacy)

use gpui::SharedString;
use gpui::{
    Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px, rgba,
};
use gpui_kit::component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::ContextMenuExt as _,
    v_flex,
};
use openlogi_workspaces_core::menu::{self, MenuTarget};
use openlogi_workspaces_core::studio_map::DraftSession;

use super::WorkspacesView;
use super::context_menu::populate_popup_menu;
use crate::ui::theme::{Palette, Typography as _};

#[expect(
    clippy::too_many_lines,
    reason = "renders the profile list, delete-undo banner, and bottom + New Profile menu"
)]
pub(super) fn render_sidebar(
    view: &WorkspacesView,
    pal: &Palette,
    width: f32,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let is_dirty = view.draft.as_ref().is_some_and(DraftSession::is_dirty);
    let mut list = v_flex().gap_1().w_full().flex_1();

    list = list.child(
        h_flex()
            .px_2()
            .pt_0p5()
            .pb_1()
            .justify_between()
            .items_center()
            .child(
                div()
                    .text_size(px(10.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(pal.text_muted)
                    .child(tr!("workspaces.sidebar.section_workspaces")),
            ),
    );

    if view.profiles.is_empty() {
        list = list.child(
            v_flex()
                .p_3()
                .gap_2()
                .rounded(px(8.0))
                .border_1()
                .border_color(pal.border)
                .bg(pal.page)
                .child(
                    div()
                        .text_body()
                        .child(tr!("workspaces.sidebar.empty_title")),
                )
                .child(
                    div()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(tr!("workspaces.sidebar.empty_body")),
                ),
        );
    } else {
        for prof in &view.profiles {
            let id = prof.id;
            let selected = view.selected_profile_id == Some(id);
            let disp_count = prof.display_count.max(1);
            let subtitle = tr!(
                "workspaces.sidebar.window_monitor_counts",
                windows => prof.window_count.to_string(),
                monitors => disp_count.to_string()
            )
            .to_string();

            let hotkey_pill = prof
                .hotkey
                .as_ref()
                .map(openlogi_core::binding::KeyCombo::compact_macos_label);
            let row_ctx = view.menu_context_for(None, None, Some(id), cx);
            let row_entries = menu::build(MenuTarget::WorkspaceRow { profile_id: id }, &row_ctx);
            let row_weak = cx.entity().downgrade();
            list = list.child(
                div()
                    .id(("ws-profile-row", id.as_u128() as usize))
                    .group("ws-row")
                    .px_2p5()
                    .py_2()
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(if selected {
                        rgba(0x2628_38ff)
                    } else {
                        rgba(0x0000_0000)
                    })
                    .border_1()
                    .border_color(if selected {
                        rgba(0x464a_66ff)
                    } else {
                        rgba(0x0000_0000)
                    })
                    .hover(|el| {
                        el.bg(if selected {
                            rgba(0x2628_38ff)
                        } else {
                            rgba(0x1b1c_24ff)
                        })
                    })
                    .on_click(cx.listener(move |v, _, _, cx| v.select_profile(id, cx)))
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .w(px(22.0))
                                            .h(px(22.0))
                                            .rounded(px(5.0))
                                            .bg(if selected {
                                                rgba(0x5c6b_f033)
                                            } else {
                                                rgba(0x1e20_2aff)
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(11.0))
                                            .text_color(if selected {
                                                rgba(0x8896_ffff).into()
                                            } else {
                                                pal.text_muted
                                            })
                                            .child("⊞"),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap_0()
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .text_size(px(12.5))
                                                            .font_weight(if selected {
                                                                gpui::FontWeight::SEMIBOLD
                                                            } else {
                                                                gpui::FontWeight::MEDIUM
                                                            })
                                                            .text_color(pal.text_primary)
                                                            .truncate()
                                                            .child(prof.name.clone()),
                                                    )
                                                    .when_some(hotkey_pill, |r, pill| {
                                                        r.child(
                                                            div()
                                                                .px_1()
                                                                .py_0()
                                                                .rounded(px(4.0))
                                                                .bg(pal.control)
                                                                .text_size(px(10.0))
                                                                .text_color(pal.text_muted)
                                                                .child(pill),
                                                        )
                                                    })
                                                    .when(selected && is_dirty, |r| {
                                                        r.child(
                                                            div()
                                                                .w(px(6.0))
                                                                .h(px(6.0))
                                                                .rounded(px(999.0))
                                                                .bg(rgba(0xf59e_0bff)),
                                                        )
                                                    })
                                                    .child(
                                                        div()
                                                            .id((
                                                                "ws-row-run",
                                                                id.as_u128() as usize,
                                                            ))
                                                            .px_1()
                                                            .py_0p5()
                                                            .rounded(px(4.0))
                                                            .text_size(px(10.5))
                                                            .text_color(pal.text_muted)
                                                            .opacity(if selected {
                                                                1.0
                                                            } else {
                                                                0.0
                                                            })
                                                            .group_hover("ws-row", |s| {
                                                                s.opacity(1.0)
                                                            })
                                                            .hover(|s| {
                                                                s.bg(rgba(0x3a3e_58ff))
                                                                    .text_color(pal.text_primary)
                                                            })
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                |_, _, cx| cx.stop_propagation(),
                                                            )
                                                            .on_click(cx.listener(
                                                                move |v, _, _, cx| {
                                                                    v.run_profile_by_id(id, cx);
                                                                },
                                                            ))
                                                            .child("▶"),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .text_color(pal.text_muted)
                                                    .truncate()
                                                    .child(subtitle),
                                            ),
                                    ),
                            )
                            .when(selected, |col| {
                                col.child(
                                    v_flex()
                                        .gap_1()
                                        .pt_1()
                                        .pl(px(30.0))
                                        .child(
                                            h_flex()
                                                .gap_1()
                                                .child(
                                                    Button::new(("ws-dup", id.as_u128() as usize))
                                                        .outline()
                                                        .xsmall()
                                                        .label(tr!("workspaces.common.duplicate"))
                                                        .on_click(cx.listener(
                                                            move |v, _, _, cx| {
                                                                v.duplicate_selected(cx);
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    Button::new(("ws-del", id.as_u128() as usize))
                                                        .ghost()
                                                        .xsmall()
                                                        .label(tr!("workspaces.common.delete"))
                                                        .on_click(cx.listener(
                                                            move |v, _, window, cx| {
                                                                v.delete_profile(id, window, cx);
                                                            },
                                                        )),
                                                ),
                                        )
                                        .child(
                                            Button::new(("ws-assign-mouse", id.as_u128() as usize))
                                                .ghost()
                                                .xsmall()
                                                .label(tr!(
                                                    "workspaces.sidebar.assign_mouse_button"
                                                ))
                                                .on_click(cx.listener(move |v, _, _, cx| {
                                                    v.assign_profile_to_mouse(id, cx);
                                                })),
                                        ),
                                )
                            }),
                    )
                    .context_menu(move |menu, window, cx| {
                        populate_popup_menu(menu, &row_entries, &row_weak, window, cx)
                    }),
            );
        }
    }

    // Shortcuts section in the sidebar.
    list = list.child(
        h_flex()
            .px_2()
            .pt_3()
            .pb_1()
            .justify_between()
            .items_center()
            .child(
                div()
                    .text_size(px(10.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(pal.text_muted)
                    .child(tr!("workspaces.sidebar.section_shortcuts")),
            )
            .child(
                Button::new("ws-new-shortcut-hdr")
                    .ghost()
                    .xsmall()
                    .label("+")
                    .on_click(cx.listener(|v, _, _, cx| v.create_shortcut_from_template(0, cx))),
            ),
    );
    if view.shortcuts.is_empty() {
        list = list.child(
            div()
                .px_2p5()
                .py_1p5()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("workspaces.shortcuts.sidebar_empty")),
        );
    } else {
        for sc in &view.shortcuts {
            let sid = sc.id;
            let selected =
                view.mode == super::StudioMode::Shortcut && view.selected_shortcut_id == Some(sid);
            let sc_subtitle = tr!(
                "workspaces.shortcuts.item_count",
                count => sc.item_count.to_string()
            )
            .to_string();
            let hk_pill = sc
                .hotkey
                .as_ref()
                .map(openlogi_core::binding::KeyCombo::compact_macos_label);
            let sc_ctx = view.menu_context_for_shortcut(sc, cx);
            let sc_entries = menu::build(MenuTarget::ShortcutRow { shortcut_id: sid }, &sc_ctx);
            let sc_weak = cx.entity().downgrade();
            list = list.child(
                div()
                    .id(("ws-shortcut-row", sid.as_u128() as usize))
                    .group("sc-row")
                    .px_2p5()
                    .py_2()
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(if selected {
                        rgba(0x2628_38ff)
                    } else {
                        rgba(0x0000_0000)
                    })
                    .border_1()
                    .border_color(if selected {
                        rgba(0x464a_66ff)
                    } else {
                        rgba(0x0000_0000)
                    })
                    .hover(|el| {
                        el.bg(if selected {
                            rgba(0x2628_38ff)
                        } else {
                            rgba(0x1b1c_24ff)
                        })
                    })
                    .on_click(cx.listener(move |v, _, _, cx| v.select_shortcut(sid, cx)))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .w(px(22.0))
                                    .h(px(22.0))
                                    .rounded(px(5.0))
                                    .bg(if selected {
                                        rgba(0x5c6b_f033)
                                    } else {
                                        rgba(0x1e20_2aff)
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.0))
                                    .text_color(if selected {
                                        rgba(0x8896_ffff).into()
                                    } else {
                                        pal.text_muted
                                    })
                                    .child("⚡"),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_0()
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(px(12.5))
                                                    .font_weight(if selected {
                                                        gpui::FontWeight::SEMIBOLD
                                                    } else {
                                                        gpui::FontWeight::MEDIUM
                                                    })
                                                    .text_color(pal.text_primary)
                                                    .truncate()
                                                    .child(sc.name.clone()),
                                            )
                                            .when_some(hk_pill, |r, pill| {
                                                r.child(
                                                    div()
                                                        .px_1()
                                                        .py_0()
                                                        .rounded(px(4.0))
                                                        .bg(pal.control)
                                                        .text_size(px(10.0))
                                                        .text_color(pal.text_muted)
                                                        .child(pill),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .id(("sc-row-run", sid.as_u128() as usize))
                                                    .px_1()
                                                    .py_0p5()
                                                    .rounded(px(4.0))
                                                    .text_size(px(10.5))
                                                    .text_color(pal.text_muted)
                                                    .opacity(if selected { 1.0 } else { 0.0 })
                                                    .group_hover("sc-row", |s| s.opacity(1.0))
                                                    .hover(|s| {
                                                        s.bg(rgba(0x3a3e_58ff))
                                                            .text_color(pal.text_primary)
                                                    })
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation();
                                                    })
                                                    .on_click(cx.listener(move |v, _, _, cx| {
                                                        v.run_shortcut_by_id(sid, cx);
                                                    }))
                                                    .child("▶"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(pal.text_muted)
                                            .truncate()
                                            .child(sc_subtitle),
                                    ),
                            ),
                    )
                    .context_menu(move |menu, window, cx| {
                        populate_popup_menu(menu, &sc_entries, &sc_weak, window, cx)
                    }),
            );
        }
    }

    let menu_item = |id: &'static str, label: SharedString| {
        div()
            .id(id)
            .w_full()
            .px_2p5()
            .py_1p5()
            .rounded(px(6.0))
            .cursor_pointer()
            .hover(|el| el.bg(rgba(0x2a2c_3cff)))
            .text_size(px(12.0))
            .text_color(pal.text_primary)
            .child(label)
    };

    v_flex()
        .relative()
        .w(px(width))
        .h_full()
        .p_2p5()
        .gap_2()
        .border_r_1()
        .border_color(pal.border)
        .bg(rgba(0x1314_1aff))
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
                    .child(
                        div()
                            .text_caption()
                            .child(tr!("workspaces.sidebar.moved_to_trash")),
                    )
                    .child(
                        Button::new("ws-undo-delete")
                            .outline()
                            .xsmall()
                            .label(tr!("workspaces.common.undo"))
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
        .when(view.show_new_profile_menu, |col| {
            col.child(
                v_flex()
                    .w_full()
                    .p_1p5()
                    .gap_0p5()
                    .rounded(px(9.0))
                    .bg(rgba(0x1e1f_28ff))
                    .border_1()
                    .border_color(rgba(0x3436_44ff))
                    .child(
                        menu_item(
                            "ws-menu-cap-all",
                            tr!("workspaces.sidebar.menu_capture_all"),
                        )
                        .on_click(cx.listener(|v, _, _, cx| v.open_named_capture(cx))),
                    )
                    .child(
                        menu_item(
                            "ws-menu-choose",
                            tr!("workspaces.common.choose_what_to_save"),
                        )
                        .on_click(cx.listener(|v, _, _, cx| v.open_selective_capture(cx))),
                    )
                    .child(
                        menu_item("ws-menu-cap-3s", tr!("workspaces.common.capture_3s"))
                            .on_click(cx.listener(|v, _, _, cx| v.start_capture_in_3s(cx))),
                    )
                    .child(
                        menu_item(
                            "ws-menu-cap-app",
                            tr!("workspaces.sidebar.menu_capture_app"),
                        )
                        .on_click(cx.listener(|v, _, _, cx| v.capture_active_app(cx))),
                    )
                    .child(
                        menu_item("ws-menu-blank", tr!("workspaces.sidebar.menu_blank"))
                            .on_click(cx.listener(|v, _, _, cx| v.create_blank_profile(cx))),
                    )
                    .child(
                        menu_item(
                            "ws-menu-import",
                            tr!("workspaces.common.import_windows_manager"),
                        )
                        .on_click(cx.listener(|v, _, _, cx| v.import_legacy(cx))),
                    ),
            )
        })
        .child(
            h_flex()
                .pt_2()
                .border_t_1()
                .border_color(pal.border)
                .items_center()
                .justify_between()
                .child(
                    div()
                        .id("ws-new-profile-trigger")
                        .flex_1()
                        .px_2()
                        .py_1p5()
                        .rounded(px(7.0))
                        .cursor_pointer()
                        .hover(|el| el.bg(rgba(0x1f20_2aff)))
                        .text_size(px(12.0))
                        .text_color(pal.text_muted)
                        .child(tr!("workspaces.sidebar.new_profile"))
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.show_new_profile_menu = !v.show_new_profile_menu;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("ws-refresh")
                        .ghost()
                        .xsmall()
                        .label("↻")
                        .on_click(cx.listener(|v, _, _, cx| v.refresh_from_agent(cx))),
                ),
        )
}
