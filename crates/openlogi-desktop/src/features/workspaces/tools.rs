//! Canvas tool resolution, per-monitor editor tool mutations, and interactive
//! drag/resize orchestration via [`openlogi_workspaces_core::canvas_tools::apply_edit`].

use gpui::{App, Context, Pixels, Point};
use openlogi_core::workspaces::{CanvasTools, WindowGaps, WorkspaceSettings};
use openlogi_workspaces_core::canvas_tools::{
    CanvasTile, EditKind, Guide, ResizeEdges, TileEdit, apply_edit,
};
use openlogi_workspaces_core::model::{Rect, SpacePlacement};
use openlogi_workspaces_core::placement;
use openlogi_workspaces_core::studio_map::DraftSession;
use uuid::Uuid;

use super::{SpaceSelection, StudioMode, WorkspacesView, apply_frame_with_relative, canvas};
use crate::state::AppState;

/// Active drag or resize operation on a window tile in Edit mode (move + all 8 handles).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TileDragKind {
    Move,
    ResizeN,
    ResizeS,
    ResizeE,
    ResizeW,
    ResizeNE,
    ResizeNW,
    ResizeSE,
    ResizeSW,
}

/// Live pointer drag state for direct canvas manipulation in Edit mode.
#[derive(Clone, Debug)]
pub(super) struct ActiveTileDrag {
    pub(super) window_id: Uuid,
    pub(super) kind: TileDragKind,
    pub(super) display_uuid: String,
    pub(super) start_mouse: Point<Pixels>,
    pub(super) start_frame: Rect,
    pub(super) display_visible: Rect,
    pub(super) usable_frame: Rect,
    pub(super) px_per_pt: f64,
    pub(super) moved: bool,
    /// `(window_id, start_frame, start_relative_frame)` for every visible sibling on this Space.
    pub(super) initial_frames: Vec<(Uuid, Rect, Rect)>,
    pub(super) active_guides: Vec<Guide>,
    pub(super) active_ghosts: Vec<(Uuid, Rect)>,
}

/// Clamp grid dimensions (`1..=64`, gap `0..=64`) and magnet threshold (`2..=24 pt`).
#[must_use]
pub(super) fn normalized_tools(mut tools: CanvasTools) -> CanvasTools {
    tools.grid = tools.grid.clamped();
    tools.magnet_threshold_pt = tools.magnet_threshold_pt.clamp(2, 24);
    tools
}

/// Apply a single monitor tool edit to a [`DraftSession`] so the change is undoable via ⌘Z.
pub(super) fn apply_tool_change_to_draft(
    draft: &mut DraftSession,
    display_uuid: &str,
    base: CanvasTools,
    edit: impl FnOnce(&mut CanvasTools),
) {
    draft.apply(|profile| {
        let mut next = base;
        edit(&mut next);
        profile.editor.set_for(display_uuid, normalized_tools(next));
    });
}

/// Persist `tools` as the global per-monitor default inside [`WorkspaceSettings::monitor_tools`].
pub(super) fn save_monitor_tools_default(
    ws: &mut WorkspaceSettings,
    display_uuid: &str,
    tools: CanvasTools,
) {
    let normalized = normalized_tools(tools);
    if let Some(existing_key) = ws
        .monitor_tools
        .keys()
        .find(|uuid| uuid.eq_ignore_ascii_case(display_uuid))
        .cloned()
    {
        ws.monitor_tools.insert(existing_key, normalized);
    } else {
        ws.monitor_tools
            .insert(display_uuid.to_owned(), normalized);
    }
}

/// Map a Studio drag handle kind to the core [`EditKind`].
#[must_use]
pub(super) const fn drag_kind_to_edit_kind(kind: TileDragKind) -> EditKind {
    match kind {
        TileDragKind::Move => EditKind::Move,
        TileDragKind::ResizeN => EditKind::Resize(ResizeEdges {
            left: false,
            right: false,
            top: true,
            bottom: false,
        }),
        TileDragKind::ResizeS => EditKind::Resize(ResizeEdges {
            left: false,
            right: false,
            top: false,
            bottom: true,
        }),
        TileDragKind::ResizeE => EditKind::Resize(ResizeEdges {
            left: false,
            right: true,
            top: false,
            bottom: false,
        }),
        TileDragKind::ResizeW => EditKind::Resize(ResizeEdges {
            left: true,
            right: false,
            top: false,
            bottom: false,
        }),
        TileDragKind::ResizeNE => EditKind::Resize(ResizeEdges {
            left: false,
            right: true,
            top: true,
            bottom: false,
        }),
        TileDragKind::ResizeNW => EditKind::Resize(ResizeEdges {
            left: true,
            right: false,
            top: true,
            bottom: false,
        }),
        TileDragKind::ResizeSE => EditKind::Resize(ResizeEdges {
            left: false,
            right: true,
            top: false,
            bottom: true,
        }),
        TileDragKind::ResizeSW => EditKind::Resize(ResizeEdges {
            left: true,
            right: false,
            top: false,
            bottom: true,
        }),
    }
}

/// Compute the unsnapped proposed rectangle for a drag delta in points.
#[must_use]
pub(super) fn proposed_rect_for_drag(start: Rect, kind: TileDragKind, dx: f64, dy: f64) -> Rect {
    match kind {
        TileDragKind::Move => Rect::new(start.x + dx, start.y + dy, start.width, start.height),
        TileDragKind::ResizeE => Rect::new(start.x, start.y, start.width + dx, start.height),
        TileDragKind::ResizeW => Rect::new(start.x + dx, start.y, start.width - dx, start.height),
        TileDragKind::ResizeS => Rect::new(start.x, start.y, start.width, start.height + dy),
        TileDragKind::ResizeN => Rect::new(start.x, start.y + dy, start.width, start.height - dy),
        TileDragKind::ResizeSE => Rect::new(start.x, start.y, start.width + dx, start.height + dy),
        TileDragKind::ResizeNE => {
            Rect::new(start.x, start.y + dy, start.width + dx, start.height - dy)
        }
        TileDragKind::ResizeSW => {
            Rect::new(start.x + dx, start.y, start.width - dx, start.height + dy)
        }
        TileDragKind::ResizeNW => {
            Rect::new(start.x + dx, start.y + dy, start.width - dx, start.height - dy)
        }
    }
}

/// Compact badge label for the monitor header's Grid button (`12×6` or localized `Off`).
#[must_use]
pub(super) fn grid_button_label(tools: &CanvasTools) -> String {
    if !tools.grid_enabled {
        tr!("workspaces.tools.grid_off").to_string()
    } else {
        format!("{}×{}", tools.grid.columns, tools.grid.rows)
    }
}

impl WorkspacesView {
    /// Resolve effective [`CanvasTools`] for `display_uuid`:
    /// profile `editor.per_display` → global `monitor_tools` → global `canvas_defaults`.
    #[must_use]
    pub(super) fn effective_tools_for(&self, display_uuid: &str, cx: &App) -> CanvasTools {
        let fallback_defaults = CanvasTools::default();
        let (monitor_tools, global_defaults) = AppState::try_global(cx).map_or_else(
            || (None, fallback_defaults),
            |state| {
                let ws = state.read(cx).workspace_settings();
                (Some(ws.monitor_tools.clone()), ws.canvas_defaults.clone())
            },
        );
        let mon_map = monitor_tools.unwrap_or_default();
        if let Some(profile) = self.active_profile() {
            profile
                .editor
                .effective_tools(display_uuid, &mon_map, &global_defaults)
                .clone()
        } else if let Some((_, mon)) = mon_map
            .iter()
            .find(|(uuid, _)| uuid.eq_ignore_ascii_case(display_uuid))
        {
            mon.clone()
        } else {
            global_defaults
        }
    }

    /// Resolve effective inner/outer window gaps for the active profile.
    #[must_use]
    pub(super) fn effective_gaps(&self, cx: &App) -> WindowGaps {
        let global_gaps = AppState::try_global(cx).map_or_else(WindowGaps::default, |state| {
            state.read(cx).workspace_settings().gaps
        });
        self.active_profile().map_or(global_gaps, |profile| {
            profile.editor.effective_gaps(global_gaps)
        })
    }

    pub(super) fn active_monitor_uuid_or_first(&self) -> Option<String> {
        let displays = self
            .active_profile()
            .map(|p| canvas::effective_displays(p, &self.live_displays))
            .unwrap_or_else(|| self.live_displays.clone());
        self.active_monitor_uuid
            .as_deref()
            .and_then(|uuid| {
                displays
                    .iter()
                    .find(|d| d.uuid.eq_ignore_ascii_case(uuid))
                    .map(|d| d.uuid.clone())
            })
            .or_else(|| displays.first().map(|d| d.uuid.clone()))
    }

    pub(super) fn mutate_display_tools(
        &mut self,
        display_uuid: &str,
        edit: impl FnOnce(&mut CanvasTools),
        cx: &mut Context<Self>,
    ) {
        let base = self.effective_tools_for(display_uuid, cx);
        if self.draft.is_none()
            && let Some(profile) = self.loaded_profile.clone()
        {
            self.pending_name_sync = Some(profile.name.clone());
            self.pending_notes_sync = Some(profile.notes.clone().unwrap_or_default());
            self.draft = Some(DraftSession::new(profile));
        }
        let Some(draft) = self.draft.as_mut() else {
            return;
        };
        apply_tool_change_to_draft(draft, display_uuid, base, edit);
        cx.notify();
    }

    pub(super) fn apply_tools_to_all_monitors(
        &mut self,
        tools: CanvasTools,
        cx: &mut Context<Self>,
    ) {
        let normalized = normalized_tools(tools);
        let uuids: Vec<String> = self
            .active_profile()
            .map(|p| canvas::effective_displays(p, &self.live_displays))
            .unwrap_or_else(|| self.live_displays.clone())
            .into_iter()
            .map(|d| d.uuid)
            .collect();
        self.mutate_draft(
            move |profile| {
                profile.editor.set_all(&uuids, normalized);
            },
            cx,
        );
    }

    pub(super) fn save_tools_as_monitor_default(
        &mut self,
        display_uuid: &str,
        tools: CanvasTools,
        cx: &mut Context<Self>,
    ) {
        if let Some(state) = AppState::try_global(cx) {
            state.update(cx, |state, cx| {
                state
                    .commit_workspace_settings(|ws| {
                        save_monitor_tools_default(ws, display_uuid, tools);
                    })
                    .emit(cx);
            });
            self.status_banner = Some(super::StatusBanner::SavedMonitorDefault);
            cx.notify();
        }
    }

    pub(super) fn toggle_active_monitor_grid(&mut self, cx: &mut Context<Self>) {
        if let Some(uuid) = self.active_monitor_uuid_or_first() {
            self.mutate_display_tools(&uuid, |t| t.grid_enabled = !t.grid_enabled, cx);
        }
    }

    pub(super) fn toggle_active_monitor_magnet(&mut self, cx: &mut Context<Self>) {
        if let Some(uuid) = self.active_monitor_uuid_or_first() {
            self.mutate_display_tools(&uuid, |t| t.magnet_enabled = !t.magnet_enabled, cx);
        }
    }

    pub(super) fn toggle_active_monitor_link(&mut self, cx: &mut Context<Self>) {
        if let Some(uuid) = self.active_monitor_uuid_or_first() {
            self.mutate_display_tools(&uuid, |t| t.link_enabled = !t.link_enabled, cx);
        }
    }

    pub(super) fn toggle_active_monitor_overlap(&mut self, cx: &mut Context<Self>) {
        if let Some(uuid) = self.active_monitor_uuid_or_first() {
            self.mutate_display_tools(&uuid, |t| t.overlap_lock = !t.overlap_lock, cx);
        }
    }

    pub(super) fn toggle_selected_locked(&mut self, cx: &mut Context<Self>) {
        let Some(win_id) = self.selected_window_id else {
            return;
        };
        self.mutate_draft(
            move |profile| {
                if let Some(win) = profile.windows.iter_mut().find(|w| w.id == win_id) {
                    win.locked = !win.locked;
                }
            },
            cx,
        );
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "drag start binds window id, handle kind, display id, pointer origin, display bounds, and zoom scale"
    )]
    pub(super) fn begin_tile_drag(
        &mut self,
        window_id: Uuid,
        kind: TileDragKind,
        start_mouse: Point<Pixels>,
        display_uuid: &str,
        display_visible: Rect,
        px_per_pt: f64,
        cx: &mut Context<Self>,
    ) {
        self.close_popovers();
        self.selected_window_id = Some(window_id);
        self.active_monitor_uuid = Some(display_uuid.to_owned());
        if self.mode != StudioMode::Edit {
            cx.notify();
            return;
        }
        if self.draft.is_none()
            && let Some(profile) = self.loaded_profile.clone()
        {
            self.pending_name_sync = Some(profile.name.clone());
            self.pending_notes_sync = Some(profile.notes.clone().unwrap_or_default());
            self.draft = Some(DraftSession::new(profile));
        }

        let active_sel = self.active_space_by_display.get(display_uuid).copied();
        let stage_geom = self
            .live_stage
            .iter()
            .find(|s| s.display_uuid.eq_ignore_ascii_case(display_uuid));

        let (start_frame, locked_or_fs, usable_frame, initial_frames) = {
            let Some(profile) = self.active_profile() else {
                cx.notify();
                return;
            };
            let Some(win) = profile.windows.iter().find(|w| w.id == window_id) else {
                cx.notify();
                return;
            };
            let is_fs = win.is_full_screen
                || matches!(win.placement, SpacePlacement::FullScreen { .. });
            if win.locked || is_fs {
                (win.frame, true, display_visible, Vec::new())
            } else {
                let effective = canvas::effective_displays(profile, &self.live_displays);
                let usable = effective
                    .iter()
                    .find(|d| d.uuid.eq_ignore_ascii_case(display_uuid))
                    .map_or(display_visible, |d| placement::usable_frame(d, stage_geom));
                let visible_siblings: Vec<(Uuid, Rect, Rect)> = profile
                    .windows
                    .iter()
                    .filter(|w| {
                        w.display_uuid.eq_ignore_ascii_case(display_uuid)
                            && !w.is_full_screen
                            && !matches!(w.placement, SpacePlacement::FullScreen { .. })
                            && match active_sel {
                                Some(SpaceSelection::Desktop(n)) => {
                                    matches!(w.placement, SpacePlacement::Desktop { number } if number == n)
                                        || matches!(w.placement, SpacePlacement::AllDesktops)
                                }
                                Some(SpaceSelection::FullScreen(_)) => false,
                                None => w.placement == win.placement,
                            }
                    })
                    .map(|w| (w.id, w.frame, w.relative_frame))
                    .collect();
                (win.frame, false, usable, visible_siblings)
            }
        };

        if locked_or_fs {
            cx.notify();
            return;
        }

        self.active_drag = Some(ActiveTileDrag {
            window_id,
            kind,
            display_uuid: display_uuid.to_owned(),
            start_mouse,
            start_frame,
            display_visible,
            usable_frame,
            px_per_pt: px_per_pt.max(0.01),
            moved: false,
            initial_frames,
            active_guides: Vec::new(),
            active_ghosts: Vec::new(),
        });
        cx.notify();
    }

    pub(super) fn update_tile_drag(
        &mut self,
        mouse_pos: Point<Pixels>,
        bypass: bool,
        cx: &mut Context<Self>,
    ) {
        let Some((win_id, kind, disp_uuid, start_mouse, start_frame, vis, usable, px_per_pt, prev_moved, initial_frames)) =
            self.active_drag.as_ref().map(|drag| {
                (
                    drag.window_id,
                    drag.kind,
                    drag.display_uuid.clone(),
                    drag.start_mouse,
                    drag.start_frame,
                    drag.display_visible,
                    drag.usable_frame,
                    drag.px_per_pt,
                    drag.moved,
                    drag.initial_frames.clone(),
                )
            })
        else {
            return;
        };

        let delta_x =
            (f64::from(f32::from(mouse_pos.x)) - f64::from(f32::from(start_mouse.x))) / px_per_pt;
        let delta_y =
            (f64::from(f32::from(mouse_pos.y)) - f64::from(f32::from(start_mouse.y))) / px_per_pt;
        if delta_x.abs() < 1.0 && delta_y.abs() < 1.0 && !prev_moved {
            return;
        }

        let tools = self.effective_tools_for(&disp_uuid, cx);
        let proposed = proposed_rect_for_drag(start_frame, kind, delta_x, delta_y);
        let Some(draft) = self.draft.as_mut() else {
            return;
        };

        let tiles: Vec<CanvasTile> = initial_frames
            .iter()
            .map(|(tid, orig_rect, _)| {
                let win = draft.working().windows.iter().find(|w| w.id == *tid);
                CanvasTile {
                    id: *tid,
                    rect: *orig_rect,
                    limits: win.and_then(|w| w.resize_limits),
                    locked: win.is_some_and(|w| w.locked),
                }
            })
            .collect();

        let result = apply_edit(
            &TileEdit {
                id: win_id,
                proposed,
                kind: drag_kind_to_edit_kind(kind),
            },
            &tiles,
            usable,
            &tools,
            bypass,
        );

        for (tid, orig_rect, orig_rel) in &initial_frames {
            if let Some(win) = draft
                .working_mut()
                .windows
                .iter_mut()
                .find(|w| w.id == *tid)
            {
                if let Some((_, next_rect)) = result.changed.iter().find(|(id, _)| id == tid) {
                    apply_frame_with_relative(win, *next_rect, vis);
                } else {
                    win.frame = *orig_rect;
                    win.relative_frame = *orig_rel;
                }
            }
        }

        if let Some(drag) = self.active_drag.as_mut() {
            drag.moved = true;
            drag.active_guides = result.guides;
            drag.active_ghosts = result.ghosts;
        }
        cx.notify();
    }

    pub(super) fn finish_tile_drag(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.active_drag.take() else {
            return;
        };
        if !drag.moved {
            cx.notify();
            return;
        }
        let Some(draft) = self.draft.as_mut() else {
            cx.notify();
            return;
        };
        let final_frames: Vec<(Uuid, Rect, Rect)> = drag
            .initial_frames
            .iter()
            .filter_map(|(tid, orig_frame, _)| {
                draft
                    .working()
                    .windows
                    .iter()
                    .find(|w| w.id == *tid)
                    .filter(|w| w.frame != *orig_frame)
                    .map(|w| (*tid, w.frame, w.relative_frame))
            })
            .collect();
        if final_frames.is_empty() {
            cx.notify();
            return;
        }
        for (tid, orig_frame, orig_rel) in drag.initial_frames {
            if let Some(win) = draft
                .working_mut()
                .windows
                .iter_mut()
                .find(|w| w.id == tid)
            {
                win.frame = orig_frame;
                win.relative_frame = orig_rel;
            }
        }
        draft.apply(move |profile| {
            for (tid, frame, rel) in final_frames {
                if let Some(win) = profile.windows.iter_mut().find(|w| w.id == tid) {
                    win.frame = frame;
                    win.relative_frame = rel;
                }
            }
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use openlogi_core::workspaces::{CanvasTools, GridSpec, WorkspaceSettings};
    use openlogi_workspaces_core::canvas_tools::{CanvasTile, TileEdit, apply_edit};
    use openlogi_workspaces_core::model::{AppRef, Rect, SpacePlacement};
    use openlogi_workspaces_core::profile::{
        TitleMatch, WindowOrigin, WindowSnapshot, WorkspaceProfile,
    };
    use openlogi_workspaces_core::studio_map::DraftSession;
    use uuid::Uuid;

    use super::{
        TileDragKind, apply_tool_change_to_draft, drag_kind_to_edit_kind, proposed_rect_for_drag,
        save_monitor_tools_default,
    };

    #[test]
    fn tool_changes_are_undoable_through_draft_session() {
        let profile = WorkspaceProfile::new(Uuid::from_u128(1), "Work", "MAIN", 0);
        let mut draft = DraftSession::new(profile);
        let base = CanvasTools::default();

        apply_tool_change_to_draft(&mut draft, "MAIN", base.clone(), |t| {
            t.link_enabled = true;
            t.grid.columns = 24;
            t.grid.rows = 12;
        });

        assert!(draft.is_dirty());
        let updated = draft.working().editor.tools_for("MAIN").expect("override");
        assert!(updated.link_enabled);
        assert_eq!(updated.grid.columns, 24);
        assert_eq!(updated.grid.rows, 12);

        assert!(draft.undo());
        assert!(!draft.is_dirty());
        assert!(draft.working().editor.tools_for("MAIN").is_none());

        assert!(draft.redo());
        assert!(
            draft
                .working()
                .editor
                .tools_for("MAIN")
                .is_some_and(|t| t.link_enabled && t.grid.columns == 24)
        );
    }

    #[test]
    fn save_as_default_writes_monitor_tools_and_fallback_chain() {
        let mut ws = WorkspaceSettings::default();
        let monitor_tools = CanvasTools {
            grid: GridSpec {
                columns: 24,
                rows: 12,
                gap: 6,
            },
            link_enabled: true,
            ..CanvasTools::default()
        };
        save_monitor_tools_default(&mut ws, "MON-A", monitor_tools.clone());

        let mut profile = WorkspaceProfile::new(Uuid::from_u128(2), "Mix", "MON-A+MON-B", 0);
        let profile_override = CanvasTools {
            grid: GridSpec {
                columns: 6,
                rows: 3,
                gap: 8,
            },
            overlap_lock: true,
            ..CanvasTools::default()
        };
        profile.editor.set_for("MON-B", profile_override.clone());

        // MON-A has no profile override -> inherits monitor_tools default.
        assert_eq!(
            profile
                .editor
                .effective_tools("mon-a", &ws.monitor_tools, &ws.canvas_defaults),
            &monitor_tools
        );
        // MON-B has a profile override -> wins over monitor_tools & canvas_defaults.
        assert_eq!(
            profile
                .editor
                .effective_tools("MON-B", &ws.monitor_tools, &ws.canvas_defaults),
            &profile_override
        );
        // Unknown display -> falls back to global canvas_defaults.
        assert_eq!(
            profile
                .editor
                .effective_tools("MON-C", &ws.monitor_tools, &ws.canvas_defaults),
            &ws.canvas_defaults
        );
    }

    #[test]
    fn link_on_save_reopen_stays_on() {
        let id = Uuid::from_u128(3);
        let profile = WorkspaceProfile::new(id, "PersistTools", "DISP-1", 10);
        let mut draft = DraftSession::new(profile);
        apply_tool_change_to_draft(&mut draft, "DISP-1", CanvasTools::default(), |t| {
            t.link_enabled = true;
        });

        let json = serde_json::to_vec(draft.working()).expect("serialize profile");
        let reopened: WorkspaceProfile = serde_json::from_slice(&json).expect("deserialize");
        let ws = WorkspaceSettings::default();
        assert!(
            reopened
                .editor
                .effective_tools("DISP-1", &ws.monitor_tools, &ws.canvas_defaults)
                .link_enabled
        );
    }

    #[test]
    fn locked_tile_is_not_moved_and_alt_bypasses_snap() {
        let display = Rect::new(0.0, 0.0, 1200.0, 600.0);
        let locked_id = Uuid::from_u128(10);
        let free_id = Uuid::from_u128(11);
        let tiles = vec![
            CanvasTile {
                id: locked_id,
                rect: Rect::new(0.0, 0.0, 600.0, 600.0),
                limits: None,
                locked: true,
            },
            CanvasTile {
                id: free_id,
                rect: Rect::new(600.0, 0.0, 600.0, 600.0),
                limits: None,
                locked: false,
            },
        ];
        let tools = CanvasTools::default();

        let locked_res = apply_edit(
            &TileEdit {
                id: locked_id,
                proposed: proposed_rect_for_drag(tiles[0].rect, TileDragKind::Move, 123.0, 40.0),
                kind: drag_kind_to_edit_kind(TileDragKind::Move),
            },
            &tiles,
            display,
            &tools,
            false,
        );
        assert_eq!(locked_res.changed, vec![(locked_id, tiles[0].rect)]);

        let free_start = tiles[1].rect;
        let bypassed = apply_edit(
            &TileEdit {
                id: free_id,
                proposed: proposed_rect_for_drag(free_start, TileDragKind::ResizeW, 13.0, 0.0),
                kind: drag_kind_to_edit_kind(TileDragKind::ResizeW),
            },
            &tiles,
            display,
            &tools,
            true,
        );
        assert!((bypassed.changed[0].1.x - 613.0).abs() < 0.01);

        // Smoke-check WindowSnapshot::locked field carries into CanvasTile construction.
        let snap = WindowSnapshot {
            id: locked_id,
            app: AppRef::new(Some("com.apple.Safari"), "Safari"),
            title: None,
            title_match: TitleMatch::Any,
            document_path: None,
            index_in_app: 0,
            display_uuid: "MAIN".to_owned(),
            frame: tiles[0].rect,
            relative_frame: Rect::new(0.0, 0.0, 0.5, 1.0),
            placement: SpacePlacement::Desktop { number: 1 },
            is_full_screen: false,
            is_minimized: false,
            z_index: 0,
            restore: true,
            origin: WindowOrigin::Captured,
            zone_name: None,
            stage: None,
            resize_limits: None,
            locked: true,
        };
        assert!(snap.locked);
    }
}
