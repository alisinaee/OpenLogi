//! **Live Mode** canvas (`StudioMode::Live`): live multi-monitor layout editor
//! synced via `observe_workspaces` (never per-frame AX polling), with drag/resize
//! through `canvas_tools::apply_edit`, Auto-layout suggestions + hover outlines,
//! 20-step Undo, Stage Manager strip lane, Desktop `+`, and Live right-click menus.

use std::collections::BTreeMap;

use gpui::{
    AppContext as _, Context, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement as _, Pixels, Point, SharedString, Styled as _, div, img,
    prelude::FluentBuilder as _, px, rgba,
};
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::ContextMenuExt as _,
    v_flex,
};
use openlogi_core::workspaces::{AutoLayoutPreset, WindowGaps};
use openlogi_workspaces_core::canvas_tools::{
    CanvasTile, Guide, GuideOrientation, TileEdit, apply_edit,
};
use openlogi_workspaces_core::menu::{self, MenuTarget};
use openlogi_workspaces_core::model::{DisplayIdentity, Rect};
use openlogi_workspaces_core::placement;
use openlogi_workspaces_core::restore::LiveWindow;
use openlogi_workspaces_core::stage_manager::build_live_stage_strip_groups;
use openlogi_workspaces_core::wire::LivePlacement;
use uuid::Uuid;

use super::canvas::{app_initial, app_tint_colors, compute_physical_desk_layout};
use super::context_menu::populate_popup_menu;
use super::stage_strip::StageStripCard;
use super::tools::{drag_kind_to_edit_kind, proposed_rect_for_drag};
use super::{StatusBanner, StudioMode, TileDragKind, WorkspacesView};
use crate::state::AppState;
use crate::ui::theme::{Palette, Typography as _};

const MONITOR_HEADER_H: f64 = 26.0;
const SPACE_STRIP_H: f64 = 34.0;

/// Active drag/resize state while manipulating a live window tile in [`StudioMode::Live`].
#[derive(Clone, Debug)]
pub(super) struct ActiveLiveDrag {
    pub(super) pid: i32,
    pub(super) window_id: u32,
    pub(super) kind: TileDragKind,
    pub(super) display_uuid: String,
    pub(super) start_mouse: Point<Pixels>,
    pub(super) start_frame: Rect,
    pub(super) usable_frame: Rect,
    pub(super) px_per_pt: f64,
    pub(super) moved: bool,
    pub(super) preview_frames: BTreeMap<(i32, u32), Rect>,
    pub(super) initial_frames: Vec<(i32, u32, Rect)>,
    pub(super) active_guides: Vec<Guide>,
}

/// Filter `live_windows` to the arrangeable on-screen windows on `display`'s current space.
#[must_use]
pub(super) fn arrangeable_windows_on_display<'a>(
    windows: &'a [LiveWindow],
    display: &DisplayIdentity,
    current_space_id: Option<u64>,
) -> Vec<&'a LiveWindow> {
    windows
        .iter()
        .filter(|w| {
            !w.app.is_openlogi()
                && !w.is_minimized
                && !w.is_full_screen
                && !w.is_app_hidden
                && !w.is_in_stage_strip
                && !w.is_strip_thumbnail
                && w.display_uuid
                    .as_deref()
                    .is_some_and(|du| du.eq_ignore_ascii_case(&display.uuid))
                && current_space_id
                    .is_none_or(|cid| w.space_ids.is_empty() || w.space_ids.contains(&cid))
        })
        .collect()
}

fn encode_live_id(pid: i32, wid: u32) -> Uuid {
    let p = u64::from(pid.cast_unsigned());
    let packed = (u128::from(p) << 64) | u128::from(wid);
    Uuid::from_u128(packed)
}

fn decode_live_id(id: Uuid) -> (i32, u32) {
    let packed = id.as_u128();
    let pid_u64 = u64::try_from(packed >> 64).unwrap_or(0);
    let pid = i32::try_from(pid_u64).unwrap_or(0);
    let wid = u32::try_from(packed & 0xffff_ffff).unwrap_or(0);
    (pid, wid)
}

fn auto_layout_label(preset: AutoLayoutPreset) -> SharedString {
    match preset {
        AutoLayoutPreset::Columns => tr!("workspaces.live.preset_columns"),
        AutoLayoutPreset::Rows => tr!("workspaces.live.preset_rows"),
        AutoLayoutPreset::Grid => tr!("workspaces.live.preset_grid"),
        AutoLayoutPreset::MainAndStack => tr!("workspaces.live.preset_main_stack"),
        AutoLayoutPreset::CenterFocus => tr!("workspaces.live.preset_center_focus"),
    }
}

impl WorkspacesView {
    /// Switch to [`StudioMode::Live`], refresh live state, and load Auto-layout suggestions.
    pub(super) fn enter_live_mode(&mut self, cx: &mut Context<Self>) {
        self.close_popovers();
        self.mode = StudioMode::Live;
        if self.active_monitor_uuid.is_none() {
            self.active_monitor_uuid = self.live_displays.first().map(|d| d.uuid.clone());
        }
        self.refresh_from_agent(cx);
        self.fetch_live_suggestions(cx);
        cx.notify();
    }

    /// Query `workspace_live_suggestions` once for the active live monitor (never per-frame).
    pub(super) fn fetch_live_suggestions(&self, cx: &mut Context<Self>) {
        let Some(display_uuid) = self
            .active_monitor_uuid
            .clone()
            .or_else(|| self.live_displays.first().map(|d| d.uuid.clone()))
        else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let suggestions = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().ok()?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .ok()?;
                        client
                            .workspace_live_suggestions(tarpc::context::current(), display_uuid)
                            .await
                            .ok()?
                            .ok()
                    })
                })
                .await;
            let Some(offers) = suggestions else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                view.live_suggestions = offers;
                cx.notify();
            });
        })
        .detach();
    }

    /// Run `workspace_live_auto_layout` on `display_uuid` and refresh live windows + suggestions.
    pub(super) fn run_live_auto_layout(
        &mut self,
        display_uuid: String,
        preset: AutoLayoutPreset,
        cx: &mut Context<Self>,
    ) {
        self.hovered_live_suggestion = None;
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().map_err(|e| e.to_string())?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .map_err(|e| e.to_string())?;
                        client
                            .workspace_live_auto_layout(
                                tarpc::context::current(),
                                display_uuid,
                                preset,
                            )
                            .await
                            .map_err(|e| e.to_string())?
                            .map_err(|e| format!("{e:?}"))
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(count) => view.status_banner = Some(StatusBanner::LiveApplied(count)),
                    Err(msg) => view.status_banner = Some(StatusBanner::LiveFailed(msg)),
                }
                view.refresh_from_agent(cx);
                view.fetch_live_suggestions(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Trigger `workspace_live_undo` and refresh live windows + suggestions.
    #[expect(
        clippy::unused_self,
        reason = "a view action called through cx.listener like its siblings that use the view"
    )]
    pub(super) fn run_live_undo(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().map_err(|e| e.to_string())?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .map_err(|e| e.to_string())?;
                        client
                            .workspace_live_undo(tarpc::context::current())
                            .await
                            .map_err(|e| e.to_string())?
                            .map_err(|e| format!("{e:?}"))
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(n) => view.status_banner = Some(StatusBanner::LiveUndone(n)),
                    Err(_) => view.status_banner = Some(StatusBanner::LiveUndoEmpty),
                }
                view.refresh_from_agent(cx);
                view.fetch_live_suggestions(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Add one live Desktop Space via `workspace_desktop_add` RPC.
    #[expect(
        clippy::unused_self,
        reason = "a view action called through cx.listener like its siblings that use the view"
    )]
    pub(super) fn run_live_add_desktop(&mut self, display_uuid: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().map_err(|e| e.to_string())?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .map_err(|e| e.to_string())?;
                        client
                            .workspace_desktop_add(tarpc::context::current(), display_uuid)
                            .await
                            .map_err(|e| e.to_string())?
                            .map_err(|e| format!("{e:?}"))
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(true) => view.status_banner = Some(StatusBanner::DesktopAdded),
                    Ok(false) => view.status_banner = Some(StatusBanner::DesktopAddSkipped),
                    Err(msg) => view.status_banner = Some(StatusBanner::LiveFailed(msg)),
                }
                view.refresh_from_agent(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Commit `placements` via `workspace_live_apply` RPC.
    #[expect(
        clippy::unused_self,
        reason = "a view action called through cx.listener like its siblings that use the view"
    )]
    pub(super) fn send_live_apply(
        &mut self,
        placements: Vec<LivePlacement>,
        cx: &mut Context<Self>,
    ) {
        if placements.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().map_err(|e| e.to_string())?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .map_err(|e| e.to_string())?;
                        client
                            .workspace_live_apply(tarpc::context::current(), placements)
                            .await
                            .map_err(|e| e.to_string())?
                            .map_err(|e| format!("{e:?}"))
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(n) => view.status_banner = Some(StatusBanner::LiveApplied(n)),
                    Err(msg) => view.status_banner = Some(StatusBanner::LiveFailed(msg)),
                }
                view.refresh_from_agent(cx);
                view.fetch_live_suggestions(cx);
                cx.notify();
            });
        })
        .detach();
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "a render helper fed by its caller's already-split view state"
    )]
    pub(super) fn begin_live_drag(
        &mut self,
        pid: i32,
        window_id: u32,
        kind: TileDragKind,
        mouse: Point<Pixels>,
        display_uuid: &str,
        px_per_pt: f64,
        cx: &mut Context<Self>,
    ) {
        self.selected_live_window = Some((pid, window_id));
        self.active_monitor_uuid = Some(display_uuid.to_owned());
        let Some(disp) = self
            .live_displays
            .iter()
            .find(|d| d.uuid.eq_ignore_ascii_case(display_uuid))
            .cloned()
        else {
            cx.notify();
            return;
        };
        let stage = self
            .live_stage
            .iter()
            .find(|s| s.display_uuid.eq_ignore_ascii_case(display_uuid));
        let usable = placement::usable_frame(&disp, stage);
        let current_space = self
            .live_spaces
            .iter()
            .find(|s| {
                s.display_identifier.eq_ignore_ascii_case(display_uuid)
                    || (disp.is_main && s.display_identifier.eq_ignore_ascii_case("Main"))
            })
            .map(|s| s.current_space_id);
        let initial_frames: Vec<(i32, u32, Rect)> =
            arrangeable_windows_on_display(&self.live_windows, &disp, current_space)
                .into_iter()
                .map(|w| (w.pid, w.window_id, w.frame))
                .collect();
        let Some((_, _, start_frame)) = initial_frames
            .iter()
            .find(|(wp, wid, _)| *wp == pid && *wid == window_id)
            .copied()
        else {
            cx.notify();
            return;
        };
        let mut preview_frames = BTreeMap::new();
        for &(wp, wid, fr) in &initial_frames {
            preview_frames.insert((wp, wid), fr);
        }
        self.live_drag = Some(ActiveLiveDrag {
            pid,
            window_id,
            kind,
            display_uuid: display_uuid.to_owned(),
            start_mouse: mouse,
            start_frame,
            usable_frame: usable,
            px_per_pt: px_per_pt.max(0.01),
            moved: false,
            preview_frames,
            initial_frames,
            active_guides: Vec::new(),
        });
        cx.notify();
    }

    #[expect(
        clippy::similar_names,
        reason = "paired x/y (or one-per-control) bindings named for the axis or control they belong to"
    )]
    pub(super) fn update_live_drag(
        &mut self,
        mouse: Point<Pixels>,
        bypass: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.live_drag.as_ref() else {
            return;
        };
        let dx_px = f64::from(f32::from(mouse.x) - f32::from(drag.start_mouse.x));
        let dy_px = f64::from(f32::from(mouse.y) - f32::from(drag.start_mouse.y));
        if !drag.moved && dx_px.hypot(dy_px) < 2.0 {
            return;
        }
        let dx = dx_px / drag.px_per_pt;
        let dy = dy_px / drag.px_per_pt;
        let proposed = proposed_rect_for_drag(drag.start_frame, drag.kind, dx, dy);
        let edit_kind = drag_kind_to_edit_kind(drag.kind);

        let tools = AppState::try_global(cx).map_or_else(Default::default, |s| {
            let ws = s.read(cx).workspace_settings();
            ws.monitor_tools
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(&drag.display_uuid))
                .map_or_else(|| ws.canvas_defaults, |(_, t)| *t)
        });
        let tiles: Vec<CanvasTile> = drag
            .initial_frames
            .iter()
            .map(|&(wp, wid, frame)| CanvasTile {
                id: encode_live_id(wp, wid),
                rect: frame,
                locked: false,
                limits: None,
            })
            .collect();
        let result = apply_edit(
            &TileEdit {
                id: encode_live_id(drag.pid, drag.window_id),
                kind: edit_kind,
                proposed,
            },
            &tiles,
            drag.usable_frame,
            &tools,
            bypass,
        );

        let Some(drag) = self.live_drag.as_mut() else {
            return;
        };
        drag.moved = true;
        drag.active_guides = result.guides;
        for (cid, next_frame) in result.changed {
            let (pid, wid) = decode_live_id(cid);
            drag.preview_frames.insert((pid, wid), next_frame);
        }
        cx.notify();
    }

    pub(super) fn finish_live_drag(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.live_drag.take() else {
            return;
        };
        if !drag.moved {
            cx.notify();
            return;
        }
        let placements: Vec<LivePlacement> = drag
            .initial_frames
            .iter()
            .filter_map(|&(pid, wid, orig)| {
                let next = drag.preview_frames.get(&(pid, wid)).copied()?;
                ((next.x - orig.x).abs() > 0.5
                    || (next.y - orig.y).abs() > 0.5
                    || (next.width - orig.width).abs() > 0.5
                    || (next.height - orig.height).abs() > 0.5)
                    .then_some(LivePlacement {
                        pid,
                        window_id: wid,
                        frame: next,
                    })
            })
            .collect();
        self.send_live_apply(placements, cx);
        cx.notify();
    }
}

#[expect(
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    reason = "renders the interactive Live Layout physical desk stage, Auto-layout bar, and live monitor cards"
)]
pub(super) fn render_live_canvas(
    view: &WorkspacesView,
    pal: &Palette,
    canvas_w: f64,
    canvas_h: f64,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let displays = &view.live_displays;
    let active_mon_uuid = view
        .active_monitor_uuid
        .as_deref()
        .filter(|u| displays.iter().any(|d| d.uuid.eq_ignore_ascii_case(u)))
        .or_else(|| displays.first().map(|d| d.uuid.as_str()))
        .unwrap_or("")
        .to_owned();

    let stage_on = view.live_stage.iter().any(|s| s.enabled);
    let gaps = AppState::try_global(cx).map_or_else(WindowGaps::default, |s| {
        s.read(cx).workspace_settings().gaps
    });

    // Top Auto-layout & Live action bar.
    let mut top_bar = h_flex()
        .w_full()
        .px_3()
        .py_1p5()
        .gap_1p5()
        .items_center()
        .flex_wrap()
        .bg(rgba(0x1213_1aff))
        .border_b_1()
        .border_color(pal.border)
        .child(
            div()
                .text_caption()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(pal.text_muted)
                .child(tr!("workspaces.live.auto_layout_bar")),
        );

    for (si, sug) in view.live_suggestions.iter().enumerate() {
        let preset = sug.preset;
        let mon_for_apply = active_mon_uuid.clone();
        let active_hover = view.hovered_live_suggestion == Some(preset);
        top_bar = top_bar.child(
            Button::new(("ws-live-sug", si))
                .xsmall()
                .when(active_hover, Button::primary)
                .when(!active_hover, Button::outline)
                .label(auto_layout_label(preset))
                .when(!sug.fits, |b| {
                    b.tooltip(tr!("workspaces.live.min_size_warn"))
                })
                .on_hover(cx.listener(move |v, entered: &bool, _, cx| {
                    v.hovered_live_suggestion = entered.then_some(preset);
                    cx.notify();
                }))
                .on_click(cx.listener(move |v, _, _, cx| {
                    if !mon_for_apply.is_empty() {
                        v.run_live_auto_layout(mon_for_apply.clone(), preset, cx);
                    }
                })),
        );
    }

    let mon_for_sc = active_mon_uuid.clone();
    top_bar = top_bar
        .child(div().flex_1())
        .child(
            Button::new("ws-live-undo")
                .outline()
                .xsmall()
                .label(tr!("workspaces.live.undo"))
                .on_click(cx.listener(|v, _, _, cx| v.run_live_undo(cx))),
        )
        .child(
            Button::new("ws-live-refresh")
                .ghost()
                .xsmall()
                .label(tr!("workspaces.common.refresh"))
                .on_click(cx.listener(|v, _, _, cx| {
                    v.refresh_from_agent(cx);
                    v.fetch_live_suggestions(cx);
                })),
        )
        .child(
            Button::new("ws-live-save-ws")
                .outline()
                .xsmall()
                .label(tr!("workspaces.live.save_workspace"))
                .on_click(cx.listener(|v, _, _, cx| v.open_named_capture(cx))),
        )
        .child(
            Button::new("ws-live-save-sc")
                .outline()
                .xsmall()
                .label(tr!("workspaces.live.save_shortcut"))
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.create_shortcut_from_live_display(&mon_for_sc, cx);
                })),
        );

    if displays.is_empty() {
        return v_flex()
            .flex_1()
            .size_full()
            .bg(rgba(0x090a_0eff))
            .child(top_bar)
            .child(
                v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(
                        div()
                            .text_body()
                            .text_color(pal.text_muted)
                            .child(tr!("workspaces.live.no_displays")),
                    ),
            )
            .into_any_element();
    }

    let avail_w = (canvas_w - 48.0).max(320.0);
    let avail_h = (canvas_h - 68.0).max(240.0);
    let (placed, stage_w, stage_h) =
        compute_physical_desk_layout(displays, avail_w, avail_h, view.zoom);
    let mut desk_stage = div()
        .relative()
        .w(px(stage_w as f32))
        .h(px(stage_h as f32))
        .mx_auto();

    let hovered_outlines: Vec<Rect> = view
        .hovered_live_suggestion
        .and_then(|preset| view.live_suggestions.iter().find(|s| s.preset == preset))
        .map(|s| s.frames.iter().map(|(_, r)| *r).collect())
        .unwrap_or_default();

    for (disp_idx, (disp, rect)) in displays.iter().zip(placed.iter()).enumerate() {
        let is_active_mon = disp.uuid.eq_ignore_ascii_case(&active_mon_uuid);
        let ds = view.live_spaces.iter().find(|s| {
            s.display_identifier.eq_ignore_ascii_case(&disp.uuid)
                || (disp.is_main && s.display_identifier.eq_ignore_ascii_case("Main"))
        });
        let current_space_id = ds.map(|s| s.current_space_id);
        let disp_wins = arrangeable_windows_on_display(&view.live_windows, disp, current_space_id);
        let disp_stage = view
            .live_stage
            .iter()
            .find(|s| s.display_uuid.eq_ignore_ascii_case(&disp.uuid));
        let mon_stage_on = stage_on || disp_stage.is_some_and(|s| s.enabled);

        let inner_w = (rect.w - 2.0).max(120.0);
        let inner_h = (rect.h - MONITOR_HEADER_H - SPACE_STRIP_H - 2.0).max(76.0);
        let px_per_pt_x = inner_w / disp.frame.width.max(1.0);
        let px_per_pt_y = inner_h / disp.frame.height.max(1.0);
        let px_per_pt = px_per_pt_x.min(px_per_pt_y).max(0.01);

        let mut viewport = div()
            .id(("ws-live-vp", disp_idx))
            .relative()
            .w(px(inner_w as f32))
            .h(px(inner_h as f32))
            .bg(rgba(0x0d0e_14ff))
            .overflow_hidden();

        for lw in &disp_wins {
            let eff_frame = view
                .live_drag
                .as_ref()
                .and_then(|d| d.preview_frames.get(&(lw.pid, lw.window_id)).copied())
                .unwrap_or(lw.frame);
            let rx =
                ((eff_frame.x - disp.frame.x) * px_per_pt_x).clamp(0.0, (inner_w - 40.0).max(0.0));
            let ry =
                ((eff_frame.y - disp.frame.y) * px_per_pt_y).clamp(0.0, (inner_h - 28.0).max(0.0));
            let tw = (eff_frame.width * px_per_pt_x).clamp(48.0, (inner_w - rx).max(48.0));
            let th = (eff_frame.height * px_per_pt_y).clamp(28.0, (inner_h - ry).max(28.0));
            let selected = view.selected_live_window == Some((lw.pid, lw.window_id));
            let (fill, stroke) =
                app_tint_colors(lw.app.bundle_id.as_deref(), &lw.app.name, None, selected);
            let icon = view
                .icon_for_app(lw.app.bundle_id.as_deref(), &lw.app.name)
                .cloned();
            let pid = lw.pid;
            let wid = lw.window_id;
            let du = disp.uuid.clone();
            let ctx = view.menu_context_for(Some(&disp.uuid), None, view.selected_profile_id, cx);
            let entries = menu::build(
                MenuTarget::LiveWindow {
                    pid,
                    window_id: wid,
                },
                &ctx,
            );
            let weak = cx.entity().downgrade();

            let mut tile = div()
                .id(("ws-live-tile", (wid as usize) ^ (disp_idx * 997)))
                .absolute()
                .left(px(rx as f32))
                .top(px(ry as f32))
                .w(px(tw as f32))
                .h(px(th as f32))
                .rounded(px(6.0))
                .bg(fill)
                .border(px(if selected { 2.0 } else { 1.25 }))
                .border_color(stroke)
                .p_1p5()
                .cursor_move()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        v.begin_live_drag(
                            pid,
                            wid,
                            TileDragKind::Move,
                            ev.position,
                            &du,
                            px_per_pt,
                            cx,
                        );
                    }),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(icon.map_or_else(
                            || {
                                div()
                                    .w(px(13.0))
                                    .h(px(13.0))
                                    .rounded(px(3.0))
                                    .bg(stroke.opacity(0.35))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(8.5))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(gpui::white())
                                    .child(app_initial(&lw.app.name))
                                    .into_any_element()
                            },
                            |p| {
                                img(p)
                                    .w(px(14.0))
                                    .h(px(14.0))
                                    .rounded(px(3.0))
                                    .into_any_element()
                            },
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(11.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(gpui::white())
                                .truncate()
                                .child(lw.app.name.clone()),
                        ),
                )
                .when_some(lw.title.clone(), |el, t| {
                    el.when(th >= 42.0, |c| {
                        c.child(
                            div()
                                .text_size(px(9.5))
                                .text_color(gpui::white().opacity(0.72))
                                .truncate()
                                .child(t),
                        )
                    })
                });

            if selected {
                let handles = [
                    (TileDragKind::ResizeE, tw - 4.0, th * 0.5 - 4.0),
                    (TileDragKind::ResizeS, tw * 0.5 - 4.0, th - 4.0),
                    (TileDragKind::ResizeSE, tw - 4.0, th - 4.0),
                ];
                for (hi, (hk, hx, hy)) in handles.into_iter().enumerate() {
                    let d_du = disp.uuid.clone();
                    tile = tile.child(
                        div()
                            .id(("ws-live-rh", (wid as usize) * 8 + hi))
                            .absolute()
                            .left(px(hx as f32))
                            .top(px(hy as f32))
                            .w(px(8.0))
                            .h(px(8.0))
                            .rounded(px(999.0))
                            .bg(gpui::white())
                            .border_1()
                            .border_color(rgba(0x5c6b_f0ff))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    v.begin_live_drag(
                                        pid,
                                        wid,
                                        hk,
                                        ev.position,
                                        &d_du,
                                        px_per_pt,
                                        cx,
                                    );
                                }),
                            ),
                    );
                }
            }

            viewport = viewport.child(tile.context_menu(move |menu, window, cx| {
                populate_popup_menu(menu, &entries, &weak, window, cx)
            }));
        }

        // Hover preview outlines for the hovered Auto-layout suggestion on active monitor.
        if is_active_mon {
            for r in &hovered_outlines {
                let rx = ((r.x - disp.frame.x) * px_per_pt_x).clamp(0.0, inner_w);
                let ry = ((r.y - disp.frame.y) * px_per_pt_y).clamp(0.0, inner_h);
                let rw = (r.width * px_per_pt_x).clamp(0.0, (inner_w - rx).max(0.0));
                let rh = (r.height * px_per_pt_y).clamp(0.0, (inner_h - ry).max(0.0));
                if rw >= 4.0 && rh >= 4.0 {
                    viewport = viewport.child(
                        div()
                            .absolute()
                            .left(px(rx as f32))
                            .top(px(ry as f32))
                            .w(px(rw as f32))
                            .h(px(rh as f32))
                            .rounded(px(6.0))
                            .bg(rgba(0x6373_e828))
                            .border_2()
                            .border_color(rgba(0x7c8a_ffdd)),
                    );
                }
            }
        }

        // Drag alignment guides.
        if let Some(drag) = view.live_drag.as_ref()
            && drag.display_uuid.eq_ignore_ascii_case(&disp.uuid)
        {
            for g in &drag.active_guides {
                match g.orientation {
                    GuideOrientation::Vertical => {
                        let gx = ((g.position - disp.frame.x) * px_per_pt_x).clamp(0.0, inner_w);
                        viewport = viewport.child(
                            div()
                                .absolute()
                                .left(px(gx as f32))
                                .top_0()
                                .w(px(1.0))
                                .h_full()
                                .bg(rgba(0x7c8a_ffff)),
                        );
                    }
                    GuideOrientation::Horizontal => {
                        let gy = ((g.position - disp.frame.y) * px_per_pt_y).clamp(0.0, inner_h);
                        viewport = viewport.child(
                            div()
                                .absolute()
                                .left_0()
                                .top(px(gy as f32))
                                .w_full()
                                .h(px(1.0))
                                .bg(rgba(0x7c8a_ffff)),
                        );
                    }
                }
            }
        }

        // Stage Manager strip lane when active on this display.
        if mon_stage_on {
            let groups = build_live_stage_strip_groups(&view.live_windows, &disp.uuid);
            let edge = disp_stage.map_or(
                openlogi_workspaces_core::stage_manager::StripEdge::Left,
                |s| s.strip_edge,
            );
            viewport = viewport.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .when(
                        edge == openlogi_workspaces_core::stage_manager::StripEdge::Left,
                        gpui::Styled::left_0,
                    )
                    .when(
                        edge == openlogi_workspaces_core::stage_manager::StripEdge::Right,
                        gpui::Styled::right_0,
                    )
                    .child(StageStripCard::new(groups, edge)),
            );
        }

        // Bottom live Desktop strip + working `+` RPC button (disabled under Stage Manager per Q6).
        let desk_count = ds.map_or(1, |s| {
            u32::try_from(
                s.spaces
                    .iter()
                    .filter(|sp| sp.kind == openlogi_workspaces_core::model::SpaceKind::Desktop)
                    .count(),
            )
            .unwrap_or(1)
            .max(1)
        });
        let add_disp = disp.uuid.clone();
        let mut strip = h_flex()
            .w_full()
            .h(px(SPACE_STRIP_H as f32))
            .px_1p5()
            .py_1()
            .gap_1()
            .items_center()
            .bg(rgba(0x1213_1aff))
            .border_t_1()
            .border_color(rgba(0x2325_31ff));
        for n in 1..=desk_count.min(16) {
            let is_cur = ds.is_some_and(|s| {
                s.spaces
                    .iter()
                    .filter(|sp| sp.kind == openlogi_workspaces_core::model::SpaceKind::Desktop)
                    .nth(usize::try_from(n).unwrap_or(1).saturating_sub(1))
                    .is_some_and(|sp| sp.id == s.current_space_id)
            });
            strip = strip.child(
                div()
                    .flex_1()
                    .h_full()
                    .rounded(px(5.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(if is_cur {
                        rgba(0x1f23_3cff)
                    } else {
                        rgba(0x1718_22ff)
                    })
                    .border_1()
                    .border_color(if is_cur {
                        rgba(0x6c7a_f0ff)
                    } else {
                        rgba(0x2a2c_38ff)
                    })
                    .text_size(px(10.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(if is_cur {
                        gpui::white()
                    } else {
                        pal.text_muted
                    })
                    .child(format!("D{n}")),
            );
        }
        strip = strip.child(
            Button::new(("ws-live-add-desk", disp_idx))
                .outline()
                .xsmall()
                .label("+")
                .disabled(mon_stage_on)
                .tooltip(if mon_stage_on {
                    tr!("workspaces.canvas.stage_add_desktop_unavailable")
                } else {
                    tr!("workspaces.desktop.add_tooltip")
                })
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.run_live_add_desktop(add_disp.clone(), cx);
                })),
        );

        let click_disp = disp.uuid.clone();
        let card = v_flex()
            .id(("ws-live-mon", disp_idx))
            .absolute()
            .left(px(rect.x as f32))
            .top(px(rect.y as f32))
            .w(px(rect.w as f32))
            .h(px(rect.h as f32))
            .rounded(px(10.0))
            .overflow_hidden()
            .bg(rgba(0x1011_17ff))
            .border_1()
            .border_color(if is_active_mon {
                rgba(0x6b7b_f5ff)
            } else {
                rgba(0x2b2d_3aff)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, _, _, cx| {
                    if v.active_monitor_uuid.as_deref() != Some(click_disp.as_str()) {
                        v.active_monitor_uuid = Some(click_disp.clone());
                        v.fetch_live_suggestions(cx);
                        cx.notify();
                    }
                }),
            )
            .child(
                h_flex()
                    .w_full()
                    .h(px(MONITOR_HEADER_H as f32))
                    .px_2p5()
                    .justify_between()
                    .items_center()
                    .bg(rgba(0x1617_20ff))
                    .border_b_1()
                    .border_color(rgba(0x2325_31ff))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .truncate()
                            .child(if disp.is_main {
                                format!("★ {}", disp.name)
                            } else {
                                disp.name.clone()
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(pal.text_muted)
                            .child(format!("{}w · gap {}pt", disp_wins.len(), gaps.inner_pt)),
                    ),
            )
            .child(viewport)
            .child(strip);

        desk_stage = desk_stage.child(card);
    }

    v_flex()
        .id("ws-live-root")
        .flex_1()
        .size_full()
        .min_h_0()
        .bg(rgba(0x090a_0eff))
        .on_mouse_move(cx.listener(|v, ev: &MouseMoveEvent, _, cx| {
            if v.live_drag.is_some() {
                v.update_live_drag(ev.position, ev.modifiers.alt, cx);
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|v, _, _, cx| {
                if v.live_drag.is_some() {
                    v.finish_live_drag(cx);
                }
            }),
        )
        .child(top_bar)
        .child(div().flex_1().p_3().overflow_hidden().child(desk_stage))
        .into_any_element()
}
