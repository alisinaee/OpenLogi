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
use openlogi_workspaces_core::layout::{LayoutPreset, ZoneLayout};
use openlogi_workspaces_core::model::{DisplayIdentity, DisplaySpaces, Rect, SpacePlacement};
use openlogi_workspaces_core::profile::{WorkspaceProfile, WorkspaceProfileSummary};
use openlogi_workspaces_core::restore::{RestorePlan, RestoreScope};
use openlogi_workspaces_core::studio_map::{DraftSession, auto_layout_grid, compute_column_widths};
use openlogi_workspaces_core::wire::{SkyLightHealth, WorkspaceCompareReport};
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
    pub(super) accessibility_granted: bool,
    pub(super) skylight: SkyLightHealth,
    pub(super) compare: Option<WorkspaceCompareReport>,
    pub(super) preview_plan: Option<RestorePlan>,
    pub(super) last_deleted_id: Option<Uuid>,
    pub(super) status_banner: Option<String>,
    pub(super) active_layout: ZoneLayout,
    pub(super) selected_zone_id: Option<Uuid>,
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
            accessibility_granted: false,
            skylight: SkyLightHealth::default(),
            compare: None,
            preview_plan: None,
            last_deleted_id: None,
            status_banner: None,
            active_layout,
            selected_zone_id,
        };
        view.refresh_from_agent(cx);
        view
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

    pub(super) fn refresh_from_agent(&self, cx: &mut Context<Self>) {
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
                        Some((*snap, spaces, first_id, loaded))
                    })
                })
                .await;
            let Some((snap, spaces, first_id, loaded)) = fetched else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                view.profiles = snap.profiles;
                view.live_displays = snap.live_displays;
                view.live_spaces = spaces;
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
        let name = format!("Workspace {count}");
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
                            .workspace_profile_capture(tarpc::context::current(), name, Vec::new())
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
            canvas::render_canvas(self, &pal, cols.canvas_w, total_h, cx).into_any_element()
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
