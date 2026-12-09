//! Interactive capture overlays for Workspace Studio, matching Windows Manager:
//! - **Capture Current Workspace…**: named-profile prompt modal
//! - **Choose What to Save…**: live monitor / Space / window checklist modal
//!   with real macOS app icons and live selection counts

use std::collections::{BTreeMap, BTreeSet};

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, img, prelude::FluentBuilder as _, px, rgba,
};
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    v_flex,
};
use openlogi_workspaces_core::model::{DisplayIdentity, DisplaySpaces, SpacePlacement};
use openlogi_workspaces_core::restore::LiveWindow;

use super::WorkspacesView;
use crate::ui::theme::{Palette, Typography as _};

type CaptureRow = (LiveWindow, SpacePlacement, String);

/// Active capture dialog shown over Workspace Studio.
#[derive(Clone, Debug)]
pub(super) enum CaptureModalState {
    /// Prompt the user for a profile name, then capture the entire live desk.
    NamedCapture,
    /// Live selective capture checklist: tick monitors, Spaces, or individual windows.
    SelectiveCapture {
        displays: Vec<DisplayIdentity>,
        spaces: Vec<DisplaySpaces>,
        windows: Vec<CaptureRow>,
        selected_wids: BTreeSet<u32>,
    },
}

#[expect(
    clippy::too_many_lines,
    reason = "renders either the named-capture modal or the hierarchical monitor/Space/window checklist modal"
)]
pub(super) fn render_capture_modal(
    view: &WorkspacesView,
    modal: &CaptureModalState,
    pal: &Palette,
    cx: &mut Context<WorkspacesView>,
) -> AnyElement {
    let card = match modal {
        CaptureModalState::NamedCapture => v_flex()
            .w(px(420.0))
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
                            .child(tr!("workspaces.capture.title")),
                    )
                    .child(
                        div()
                            .text_caption()
                            .text_color(pal.text_muted)
                            .child(tr!("workspaces.capture.name_desc")),
                    ),
            )
            .child(Input::new(&view.capture_name_input).small())
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .pt_1()
                    .child(
                        Button::new("cap-named-switch-3s")
                            .ghost()
                            .small()
                            .label(tr!("workspaces.capture.switch_3s"))
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.capture_modal = None;
                                v.start_capture_in_3s(cx);
                            })),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("cap-named-cancel")
                                    .outline()
                                    .small()
                                    .label(tr!("workspaces.common.cancel"))
                                    .on_click(cx.listener(|v, _, _, cx| {
                                        v.capture_modal = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("cap-named-save")
                                    .primary()
                                    .small()
                                    .label(tr!("workspaces.capture.capture_save"))
                                    .on_click(cx.listener(|v, _, _, cx| {
                                        v.commit_named_capture(cx);
                                    })),
                            ),
                    ),
            ),

        CaptureModalState::SelectiveCapture {
            displays,
            windows,
            selected_wids,
            ..
        } => {
            let total_count = windows.len();
            let chosen_count = selected_wids.len();

            let mut tree = v_flex().w_full().gap_2p5();
            for (di, disp) in displays.iter().enumerate() {
                let on_disp: Vec<&CaptureRow> = windows
                    .iter()
                    .filter(|(_, _, du)| du.eq_ignore_ascii_case(&disp.uuid))
                    .collect();
                if on_disp.is_empty() {
                    continue;
                }
                let disp_wids: Vec<u32> = on_disp.iter().map(|(w, _, _)| w.window_id).collect();
                let disp_selected = disp_wids
                    .iter()
                    .filter(|id| selected_wids.contains(id))
                    .count();
                let all_disp_on = disp_selected == disp_wids.len();
                let disp_wids_click = disp_wids.clone();

                let disp_title = if disp.is_main {
                    format!("★ {} ({}/{})", disp.name, disp_selected, disp_wids.len())
                } else {
                    format!("{} ({}/{})", disp.name, disp_selected, disp_wids.len())
                };

                let mut groups: BTreeMap<(u8, u32), Vec<&CaptureRow>> = BTreeMap::new();
                for entry in &on_disp {
                    let key = match entry.1 {
                        SpacePlacement::Desktop { number } => (0, number),
                        SpacePlacement::FullScreen { position } => (1, position),
                        SpacePlacement::AllDesktops => (2, 0),
                        SpacePlacement::Unknown => (3, 0),
                    };
                    groups.entry(key).or_default().push(*entry);
                }

                let mut mon_box = v_flex()
                    .w_full()
                    .p_2p5()
                    .gap_1p5()
                    .rounded(px(10.0))
                    .bg(rgba(0x1112_19ff))
                    .border_1()
                    .border_color(rgba(0x282a_36ff))
                    .child(
                        h_flex()
                            .id(("cap-sel-mon", di))
                            .w_full()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .on_click(cx.listener(move |v, _, _, cx| {
                                v.toggle_selective_group(&disp_wids_click, cx);
                            }))
                            .child(checkbox_badge(all_disp_on, disp_selected > 0))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(disp_title),
                            ),
                    );

                for (gi, ((kind, num), items)) in groups.into_iter().enumerate() {
                    let grp_wids: Vec<u32> = items.iter().map(|(w, _, _)| w.window_id).collect();
                    let grp_sel = grp_wids
                        .iter()
                        .filter(|id| selected_wids.contains(id))
                        .count();
                    let all_grp_on = grp_sel == grp_wids.len();
                    let grp_label = match kind {
                        0 if items.len() == 1 => tr!(
                            "workspaces.capture.desktop_windows_singular",
                            number => num.to_string(),
                            count => items.len().to_string()
                        )
                        .to_string(),
                        0 => tr!(
                            "workspaces.capture.desktop_windows_plural",
                            number => num.to_string(),
                            count => items.len().to_string()
                        )
                        .to_string(),
                        1 => {
                            let app = items.first().map_or_else(|| tr!("workspaces.capture.app_fallback").to_string(), |(w, _, _)| w.app.name.clone());
                            tr!("workspaces.capture.fullscreen_space", app => app.clone()).to_string()
                        }
                        2 => tr!("workspaces.capture.all_desktops_count", count => items.len().to_string()).to_string(),
                        _ => tr!("workspaces.capture.other_windows_count", count => items.len().to_string()).to_string(),
                    };

                    let mut grp_col = v_flex().pl_4().gap_1().child(
                        h_flex()
                            .id(("cap-sel-grp", di * 100 + gi))
                            .items_center()
                            .gap_2()
                            .py_0p5()
                            .cursor_pointer()
                            .on_click(cx.listener(move |v, _, _, cx| {
                                v.toggle_selective_group(&grp_wids, cx);
                            }))
                            .child(checkbox_badge(all_grp_on, grp_sel > 0))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(grp_label),
                            ),
                    );

                    for (wi, (win, _, _)) in items.into_iter().enumerate() {
                        let wid = win.window_id;
                        let checked = selected_wids.contains(&wid);
                        let icon = view
                            .icon_for_app(win.app.bundle_id.as_deref(), &win.app.name)
                            .cloned();
                        let row_title = match &win.title {
                            Some(t) if !t.is_empty() => format!("{} — {}", win.app.name, t),
                            _ => win.app.name.clone(),
                        };
                        grp_col = grp_col.child(
                            h_flex()
                                .id(("cap-sel-win", di * 1000 + gi * 100 + wi))
                                .pl_4()
                                .py_0p5()
                                .px_1p5()
                                .rounded(px(5.0))
                                .items_center()
                                .gap_1p5()
                                .cursor_pointer()
                                .hover(|el| el.bg(rgba(0x1f21_2dff)))
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    v.toggle_selective_window(wid, cx);
                                }))
                                .child(checkbox_badge(checked, false))
                                .when_some(icon, |r, p| {
                                    r.child(img(p).w(px(14.0)).h(px(14.0)).rounded(px(3.0)))
                                })
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(if checked {
                                            pal.text_primary
                                        } else {
                                            pal.text_muted
                                        })
                                        .truncate()
                                        .child(row_title),
                                ),
                        );
                    }
                    mon_box = mon_box.child(grp_col);
                }

                tree = tree.child(mon_box);
            }

            if windows.is_empty() {
                tree = tree.child(
                    div()
                        .p_4()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(tr!("workspaces.capture.none_found")),
                );
            }

            v_flex()
                .w(px(540.0))
                .max_h(px(560.0))
                .p_5()
                .gap_3()
                .rounded(px(14.0))
                .bg(rgba(0x1819_22fc))
                .border_1()
                .border_color(rgba(0x3638_48ff))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
                                        .text_size(px(15.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .child(tr!("workspaces.capture.choose_title")),
                                )
                                .child(div().text_caption().text_color(pal.text_muted).child(
                                    tr!("workspaces.capture.selected_of", chosen => chosen_count.to_string(), total => total_count.to_string()),
                                )),
                        )
                        .child(
                            h_flex()
                                .gap_1()
                                .child(
                                    Button::new("cap-sel-all")
                                        .outline()
                                        .xsmall()
                                        .label(tr!("workspaces.common.select_all"))
                                        .on_click(cx.listener(|v, _, _, cx| {
                                            v.set_all_selective(true, cx);
                                        })),
                                )
                                .child(
                                    Button::new("cap-sel-none")
                                        .ghost()
                                        .xsmall()
                                        .label(tr!("workspaces.common.clear"))
                                        .on_click(cx.listener(|v, _, _, cx| {
                                            v.set_all_selective(false, cx);
                                        })),
                                ),
                        ),
                )
                .child(
                    div()
                        .id("cap-sel-scroll")
                        .flex_1()
                        .min_h(px(140.0))
                        .max_h(px(330.0))
                        .overflow_y_scroll()
                        .pr_1()
                        .child(tree),
                )
                .child(Input::new(&view.capture_name_input).small())
                .child(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("cap-sel-cancel")
                                .outline()
                                .small()
                                .label(tr!("workspaces.common.cancel"))
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.capture_modal = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("cap-sel-save")
                                .primary()
                                .small()
                                .label(tr!("workspaces.capture.save_profile", count => chosen_count.to_string()))
                                .disabled(chosen_count == 0)
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.commit_selective_capture(cx);
                                })),
                        ),
                )
        }
    };

    div()
        .id("ws-capture-modal-backdrop")
        .absolute()
        .inset_0()
        .bg(rgba(0x0000_0099))
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|v, _, _, cx| {
                v.capture_modal = None;
                cx.notify();
            }),
        )
        .child(card)
        .into_any_element()
}

fn checkbox_badge(checked: bool, partial: bool) -> AnyElement {
    let (bg, border, glyph) = if checked {
        (rgba(0x5c6b_f0ff), rgba(0x7c8a_ffff), "✓")
    } else if partial {
        (rgba(0x5c6b_f055), rgba(0x7c8a_ffff), "−")
    } else {
        (rgba(0x1617_20ff), rgba(0x3a3d_4dff), "")
    };
    div()
        .w(px(15.0))
        .h(px(15.0))
        .rounded(px(4.0))
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(10.0))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(gpui::white())
        .flex_shrink_0()
        .child(glyph)
        .into_any_element()
}
