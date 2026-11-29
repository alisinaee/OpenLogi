//! Native **Workspace Studio** & **Zone Layout Editor** mounted inline inside
//! the Main Window's `Workspaces` tab (`MainSection::Workspaces`).
//!
//! Pure IPC client of `openlogi-agent`: never imports `openlogi-workspaces` or
//! touches Accessibility/SkyLight directly.

use gpui::{
    AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use openlogi_workspaces_core::layout::{LayoutPreset, SplitAxis, ZoneLayout};
use openlogi_workspaces_core::model::{DisplayIdentity, Rect};
use openlogi_workspaces_core::profile::{WorkspaceProfile, WorkspaceProfileSummary};
use openlogi_workspaces_core::restore::RestoreScope;
use openlogi_workspaces_core::studio_map::{
    CanvasViewport, DraftSession, compute_column_widths, validate_profile_draft,
};
use openlogi_workspaces_core::wire::{WindowCompareStatus, WorkspaceCompareReport};
use uuid::Uuid;

use crate::ui::theme::{self, Palette, Typography as _};

/// Active top-level mode in the inline Workspace Studio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StudioMode {
    View,
    Edit,
    Layouts,
}

/// Inline Workspace Studio & Zone Layout Editor view mounted inside [`crate::app::AppView`].
pub struct WorkspacesView {
    mode: StudioMode,
    profiles: Vec<WorkspaceProfileSummary>,
    selected_profile_id: Option<Uuid>,
    loaded_profile: Option<WorkspaceProfile>,
    draft: Option<DraftSession>,
    selected_window_id: Option<Uuid>,
    live_displays: Vec<DisplayIdentity>,
    compare: Option<WorkspaceCompareReport>,
    status_banner: Option<String>,
    active_layout: ZoneLayout,
    selected_zone_id: Option<Uuid>,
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
            profiles: Vec::new(),
            selected_profile_id: None,
            loaded_profile: None,
            draft: None,
            selected_window_id: None,
            live_displays: Vec::new(),
            compare: None,
            status_banner: None,
            active_layout,
            selected_zone_id,
        };
        view.refresh_from_agent(cx);
        view
    }

    fn refresh_from_agent(&self, cx: &mut Context<Self>) {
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
                        Some((*snap, first_id, loaded))
                    })
                })
                .await;
            let Some((snap, first_id, loaded)) = fetched else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                view.profiles = snap.profiles;
                view.live_displays = snap.live_displays;
                if view.selected_profile_id.is_none() {
                    view.selected_profile_id = first_id;
                    view.loaded_profile = loaded;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn select_profile(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.selected_profile_id = Some(id);
        self.selected_window_id = None;
        self.compare = None;
        self.draft = None;
        self.mode = StudioMode::View;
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

    fn capture_current(&mut self, cx: &mut Context<Self>) {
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

    fn run_selected(&mut self, cx: &mut Context<Self>) {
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

    fn verify_selected(&mut self, cx: &mut Context<Self>) {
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
                        "Live desktop drifted from saved profile.".to_owned()
                    });
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn save_draft(&mut self, cx: &mut Context<Self>) {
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

    fn active_profile(&self) -> Option<&WorkspaceProfile> {
        self.draft
            .as_ref()
            .map(DraftSession::working)
            .or(self.loaded_profile.as_ref())
    }

    fn render_toolbar(&self, pal: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let is_view = self.mode == StudioMode::View;
        let is_edit = self.mode == StudioMode::Edit;
        let is_layouts = self.mode == StudioMode::Layouts;
        let has_profile = self.selected_profile_id.is_some();
        let is_dirty = self.draft.as_ref().is_some_and(DraftSession::is_dirty);

        h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(pal.border)
            .bg(pal.panel)
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("studio-mode-view")
                            .small()
                            .label("View")
                            .when(is_view, Button::primary)
                            .when(!is_view, Button::ghost)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.mode = StudioMode::View;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("studio-mode-edit")
                            .small()
                            .label("Edit")
                            .when(is_edit, Button::primary)
                            .when(!is_edit, Button::ghost)
                            .on_click(cx.listener(|view, _, _, cx| {
                                if view.draft.is_none()
                                    && let Some(p) = view.loaded_profile.clone()
                                {
                                    view.draft = Some(DraftSession::new(p));
                                }
                                view.mode = StudioMode::Edit;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("studio-mode-layouts")
                            .small()
                            .label("Layouts")
                            .when(is_layouts, Button::primary)
                            .when(!is_layouts, Button::ghost)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.mode = StudioMode::Layouts;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .when(is_dirty, |row| {
                        row.child(
                            Button::new("studio-save")
                                .primary()
                                .small()
                                .label("Save")
                                .on_click(cx.listener(|view, _, _, cx| view.save_draft(cx))),
                        )
                    })
                    .child(
                        Button::new("studio-capture")
                            .outline()
                            .small()
                            .label("Capture")
                            .on_click(cx.listener(|view, _, _, cx| view.capture_current(cx))),
                    )
                    .when(has_profile, |row| {
                        row.child(
                            Button::new("studio-verify")
                                .outline()
                                .small()
                                .label("Compare")
                                .on_click(cx.listener(|view, _, _, cx| view.verify_selected(cx))),
                        )
                        .child(
                            Button::new("studio-run")
                                .primary()
                                .small()
                                .label("Run")
                                .on_click(cx.listener(|view, _, _, cx| view.run_selected(cx))),
                        )
                    })
                    .child(
                        Button::new("workspaces-open-settings")
                            .ghost()
                            .small()
                            .icon(IconName::Settings)
                            .on_click(|_, _, cx| crate::windows::settings::open(cx)),
                    ),
            )
    }

    fn render_sidebar(
        &self,
        pal: &Palette,
        width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut list = v_flex().gap_1().w_full();
        if self.profiles.is_empty() {
            list = list.child(
                div()
                    .p_3()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child("No saved profiles yet. Click Capture to save your current layout."),
            );
        } else {
            for prof in &self.profiles {
                let id = prof.id;
                let selected = self.selected_profile_id == Some(id);
                list = list.child(
                    div()
                        .id(("ws-profile-row", id.as_u128() as usize))
                        .px_3()
                        .py_2()
                        .rounded(px(8.0))
                        .cursor_pointer()
                        .bg(if selected { pal.control } else { pal.panel })
                        .border_1()
                        .border_color(if selected {
                            pal.text_primary
                        } else {
                            pal.border
                        })
                        .on_click(cx.listener(move |view, _, _, cx| view.select_profile(id, cx)))
                        .child(
                            v_flex()
                                .gap_0p5()
                                .child(div().text_body().child(prof.name.clone()))
                                .child(
                                    div()
                                        .text_caption()
                                        .text_color(pal.text_muted)
                                        .child(format!("{} windows", prof.window_count)),
                                ),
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
                            .child("PROFILES"),
                    )
                    .child(
                        Button::new("ws-refresh")
                            .ghost()
                            .xsmall()
                            .label("Refresh")
                            .on_click(cx.listener(|view, _, _, cx| view.refresh_from_agent(cx))),
                    ),
            )
            .child(list)
    }

    fn render_canvas(&self, pal: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        if self.mode == StudioMode::Layouts {
            return self.render_layout_editor(pal, cx).into_any_element();
        }
        let Some(profile) = self.active_profile() else {
            return v_flex()
                .flex_1()
                .h_full()
                .items_center()
                .justify_center()
                .gap_2()
                .child(
                    div()
                        .text_body()
                        .child("Select or capture a Workspace Profile"),
                )
                .child(
                    div()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child("Captured profiles display their multi-monitor window map here."),
                )
                .into_any_element();
        };

        let displays = if profile.displays.is_empty() {
            &self.live_displays
        } else {
            &profile.displays
        };
        let vp = CanvasViewport::fit_displays(displays, 620.0, 420.0, 24.0);
        let mut stage = div()
            .relative()
            .w(px(620.0))
            .h(px(420.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(pal.border)
            .bg(pal.control);

        for disp in displays {
            let r = vp.rect_to_canvas(disp.frame);
            stage = stage.child(
                div()
                    .absolute()
                    .left(px(r.x as f32))
                    .top(px(r.y as f32))
                    .w(px(r.width as f32))
                    .h(px(r.height as f32))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(pal.border)
                    .bg(pal.panel)
                    .p_1()
                    .child(
                        div()
                            .text_caption()
                            .text_color(pal.text_muted)
                            .child(disp.name.clone()),
                    ),
            );
        }

        for win in &profile.windows {
            let r = vp.rect_to_canvas(win.frame);
            let win_id = win.id;
            let selected = self.selected_window_id == Some(win_id);
            let badge = self
                .compare
                .as_ref()
                .and_then(|c| c.windows.iter().find(|e| e.snapshot_id == win_id))
                .map(|e| match e.status {
                    WindowCompareStatus::Matched => "OK",
                    WindowCompareStatus::Moved => "Moved",
                    WindowCompareStatus::Missing => "Missing",
                    WindowCompareStatus::MissingDesktop => "No Space",
                });
            stage = stage.child(
                div()
                    .id(("ws-tile", win_id.as_u128() as usize))
                    .absolute()
                    .left(px(r.x as f32))
                    .top(px(r.y as f32))
                    .w(px((r.width as f32).max(48.0)))
                    .h(px((r.height as f32).max(28.0)))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(if selected {
                        pal.text_primary
                    } else {
                        pal.border
                    })
                    .bg(pal.page)
                    .p_1()
                    .cursor_pointer()
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.selected_window_id = Some(win_id);
                        cx.notify();
                    }))
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(div().text_caption().child(win.app.name.clone()))
                            .when_some(badge, |el, b| {
                                el.child(div().text_caption().text_color(pal.text_muted).child(b))
                            }),
                    ),
            );
        }

        v_flex()
            .flex_1()
            .h_full()
            .items_center()
            .justify_center()
            .p_4()
            .child(stage)
            .into_any_element()
    }

    fn render_layout_editor(&self, pal: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let presets = [
            ("Halves", LayoutPreset::Halves),
            ("Thirds", LayoutPreset::Thirds),
            ("2/3 Left", LayoutPreset::TwoThirdsLeft),
            ("2/3 Right", LayoutPreset::TwoThirdsRight),
            ("Quarters", LayoutPreset::Quarters),
            ("Focus", LayoutPreset::FocusCenter),
        ];
        let mut preset_bar = h_flex().gap_2().flex_wrap();
        for (idx, (label, preset)) in presets.into_iter().enumerate() {
            preset_bar = preset_bar.child(
                Button::new(("preset", idx))
                    .outline()
                    .small()
                    .label(label)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.active_layout =
                            ZoneLayout::from_preset(Uuid::nil(), preset, label, None, 8.0);
                        view.selected_zone_id = view.active_layout.zones.first().map(|z| z.id);
                        cx.notify();
                    })),
            );
        }

        let preview_bounds = Rect::new(0.0, 0.0, 560.0, 340.0);
        let mut preview = div()
            .relative()
            .w(px(560.0))
            .h(px(340.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(pal.border)
            .bg(pal.control);
        for z in &self.active_layout.zones {
            let r = z.rect.to_rect(preview_bounds, self.active_layout.gap);
            let zid = z.id;
            let selected = self.selected_zone_id == Some(zid);
            preview = preview.child(
                div()
                    .id(("zone-cell", zid.as_u128() as usize))
                    .absolute()
                    .left(px(r.x as f32))
                    .top(px(r.y as f32))
                    .w(px(r.width as f32))
                    .h(px(r.height as f32))
                    .rounded(px(8.0))
                    .border_2()
                    .border_color(if selected {
                        pal.text_primary
                    } else {
                        pal.border
                    })
                    .bg(pal.panel)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.selected_zone_id = Some(zid);
                        cx.notify();
                    }))
                    .child(format!("Zone {}", z.index + 1)),
            );
        }

        v_flex()
            .flex_1()
            .h_full()
            .items_center()
            .justify_center()
            .p_4()
            .gap_3()
            .child(preset_bar)
            .child(preview)
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("zone-split-v")
                            .outline()
                            .small()
                            .label("Split Vertical")
                            .on_click(cx.listener(|view, _, _, cx| {
                                if let Some(zid) = view.selected_zone_id {
                                    view.active_layout.split_zone(zid, SplitAxis::Vertical, 0.5);
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new("zone-split-h")
                            .outline()
                            .small()
                            .label("Split Horizontal")
                            .on_click(cx.listener(|view, _, _, cx| {
                                if let Some(zid) = view.selected_zone_id {
                                    view.active_layout
                                        .split_zone(zid, SplitAxis::Horizontal, 0.5);
                                    cx.notify();
                                }
                            })),
                    ),
            )
    }

    fn render_inspector(&self, pal: &Palette, width: f32) -> impl IntoElement {
        let mut body = v_flex().gap_2();
        if let Some(profile) = self.active_profile() {
            let problems = validate_profile_draft(profile);
            body = body
                .child(div().text_body().child(profile.name.clone()))
                .child(
                    div()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(format!(
                            "{} windows across {} display(s)",
                            profile.windows.len(),
                            profile.displays.len()
                        )),
                );
            if let Some(win_id) = self.selected_window_id
                && let Some(win) = profile.windows.iter().find(|w| w.id == win_id)
            {
                body = body
                    .child(div().pt_2().text_body().child(win.app.name.clone()))
                    .child(
                        div()
                            .text_caption()
                            .text_color(pal.text_muted)
                            .child(format!(
                                "{:.0}×{:.0} @ ({:.0}, {:.0})",
                                win.frame.width, win.frame.height, win.frame.x, win.frame.y
                            )),
                    );
            }
            for prob in problems {
                body = body.child(
                    div()
                        .text_caption()
                        .text_color(pal.text_primary)
                        .child(prob.message),
                );
            }
        } else {
            body = body.child(
                div()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child("Inspector ready."),
            );
        }

        v_flex()
            .w(px(width))
            .h_full()
            .p_3()
            .gap_2()
            .border_l_1()
            .border_color(pal.border)
            .bg(pal.panel)
            .child(
                div()
                    .text_caption()
                    .text_color(pal.text_muted)
                    .child("INSPECTOR"),
            )
            .child(body)
    }
}

impl Render for WorkspacesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = theme::palette(cx);
        let total_w = f64::from(f32::from(window.viewport_size().width));
        let cols = compute_column_widths(total_w.max(960.0), true, 220.0, true, 250.0);

        v_flex()
            .flex_1()
            .size_full()
            .child(self.render_toolbar(&pal, cx))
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
                    .child(self.render_sidebar(&pal, cols.sidebar_w as f32, cx))
                    .child(self.render_canvas(&pal, cx))
                    .child(self.render_inspector(&pal, cols.inspector_w as f32)),
            )
    }
}
