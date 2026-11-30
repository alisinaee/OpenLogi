//! Visual 2-column Workspaces Command Center rendered on the Overlay's
//! dedicated `Workspaces` page (`RowKind::Workspaces`).
//!
//! Layout:
//! - **Top Command Bar**: capture all / capture active app / open Studio
//! - **Left Column (~34%)**: rich Profile Gallery cards, each with its own live
//!   miniature multi-display spatial minimap, app tags, and 1-click Restore
//! - **Right Column (~66%)**: large interactive Multi-Monitor Spatial Preview
//!   for the selected profile with per-display Space Strip tabs (`D1`, `D2`,
//!   `FS`, `All`), per-display Restore, Update/Duplicate/Delete, and clickable
//!   window tiles + app chips
//! - **Bottom Control Dock**: 1-click frontmost-window tiling (`Left`, `Right`,
//!   `Top`, `Bottom`, `Center`, `Full`, `Full Screen`, `Prev/Next Display`) and
//!   per-monitor `Move` / `FS` / `Capture` controls

use std::collections::{BTreeMap, BTreeSet};

use gpui::{
    AnyElement, Context, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, hsla,
    prelude::FluentBuilder as _, px, rgba,
};
use openlogi_core::switcher_layout::{
    ViewRow, WorkspacePreviewDisplay, WorkspacePreviewWindow, WorkspaceRowItem, logical_px,
};
use openlogi_core::workspaces::{DisplayDirection, WindowSizeDirection};
use openlogi_ipc::SwitcherWorkspaceAction;
use openlogi_ui::switcher_palette::Palette;
use tokio::sync::mpsc::UnboundedSender;
use uuid::Uuid;

use crate::app_switcher::Panel;
use crate::ipc::OverlayCommand;

/// Sentinel value in `ws_space_filter` meaning "show every Space on this display".
pub(crate) const OVERLAY_SPACE_ALL: u8 = 255;

#[expect(
    clippy::too_many_lines,
    reason = "composes the full 2-column overlay workspace command center cleanly in one view"
)]
pub(crate) fn render_workspaces_page(
    panel: &Panel,
    row: &ViewRow,
    palette: &Palette,
    cx: &mut Context<Panel>,
) -> AnyElement {
    let scale = panel.scale();
    let at = |v: u32| px(logical_px(v) * scale);
    let ws = row.workspaces.clone().unwrap_or_default();
    let displays = panel.view().displays.clone();
    let commands = panel.commands();

    // Pick which profile is inspected in the large right preview stage.
    let selected_id: Option<Uuid> = panel
        .ws_selected_profile
        .filter(|id| ws.profiles.iter().any(|p| p.id == *id))
        .or_else(|| ws.profiles.iter().find(|p| p.is_active).map(|p| p.id))
        .or_else(|| ws.profiles.first().map(|p| p.id));
    let selected_profile = selected_id.and_then(|id| ws.profiles.iter().find(|p| p.id == id));

    let surface_bg = hsla(palette.card.h, palette.card.s, palette.card.l, 0.96);
    let well_bg = if palette.light {
        hsla(0.0, 0.0, 0.94, 0.92)
    } else {
        rgba(0x0d0d_12ee).into()
    };
    let card_w_px = logical_px(row.body.w) * scale;

    // ── 1. TOP COMMAND BAR ──────────────────────────────────────────────
    let mut top_bar = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0 * scale))
        .pb(px(8.0 * scale))
        .border_b_1()
        .border_color(palette.tile_border)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0 * scale))
                .child(
                    div()
                        .text_size(px(13.0 * scale))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(palette.text)
                        .child("Workspaces"),
                )
                .child(
                    div()
                        .px(px(7.0 * scale))
                        .py(px(2.0 * scale))
                        .rounded(px(999.0))
                        .bg(palette.surface_muted)
                        .text_size(px(10.5 * scale))
                        .text_color(palette.label)
                        .child(format!(
                            "{} profile{} · {} display{}",
                            ws.profiles.len(),
                            if ws.profiles.len() == 1 { "" } else { "s" },
                            displays.len(),
                            if displays.len() == 1 { "" } else { "s" },
                        )),
                )
                .when_some(ws.active_run_label.clone(), |row_el, run_label| {
                    row_el.child(
                        div()
                            .px(px(8.0 * scale))
                            .py(px(2.0 * scale))
                            .rounded(px(999.0))
                            .bg(palette.accent_soft)
                            .border_1()
                            .border_color(palette.accent)
                            .text_size(px(10.5 * scale))
                            .text_color(palette.text)
                            .child(format!("Restoring: {run_label}")),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0 * scale))
                .child(cmd_button(
                    ("ws-top", 0),
                    "+ Capture All",
                    true,
                    palette,
                    scale,
                    SwitcherWorkspaceAction::CaptureCurrent,
                    commands.clone(),
                ))
                .child(cmd_button(
                    ("ws-top", 1),
                    "+ Capture App",
                    false,
                    palette,
                    scale,
                    SwitcherWorkspaceAction::CaptureActiveApp,
                    commands.clone(),
                ))
                .child(cmd_button(
                    ("ws-top", 2),
                    "Open Studio ↗",
                    false,
                    palette,
                    scale,
                    SwitcherWorkspaceAction::OpenWorkspaces,
                    commands.clone(),
                )),
        );

    // ── 2. LEFT COLUMN: PROFILES GALLERY WITH LIVE MINI-PREVIEWS ────────
    let left_w = (card_w_px * 0.34).clamp(220.0 * scale, 340.0 * scale);
    let mut profile_list = div()
        .id("ws-ov-profiles-scroll")
        .w(px(left_w))
        .h_full()
        .min_h_0()
        .overflow_y_scroll()
        .pr(px(6.0 * scale))
        .flex()
        .flex_col()
        .gap(px(8.0 * scale));

    if ws.profiles.is_empty() {
        profile_list = profile_list.child(
            div()
                .p(px(14.0 * scale))
                .rounded(px(10.0 * scale))
                .bg(palette.tile)
                .border_1()
                .border_color(palette.tile_border)
                .flex()
                .flex_col()
                .gap(px(6.0 * scale))
                .child(
                    div()
                        .text_size(px(12.0 * scale))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(palette.text)
                        .child("No workspace profiles yet"),
                )
                .child(
                    div()
                        .text_size(px(11.0 * scale))
                        .text_color(palette.label)
                        .child("Click + Capture All or + Capture App above to save your current multi-display layout."),
                ),
        );
    } else {
        for (idx, prof) in ws.profiles.iter().enumerate() {
            let is_selected = selected_id == Some(prof.id);
            profile_list = profile_list.child(render_profile_gallery_card(
                prof,
                idx,
                is_selected,
                palette,
                well_bg,
                scale,
                commands.clone(),
                cx,
            ));
        }
    }

    // ── 3. RIGHT COLUMN: LARGE VISUAL PROFILE PREVIEW & CONTROL STAGE ───
    let right_stage_w = (card_w_px - left_w - 36.0 * scale).max(320.0 * scale);
    let right_stage = if let Some(prof) = selected_profile {
        render_profile_preview_stage(
            panel,
            prof,
            right_stage_w,
            palette,
            well_bg,
            scale,
            commands.clone(),
            cx,
        )
    } else {
        div()
            .flex_1()
            .h_full()
            .rounded(px(10.0 * scale))
            .bg(well_bg)
            .border_1()
            .border_color(palette.tile_border)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.0 * scale))
            .child(
                div()
                    .text_size(px(13.0 * scale))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(palette.text)
                    .child("Capture your first Workspace Profile"),
            )
            .child(
                div()
                    .text_size(px(11.0 * scale))
                    .text_color(palette.label)
                    .child("Save all displays, spaces, and open windows — or use the quick window controls below."),
            )
            .into_any_element()
    };

    let main_split = div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_row()
        .gap(px(10.0 * scale))
        .child(profile_list)
        .child(right_stage);

    // ── 4. BOTTOM QUICK WINDOW TILING & MONITOR CONTROL DOCK ────────────
    let bottom_dock = render_bottom_control_dock(&displays, palette, scale, commands);

    // Suppress unused mut warning on top_bar.
    top_bar = top_bar;

    div()
        .id(("ws-ov-section", u32::from(row.id)))
        .absolute()
        .left(at(row.body.x))
        .top(at(row.body.y))
        .w(at(row.body.w))
        .h(at(row.body.h))
        .p(px(12.0 * scale))
        .rounded(px(12.0 * scale))
        .bg(surface_bg)
        .flex()
        .flex_col()
        .gap(px(10.0 * scale))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(top_bar)
        .child(main_split)
        .child(bottom_dock)
        .into_any_element()
}

/// One visual profile card inside the left gallery, featuring its own miniature
/// multi-display spatial layout preview, app badges, and 1-click Restore.
#[expect(
    clippy::too_many_arguments,
    reason = "card rendering combines profile preview geometry, theme palette, and click handlers"
)]
fn render_profile_gallery_card(
    prof: &WorkspaceRowItem,
    idx: usize,
    is_selected: bool,
    palette: &Palette,
    well_bg: Hsla,
    scale: f32,
    commands: UnboundedSender<OverlayCommand>,
    cx: &mut Context<Panel>,
) -> AnyElement {
    let prof_id = prof.id;
    let card_bg = if is_selected {
        palette.accent_soft
    } else {
        palette.tile
    };
    let card_border = if is_selected {
        palette.accent
    } else {
        palette.tile_border
    };

    // Build miniature multi-display minimap right inside the card.
    let disp_count = prof.displays.len().max(1);
    let mini_h = 54.0 * scale;
    let mut minimap = div()
        .w_full()
        .h(px(mini_h))
        .p(px(5.0 * scale))
        .rounded(px(7.0 * scale))
        .bg(well_bg)
        .border_1()
        .border_color(palette.tile_border)
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(5.0 * scale));

    for d_idx in 0..disp_count.min(4) {
        let aspect = prof.displays.get(d_idx).map_or(0.625, |d| {
            (f32::from(d.aspect_milli) / 1000.0).clamp(0.45, 0.9)
        });
        let mon_h = (mini_h - 12.0 * scale).max(28.0 * scale);
        let mon_w = (mon_h / aspect).min(78.0 * scale);
        let mut mon = div()
            .relative()
            .w(px(mon_w))
            .h(px(mon_h))
            .rounded(px(4.0 * scale))
            .bg(rgba(0x1616_1eff))
            .border_1()
            .border_color(if d_idx == 0 {
                palette.accent.opacity(0.75)
            } else {
                palette.tile_border
            })
            .overflow_hidden();

        // Draw miniature window blocks on this display (prefer Desktop 1 if populated).
        let on_disp: Vec<&WorkspacePreviewWindow> = prof
            .windows
            .iter()
            .filter(|w| usize::from(w.display_index) == d_idx)
            .collect();
        let has_d1 = on_disp.iter().any(|w| w.desktop == 1);
        for w in on_disp
            .into_iter()
            .filter(|w| !has_d1 || w.desktop == 1)
            .take(8)
        {
            let rx = (f32::from(w.x_milli) / 1000.0) * mon_w;
            let ry = (f32::from(w.y_milli) / 1000.0) * mon_h;
            let rw = ((f32::from(w.w_milli) / 1000.0) * mon_w).max(6.0 * scale);
            let rh = ((f32::from(w.h_milli) / 1000.0) * mon_h).max(5.0 * scale);
            let (fill, stroke) = app_tile_colors(&w.app_name);
            mon = mon.child(
                div()
                    .absolute()
                    .left(px(rx.clamp(0.0, (mon_w - rw).max(0.0))))
                    .top(px(ry.clamp(0.0, (mon_h - rh).max(0.0))))
                    .w(px(rw.min(mon_w)))
                    .h(px(rh.min(mon_h)))
                    .rounded(px(2.0 * scale))
                    .bg(fill)
                    .border_1()
                    .border_color(stroke),
            );
        }
        minimap = minimap.child(mon);
    }

    // Unique app names summary.
    let mut apps: Vec<&str> = Vec::new();
    for w in &prof.windows {
        if !apps.contains(&w.app_name.as_str()) {
            apps.push(w.app_name.as_str());
        }
    }
    let mut app_chips = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(4.0 * scale))
        .flex_1()
        .min_w_0();
    for name in apps.iter().take(3) {
        app_chips = app_chips.child(
            div()
                .px(px(5.0 * scale))
                .py(px(1.5 * scale))
                .rounded(px(4.0 * scale))
                .bg(palette.surface_muted)
                .text_size(px(9.5 * scale))
                .text_color(palette.label)
                .child((*name).to_owned()),
        );
    }
    if apps.len() > 3 {
        app_chips = app_chips.child(
            div()
                .text_size(px(9.5 * scale))
                .text_color(palette.label)
                .child(format!("+{}", apps.len() - 3)),
        );
    }

    div()
        .id(("ws-ov-card", idx))
        .w_full()
        .p(px(9.0 * scale))
        .rounded(px(10.0 * scale))
        .bg(card_bg)
        .border_1()
        .border_color(card_border)
        .cursor_pointer()
        .hover(|el| {
            el.bg(if is_selected {
                card_bg
            } else {
                palette.tile_selected
            })
        })
        .flex()
        .flex_col()
        .gap(px(7.0 * scale))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.ws_selected_profile = Some(prof_id);
                cx.notify();
            }),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0 * scale))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0 * scale))
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(12.5 * scale))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(palette.text)
                                .truncate()
                                .child(prof.name.clone()),
                        )
                        .when(prof.is_active, |row_el| {
                            row_el.child(
                                div()
                                    .px(px(6.0 * scale))
                                    .py(px(1.5 * scale))
                                    .rounded(px(999.0))
                                    .bg(palette.ok.opacity(0.22))
                                    .border_1()
                                    .border_color(palette.ok)
                                    .text_size(px(9.5 * scale))
                                    .text_color(palette.text)
                                    .child("Active"),
                            )
                        }),
                )
                .child(
                    div()
                        .text_size(px(10.0 * scale))
                        .text_color(palette.label)
                        .child(format!("{}w · {}d", prof.window_count, disp_count)),
                ),
        )
        .child(minimap)
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0 * scale))
                .child(app_chips)
                .child(cmd_button(
                    ("ws-card-run", idx),
                    "▶ Run",
                    true,
                    palette,
                    scale,
                    SwitcherWorkspaceAction::RunProfile { id: prof_id },
                    commands,
                )),
        )
        .into_any_element()
}

/// Large interactive Multi-Monitor Spatial Preview Stage for the selected profile.
#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "renders the interactive multi-monitor preview, Space strips, per-display restore, and app list"
)]
fn render_profile_preview_stage(
    panel: &Panel,
    prof: &WorkspaceRowItem,
    stage_w: f32,
    palette: &Palette,
    well_bg: Hsla,
    scale: f32,
    commands: UnboundedSender<OverlayCommand>,
    cx: &mut Context<Panel>,
) -> AnyElement {
    let prof_id = prof.id;
    let preview_displays: Vec<WorkspacePreviewDisplay> = if prof.displays.is_empty() {
        vec![WorkspacePreviewDisplay {
            uuid: String::new(),
            name: "Primary Display".to_owned(),
            is_main: true,
            aspect_milli: 625,
        }]
    } else {
        prof.displays.clone()
    };

    // Header: profile title + full control actions (Restore All, Update, Duplicate, Delete).
    let stage_header = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.0 * scale))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(1.0 * scale))
                .child(
                    div()
                        .text_size(px(14.0 * scale))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(palette.text)
                        .child(prof.name.clone()),
                )
                .child(
                    div()
                        .text_size(px(10.5 * scale))
                        .text_color(palette.label)
                        .child(format!(
                            "{} windows across {} display{} — click any Space chip or window tile",
                            prof.window_count,
                            preview_displays.len(),
                            if preview_displays.len() == 1 { "" } else { "s" }
                        )),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(6.0 * scale))
                .child(cmd_button(
                    ("ws-stage-act", 0),
                    "▶ Restore All",
                    true,
                    palette,
                    scale,
                    SwitcherWorkspaceAction::RunProfile { id: prof_id },
                    commands.clone(),
                ))
                .child(cmd_button(
                    ("ws-stage-act", 1),
                    "↻ Update from Now",
                    false,
                    palette,
                    scale,
                    SwitcherWorkspaceAction::UpdateProfile { id: prof_id },
                    commands.clone(),
                ))
                .child(cmd_button(
                    ("ws-stage-act", 2),
                    "Duplicate",
                    false,
                    palette,
                    scale,
                    SwitcherWorkspaceAction::DuplicateProfile { id: prof_id },
                    commands.clone(),
                ))
                .child(cmd_button(
                    ("ws-stage-act", 3),
                    "Delete",
                    false,
                    palette,
                    scale,
                    SwitcherWorkspaceAction::DeleteProfile { id: prof_id },
                    commands.clone(),
                )),
        );

    // Multi-monitor spatial preview cards sized cleanly to fit side-by-side.
    let cols = preview_displays.len().clamp(1, 3);
    let mon_card_w = ((stage_w - 24.0 * scale - (cols as f32 - 1.0) * 10.0 * scale) / cols as f32)
        .clamp(190.0 * scale, 460.0 * scale);

    let mut monitors_wrap = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_start()
        .justify_center()
        .gap(px(10.0 * scale));

    for (d_idx, disp) in preview_displays.iter().enumerate() {
        let d_u8 = u8::try_from(d_idx).unwrap_or(0);
        let on_disp: Vec<&WorkspacePreviewWindow> = prof
            .windows
            .iter()
            .filter(|w| w.display_index == d_u8)
            .collect();

        let mut desktops: BTreeSet<u8> = BTreeSet::new();
        let mut has_fs = false;
        for w in &on_disp {
            if w.desktop == 0 {
                has_fs = true;
            } else {
                desktops.insert(w.desktop);
            }
        }
        if desktops.is_empty() {
            desktops.insert(1);
        }
        let default_space = if on_disp.iter().any(|w| w.desktop == 1) {
            1
        } else {
            OVERLAY_SPACE_ALL
        };
        let active_space = panel
            .ws_space_filter
            .get(&(prof_id, d_u8))
            .copied()
            .unwrap_or(default_space);

        let visible: Vec<&WorkspacePreviewWindow> = on_disp
            .iter()
            .copied()
            .filter(|w| active_space == OVERLAY_SPACE_ALL || w.desktop == active_space)
            .collect();

        let aspect = (f32::from(disp.aspect_milli) / 1000.0).clamp(0.48, 0.85);
        let canvas_w = mon_card_w - 4.0 * scale;
        let canvas_h = (canvas_w * aspect).clamp(110.0 * scale, 230.0 * scale);

        let mut canvas = div()
            .relative()
            .w(px(canvas_w))
            .h(px(canvas_h))
            .bg(rgba(0x0b0b_10ff))
            .overflow_hidden();

        if visible.is_empty() {
            canvas = canvas.flex().items_center().justify_center().child(
                div()
                    .text_size(px(10.5 * scale))
                    .text_color(palette.label)
                    .child("No windows on this Space"),
            );
        } else {
            for (wi, w) in visible.iter().enumerate() {
                let rx = (f32::from(w.x_milli) / 1000.0) * canvas_w;
                let ry = (f32::from(w.y_milli) / 1000.0) * canvas_h;
                let rw = ((f32::from(w.w_milli) / 1000.0) * canvas_w).clamp(48.0 * scale, canvas_w);
                let rh = ((f32::from(w.h_milli) / 1000.0) * canvas_h).clamp(24.0 * scale, canvas_h);
                let (fill, stroke) = app_tile_colors(&w.app_name);
                let app_id = w.bundle_id.clone().unwrap_or_else(|| w.app_name.clone());
                let disp_uuid = disp.uuid.clone();
                let is_fs = w.desktop == 0;
                let cmd_tx = commands.clone();
                let badge = if is_fs {
                    "FS".to_owned()
                } else {
                    format!("D{}", w.desktop)
                };

                canvas = canvas.child(
                    div()
                        .id(("ws-ov-tile", d_idx * 100 + wi))
                        .absolute()
                        .left(px(rx.clamp(0.0, (canvas_w - rw).max(0.0))))
                        .top(px(ry.clamp(0.0, (canvas_h - rh).max(0.0))))
                        .w(px(rw.min(canvas_w)))
                        .h(px(rh.min(canvas_h)))
                        .p(px(4.0 * scale))
                        .rounded(px(5.0 * scale))
                        .bg(fill)
                        .border_1()
                        .border_color(stroke)
                        .overflow_hidden()
                        .cursor_pointer()
                        .hover(|el| el.border_color(palette.text))
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            cx.stop_propagation();
                            let _ = cmd_tx.send(OverlayCommand::SwitcherWorkspace(
                                SwitcherWorkspaceAction::OpenAppOnDisplay {
                                    app_id: app_id.clone(),
                                    display_uuid: disp_uuid.clone(),
                                    full_screen: is_fs,
                                },
                            ));
                        })
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(px(3.0 * scale))
                                .child(
                                    div()
                                        .text_size(px(10.0 * scale))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(gpui::white())
                                        .truncate()
                                        .child(w.app_name.clone()),
                                )
                                .child(
                                    div()
                                        .px(px(3.0 * scale))
                                        .rounded(px(3.0 * scale))
                                        .bg(rgba(0x0000_0066))
                                        .text_size(px(8.5 * scale))
                                        .text_color(gpui::white().opacity(0.8))
                                        .child(badge),
                                ),
                        ),
                );
            }
        }

        // Bottom Space Strip inside this monitor card.
        let mut space_strip = div()
            .w_full()
            .px(px(6.0 * scale))
            .py(px(4.0 * scale))
            .bg(rgba(0x1414_1cff))
            .border_t_1()
            .border_color(palette.tile_border)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0 * scale));

        for d_num in &desktops {
            let num = *d_num;
            let cnt = on_disp.iter().filter(|w| w.desktop == num).count();
            let active = active_space == num;
            space_strip = space_strip.child(space_tab_chip(
                ("ws-ov-sp", d_idx * 50 + usize::from(num)),
                format!("D{num} ({cnt})"),
                active,
                palette,
                scale,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.ws_space_filter.insert((prof_id, d_u8), num);
                    cx.notify();
                }),
            ));
        }
        if has_fs {
            let cnt = on_disp.iter().filter(|w| w.desktop == 0).count();
            let active = active_space == 0;
            space_strip = space_strip.child(space_tab_chip(
                ("ws-ov-sp-fs", d_idx),
                format!("FS ({cnt})"),
                active,
                palette,
                scale,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.ws_space_filter.insert((prof_id, d_u8), 0);
                    cx.notify();
                }),
            ));
        }
        {
            let active = active_space == OVERLAY_SPACE_ALL;
            space_strip = space_strip.child(space_tab_chip(
                ("ws-ov-sp-all", d_idx),
                format!("All ({})", on_disp.len()),
                active,
                palette,
                scale,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.ws_space_filter
                        .insert((prof_id, d_u8), OVERLAY_SPACE_ALL);
                    cx.notify();
                }),
            ));
        }

        let header_name = if disp.is_main {
            format!("★ {}", disp.name)
        } else {
            disp.name.clone()
        };
        let mon_card = div()
            .w(px(mon_card_w))
            .rounded(px(9.0 * scale))
            .overflow_hidden()
            .border_1()
            .border_color(if disp.is_main {
                palette.accent
            } else {
                palette.tile_border
            })
            .bg(rgba(0x1111_18ff))
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .px(px(8.0 * scale))
                    .py(px(5.0 * scale))
                    .bg(rgba(0x1819_24ff))
                    .border_b_1()
                    .border_color(palette.tile_border)
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(4.0 * scale))
                    .child(
                        div()
                            .text_size(px(10.5 * scale))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(palette.text)
                            .truncate()
                            .child(header_name),
                    )
                    .child(cmd_button(
                        ("ws-ov-rest-disp", d_idx),
                        "Restore",
                        false,
                        palette,
                        scale * 0.9,
                        SwitcherWorkspaceAction::RunProfileOnDisplay {
                            id: prof_id,
                            display_uuid: disp.uuid.clone(),
                        },
                        commands.clone(),
                    )),
            )
            .child(canvas)
            .child(space_strip);

        monitors_wrap = monitors_wrap.child(mon_card);
    }

    // Apps in this profile (clickable to focus/launch onto their saved display).
    let mut app_counts: BTreeMap<String, (usize, Option<String>, String, bool)> = BTreeMap::new();
    for w in &prof.windows {
        let disp_uuid = preview_displays
            .get(usize::from(w.display_index))
            .map_or_else(String::new, |d| d.uuid.clone());
        let entry = app_counts.entry(w.app_name.clone()).or_insert((
            0,
            w.bundle_id.clone(),
            disp_uuid,
            w.desktop == 0,
        ));
        entry.0 += 1;
    }
    let mut apps_bar = div()
        .w_full()
        .pt(px(6.0 * scale))
        .border_t_1()
        .border_color(palette.tile_border)
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(5.0 * scale))
        .child(
            div()
                .text_size(px(10.0 * scale))
                .text_color(palette.label)
                .child("APPS:"),
        );
    for (ai, (name, (count, bundle_id, disp_uuid, is_fs))) in app_counts.into_iter().enumerate() {
        let app_id = bundle_id.unwrap_or_else(|| name.clone());
        let cmd_tx = commands.clone();
        apps_bar = apps_bar.child(
            div()
                .id(("ws-ov-app-chip", ai))
                .px(px(7.0 * scale))
                .py(px(3.0 * scale))
                .rounded(px(6.0 * scale))
                .bg(palette.tile)
                .border_1()
                .border_color(palette.tile_border)
                .cursor_pointer()
                .hover(|el| el.bg(palette.tile_selected))
                .text_size(px(10.5 * scale))
                .text_color(palette.text)
                .child(if count > 1 {
                    format!("{name} ×{count}")
                } else {
                    name
                })
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    let _ = cmd_tx.send(OverlayCommand::SwitcherWorkspace(
                        SwitcherWorkspaceAction::OpenAppOnDisplay {
                            app_id: app_id.clone(),
                            display_uuid: disp_uuid.clone(),
                            full_screen: is_fs,
                        },
                    ));
                }),
        );
    }

    div()
        .flex_1()
        .h_full()
        .min_w_0()
        .min_h_0()
        .p(px(12.0 * scale))
        .rounded(px(10.0 * scale))
        .bg(well_bg)
        .border_1()
        .border_color(palette.tile_border)
        .flex()
        .flex_col()
        .gap(px(10.0 * scale))
        .child(stage_header)
        .child(
            div()
                .id("ws-ov-stage-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(monitors_wrap),
        )
        .child(apps_bar)
        .into_any_element()
}

/// Bottom quick window tiling + per-monitor action dock.
fn render_bottom_control_dock(
    displays: &[openlogi_core::switcher_layout::SwitcherDisplayItem],
    palette: &Palette,
    scale: f32,
    commands: UnboundedSender<OverlayCommand>,
) -> AnyElement {
    let tiling_row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(5.0 * scale))
        .child(
            div()
                .text_size(px(10.0 * scale))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(palette.label)
                .child("ACTIVE WINDOW:"),
        )
        .child(cmd_button(
            ("ws-tile-btn", 0),
            "◧ Left",
            false,
            palette,
            scale,
            SwitcherWorkspaceAction::SizeFrontmost {
                direction: WindowSizeDirection::Left,
            },
            commands.clone(),
        ))
        .child(cmd_button(
            ("ws-tile-btn", 1),
            "◨ Right",
            false,
            palette,
            scale,
            SwitcherWorkspaceAction::SizeFrontmost {
                direction: WindowSizeDirection::Right,
            },
            commands.clone(),
        ))
        .child(cmd_button(
            ("ws-tile-btn", 2),
            "⬒ Top",
            false,
            palette,
            scale,
            SwitcherWorkspaceAction::SizeFrontmost {
                direction: WindowSizeDirection::Top,
            },
            commands.clone(),
        ))
        .child(cmd_button(
            ("ws-tile-btn", 3),
            "⬓ Bottom",
            false,
            palette,
            scale,
            SwitcherWorkspaceAction::SizeFrontmost {
                direction: WindowSizeDirection::Bottom,
            },
            commands.clone(),
        ))
        .child(cmd_button(
            ("ws-tile-btn", 4),
            "▣ Center",
            false,
            palette,
            scale,
            SwitcherWorkspaceAction::SizeFrontmost {
                direction: WindowSizeDirection::Center,
            },
            commands.clone(),
        ))
        .child(cmd_button(
            ("ws-tile-btn", 5),
            "⬜ Full",
            false,
            palette,
            scale,
            SwitcherWorkspaceAction::MaximizeFrontmost,
            commands.clone(),
        ))
        .child(cmd_button(
            ("ws-tile-btn", 6),
            "⤢ Full Screen",
            false,
            palette,
            scale,
            SwitcherWorkspaceAction::FullScreenFrontmost,
            commands.clone(),
        ))
        .child(cmd_button(
            ("ws-tile-btn", 7),
            "◀ Prev Display",
            false,
            palette,
            scale,
            SwitcherWorkspaceAction::MoveFrontmostDisplay {
                direction: DisplayDirection::Previous,
            },
            commands.clone(),
        ))
        .child(cmd_button(
            ("ws-tile-btn", 8),
            "Next Display ▶",
            false,
            palette,
            scale,
            SwitcherWorkspaceAction::MoveFrontmostDisplay {
                direction: DisplayDirection::Next,
            },
            commands.clone(),
        ));

    let mut monitors_row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0 * scale))
        .child(
            div()
                .text_size(px(10.0 * scale))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(palette.label)
                .child("MONITORS:"),
        );

    for (di, d) in displays.iter().enumerate() {
        let name = if d.is_main {
            format!("★ {}", d.name)
        } else {
            d.name.clone()
        };
        monitors_row = monitors_row.child(
            div()
                .px(px(7.0 * scale))
                .py(px(4.0 * scale))
                .rounded(px(7.0 * scale))
                .bg(palette.tile)
                .border_1()
                .border_color(palette.tile_border)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0 * scale))
                .child(
                    div()
                        .text_size(px(10.5 * scale))
                        .text_color(palette.text)
                        .child(name),
                )
                .child(cmd_button(
                    ("ws-mon-mv", di),
                    "Move",
                    false,
                    palette,
                    scale * 0.88,
                    SwitcherWorkspaceAction::SnapFrontmostToDisplay {
                        display_uuid: d.uuid.clone(),
                        full_screen: false,
                    },
                    commands.clone(),
                ))
                .child(cmd_button(
                    ("ws-mon-fs", di),
                    "FS",
                    false,
                    palette,
                    scale * 0.88,
                    SwitcherWorkspaceAction::SnapFrontmostToDisplay {
                        display_uuid: d.uuid.clone(),
                        full_screen: true,
                    },
                    commands.clone(),
                ))
                .child(cmd_button(
                    ("ws-mon-cap", di),
                    "Capture",
                    false,
                    palette,
                    scale * 0.88,
                    SwitcherWorkspaceAction::CaptureDisplay {
                        display_uuid: d.uuid.clone(),
                    },
                    commands.clone(),
                )),
        );
    }

    div()
        .w_full()
        .pt(px(8.0 * scale))
        .border_t_1()
        .border_color(palette.tile_border)
        .flex()
        .flex_col()
        .gap(px(6.0 * scale))
        .child(tiling_row)
        .when(!displays.is_empty(), |col| col.child(monitors_row))
        .into_any_element()
}

fn cmd_button(
    id: (&'static str, usize),
    label: &'static str,
    accent: bool,
    palette: &Palette,
    scale: f32,
    action: SwitcherWorkspaceAction,
    commands: UnboundedSender<OverlayCommand>,
) -> AnyElement {
    let bg = if accent {
        palette.accent_soft
    } else {
        palette.tile
    };
    let border = if accent {
        palette.accent
    } else {
        palette.tile_border
    };
    div()
        .id(id)
        .px(px(8.5 * scale))
        .py(px(4.0 * scale))
        .rounded(px(6.5 * scale))
        .bg(bg)
        .border_1()
        .border_color(border)
        .cursor_pointer()
        .hover(|el| el.bg(palette.tile_selected))
        .text_size(px(11.0 * scale))
        .font_weight(if accent {
            gpui::FontWeight::SEMIBOLD
        } else {
            gpui::FontWeight::MEDIUM
        })
        .text_color(palette.text)
        .child(label)
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
            let _ = commands.send(OverlayCommand::SwitcherWorkspace(action.clone()));
        })
        .into_any_element()
}

fn space_tab_chip(
    id: (&'static str, usize),
    label: String,
    active: bool,
    palette: &Palette,
    scale: f32,
    on_down: impl Fn(&gpui::MouseDownEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .flex_1()
        .px(px(5.0 * scale))
        .py(px(2.5 * scale))
        .rounded(px(4.5 * scale))
        .bg(if active {
            palette.accent_soft
        } else {
            palette.surface_muted
        })
        .border_1()
        .border_color(if active {
            palette.accent
        } else {
            palette.tile_border
        })
        .cursor_pointer()
        .text_center()
        .text_size(px(9.5 * scale))
        .text_color(if active { palette.text } else { palette.label })
        .child(label)
        .on_mouse_down(MouseButton::Left, on_down)
        .into_any_element()
}

fn app_tile_colors(app_name: &str) -> (Hsla, Hsla) {
    let hash = app_name.bytes().fold(0usize, |acc, b| {
        acc.wrapping_mul(31).wrapping_add(b as usize)
    });
    let swatches: [(u32, u32); 6] = [
        (0x1e25_47dd, 0x6373_e8ff), // Indigo
        (0x1d4b_4add, 0x38b2_acff), // Teal
        (0x2d1f_4add, 0x9f7a_eaff), // Violet
        (0x193d_2cdd, 0x34d3_99ff), // Emerald
        (0x4230_18dd, 0xf59e_0bff), // Amber
        (0x421d_2cdd, 0xf472_b6ff), // Rose
    ];
    let (fill, stroke) = swatches[hash % swatches.len()];
    (rgba(fill).into(), rgba(stroke).into())
}
