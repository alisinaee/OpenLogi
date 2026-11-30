//! Native **Workspace Studio** & **Zone Layout Editor** mounted inline inside
//! the Main Window's `Workspaces` tab (`MainSection::Workspaces`).
//!
//! Pure IPC client of `openlogi-agent`: never imports `openlogi-workspaces` or
//! touches Accessibility/SkyLight directly.

mod canvas;
mod inspector;
mod layout_editor;
mod sidebar;
mod toolbar;

use std::collections::BTreeMap;

use gpui::{
    AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _, Window, div,
    prelude::FluentBuilder as _,
};
use gpui_component::{h_flex, v_flex};
use openlogi_workspaces_core::display_map::monitor_set_key;
use openlogi_workspaces_core::layout::{LayoutPreset, ZoneLayout};
use openlogi_workspaces_core::model::{
    AppRef, DisplayIdentity, DisplaySpaces, Rect, SpacePlacement,
};
use openlogi_workspaces_core::profile::{
    TitleMatch, WindowOrigin, WindowSnapshot, WorkspaceProfile, WorkspaceProfileSummary,
};
use openlogi_workspaces_core::restore::{LiveWindow, RestorePlan, RestoreScope};
use openlogi_workspaces_core::studio_map::{DraftSession, auto_layout_grid, compute_column_widths};
use openlogi_workspaces_core::wire::{CaptureSelector, SkyLightHealth, WorkspaceCompareReport};
use uuid::Uuid;

use crate::ui::theme::{self, Typography as _};

/// Active top-level mode in the inline Workspace Studio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StudioMode {
    View,
    Edit,
    Layouts,
}

/// Active tab inside the right Details Inspector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InspectorTab {
    Selection,
    Options,
    Apps,
    Live,
}

/// Active drag or resize operation on a window tile in Edit mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TileDragKind {
    Move,
    ResizeRight,
    ResizeBottom,
    ResizeBottomRight,
}

/// Live pointer drag state for direct canvas manipulation in Edit mode.
#[derive(Clone, Debug)]
pub(super) struct ActiveTileDrag {
    pub(super) window_id: Uuid,
    pub(super) kind: TileDragKind,
    pub(super) start_mouse: gpui::Point<gpui::Pixels>,
    pub(super) start_frame: Rect,
    pub(super) display_visible: Rect,
    pub(super) px_per_pt: f64,
    pub(super) moved: bool,
}

/// Inline Workspace Studio & Zone Layout Editor mounted inside [`crate::app::AppView`].
pub struct WorkspacesView {
    pub(super) mode: StudioMode,
    pub(super) inspector_tab: InspectorTab,
    pub(super) sidebar_shown: bool,
    pub(super) inspector_shown: bool,
    pub(super) zoom: f64,
    pub(super) profiles: Vec<WorkspaceProfileSummary>,
    pub(super) selected_profile_id: Option<Uuid>,
    pub(super) loaded_profile: Option<WorkspaceProfile>,
    pub(super) draft: Option<DraftSession>,
    pub(super) selected_window_id: Option<Uuid>,
    pub(super) active_space_by_display: BTreeMap<String, u32>,
    pub(super) live_displays: Vec<DisplayIdentity>,
    pub(super) live_spaces: Vec<DisplaySpaces>,
    pub(super) live_windows: Vec<LiveWindow>,
    pub(super) accessibility_granted: bool,
    pub(super) skylight: SkyLightHealth,
    pub(super) compare: Option<WorkspaceCompareReport>,
    pub(super) preview_plan: Option<RestorePlan>,
    pub(super) last_deleted_id: Option<Uuid>,
    pub(super) status_banner: Option<String>,
    pub(super) active_layout: ZoneLayout,
    pub(super) selected_zone_id: Option<Uuid>,
    pub(super) active_drag: Option<ActiveTileDrag>,
}

impl WorkspacesView {
    /// Construct the inline Workspace Studio view and trigger an initial agent refresh.
    #[must_use]
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let active_layout =
            ZoneLayout::from_preset(Uuid::nil(), LayoutPreset::Halves, "Halves", None, 8.0);
        let selected_zone_id = active_layout.zones.first().map(|z| z.id);
        let view = Self {
            mode: StudioMode::View,
            inspector_tab: InspectorTab::Selection,
            sidebar_shown: true,
            inspector_shown: true,
            zoom: 1.0,
            profiles: Vec::new(),
            selected_profile_id: None,
            loaded_profile: None,
            draft: None,
            selected_window_id: None,
            active_space_by_display: BTreeMap::new(),
            live_displays: Vec::new(),
            live_spaces: Vec::new(),
            live_windows: Vec::new(),
            accessibility_granted: false,
            skylight: SkyLightHealth::default(),
            compare: None,
            preview_plan: None,
            last_deleted_id: None,
            status_banner: None,
            active_layout,
            selected_zone_id,
            active_drag: None,
        };
        view.refresh_from_agent(cx);
        view.spawn_live_observer(cx);
        view
    }

    /// Long-poll the agent's `observe_workspaces` stream so profiles captured or
    /// updated from the CLI, overlay, or Studio show up automatically.
    fn spawn_live_observer(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut generation = 0_u64;
            loop {
                let next_gen = cx
                    .background_spawn(async move {
                        let rt = openlogi_core::worker::runtime().ok()?;
                        rt.block_on(async {
                            let client =
                                openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                    .await
                                    .ok()?;
                            let mut ctx = tarpc::context::current();
                            ctx.deadline = std::time::Instant::now()
                                + openlogi_ipc::OBSERVE_HOLD
                                + std::time::Duration::from_secs(5);
                            let obs = client.observe_workspaces(ctx, generation).await.ok()?;
                            Some(obs.generation)
                        })
                    })
                    .await;
                match next_gen {
                    Some(g) => {
                        let changed = g != generation;
                        generation = g;
                        if changed {
                            if this
                                .update(cx, |view, cx| view.refresh_from_agent(cx))
                                .is_err()
                            {
                                break;
                            }
                        }
                    }
                    None => {
                        cx.background_executor()
                            .timer(std::time::Duration::from_secs(2))
                            .await;
                    }
                }
            }
        })
        .detach();
    }

    pub(super) fn active_profile(&self) -> Option<&WorkspaceProfile> {
        self.draft
            .as_ref()
            .map(DraftSession::working)
            .or(self.loaded_profile.as_ref())
    }

    pub(super) fn enter_edit_mode(&mut self, cx: &mut Context<Self>) {
        if self.draft.is_none()
            && let Some(p) = self.loaded_profile.clone()
        {
            self.draft = Some(DraftSession::new(p));
        }
        self.mode = StudioMode::Edit;
        self.preview_plan = None;
        cx.notify();
    }

    pub(super) fn discard_draft(&mut self, cx: &mut Context<Self>) {
        self.draft = None;
        self.mode = StudioMode::View;
        self.status_banner = Some("Discarded unsaved draft changes.".to_owned());
        cx.notify();
    }

    pub(super) fn mutate_draft(
        &mut self,
        edit: impl FnOnce(&mut WorkspaceProfile),
        cx: &mut Context<Self>,
    ) {
        if self.draft.is_none()
            && let Some(p) = self.loaded_profile.clone()
        {
            self.draft = Some(DraftSession::new(p));
        }
        if let Some(draft) = self.draft.as_mut() {
            draft.apply(edit);
            cx.notify();
        }
    }

    pub(super) fn undo_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(draft) = self.draft.as_mut()
            && draft.undo()
        {
            cx.notify();
        }
    }

    pub(super) fn redo_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(draft) = self.draft.as_mut()
            && draft.redo()
        {
            cx.notify();
        }
    }

    pub(super) fn begin_tile_drag(
        &mut self,
        window_id: Uuid,
        kind: TileDragKind,
        start_mouse: gpui::Point<gpui::Pixels>,
        display_visible: Rect,
        px_per_pt: f64,
        cx: &mut Context<Self>,
    ) {
        self.selected_window_id = Some(window_id);
        self.inspector_shown = true;
        if self.mode != StudioMode::Edit {
            cx.notify();
            return;
        }
        if self.draft.is_none()
            && let Some(p) = self.loaded_profile.clone()
        {
            self.draft = Some(DraftSession::new(p));
        }
        let Some(start_frame) = self
            .active_profile()
            .and_then(|p| p.windows.iter().find(|w| w.id == window_id))
            .map(|w| w.frame)
        else {
            cx.notify();
            return;
        };
        self.active_drag = Some(ActiveTileDrag {
            window_id,
            kind,
            start_mouse,
            start_frame,
            display_visible,
            px_per_pt: px_per_pt.max(0.01),
            moved: false,
        });
        cx.notify();
    }

    pub(super) fn update_tile_drag(
        &mut self,
        mouse_pos: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.active_drag.as_mut() else {
            return;
        };
        let dx_pt = (f64::from(f32::from(mouse_pos.x)) - f64::from(f32::from(drag.start_mouse.x)))
            / drag.px_per_pt;
        let dy_pt = (f64::from(f32::from(mouse_pos.y)) - f64::from(f32::from(drag.start_mouse.y)))
            / drag.px_per_pt;
        if dx_pt.abs() < 1.0 && dy_pt.abs() < 1.0 && !drag.moved {
            return;
        }
        drag.moved = true;
        let vis = drag.display_visible;
        let sf = drag.start_frame;
        let min_w = (vis.width * 0.12).max(160.0);
        let min_h = (vis.height * 0.12).max(120.0);
        let next = match drag.kind {
            TileDragKind::Move => {
                let x = (sf.x + dx_pt).clamp(vis.x, (vis.x + vis.width - sf.width).max(vis.x));
                let y = (sf.y + dy_pt).clamp(vis.y, (vis.y + vis.height - sf.height).max(vis.y));
                Rect::new(x, y, sf.width, sf.height)
            }
            TileDragKind::ResizeRight => {
                let w = (sf.width + dx_pt).clamp(min_w, (vis.x + vis.width - sf.x).max(min_w));
                Rect::new(sf.x, sf.y, w, sf.height)
            }
            TileDragKind::ResizeBottom => {
                let h = (sf.height + dy_pt).clamp(min_h, (vis.y + vis.height - sf.y).max(min_h));
                Rect::new(sf.x, sf.y, sf.width, h)
            }
            TileDragKind::ResizeBottomRight => {
                let w = (sf.width + dx_pt).clamp(min_w, (vis.x + vis.width - sf.x).max(min_w));
                let h = (sf.height + dy_pt).clamp(min_h, (vis.y + vis.height - sf.y).max(min_h));
                Rect::new(sf.x, sf.y, w, h)
            }
        };
        let win_id = drag.window_id;
        if let Some(draft) = self.draft.as_mut()
            && let Some(win) = draft
                .working_mut()
                .windows
                .iter_mut()
                .find(|w| w.id == win_id)
        {
            win.frame = next;
            if vis.width > 0.0 && vis.height > 0.0 {
                win.relative_frame = Rect::new(
                    ((next.x - vis.x) / vis.width).clamp(0.0, 1.0),
                    ((next.y - vis.y) / vis.height).clamp(0.0, 1.0),
                    (next.width / vis.width).clamp(0.05, 1.0),
                    (next.height / vis.height).clamp(0.05, 1.0),
                );
            }
            cx.notify();
        }
    }

    pub(super) fn finish_tile_drag(&mut self, cx: &mut Context<Self>) {
        if let Some(drag) = self.active_drag.take()
            && drag.moved
        {
            let win_id = drag.window_id;
            if let Some(final_frame) = self
                .active_profile()
                .and_then(|p| p.windows.iter().find(|w| w.id == win_id))
                .map(|w| (w.frame, w.relative_frame))
            {
                // Record the completed drag as a single Undo step.
                if let Some(draft) = self.draft.as_mut() {
                    if let Some(win) = draft
                        .working_mut()
                        .windows
                        .iter_mut()
                        .find(|w| w.id == win_id)
                    {
                        win.frame = drag.start_frame;
                    }
                    draft.apply(move |p| {
                        if let Some(win) = p.windows.iter_mut().find(|w| w.id == win_id) {
                            win.frame = final_frame.0;
                            win.relative_frame = final_frame.1;
                        }
                    });
                }
            }
            cx.notify();
        }
    }

    pub(super) fn snap_selected_window_fraction(
        &mut self,
        (fx, fy, fw, fh): (f64, f64, f64, f64),
        cx: &mut Context<Self>,
    ) {
        let Some(win_id) = self.selected_window_id else {
            return;
        };
        let fallback_displays = self.live_displays.clone();
        self.mutate_draft(
            move |p| {
                let Some(win) = p.windows.iter_mut().find(|w| w.id == win_id) else {
                    return;
                };
                let disp = p
                    .displays
                    .iter()
                    .find(|d| d.uuid.eq_ignore_ascii_case(&win.display_uuid))
                    .or_else(|| fallback_displays.first());
                let vis =
                    disp.map_or_else(|| Rect::new(0.0, 25.0, 1440.0, 875.0), |d| d.visible_frame);
                win.frame = Rect::new(
                    vis.x + fx * vis.width,
                    vis.y + fy * vis.height,
                    fw * vis.width,
                    fh * vis.height,
                );
                win.relative_frame = Rect::new(fx, fy, fw, fh);
            },
            cx,
        );
    }

    pub(super) fn shift_selected_desktop(&mut self, delta: i32, cx: &mut Context<Self>) {
        let Some(win_id) = self.selected_window_id else {
            return;
        };
        self.mutate_draft(
            move |p| {
                if let Some(win) = p.windows.iter_mut().find(|w| w.id == win_id) {
                    let cur = match win.placement {
                        SpacePlacement::Desktop { number } => number,
                        _ => 1,
                    };
                    let next = if delta < 0 {
                        cur.saturating_sub(1).max(1)
                    } else {
                        cur.saturating_add(1).min(16)
                    };
                    win.placement = SpacePlacement::Desktop { number: next };
                }
            },
            cx,
        );
    }

    pub(super) fn toggle_selected_restore(&mut self, cx: &mut Context<Self>) {
        let Some(win_id) = self.selected_window_id else {
            return;
        };
        self.mutate_draft(
            move |p| {
                if let Some(win) = p.windows.iter_mut().find(|w| w.id == win_id) {
                    win.restore = !win.restore;
                }
            },
            cx,
        );
    }

    pub(super) fn toggle_selected_fullscreen(&mut self, cx: &mut Context<Self>) {
        let Some(win_id) = self.selected_window_id else {
            return;
        };
        self.mutate_draft(
            move |p| {
                if let Some(win) = p.windows.iter_mut().find(|w| w.id == win_id) {
                    win.is_full_screen = !win.is_full_screen;
                }
            },
            cx,
        );
    }

    pub(super) fn remove_selected_window(&mut self, cx: &mut Context<Self>) {
        let Some(win_id) = self.selected_window_id.take() else {
            return;
        };
        self.mutate_draft(
            move |p| {
                p.windows.retain(|w| w.id != win_id);
            },
            cx,
        );
    }

    pub(super) fn move_selected_to_display(&mut self, target_uuid: String, cx: &mut Context<Self>) {
        let Some(win_id) = self.selected_window_id else {
            return;
        };
        self.mutate_draft(
            move |p| {
                let Some(disp) = p
                    .displays
                    .iter()
                    .find(|d| d.uuid.eq_ignore_ascii_case(&target_uuid))
                    .cloned()
                else {
                    return;
                };
                if let Some(win) = p.windows.iter_mut().find(|w| w.id == win_id) {
                    win.display_uuid = disp.uuid.clone();
                    let rel = win.relative_frame;
                    let rw = if rel.width > 0.05 { rel.width } else { 0.5 };
                    let rh = if rel.height > 0.05 { rel.height } else { 0.8 };
                    let rx = rel.x.clamp(0.0, (1.0 - rw).max(0.0));
                    let ry = rel.y.clamp(0.0, (1.0 - rh).max(0.0));
                    win.frame = Rect::new(
                        disp.visible_frame.x + rx * disp.visible_frame.width,
                        disp.visible_frame.y + ry * disp.visible_frame.height,
                        rw * disp.visible_frame.width,
                        rh * disp.visible_frame.height,
                    );
                }
            },
            cx,
        );
    }

    pub(super) fn nudge_selected_window(
        &mut self,
        (dx, dy, dw, dh): (f64, f64, f64, f64),
        cx: &mut Context<Self>,
    ) {
        let Some(win_id) = self.selected_window_id else {
            return;
        };
        let fallback_displays = self.live_displays.clone();
        self.mutate_draft(
            move |p| {
                let Some(win) = p.windows.iter_mut().find(|w| w.id == win_id) else {
                    return;
                };
                let vis = p
                    .displays
                    .iter()
                    .find(|d| d.uuid.eq_ignore_ascii_case(&win.display_uuid))
                    .or_else(|| fallback_displays.first())
                    .map_or_else(|| Rect::new(0.0, 25.0, 1440.0, 875.0), |d| d.visible_frame);
                let rw = ((win.frame.width / vis.width.max(1.0)) + dw).clamp(0.15, 1.0);
                let rh = ((win.frame.height / vis.height.max(1.0)) + dh).clamp(0.15, 1.0);
                let rx = ((win.frame.x - vis.x) / vis.width.max(1.0) + dx)
                    .clamp(0.0, (1.0 - rw).max(0.0));
                let ry = ((win.frame.y - vis.y) / vis.height.max(1.0) + dy)
                    .clamp(0.0, (1.0 - rh).max(0.0));
                win.relative_frame = Rect::new(rx, ry, rw, rh);
                win.frame = Rect::new(
                    vis.x + rx * vis.width,
                    vis.y + ry * vis.height,
                    rw * vis.width,
                    rh * vis.height,
                );
            },
            cx,
        );
    }

    pub(super) fn add_planned_window(
        &mut self,
        app_name: String,
        bundle_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let new_id = Uuid::new_v4();
        let fallback_displays = self.live_displays.clone();
        self.mutate_draft(
            move |p| {
                let disp = p.displays.first().or_else(|| fallback_displays.first());
                let (disp_uuid, vis) = disp.map_or_else(
                    || ("primary".to_owned(), Rect::new(0.0, 25.0, 1440.0, 875.0)),
                    |d| (d.uuid.clone(), d.visible_frame),
                );
                let frame = Rect::new(
                    vis.x + 0.1 * vis.width,
                    vis.y + 0.1 * vis.height,
                    0.5 * vis.width,
                    0.75 * vis.height,
                );
                let index_in_app =
                    p.windows.iter().filter(|w| w.app.name == app_name).count() as u32;
                let z_index = p.windows.len() as u32;
                p.windows.push(WindowSnapshot {
                    id: new_id,
                    app: AppRef {
                        bundle_id,
                        name: app_name,
                        path: None,
                    },
                    title: None,
                    title_match: TitleMatch::Any,
                    document_path: None,
                    index_in_app,
                    display_uuid: disp_uuid,
                    frame,
                    relative_frame: Rect::new(0.1, 0.1, 0.5, 0.75),
                    placement: SpacePlacement::Desktop { number: 1 },
                    is_full_screen: false,
                    is_minimized: false,
                    z_index,
                    restore: true,
                    origin: WindowOrigin::Planned,
                    zone_name: None,
                    stage: None,
                    resize_limits: None,
                });
            },
            cx,
        );
        self.selected_window_id = Some(new_id);
        self.inspector_tab = InspectorTab::Selection;
        cx.notify();
    }

    pub(super) fn create_blank_profile(&mut self, cx: &mut Context<Self>) {
        let name = format!("Workspace {}", self.profiles.len() + 1);
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        let msk = monitor_set_key(&self.live_displays);
        let mut profile = WorkspaceProfile::new(Uuid::new_v4(), name, msk, now_ms);
        profile.displays = self.live_displays.clone();
        self.selected_profile_id = Some(profile.id);
        self.loaded_profile = Some(profile.clone());
        self.draft = Some(DraftSession::new(profile));
        self.selected_window_id = None;
        self.mode = StudioMode::Edit;
        self.inspector_tab = InspectorTab::Apps;
        self.inspector_shown = true;
        self.status_banner =
            Some("Created new draft profile. Add apps from the Apps tab, then Save.".to_owned());
        cx.notify();
    }

    pub(super) fn auto_layout_active_display(&mut self, cx: &mut Context<Self>) {
        let filters = self.active_space_by_display.clone();
        self.mutate_draft(
            move |p| {
                for disp in &p.displays {
                    let filter = filters
                        .get(&disp.uuid)
                        .copied()
                        .unwrap_or(canvas::SPACE_FILTER_ALL);
                    let idxs: Vec<usize> = p
                        .windows
                        .iter()
                        .enumerate()
                        .filter(|(_, w)| {
                            w.display_uuid.eq_ignore_ascii_case(&disp.uuid)
                                && match filter {
                                    canvas::SPACE_FILTER_ALL => true,
                                    canvas::SPACE_FILTER_FULLSCREEN => {
                                        matches!(w.placement, SpacePlacement::FullScreen { .. })
                                    }
                                    n => matches!(
                                        w.placement,
                                        SpacePlacement::Desktop { number } if number == n
                                    ),
                                }
                        })
                        .map(|(i, _)| i)
                        .collect();
                    let rects = auto_layout_grid(idxs.len(), disp.visible_frame, 10.0);
                    for (win_idx, rect) in idxs.into_iter().zip(rects) {
                        p.windows[win_idx].frame = rect;
                    }
                }
            },
            cx,
        );
        self.status_banner = Some("Applied Auto-Layout grid to visible windows.".to_owned());
        cx.notify();
    }

    pub(crate) fn refresh_from_agent(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let fetched = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().ok()?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .ok()?;
                        let snap = client
                            .workspace_status(tarpc::context::current())
                            .await
                            .ok()?;
                        let spaces = client
                            .workspace_spaces(tarpc::context::current())
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .unwrap_or_default();
                        let live_windows = client
                            .workspace_windows_list(tarpc::context::current())
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .unwrap_or_default();
                        let first_id = snap.profiles.first().map(|p| p.id);
                        let loaded = if let Some(id) = first_id {
                            client
                                .workspace_profile_get(tarpc::context::current(), id)
                                .await
                                .ok()
                                .and_then(Result::ok)
                                .map(|b| *b)
                        } else {
                            None
                        };
                        Some((*snap, spaces, live_windows, first_id, loaded))
                    })
                })
                .await;
            let Some((snap, spaces, live_windows, first_id, loaded)) = fetched else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                view.profiles = snap.profiles;
                view.live_displays = snap.live_displays;
                view.live_spaces = spaces;
                view.live_windows = live_windows;
                view.accessibility_granted = snap.accessibility_granted;
                view.skylight = snap.skylight;
                if view.selected_profile_id.is_none() {
                    view.selected_profile_id = first_id;
                    view.loaded_profile = loaded;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn select_profile(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.selected_profile_id = Some(id);
        self.selected_window_id = None;
        self.compare = None;
        self.preview_plan = None;
        self.draft = None;
        self.mode = StudioMode::View;
        self.active_space_by_display.clear();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().ok()?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .ok()?;
                        client
                            .workspace_profile_get(tarpc::context::current(), id)
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .map(|b| *b)
                    })
                })
                .await;
            if let Some(prof) = loaded {
                let _ = this.update(cx, |view, cx| {
                    view.loaded_profile = Some(prof);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn capture_current(&mut self, cx: &mut Context<Self>) {
        let count = self.profiles.len() + 1;
        self.capture_with_selectors(format!("Workspace {count}"), Vec::new(), cx);
    }

    pub(super) fn capture_active_app(&mut self, cx: &mut Context<Self>) {
        let Some(front) = self.live_windows.iter().find(|w| {
            !w.app
                .bundle_id
                .as_deref()
                .is_some_and(|b| b.starts_with("org.openlogi."))
                && !w.app.name.eq_ignore_ascii_case("OpenLogi")
        }) else {
            self.status_banner = Some("No active external app window found to capture.".to_owned());
            cx.notify();
            return;
        };
        let key = front
            .app
            .bundle_id
            .clone()
            .unwrap_or_else(|| front.app.name.clone());
        let name = format!("App: {}", front.app.name);
        self.capture_with_selectors(name, vec![CaptureSelector::App(key)], cx);
    }

    pub(super) fn capture_with_selectors(
        &mut self,
        name: String,
        selectors: Vec<CaptureSelector>,
        cx: &mut Context<Self>,
    ) {
        self.status_banner = Some(format!("Capturing '{name}'…"));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().map_err(|e| e.to_string())?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .map_err(|e| e.to_string())?;
                        client
                            .workspace_profile_capture(tarpc::context::current(), name, selectors)
                            .await
                            .map_err(|e| e.to_string())?
                            .map(|b| *b)
                            .map_err(|e| format!("{e:?}"))
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                match result {
                    Ok(prof) => {
                        view.selected_profile_id = Some(prof.id);
                        view.loaded_profile = Some(prof);
                        view.status_banner = Some("Captured current workspace.".to_owned());
                        view.refresh_from_agent(cx);
                    }
                    Err(msg) => {
                        view.status_banner = Some(format!("Capture failed: {msg}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn preview_selected(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected_profile_id else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let plan = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().ok()?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .ok()?;
                        client
                            .workspace_profile_plan(
                                tarpc::context::current(),
                                id,
                                RestoreScope::whole(),
                            )
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .map(|b| *b)
                    })
                })
                .await;
            if let Some(plan) = plan {
                let _ = this.update(cx, |view, cx| {
                    view.preview_plan = Some(plan);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn run_selected(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected_profile_id else {
            return;
        };
        self.status_banner = Some("Restoring workspace…".to_owned());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().map_err(|e| e.to_string())?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .map_err(|e| e.to_string())?;
                        client
                            .workspace_profile_run(
                                tarpc::context::current(),
                                id,
                                RestoreScope::whole(),
                                false,
                            )
                            .await
                            .map_err(|e| e.to_string())?
                            .map(|b| *b)
                            .map_err(|e| format!("{e:?}"))
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.status_banner = Some(match result {
                    Ok(report) => format!(
                        "Restored '{}' ({} steps, {} settled).",
                        report.profile_name,
                        report.steps.len(),
                        report.settled_windows
                    ),
                    Err(msg) => format!("Restore failed: {msg}"),
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn verify_selected(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected_profile_id else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().ok()?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .ok()?;
                        client
                            .workspace_profile_verify(tarpc::context::current(), id)
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .map(|b| *b)
                    })
                })
                .await;
            if let Some(report) = result {
                let _ = this.update(cx, |view, cx| {
                    let matched = report.all_matched;
                    view.compare = Some(report);
                    view.status_banner = Some(if matched {
                        "Live desktop matches saved profile.".to_owned()
                    } else {
                        "Live desktop drifted from saved profile (see badges on map).".to_owned()
                    });
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn save_draft(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.draft.take() else {
            return;
        };
        let profile = draft.working().clone();
        self.loaded_profile = Some(profile.clone());
        self.mode = StudioMode::View;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let saved = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().ok()?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .ok()?;
                        client
                            .workspace_profile_save(tarpc::context::current(), Box::new(profile))
                            .await
                            .ok()?
                            .ok()
                    })
                })
                .await;
            if saved.is_some() {
                let _ = this.update(cx, |view, cx| {
                    view.status_banner = Some("Saved profile changes.".to_owned());
                    view.refresh_from_agent(cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn duplicate_selected(&mut self, cx: &mut Context<Self>) {
        let Some(mut copy) = self.active_profile().cloned() else {
            return;
        };
        let new_id = Uuid::from_u128(copy.id.as_u128().wrapping_add(1));
        copy.id = new_id;
        copy.name = format!("{} Copy", copy.name);
        cx.spawn(async move |this, cx| {
            let ok = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().ok()?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .ok()?;
                        client
                            .workspace_profile_save(tarpc::context::current(), Box::new(copy))
                            .await
                            .ok()?
                            .ok()
                    })
                })
                .await;
            if ok.is_some() {
                let _ = this.update(cx, |view, cx| {
                    view.status_banner = Some("Duplicated profile.".to_owned());
                    view.refresh_from_agent(cx);
                    view.select_profile(new_id, cx);
                });
            }
        })
        .detach();
    }

    pub(super) fn delete_profile(&mut self, id: Uuid, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let ok = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().ok()?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .ok()?;
                        client
                            .workspace_profile_delete(tarpc::context::current(), id)
                            .await
                            .ok()?
                            .ok()
                    })
                })
                .await;
            if ok.is_some() {
                let _ = this.update(cx, |view, cx| {
                    view.last_deleted_id = Some(id);
                    if view.selected_profile_id == Some(id) {
                        view.selected_profile_id = None;
                        view.loaded_profile = None;
                    }
                    view.refresh_from_agent(cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn undo_delete(&mut self, id: Uuid, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let restored = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().ok()?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .ok()?;
                        client
                            .workspace_profile_restore_deleted(tarpc::context::current(), id)
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .map(|b| *b)
                    })
                })
                .await;
            if let Some(prof) = restored {
                let _ = this.update(cx, |view, cx| {
                    view.last_deleted_id = None;
                    view.selected_profile_id = Some(prof.id);
                    view.loaded_profile = Some(prof);
                    view.status_banner = Some("Restored deleted profile.".to_owned());
                    view.refresh_from_agent(cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn import_legacy(&mut self, cx: &mut Context<Self>) {
        self.status_banner = Some("Importing from Windows Manager…".to_owned());
        cx.notify();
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
                            .workspace_import_legacy(tarpc::context::current(), None)
                            .await
                            .map_err(|e| e.to_string())?
                            .map_err(|e| format!("{e:?}"))
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.status_banner = Some(match res {
                    Ok(0) => "All legacy Windows Manager profiles are already imported.".to_owned(),
                    Ok(n) => format!("Imported {n} legacy Windows Manager profile(s)."),
                    Err(msg) => format!("Legacy import failed: {msg}"),
                });
                view.refresh_from_agent(cx);
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for WorkspacesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = theme::palette(cx);
        let vp_size = window.viewport_size();
        let total_w = f64::from(f32::from(vp_size.width)).max(960.0);
        let total_h = f64::from(f32::from(vp_size.height)).max(640.0);
        let cols = compute_column_widths(
            total_w,
            self.sidebar_shown,
            230.0,
            self.inspector_shown,
            270.0,
        );

        let center = if self.mode == StudioMode::Layouts {
            layout_editor::render_layout_editor(self, &pal, cols.canvas_w, total_h, cx)
                .into_any_element()
        } else {
            canvas::render_canvas(self, &pal, cx).into_any_element()
        };

        v_flex()
            .flex_1()
            .size_full()
            .child(toolbar::render_toolbar(self, &pal, cx))
            .when_some(self.status_banner.clone(), |el, msg| {
                el.child(
                    div()
                        .w_full()
                        .px_4()
                        .py_1()
                        .border_b_1()
                        .border_color(pal.border)
                        .bg(pal.control)
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(msg),
                )
            })
            .child(
                h_flex()
                    .flex_1()
                    .w_full()
                    .when(self.sidebar_shown, |row| {
                        row.child(sidebar::render_sidebar(
                            self,
                            &pal,
                            cols.sidebar_w as f32,
                            cx,
                        ))
                    })
                    .child(center)
                    .when(self.inspector_shown, |row| {
                        row.child(inspector::render_inspector(
                            self,
                            &pal,
                            cols.inspector_w as f32,
                            cx,
                        ))
                    }),
            )
    }
}
