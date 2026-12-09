//! Windows Manager-style Workspace Studio top toolbar (`View | Edit | Layouts`
//! centered indigo pill + Edit/View mode actions) and Edit sub-header profile
//! name editor with dirty indicator.

use gpui::SharedString;
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px, rgba,
};
use gpui_kit::component::{
    IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    v_flex,
};
use openlogi_workspaces_core::studio_map::{DraftSession, validate_profile_draft};

use super::{InspectorTab, StudioMode, WorkspacesView};
use crate::ui::theme::{Palette, Typography as _};

#[expect(
    clippy::too_many_lines,
    reason = "renders the full 3-zone Windows Manager toolbar with centered mode pill and problems popover"
)]
pub(super) fn render_toolbar(
    view: &WorkspacesView,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let is_view = view.mode == StudioMode::View;
    let is_edit = view.mode == StudioMode::Edit;
    let is_live = view.mode == StudioMode::Live;
    let is_layouts = view.mode == StudioMode::Layouts;
    let has_profile = view.selected_profile_id.is_some();
    let is_dirty = view.draft.as_ref().is_some_and(DraftSession::is_dirty);

    let (title_text, subtitle_text) = if view.mode == StudioMode::Shortcut {
        if let Some(sc) = view.editing_shortcut.as_ref() {
            (
                sc.name.clone(),
                tr!("workspaces.shortcuts.item_count", count => sc.items.len().to_string())
                    .to_string(),
            )
        } else {
            (
                tr!("workspaces.sidebar.section_shortcuts").to_string(),
                tr!("workspaces.toolbar.no_profile").to_string(),
            )
        }
    } else if let Some(prof) = view.active_profile() {
        (
            prof.name.clone(),
            tr!(
                "workspaces.toolbar.summary",
                windows => prof.windows.len().to_string(),
                monitors => prof.displays.len().to_string()
            )
            .to_string(),
        )
    } else {
        (
            tr!("nav.workspaces").to_string(),
            tr!("workspaces.toolbar.no_profile").to_string(),
        )
    };

    let problems = view
        .active_profile()
        .map(validate_profile_draft)
        .unwrap_or_default();

    // Left zone: sidebar toggle + active profile title & summary.
    let left = h_flex()
        .gap_2()
        .items_center()
        .min_w(px(190.0))
        .child(
            Button::new("studio-toggle-sidebar")
                .small()
                .ghost()
                .label(if view.sidebar_shown { "◧" } else { "▤" })
                .on_click(cx.listener(|v, _, _, cx| {
                    v.sidebar_shown = !v.sidebar_shown;
                    v.persist_studio_layout(cx);
                    cx.notify();
                })),
        )
        .child(
            v_flex()
                .gap_0()
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .truncate()
                        .child(title_text),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(pal.text_muted)
                        .truncate()
                        .child(subtitle_text),
                ),
        );

    // Center zone: Windows Manager segmented `[ View | Edit | Layouts ]` indigo pill.
    let mode_btn = |id: &'static str, label: SharedString, active: bool| {
        div()
            .id(id)
            .px_3()
            .py_1()
            .rounded(px(999.0))
            .cursor_pointer()
            .bg(if active {
                rgba(0x5c6b_f0ff)
            } else {
                rgba(0x0000_0000)
            })
            .text_size(px(12.0))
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
            .child(label)
    };

    let center = h_flex()
        .p_0p5()
        .gap_0p5()
        .items_center()
        .rounded(px(999.0))
        .bg(rgba(0x1617_1fff))
        .border_1()
        .border_color(rgba(0x2d2e_38ff))
        .child(
            mode_btn(
                "studio-mode-view",
                tr!("workspaces.toolbar.mode_view"),
                is_view,
            )
            .on_click(cx.listener(|v, _, _, cx| {
                v.close_popovers();
                v.mode = StudioMode::View;
                cx.notify();
            })),
        )
        .child(
            mode_btn(
                "studio-mode-edit",
                tr!("workspaces.toolbar.mode_edit"),
                is_edit,
            )
            .on_click(cx.listener(|v, _, _, cx| {
                v.enter_edit_mode(cx);
            })),
        )
        .child(
            mode_btn(
                "studio-mode-live",
                tr!("workspaces.toolbar.mode_live"),
                is_live,
            )
            .on_click(cx.listener(|v, _, _, cx| {
                v.enter_live_mode(cx);
            })),
        )
        .child(
            mode_btn(
                "studio-mode-layouts",
                tr!("workspaces.toolbar.mode_layouts"),
                is_layouts,
            )
            .on_click(cx.listener(|v, _, _, cx| {
                v.close_popovers();
                v.mode = StudioMode::Layouts;
                cx.notify();
            })),
        );

    // Right zone: mode-specific actions matching Windows Manager.
    let right = h_flex()
        .relative()
        .gap_1p5()
        .items_center()
        .when(is_edit, |row| {
            let problem_count = problems.len();
            row.child(
                Button::new("studio-cancel-edit")
                    .ghost()
                    .small()
                    .label(tr!("workspaces.common.cancel"))
                    .on_click(cx.listener(|v, _, _, cx| v.discard_draft(cx))),
            )
            .child(
                Button::new("studio-undo")
                    .ghost()
                    .small()
                    .label("↩")
                    .on_click(cx.listener(|v, _, _, cx| v.undo_edit(cx))),
            )
            .child(
                Button::new("studio-redo")
                    .ghost()
                    .small()
                    .label("↪")
                    .on_click(cx.listener(|v, _, _, cx| v.redo_edit(cx))),
            )
            .when(problem_count > 0, |r| {
                r.child(
                    Button::new("studio-problems")
                        .ghost()
                        .small()
                        .label(format!("⚠ {problem_count}"))
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.show_problems_popover = !v.show_problems_popover;
                            cx.notify();
                        })),
                )
            })
            .child(
                div()
                    .id("studio-save")
                    .px_3()
                    .py_1()
                    .rounded(px(7.0))
                    .cursor_pointer()
                    .bg(if is_dirty {
                        rgba(0x5c6b_f0ff)
                    } else {
                        rgba(0x2c2e_3bff)
                    })
                    .border_1()
                    .border_color(if is_dirty {
                        rgba(0x7c8a_ffff)
                    } else {
                        rgba(0x3a3c_4aff)
                    })
                    .text_size(px(12.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(gpui::white())
                    .child(tr!("workspaces.common.save"))
                    .on_click(cx.listener(|v, _, _, cx| v.save_draft(cx))),
            )
        })
        .when(is_view, |row| {
            row.child(
                Button::new("studio-capture")
                    .outline()
                    .small()
                    .label(tr!("workspaces.toolbar.capture"))
                    .on_click(cx.listener(|v, _, _, cx| v.open_named_capture(cx))),
            )
            .child(
                Button::new("studio-choose-save")
                    .outline()
                    .small()
                    .label(tr!("workspaces.common.choose_what_to_save"))
                    .on_click(cx.listener(|v, _, _, cx| v.open_selective_capture(cx))),
            )
            .child(
                Button::new("studio-capture-3s")
                    .outline()
                    .small()
                    .label(tr!("workspaces.toolbar.capture_3s"))
                    .on_click(cx.listener(|v, _, _, cx| v.start_capture_in_3s(cx))),
            )
            .when(has_profile, |r| {
                r.child(
                    Button::new("studio-compare")
                        .outline()
                        .small()
                        .label(tr!("workspaces.common.compare"))
                        .on_click(cx.listener(|v, _, _, cx| v.verify_selected(cx))),
                )
                .child(
                    Button::new("studio-preview")
                        .outline()
                        .small()
                        .label(tr!("workspaces.common.preview"))
                        .on_click(cx.listener(|v, _, _, cx| v.preview_selected(cx))),
                )
                .child(
                    div()
                        .id("studio-run")
                        .px_3()
                        .py_1()
                        .rounded(px(7.0))
                        .cursor_pointer()
                        .bg(rgba(0x5c6b_f0ff))
                        .border_1()
                        .border_color(rgba(0x7c8a_ffff))
                        .text_size(px(12.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(gpui::white())
                        .child(tr!("workspaces.toolbar.run"))
                        .on_click(cx.listener(|v, _, _, cx| v.run_selected(cx))),
                )
            })
        })
        .when(has_profile, |row| {
            let win_count = view.active_profile().map_or(0, |p| p.windows.len());
            let apps_active = view.inspector_shown && view.inspector_tab == InspectorTab::Apps;
            row.child(
                Button::new("studio-apps-chip")
                    .small()
                    .when(apps_active, Button::primary)
                    .when(!apps_active, Button::outline)
                    .label(tr!("workspaces.toolbar.apps_chip", count => win_count.to_string()))
                    .on_click(cx.listener(|v, _, _, cx| {
                        if v.inspector_shown && v.inspector_tab == InspectorTab::Apps {
                            v.inspector_shown = false;
                        } else {
                            v.inspector_tab = InspectorTab::Apps;
                            v.inspector_shown = true;
                        }
                        v.persist_studio_layout(cx);
                        cx.notify();
                    })),
            )
        })
        .child(
            Button::new("studio-toggle-inspector")
                .ghost()
                .small()
                .label(if view.inspector_shown { "◨" } else { "⊞" })
                .on_click(cx.listener(|v, _, _, cx| {
                    v.inspector_shown = !v.inspector_shown;
                    v.persist_studio_layout(cx);
                    cx.notify();
                })),
        )
        .child(
            Button::new("workspaces-open-settings")
                .ghost()
                .small()
                .icon(IconName::Settings)
                .on_click(|_, _, cx| {
                    crate::windows::settings::open_at(
                        crate::windows::settings::SettingsPage::Workspaces,
                        cx,
                    );
                }),
        )
        .when(view.show_problems_popover && !problems.is_empty(), |r| {
            let mut pop = v_flex()
                .absolute()
                .right(px(64.0))
                .top(px(34.0))
                .w(px(280.0))
                .p_2p5()
                .gap_1()
                .rounded(px(10.0))
                .bg(rgba(0x1c1d_24fa))
                .border_1()
                .border_color(rgba(0x3a3b_46ff))
                .child(
                    div()
                        .text_caption()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(tr!("workspaces.toolbar.problems")),
                );
            for prob in &problems {
                pop = pop.child(
                    div()
                        .text_caption()
                        .text_color(rgba(0xf59e_0bff))
                        .child(format!("• {}", prob.message)),
                );
            }
            r.child(pop)
        });

    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .px_3()
        .py_1p5()
        .gap_2()
        .border_b_1()
        .border_color(pal.border)
        .bg(pal.panel)
        .child(left)
        .child(center)
        .child(right)
}

/// Windows Manager Edit-mode sub-header bar directly above the canvas:
/// `[ ⊞ icon ] [ editable profile name ] •`
pub(super) fn render_edit_subheader(
    view: &WorkspacesView,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let is_dirty = view.draft.as_ref().is_some_and(DraftSession::is_dirty);
    h_flex()
        .w_full()
        .px_3()
        .py_1p5()
        .gap_2()
        .items_center()
        .bg(rgba(0x1213_18ff))
        .border_b_1()
        .border_color(pal.border)
        .child(
            div()
                .w(px(24.0))
                .h(px(24.0))
                .rounded(px(6.0))
                .bg(rgba(0x1e20_2bff))
                .border_1()
                .border_color(rgba(0x3234_44ff))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.0))
                .text_color(pal.text_muted)
                .child("⊞"),
        )
        .child(
            div()
                .w(px(250.0))
                .child(Input::new(&view.name_input).small()),
        )
        .when(is_dirty, |row| {
            row.child(
                div()
                    .w(px(8.0))
                    .h(px(8.0))
                    .rounded(px(999.0))
                    .bg(rgba(0xf59e_0bff)),
            )
        })
        .child(div().flex_1())
        .child(
            Button::new("studio-toggle-app-library")
                .small()
                .when(view.show_app_library, Button::primary)
                .when(!view.show_app_library, Button::outline)
                .label(tr!("workspaces.toolbar.app_library"))
                .on_click(cx.listener(|v, _, _, cx| v.toggle_app_library(cx))),
        )
}
