//! Visual 2-column Workspaces Command Center rendered on the Overlay's
//! dedicated `Workspaces` page (`RowKind::Workspaces`), styled to match
//! Windows Manager and OpenLogi Workspace Studio:
//! - **Top Command Bar**: capture all / capture active app / open Studio
//! - **Left Column (~32%)**: Profile Gallery cards with true physical-desk
//!   miniature multi-display previews (including portrait monitors!), app tags,
//!   and 1-click Restore
//! - **Right Column (~68%)**: large interactive Physical-Desk Spatial Preview
//!   for the selected profile with real macOS app icons inside every tile,
//!   Mission Control Space Strips (mini wireframe outlines inside `D1` + individual
//!   `[icon] AppName` Full-Screen Space chips), per-display Restore, and full
//!   Update / Duplicate / Delete actions
//! - **Bottom Control Dock**: 1-click frontmost-window tiling and per-monitor
//!   `Move` / `FS` / `Capture` controls

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, Context, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, hsla, img,
    prelude::FluentBuilder as _, px, rgba,
};
use openlogi_core::switcher_layout::{
    ViewRow, WorkspacePreviewDisplay, WorkspacePreviewWindow, WorkspaceRowData, WorkspaceRowItem,
    logical_px,
};
use openlogi_core::workspaces::{
    AutoLayoutPreset, DesktopTarget, DisplayDirection, DisplayRole, SizeTarget, WindowPlacement,
    WindowSizeDirection,
};
use openlogi_ipc::SwitcherWorkspaceAction;
use openlogi_ui::switcher_palette::Palette;
use tokio::sync::mpsc::UnboundedSender;
use uuid::Uuid;

use crate::app_switcher::Panel;
use crate::ipc::OverlayCommand;
use crate::text::tr;

/// Active Space chip selection for one `(profile, display)` in the Overlay preview.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OverlaySpaceSelection {
    /// Numbered macOS Desktop (`D1`, `D2`, …).
    Desktop(u8),
    /// Individual Full-Screen Space identified by window index inside `prof.windows`.
    FullScreenWin(usize),
}

#[derive(Clone, Debug)]
struct OverlaySpaceEntry {
    order: u8,
    selection: OverlaySpaceSelection,
    label: String,
    bundle_id: Option<String>,
    desktop_rects: Vec<(f32, f32, f32, f32, Hsla)>,
}

#[derive(Clone, Copy, Debug)]
struct DeskBox {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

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
        rgba(0x0a0b_10ee).into()
    };
    let section_width = logical_px(row.body.w) * scale;
    let section_height = logical_px(row.body.h) * scale;

    // ── 1. TOP COMMAND BAR ──────────────────────────────────────────────
    let top_bar = div()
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
                .child({
                    let cmd_tx = commands.clone();
                    div()
                        .id(("ws-top", 3_usize))
                        .px(px(8.5 * scale))
                        .py(px(4.0 * scale))
                        .rounded(px(6.5 * scale))
                        .bg(palette.tile)
                        .border_1()
                        .border_color(palette.tile_border)
                        .cursor_pointer()
                        .hover(|el| el.bg(palette.tile_selected))
                        .text_size(px(11.0 * scale))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(palette.text)
                        .child("⏱ 3s")
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            cx.stop_propagation();
                            let _ = cmd_tx.send(OverlayCommand::CloseSwitcher);
                            let delayed = cmd_tx.clone();
                            let _ = std::thread::Builder::new()
                                .name("overlay-capture-3s".into())
                                .spawn(move || {
                                    std::thread::sleep(std::time::Duration::from_secs(3));
                                    let _ = delayed.send(OverlayCommand::SwitcherWorkspace(
                                        SwitcherWorkspaceAction::CaptureCurrent,
                                    ));
                                });
                        })
                })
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

    // ── 2. LEFT COLUMN: PROFILES GALLERY WITH PHYSICAL-DESK MINIMAPS ────
    let left_w = (section_width * 0.30).clamp(210.0 * scale, 310.0 * scale);
    let mut profile_list = div()
        .id("ws-ov-profiles-scroll")
        .w(px(left_w))
        .h_full()
        .min_h_0()
        .overflow_y_scroll()
        .on_scroll_wheel(|event, _, cx| {
            if !crate::app_switcher::is_horizontal_scroll(event) {
                cx.stop_propagation();
            }
        })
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
                left_w - 28.0 * scale,
                palette,
                well_bg,
                scale,
                commands.clone(),
                cx,
            ));
        }
    }

    // ── 3. RIGHT COLUMN: LARGE PHYSICAL-DESK PREVIEW STAGE ──────────────
    let right_stage_w = (section_width - left_w - 42.0 * scale).max(340.0 * scale);
    let right_stage_h = (section_height - 175.0 * scale).max(240.0 * scale);
    let right_stage = if let Some(prof) = selected_profile {
        render_profile_preview_stage(
            panel,
            prof,
            right_stage_w,
            right_stage_h,
            palette,
            well_bg,
            scale,
            &commands,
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

    let shortcuts_strip = if ws.shortcuts.is_empty() {
        None
    } else {
        let mut strip = div()
            .w_full()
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
                    .child("SHORTCUTS:"),
            );
        for (si, sc) in ws.shortcuts.iter().enumerate() {
            let sid = sc.id;
            let cmd_tx = commands.clone();
            let hk = sc
                .hotkey_label
                .as_deref()
                .map_or_else(String::new, |h| format!(" ({h})"));
            strip = strip.child(
                div()
                    .id(("ws-ov-sc", si))
                    .px(px(8.0 * scale))
                    .py(px(3.5 * scale))
                    .rounded(px(6.0 * scale))
                    .bg(palette.tile)
                    .border_1()
                    .border_color(palette.tile_border)
                    .cursor_pointer()
                    .hover(|el| el.bg(palette.tile_selected))
                    .text_size(px(10.5 * scale))
                    .text_color(palette.text)
                    .child(format!("⚡ {}{hk}", sc.name))
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        let _ = cmd_tx.send(OverlayCommand::SwitcherWorkspace(
                            SwitcherWorkspaceAction::RunShortcut { id: sid },
                        ));
                    }),
            );
        }
        Some(strip)
    };

    // ── 4. BOTTOM QUICK WINDOW TILING & MONITOR CONTROL DOCK ────────────
    let bottom_dock = render_bottom_control_dock(&displays, &ws, palette, scale, &commands);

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
        .when_some(shortcuts_strip, gpui::ParentElement::child)
        .child(main_split)
        .child(bottom_dock)
        .into_any_element()
}

/// One visual profile card inside the left gallery, featuring its own miniature
/// physical-desk spatial preview (preserving stacked & portrait monitors!),
/// app badges, and 1-click Restore.
#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "card rendering combines physical desk geometry, theme palette, and click handlers"
)]
fn render_profile_gallery_card(
    prof: &WorkspaceRowItem,
    idx: usize,
    is_selected: bool,
    inner_card_w: f32,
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

    let disp_count = prof.displays.len().max(1);
    let mini_w = inner_card_w.max(140.0 * scale);
    let mini_h = 74.0 * scale;
    let boxes = layout_preview_displays(
        &prof.displays,
        mini_w - 10.0 * scale,
        mini_h - 10.0 * scale,
        4.0 * scale,
    );

    let mut minimap_stage = div()
        .relative()
        .w(px(mini_w - 10.0 * scale))
        .h(px(mini_h - 10.0 * scale));

    for (d_idx, b) in boxes.iter().enumerate() {
        let is_main = prof.displays.get(d_idx).is_some_and(|d| d.is_main);
        let mut mon = div()
            .absolute()
            .left(px(b.x))
            .top(px(b.y))
            .w(px(b.w))
            .h(px(b.h))
            .rounded(px(3.5 * scale))
            .bg(rgba(0x1415_1eff))
            .border_1()
            .border_color(if is_main {
                rgba(0x6b7b_f5cc).into()
            } else {
                palette.tile_border
            })
            .overflow_hidden();

        let on_disp: Vec<&WorkspacePreviewWindow> = prof
            .windows
            .iter()
            .filter(|w| usize::from(w.display_index) == d_idx)
            .collect();
        let has_strip = on_disp.iter().any(|w| w.stage_group.is_some());
        if has_strip {
            mon = mon.child(
                div()
                    .absolute()
                    .left(px(1.5 * scale))
                    .top(px(2.0 * scale))
                    .bottom(px(2.0 * scale))
                    .w(px((6.0 * scale).max(3.0)))
                    .rounded(px(1.5 * scale))
                    .bg(rgba(0x6b7b_f544))
                    .border_1()
                    .border_color(rgba(0x6b7b_f588)),
            );
        }
        let has_d1 = on_disp.iter().any(|w| w.desktop == 1);
        for w in on_disp
            .into_iter()
            .filter(|w| if has_d1 { w.desktop == 1 } else { true })
            .take(6)
        {
            let rx = (f32::from(w.x_milli) / 1000.0) * b.w;
            let ry = (f32::from(w.y_milli) / 1000.0) * b.h;
            let rw = ((f32::from(w.w_milli) / 1000.0) * b.w).max(5.0 * scale);
            let rh = ((f32::from(w.h_milli) / 1000.0) * b.h).max(4.0 * scale);
            let (fill, stroke) = app_tint_colors(w.bundle_id.as_deref(), &w.app_name);
            mon = mon.child(
                div()
                    .absolute()
                    .left(px(rx.clamp(0.0, (b.w - rw).max(0.0))))
                    .top(px(ry.clamp(0.0, (b.h - rh).max(0.0))))
                    .w(px(rw.min(b.w)))
                    .h(px(rh.min(b.h)))
                    .rounded(px(1.5 * scale))
                    .bg(fill)
                    .border_1()
                    .border_color(stroke),
            );
        }
        minimap_stage = minimap_stage.child(mon);
    }

    let minimap = div()
        .w_full()
        .h(px(mini_h))
        .p(px(5.0 * scale))
        .rounded(px(7.0 * scale))
        .bg(well_bg)
        .border_1()
        .border_color(palette.tile_border)
        .flex()
        .items_center()
        .justify_center()
        .child(minimap_stage);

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
                        .child(format!("{}w · {}m", prof.window_count, disp_count)),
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

/// Large interactive Physical-Desk Multi-Monitor Preview Stage for the selected profile,
/// featuring real macOS app icons, miniature Desktop outlines, and individual FS chips.
#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "renders physical-desk monitor cards, window tiles with icons, Space strips, and app bar"
)]
fn render_profile_preview_stage(
    panel: &Panel,
    prof: &WorkspaceRowItem,
    stage_w: f32,
    stage_h: f32,
    palette: &Palette,
    well_bg: Hsla,
    scale: f32,
    commands: &UnboundedSender<OverlayCommand>,
    cx: &mut Context<Panel>,
) -> AnyElement {
    let prof_id = prof.id;
    let icons = &panel.view().icons;
    let preview_displays: Vec<WorkspacePreviewDisplay> = if prof.displays.is_empty() {
        vec![WorkspacePreviewDisplay {
            uuid: String::new(),
            name: "Built-in Retina Display".to_owned(),
            is_main: true,
            aspect_milli: 625,
            desk_x_milli: 0,
            desk_y_milli: 0,
            desk_w_milli: 1000,
            desk_h_milli: 1000,
        }]
    } else {
        prof.displays.clone()
    };

    // Header: profile title + full control actions.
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
                            "{} windows · {} monitor{} — click any Space chip or app tile",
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
                    "↻ Update",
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

    // Compute true physical desk coordinates inside the preview canvas!
    let desk_w = (stage_w - 28.0 * scale).max(300.0 * scale);
    let desk_h = (stage_h - 102.0 * scale).clamp(210.0 * scale, 480.0 * scale);
    let boxes = layout_preview_displays(&preview_displays, desk_w, desk_h, 10.0 * scale);

    let mut desk_stage = div().relative().w(px(desk_w)).h(px(desk_h)).mx_auto();

    let header_h = 22.0 * scale;
    let strip_h = 28.0 * scale;

    for (d_idx, (disp, b)) in preview_displays.iter().zip(boxes.iter()).enumerate() {
        let d_u8 = u8::try_from(d_idx).unwrap_or(0);
        let on_disp: Vec<(usize, &WorkspacePreviewWindow)> = prof
            .windows
            .iter()
            .enumerate()
            .filter(|(_, w)| w.display_index == d_u8)
            .collect();

        let entries = build_overlay_space_entries(&on_disp);
        let default_sel = default_overlay_space(&entries, &on_disp);
        let active_sel = panel
            .ws_space_filter
            .get(&(prof_id, d_u8))
            .copied()
            .filter(|s| entries.iter().any(|e| e.selection == *s))
            .unwrap_or(default_sel);

        let visible: Vec<(usize, &WorkspacePreviewWindow)> = on_disp
            .iter()
            .copied()
            .filter(|(wi, w)| match active_sel {
                OverlaySpaceSelection::Desktop(n) => w.desktop == n,
                OverlaySpaceSelection::FullScreenWin(target_wi) => *wi == target_wi,
            })
            .collect();

        let inner_w = (b.w - 2.0).max(96.0 * scale);
        let inner_h = (b.h - header_h - strip_h - 2.0).max(58.0 * scale);

        let mut canvas = div()
            .relative()
            .w(px(inner_w))
            .h(px(inner_h))
            .bg(rgba(0x0b0c_12ff))
            .overflow_hidden();

        if visible.is_empty() {
            canvas = canvas.flex().items_center().justify_center().child(
                div()
                    .text_size(px(9.5 * scale))
                    .text_color(palette.label)
                    .child("Empty Space"),
            );
        } else {
            for (wi, w) in &visible {
                let is_fs = w.desktop == 0;
                let (rx, ry, rw, rh) = if is_fs {
                    let pad = 4.0 * scale;
                    (
                        pad,
                        pad,
                        (inner_w - pad * 2.0).max(36.0 * scale),
                        (inner_h - pad * 2.0).max(24.0 * scale),
                    )
                } else {
                    let rx = (f32::from(w.x_milli) / 1000.0) * inner_w;
                    let ry = (f32::from(w.y_milli) / 1000.0) * inner_h;
                    let rw =
                        ((f32::from(w.w_milli) / 1000.0) * inner_w).clamp(40.0 * scale, inner_w);
                    let rh =
                        ((f32::from(w.h_milli) / 1000.0) * inner_h).clamp(22.0 * scale, inner_h);
                    (
                        rx.clamp(0.0, (inner_w - rw).max(0.0)),
                        ry.clamp(0.0, (inner_h - rh).max(0.0)),
                        rw.min(inner_w),
                        rh.min(inner_h),
                    )
                };

                let (fill, stroke) = app_tint_colors(w.bundle_id.as_deref(), &w.app_name);
                let icon_path = resolve_overlay_icon(icons, w.bundle_id.as_deref());
                let app_id = w.bundle_id.clone().unwrap_or_else(|| w.app_name.clone());
                let disp_uuid = disp.uuid.clone();
                let cmd_tx = commands.clone();
                let show_center_icon = rh >= 56.0 * scale && rw >= 44.0 * scale;
                let center_icon_px = (rw.min(rh) * 0.42).clamp(20.0 * scale, 48.0 * scale);

                let mut tile = div()
                    .id(("ws-ov-tile", d_idx * 100 + *wi))
                    .absolute()
                    .left(px(rx))
                    .top(px(ry))
                    .w(px(rw))
                    .h(px(rh))
                    .p(px(3.5 * scale))
                    .rounded(px(5.0 * scale))
                    .bg(fill)
                    .border_1()
                    .border_color(stroke)
                    .overflow_hidden()
                    .cursor_pointer()
                    .hover(|el| el.border_color(gpui::white()))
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
                            .gap(px(3.0 * scale))
                            .when_some(icon_path.clone(), |r, p| {
                                r.child(
                                    img(p)
                                        .w(px(11.0 * scale))
                                        .h(px(11.0 * scale))
                                        .rounded(px(2.5 * scale))
                                        .flex_shrink_0(),
                                )
                            })
                            .child(
                                div()
                                    .text_size(px(9.5 * scale))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(gpui::white())
                                    .truncate()
                                    .child(w.app_name.clone()),
                            ),
                    );

                if show_center_icon && let Some(path) = icon_path {
                    tile = tile.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .p(px(4.0 * scale))
                                    .rounded(px(8.0 * scale))
                                    .bg(rgba(0x0000_0038))
                                    .child(
                                        img(path)
                                            .w(px(center_icon_px))
                                            .h(px(center_icon_px))
                                            .rounded(px(center_icon_px * 0.22)),
                                    ),
                            ),
                    );
                }
                if is_fs {
                    tile = tile.child(
                        div()
                            .absolute()
                            .left(px(5.0 * scale))
                            .bottom(px(3.0 * scale))
                            .text_size(px(8.5 * scale))
                            .text_color(gpui::white().opacity(0.82))
                            .child("Full screen"),
                    );
                }

                canvas = canvas.child(tile);
            }
        }

        let strip_items: Vec<(usize, &WorkspacePreviewWindow)> = on_disp
            .iter()
            .copied()
            .filter(|(_, w)| w.stage_group.is_some())
            .collect();
        if !strip_items.is_empty() {
            let lane_w = (22.0 * scale).max(14.0);
            let mut lane = div()
                .flex()
                .flex_col()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(lane_w))
                .p(px(2.0 * scale))
                .gap(px(2.0 * scale))
                .bg(rgba(0x1618_24dd))
                .border_r_1()
                .border_color(rgba(0x6b7b_f566));
            for (_, sw) in strip_items.iter().take(4) {
                let (fill, stroke) = app_tint_colors(sw.bundle_id.as_deref(), &sw.app_name);
                lane = lane.child(
                    div()
                        .w_full()
                        .h(px((12.0 * scale).max(7.0)))
                        .rounded(px(2.5 * scale))
                        .bg(fill)
                        .border_1()
                        .border_color(stroke),
                );
            }
            canvas = canvas.child(lane);
        }

        // Bottom Space Strip inside this monitor card (mini Desktop outlines + individual FS chips).
        let mut space_strip = div()
            .w_full()
            .h(px(strip_h))
            .px(px(4.0 * scale))
            .py(px(3.0 * scale))
            .bg(rgba(0x1314_1cff))
            .border_t_1()
            .border_color(rgba(0x2325_31ff))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(3.0 * scale));

        for (ei, entry) in entries.iter().enumerate() {
            let sel = entry.selection;
            let active = active_sel == sel;
            let chip_id = ("ws-ov-sp", d_idx * 100 + ei);
            let chip: AnyElement = match sel {
                OverlaySpaceSelection::Desktop(_) => {
                    let mut mini = div()
                        .id(chip_id)
                        .relative()
                        .flex_1()
                        .h_full()
                        .rounded(px(4.0 * scale))
                        .overflow_hidden()
                        .cursor_pointer()
                        .bg(if active {
                            rgba(0x1f23_3cff)
                        } else {
                            rgba(0x1819_23ff)
                        })
                        .border_1()
                        .border_color(if active {
                            rgba(0x6c7a_f0ff)
                        } else {
                            rgba(0x2a2c_38ff)
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.ws_space_filter.insert((prof_id, d_u8), sel);
                                cx.notify();
                            }),
                        );
                    for (rx, ry, rw, rh, stroke) in &entry.desktop_rects {
                        mini = mini.child(
                            div()
                                .absolute()
                                .left(gpui::relative(*rx))
                                .top(gpui::relative(*ry))
                                .w(gpui::relative(*rw))
                                .h(gpui::relative(*rh))
                                .rounded(px(1.5 * scale))
                                .border_1()
                                .border_color(*stroke),
                        );
                    }
                    mini.child(
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .px(px(4.0 * scale))
                                    .rounded(px(3.0 * scale))
                                    .bg(rgba(0x0b0c_12cc))
                                    .text_size(px(8.5 * scale))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(if active { gpui::white() } else { palette.label })
                                    .child(entry.label.clone()),
                            ),
                    )
                    .into_any_element()
                }
                OverlaySpaceSelection::FullScreenWin(_) => {
                    let icon_path = resolve_overlay_icon(icons, entry.bundle_id.as_deref());
                    div()
                        .id(chip_id)
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .px(px(4.0 * scale))
                        .rounded(px(4.0 * scale))
                        .cursor_pointer()
                        .bg(if active {
                            rgba(0x1f23_3cff)
                        } else {
                            rgba(0x1819_23ff)
                        })
                        .border_1()
                        .border_color(if active {
                            rgba(0x6c7a_f0ff)
                        } else {
                            rgba(0x2a2c_38ff)
                        })
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .gap(px(3.0 * scale))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.ws_space_filter.insert((prof_id, d_u8), sel);
                                cx.notify();
                            }),
                        )
                        .when_some(icon_path, |r, p| {
                            r.child(
                                img(p)
                                    .w(px(10.5 * scale))
                                    .h(px(10.5 * scale))
                                    .rounded(px(2.0 * scale))
                                    .flex_shrink_0(),
                            )
                        })
                        .child(
                            div()
                                .text_size(px(8.5 * scale))
                                .font_weight(if active {
                                    gpui::FontWeight::SEMIBOLD
                                } else {
                                    gpui::FontWeight::MEDIUM
                                })
                                .text_color(if active { gpui::white() } else { palette.label })
                                .truncate()
                                .child(entry.label.clone()),
                        )
                        .into_any_element()
                }
            };
            space_strip = space_strip.child(chip);
        }

        let active_label = match active_sel {
            OverlaySpaceSelection::Desktop(n) => format!("Desktop {n}"),
            OverlaySpaceSelection::FullScreenWin(_) => entries
                .iter()
                .find(|e| e.selection == active_sel)
                .map_or_else(|| "Full screen".to_owned(), |e| format!("FS: {}", e.label)),
        };
        let header_name = if disp.is_main {
            format!("★ {} · {}", disp.name, active_label)
        } else {
            format!("{} · {}", disp.name, active_label)
        };

        let mon_card = div()
            .absolute()
            .left(px(b.x))
            .top(px(b.y))
            .w(px(b.w))
            .h(px(b.h))
            .rounded(px(8.0 * scale))
            .overflow_hidden()
            .border_1()
            .border_color(if disp.is_main {
                rgba(0x6b7b_f5cc)
            } else {
                rgba(0x2d30_3eff)
            })
            .bg(rgba(0x1011_18ff))
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .h(px(header_h))
                    .px(px(6.0 * scale))
                    .bg(rgba(0x1718_22ff))
                    .border_b_1()
                    .border_color(rgba(0x2325_31ff))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(4.0 * scale))
                    .child(
                        div()
                            .text_size(px(9.5 * scale))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(palette.text)
                            .truncate()
                            .child(header_name),
                    )
                    .child(cmd_button(
                        ("ws-ov-rest-disp", d_idx),
                        "▶",
                        false,
                        palette,
                        scale * 0.78,
                        SwitcherWorkspaceAction::RunProfileOnDisplay {
                            id: prof_id,
                            display_uuid: disp.uuid.clone(),
                        },
                        commands.clone(),
                    )),
            )
            .child(canvas)
            .child(space_strip);

        desk_stage = desk_stage.child(mon_card);
    }

    // Apps in this profile (with real app icons, clickable to focus/launch onto their saved display).
    let mut app_counts: BTreeMap<String, (usize, Option<String>, String, bool)> = BTreeMap::new();
    for w in &prof.windows {
        let disp_uuid = preview_displays
            .get(usize::from(w.display_index))
            .map_or_else(String::new, |d| d.uuid.clone());
        let entry = app_counts
            .entry(w.app_name.clone())
            .or_insert_with(|| (0, w.bundle_id.clone(), disp_uuid, w.desktop == 0));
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
        let icon_path = resolve_overlay_icon(icons, bundle_id.as_deref());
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
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0 * scale))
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
                .when_some(icon_path, |r, p| {
                    r.child(
                        img(p)
                            .w(px(13.0 * scale))
                            .h(px(13.0 * scale))
                            .rounded(px(3.0 * scale)),
                    )
                })
                .child(
                    div()
                        .text_size(px(10.5 * scale))
                        .text_color(palette.text)
                        .child(if count > 1 {
                            format!("{name} ×{count}")
                        } else {
                            name
                        }),
                ),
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
        .gap(px(8.0 * scale))
        .child(stage_header)
        .child(
            div()
                .id("ws-ov-stage-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .on_scroll_wheel(|event, _, cx| {
                    if !crate::app_switcher::is_horizontal_scroll(event) {
                        cx.stop_propagation();
                    }
                })
                .flex()
                .items_center()
                .justify_center()
                .child(desk_stage),
        )
        .child(apps_bar)
        .into_any_element()
}

/// Lay out displays inside `(avail_w, avail_h)` using their true normalized physical
/// desk coordinates (`desk_{x,y,w,h}_milli`), falling back to side-by-side if older
/// profiles lack physical desk fields.
fn layout_preview_displays(
    displays: &[WorkspacePreviewDisplay],
    avail_w: f32,
    avail_h: f32,
    gap: f32,
) -> Vec<DeskBox> {
    if displays.is_empty() {
        return Vec::new();
    }
    let has_desk = displays
        .iter()
        .any(|d| d.desk_w_milli > 0 && d.desk_h_milli > 0);
    if !has_desk {
        // Fallback side-by-side layout.
        let n = f32::from(u16::try_from(displays.len()).unwrap_or(1));
        let w = ((avail_w - gap * (n - 1.0)) / n).max(32.0);
        return displays
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let idx_f = f32::from(u16::try_from(i).unwrap_or(u16::MAX));
                let aspect = (f32::from(d.aspect_milli) / 1000.0).clamp(0.45, 1.8);
                let h = (w * aspect).min(avail_h);
                DeskBox {
                    x: idx_f * (w + gap),
                    y: ((avail_h - h) * 0.5).max(0.0),
                    w,
                    h,
                }
            })
            .collect();
    }

    // Reconstruct true relative proportions from `desk_w_milli`, `desk_h_milli`,
    // and each display's true `aspect_milli` so aspect ratio is NEVER squished!
    // Reference display 0 gives the unit scale between desk-X and desk-Y axes.
    let ref_d = &displays[0];
    let ref_width_frac = (f32::from(ref_d.desk_w_milli) / 1000.0).max(0.05);
    let ref_height_frac = (f32::from(ref_d.desk_h_milli) / 1000.0).max(0.05);
    let ref_aspect = (f32::from(ref_d.aspect_milli) / 1000.0).clamp(0.4, 2.2);
    // `union_aspect = union_h / union_w = (ref_width_frac * ref_aspect) / ref_height_frac`
    let union_aspect = ((ref_width_frac * ref_aspect) / ref_height_frac).clamp(0.35, 2.4);

    let fit_w = avail_w.min(avail_h / union_aspect);
    let fit_h = fit_w * union_aspect;
    let off_x = ((avail_w - fit_w) * 0.5).max(0.0);
    let off_y = ((avail_h - fit_h) * 0.5).max(0.0);

    let raw: Vec<DeskBox> = displays
        .iter()
        .map(|d| DeskBox {
            x: off_x + (f32::from(d.desk_x_milli) / 1000.0) * fit_w,
            y: off_y + (f32::from(d.desk_y_milli) / 1000.0) * fit_h,
            w: ((f32::from(d.desk_w_milli) / 1000.0) * fit_w).max(24.0),
            h: ((f32::from(d.desk_h_milli) / 1000.0) * fit_h).max(24.0),
        })
        .collect();

    // Inset touching edges by gap / 2 so monitors keep crisp spacing.
    let half = gap * 0.5;
    let tol = 4.0_f32.max(gap);
    let mut out = raw.clone();
    for (i, a) in raw.iter().enumerate() {
        let (mut l, mut t, mut r, mut b) = (a.x, a.y, a.x + a.w, a.y + a.h);
        for (j, o) in raw.iter().enumerate() {
            if i == j {
                continue;
            }
            let (o_l, o_t, o_r, o_b) = (o.x, o.y, o.x + o.w, o.y + o.h);
            let y_ov = (b.min(o_b) - t.max(o_t)) > 4.0;
            let x_ov = (r.min(o_r) - l.max(o_l)) > 4.0;
            if y_ov && (r - o_l).abs() <= tol {
                r -= half;
            }
            if y_ov && (l - o_r).abs() <= tol {
                l += half;
            }
            if x_ov && (b - o_t).abs() <= tol {
                b -= half;
            }
            if x_ov && (t - o_b).abs() <= tol {
                t += half;
            }
        }
        out[i] = DeskBox {
            x: l,
            y: t,
            w: (r - l).max(22.0),
            h: (b - t).max(22.0),
        };
    }
    out
}

fn build_overlay_space_entries(
    on_disp: &[(usize, &WorkspacePreviewWindow)],
) -> Vec<OverlaySpaceEntry> {
    let mut entries: Vec<OverlaySpaceEntry> = Vec::new();
    let mut desktops: BTreeMap<u8, u8> = BTreeMap::new();
    let mut seen_fs: BTreeSet<usize> = BTreeSet::new();

    for &(wi, w) in on_disp {
        if w.desktop == 0 {
            if seen_fs.insert(wi) {
                entries.push(OverlaySpaceEntry {
                    order: w.space_position,
                    selection: OverlaySpaceSelection::FullScreenWin(wi),
                    label: w.app_name.clone(),
                    bundle_id: w.bundle_id.clone(),
                    desktop_rects: Vec::new(),
                });
            }
        } else {
            desktops
                .entry(w.desktop)
                .and_modify(|ord| *ord = (*ord).min(w.space_position))
                .or_insert(w.space_position);
        }
    }

    if desktops.is_empty() {
        desktops.insert(1, 1);
    }

    for (d_num, ord) in desktops {
        let rects = on_disp
            .iter()
            .filter(|(_, w)| w.desktop == d_num)
            .take(8)
            .map(|(_, w)| {
                let rx = (f32::from(w.x_milli) / 1000.0).clamp(0.03, 0.85);
                let ry = (f32::from(w.y_milli) / 1000.0).clamp(0.06, 0.78);
                let rw = (f32::from(w.w_milli) / 1000.0).clamp(0.12, 1.0 - rx - 0.03);
                let rh = (f32::from(w.h_milli) / 1000.0).clamp(0.16, 1.0 - ry - 0.06);
                let (_, stroke) = app_tint_colors(w.bundle_id.as_deref(), &w.app_name);
                (rx, ry, rw, rh, stroke.opacity(0.85))
            })
            .collect();
        entries.push(OverlaySpaceEntry {
            order: ord,
            selection: OverlaySpaceSelection::Desktop(d_num),
            label: format!("D{d_num}"),
            bundle_id: None,
            desktop_rects: rects,
        });
    }

    entries.sort_by_key(|e| e.order);
    entries
}

fn default_overlay_space(
    entries: &[OverlaySpaceEntry],
    on_disp: &[(usize, &WorkspacePreviewWindow)],
) -> OverlaySpaceSelection {
    if on_disp.iter().any(|(_, w)| w.desktop == 1) {
        return OverlaySpaceSelection::Desktop(1);
    }
    if let Some(fs) = entries
        .iter()
        .find(|e| matches!(e.selection, OverlaySpaceSelection::FullScreenWin(_)))
    {
        return fs.selection;
    }
    entries
        .first()
        .map_or(OverlaySpaceSelection::Desktop(1), |e| e.selection)
}

fn resolve_overlay_icon(
    icons: &BTreeMap<String, String>,
    bundle_id: Option<&str>,
) -> Option<PathBuf> {
    let bid = bundle_id?;
    let raw = icons.get(bid).or_else(|| {
        icons
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(bid))
            .map(|(_, v)| v)
    })?;
    let color = Path::new(raw).with_extension("color.png");
    if color.is_file() {
        Some(color)
    } else {
        let p = PathBuf::from(raw);
        p.is_file().then_some(p)
    }
}

/// Bottom quick window tiling + per-monitor action dock.
#[expect(
    clippy::too_many_lines,
    reason = "renders the full active-window tiling bar and connected-monitor action dock"
)]
fn render_bottom_control_dock(
    displays: &[openlogi_core::switcher_layout::SwitcherDisplayItem],
    ws: &WorkspaceRowData,
    palette: &Palette,
    scale: f32,
    commands: &UnboundedSender<OverlayCommand>,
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

    let primary_uuid = displays
        .iter()
        .find(|d| d.is_main)
        .or_else(|| displays.first())
        .map(|d| d.uuid.clone())
        .unwrap_or_default();

    let mut presets_row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(5.0 * scale));
    for (pi, pr) in ws
        .size_presets
        .iter()
        .filter(|p| p.show_in_menus)
        .take(4)
        .enumerate()
    {
        let pid = pr.id;
        let cmd_tx = commands.clone();
        presets_row = presets_row.child(
            div()
                .id(("ws-ov-preset", pi))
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
                .child(pr.title.clone())
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    let _ = cmd_tx.send(OverlayCommand::SwitcherWorkspace(
                        SwitcherWorkspaceAction::ApplyAppPlacement {
                            app_id: String::new(),
                            window_id: None,
                            placement: WindowPlacement {
                                display: DisplayRole::Current,
                                desktop: DesktopTarget::Current,
                                size: SizeTarget::Preset(pid),
                            },
                        },
                    ));
                }),
        );
    }
    if !primary_uuid.is_empty() {
        for (ai, &preset) in ws.auto_layouts.iter().take(3).enumerate() {
            let du = primary_uuid.clone();
            let label = match preset {
                AutoLayoutPreset::Columns => tr("workspaces.live.preset_columns"),
                AutoLayoutPreset::Rows => tr("workspaces.live.preset_rows"),
                AutoLayoutPreset::Grid => tr("workspaces.live.preset_grid"),
                AutoLayoutPreset::MainAndStack => tr("workspaces.live.preset_main_stack"),
                AutoLayoutPreset::CenterFocus => tr("workspaces.live.preset_center_focus"),
            };
            let cmd_tx = commands.clone();
            presets_row = presets_row.child(
                div()
                    .id(("ws-ov-autolay", ai))
                    .px(px(7.0 * scale))
                    .py(px(3.0 * scale))
                    .rounded(px(6.0 * scale))
                    .bg(palette.accent_soft)
                    .border_1()
                    .border_color(palette.tile_border)
                    .cursor_pointer()
                    .hover(|el| el.bg(palette.tile_selected))
                    .text_size(px(10.5 * scale))
                    .text_color(palette.text)
                    .child(label.to_string())
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        let _ = cmd_tx.send(OverlayCommand::SwitcherWorkspace(
                            SwitcherWorkspaceAction::AutoLayoutDisplay {
                                display_uuid: du.clone(),
                                preset,
                            },
                        ));
                    }),
            );
        }
        presets_row = presets_row.child(cmd_button(
            ("ws-ov-undo", 0),
            "↩ Undo",
            false,
            palette,
            scale * 0.9,
            SwitcherWorkspaceAction::UndoLiveChange,
            commands.clone(),
        ));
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
        .when(
            !ws.size_presets.is_empty() || !ws.auto_layouts.is_empty(),
            |col| col.child(presets_row),
        )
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

/// Windows Manager `AppTint` palette from the shared UI owner.
fn app_tint_colors(bundle_id: Option<&str>, app_name: &str) -> (Hsla, Hsla) {
    openlogi_ui::color::workspace_tile_tint(bundle_id, app_name)
}
