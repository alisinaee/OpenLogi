//! Inline **Shortcuts** editor (`StudioMode::Shortcut`): create, test-run, save,
//! and delete Launch Shortcuts (apps, Finder folders, files, and URLs placed on
//! symbolic displays and Desktops using Auto or Per-item layout).

use gpui::{
    AppContext as _, ClipboardItem, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px, rgba,
};
use gpui_kit::component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    v_flex,
};
use openlogi_core::binding::ActionRingIcon;
use openlogi_core::workspaces::{
    AutoLayoutPreset, DesktopTarget, DisplayRole, SizeTarget, WindowGaps, WindowPlacement,
    WindowSizePreset, default_window_size_presets,
};
use openlogi_workspaces_core::layout::ZoneLayout;
use openlogi_workspaces_core::model::AppRef;
use openlogi_workspaces_core::placement::usable_frame;
use openlogi_workspaces_core::rules::suggest_free_shortcut;
use openlogi_workspaces_core::shortcut::{
    LaunchShortcut, LaunchTarget, Location, ShortcutItem, ShortcutLayoutMode, ShortcutLiveContext,
    WindowPolicy, plan_shortcut, template_browser_and_notes, template_three_finder_folders,
    template_url_and_docs, template_vscode_second_display,
};
use openlogi_workspaces_core::wire::WorkspaceHotkeyTarget;
use uuid::Uuid;

use super::{StatusBanner, StudioMode, WorkspacesView, canvas};
use crate::features::binding_editor::ShortcutRecorder;
use crate::state::AppState;
use crate::ui::theme::{Palette, Typography as _};

const SHORTCUT_ICONS: [ActionRingIcon; 6] = [
    ActionRingIcon::Layers,
    ActionRingIcon::Applications,
    ActionRingIcon::Grid,
    ActionRingIcon::Monitor,
    ActionRingIcon::Play,
    ActionRingIcon::Keyboard,
];

fn icon_glyph(icon: ActionRingIcon) -> &'static str {
    match icon {
        ActionRingIcon::Layers => "⊞",
        ActionRingIcon::Applications => "⌘",
        ActionRingIcon::Grid => "▦",
        ActionRingIcon::Monitor => "▭",
        ActionRingIcon::Play => "▶",
        ActionRingIcon::Keyboard => "⌨",
        _ => "✦",
    }
}

fn display_role_label(role: &DisplayRole) -> SharedString {
    match role {
        DisplayRole::Current => tr!("workspaces.shortcuts.disp_current"),
        DisplayRole::UnderPointer => tr!("workspaces.shortcuts.disp_pointer"),
        DisplayRole::Main => tr!("workspaces.shortcuts.disp_main"),
        DisplayRole::BuiltIn => tr!("workspaces.shortcuts.disp_builtin"),
        DisplayRole::Nth(n) => tr!("workspaces.shortcuts.disp_nth", index => (*n + 1).to_string()),
        DisplayRole::Specific { name, .. } => SharedString::from(name.clone()),
    }
}

fn layout_mode_label(mode: ShortcutLayoutMode) -> SharedString {
    match mode {
        ShortcutLayoutMode::Auto(AutoLayoutPreset::Columns) => {
            tr!("workspaces.live.preset_columns")
        }
        ShortcutLayoutMode::Auto(AutoLayoutPreset::Rows) => tr!("workspaces.live.preset_rows"),
        ShortcutLayoutMode::Auto(AutoLayoutPreset::Grid) => tr!("workspaces.live.preset_grid"),
        ShortcutLayoutMode::Auto(AutoLayoutPreset::MainAndStack) => {
            tr!("workspaces.live.preset_main_stack")
        }
        ShortcutLayoutMode::Auto(AutoLayoutPreset::CenterFocus) => {
            tr!("workspaces.live.preset_center_focus")
        }
        ShortcutLayoutMode::PerItem => tr!("workspaces.shortcuts.layout_per_item"),
    }
}

fn item_title(item: &ShortcutItem) -> String {
    match &item.target {
        LaunchTarget::App { app } => app.name.clone(),
        LaunchTarget::Open { app, location } => {
            let loc = match location {
                Location::Folder(p) | Location::File(p) | Location::Url(p) => p.as_str(),
            };
            match app {
                Some(a) => format!("{} — {loc}", a.name),
                None => loc.to_owned(),
            }
        }
    }
}

fn unix_now_ms() -> i64 {
    let dur = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(dur.as_millis()).unwrap_or(i64::MAX)
}

impl WorkspacesView {
    pub(super) fn select_shortcut(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.close_popovers();
        self.hotkey_recorder = None;
        self.hotkey_conflict = None;
        self.shortcut_recording_hotkey = false;
        self.selected_shortcut_id = Some(id);
        self.mode = StudioMode::Shortcut;
        self.shortcut_dirty = false;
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
                            .workspace_shortcut_get(tarpc::context::current(), id)
                            .await
                            .ok()
                            .and_then(Result::ok)
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.selected_shortcut_id != Some(id) {
                    return;
                }
                if let Some(sc) = loaded {
                    view.pending_shortcut_name_sync = Some(sc.name.clone());
                    let icons: Vec<String> = sc
                        .items
                        .iter()
                        .filter_map(|it| it.target.effective_app().and_then(|a| a.bundle_id))
                        .collect();
                    view.editing_shortcut = Some(sc);
                    view.shortcut_dirty = false;
                    view.fetch_app_icons(icons, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn create_shortcut_from_template(&mut self, kind: usize, cx: &mut Context<Self>) {
        self.close_popovers();
        let now = unix_now_ms();
        let id = Uuid::new_v4();
        let sc = match kind {
            0 => template_three_finder_folders(id, now),
            1 => template_vscode_second_display(id, now),
            2 => template_browser_and_notes(id, now),
            3 => template_url_and_docs(id, now),
            _ => LaunchShortcut {
                id,
                name: tr!("workspaces.shortcuts.new_default_name").to_string(),
                icon: ActionRingIcon::Layers,
                hotkey: None,
                show_in_switcher: true,
                display: DisplayRole::Current,
                desktop: DesktopTarget::Current,
                layout: ShortcutLayoutMode::Auto(AutoLayoutPreset::Columns),
                items: Vec::new(),
                created_at_ms: now,
                updated_at_ms: now,
            },
        };
        self.selected_shortcut_id = Some(sc.id);
        self.pending_shortcut_name_sync = Some(sc.name.clone());
        self.editing_shortcut = Some(sc);
        self.shortcut_dirty = true;
        self.mode = StudioMode::Shortcut;
        cx.notify();
    }

    pub(super) fn create_shortcut_from_live_display(
        &mut self,
        display_uuid: &str,
        cx: &mut Context<Self>,
    ) {
        let now = unix_now_ms();
        let disp = self
            .live_displays
            .iter()
            .find(|d| d.uuid.eq_ignore_ascii_case(display_uuid))
            .or_else(|| self.live_displays.first())
            .cloned();
        let current_space = disp.as_ref().and_then(|d| {
            self.live_spaces
                .iter()
                .find(|s| {
                    s.display_identifier.eq_ignore_ascii_case(&d.uuid)
                        || (d.is_main && s.display_identifier.eq_ignore_ascii_case("Main"))
                })
                .map(|s| s.current_space_id)
        });
        let items: Vec<ShortcutItem> = if let Some(ref d) = disp {
            super::live_mode::arrangeable_windows_on_display(&self.live_windows, d, current_space)
                .into_iter()
                .map(|w| {
                    let target = if let Some(ref doc) = w.document_path
                        && let Some(path) = doc.strip_prefix("file://")
                    {
                        LaunchTarget::Open {
                            app: Some(w.app.clone()),
                            location: if std::path::Path::new(path).is_dir() {
                                Location::Folder(path.to_owned())
                            } else {
                                Location::File(path.to_owned())
                            },
                        }
                    } else {
                        LaunchTarget::App { app: w.app.clone() }
                    };
                    ShortcutItem {
                        id: Uuid::new_v4(),
                        target,
                        placement: None,
                        window_policy: WindowPolicy::ReuseExisting,
                    }
                })
                .collect()
        } else {
            Vec::new()
        };

        let sc = LaunchShortcut {
            id: Uuid::new_v4(),
            name: disp.as_ref().map_or_else(
                || tr!("workspaces.shortcuts.new_default_name").to_string(),
                |d| format!("{} Live", d.name),
            ),
            icon: ActionRingIcon::Layers,
            hotkey: None,
            show_in_switcher: true,
            display: disp.map_or(DisplayRole::Current, |d| DisplayRole::Specific {
                uuid: d.uuid,
                name: d.name,
            }),
            desktop: DesktopTarget::Current,
            layout: ShortcutLayoutMode::Auto(AutoLayoutPreset::Columns),
            items,
            created_at_ms: now,
            updated_at_ms: now,
        };
        self.selected_shortcut_id = Some(sc.id);
        self.pending_shortcut_name_sync = Some(sc.name.clone());
        self.editing_shortcut = Some(sc);
        self.shortcut_dirty = true;
        self.mode = StudioMode::Shortcut;
        self.save_editing_shortcut(cx);
    }

    pub(super) fn mutate_editing_shortcut(
        &mut self,
        edit: impl FnOnce(&mut LaunchShortcut),
        cx: &mut Context<Self>,
    ) {
        if let Some(sc) = self.editing_shortcut.as_mut() {
            edit(sc);
            sc.updated_at_ms = unix_now_ms();
            self.shortcut_dirty = true;
            cx.notify();
        }
    }

    pub(super) fn save_editing_shortcut(&mut self, cx: &mut Context<Self>) {
        let Some(mut sc) = self.editing_shortcut.clone() else {
            return;
        };
        sc.updated_at_ms = unix_now_ms();
        if sc.name.trim().is_empty() {
            sc.name = tr!("workspaces.shortcuts.new_default_name").to_string();
        }
        self.editing_shortcut = Some(sc.clone());
        self.selected_shortcut_id = Some(sc.id);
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
                            .workspace_shortcut_save(tarpc::context::current(), sc)
                            .await
                            .map_err(|e| e.to_string())?
                            .map_err(|e| format!("{e:?}"))
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(()) => {
                        view.shortcut_dirty = false;
                        view.status_banner = Some(StatusBanner::ShortcutSaved);
                    }
                    Err(msg) => {
                        view.status_banner = Some(StatusBanner::ShortcutFailed(msg));
                    }
                }
                view.refresh_from_agent(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn run_shortcut_by_id(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.close_popovers();
        self.status_banner = Some(StatusBanner::Resolving);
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
                            .workspace_shortcut_run(tarpc::context::current(), id)
                            .await
                            .map_err(|e| e.to_string())?
                            .map_err(|e| format!("{e:?}"))
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.status_banner = Some(match res {
                    Ok(report) => StatusBanner::ShortcutRunFinished {
                        succeeded: report.outcomes.iter().filter(|o| o.placed).count(),
                        total: report.outcomes.len(),
                    },
                    Err(msg) => StatusBanner::ShortcutFailed(msg),
                });
                view.refresh_from_agent(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn delete_shortcut_by_id(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.close_popovers();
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
                            .workspace_shortcut_delete(tarpc::context::current(), id)
                            .await
                            .map_err(|e| e.to_string())?
                            .map_err(|e| format!("{e:?}"))
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(()) => {
                        if view.selected_shortcut_id == Some(id) {
                            view.selected_shortcut_id = None;
                            view.editing_shortcut = None;
                            view.shortcut_dirty = false;
                            if view.mode == StudioMode::Shortcut {
                                view.mode = StudioMode::View;
                            }
                        }
                        view.status_banner = Some(StatusBanner::ShortcutDeleted);
                    }
                    Err(msg) => {
                        view.status_banner = Some(StatusBanner::ShortcutFailed(msg));
                    }
                }
                view.refresh_from_agent(cx);
                cx.notify();
            });
        })
        .detach();
    }

    #[expect(
        clippy::unused_self,
        reason = "a view action called through cx.listener like its siblings that use the view"
    )]
    pub(super) fn duplicate_shortcut_by_id(&mut self, id: Uuid, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().map_err(|e| e.to_string())?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .map_err(|e| e.to_string())?;
                        let mut copy = client
                            .workspace_shortcut_get(tarpc::context::current(), id)
                            .await
                            .map_err(|e| e.to_string())?
                            .map_err(|e| format!("{e:?}"))?;
                        copy.id = Uuid::new_v4();
                        copy.name = format!("{} Copy", copy.name);
                        copy.hotkey = None;
                        copy.updated_at_ms = unix_now_ms();
                        for it in &mut copy.items {
                            it.id = Uuid::new_v4();
                        }
                        client
                            .workspace_shortcut_save(tarpc::context::current(), copy.clone())
                            .await
                            .map_err(|e| e.to_string())?
                            .map_err(|e| format!("{e:?}"))?;
                        Ok::<LaunchShortcut, String>(copy)
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Ok(copy) = res {
                    view.selected_shortcut_id = Some(copy.id);
                    view.pending_shortcut_name_sync = Some(copy.name.clone());
                    view.editing_shortcut = Some(copy);
                    view.shortcut_dirty = false;
                    view.mode = StudioMode::Shortcut;
                    view.status_banner = Some(StatusBanner::ShortcutSaved);
                    view.refresh_from_agent(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn toggle_shortcut_switcher(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if let Some(sc) = self.editing_shortcut.as_mut().filter(|s| s.id == id) {
            sc.show_in_switcher = !sc.show_in_switcher;
            self.save_editing_shortcut(cx);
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
                        let mut sc = client
                            .workspace_shortcut_get(tarpc::context::current(), id)
                            .await
                            .map_err(|e| e.to_string())?
                            .map_err(|e| format!("{e:?}"))?;
                        sc.show_in_switcher = !sc.show_in_switcher;
                        sc.updated_at_ms = unix_now_ms();
                        client
                            .workspace_shortcut_save(tarpc::context::current(), sc)
                            .await
                            .map_err(|e| e.to_string())?
                            .map_err(|e| format!("{e:?}"))?;
                        Ok::<(), String>(())
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if res.is_ok() {
                    view.refresh_from_agent(cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn export_shortcut_to_clipboard(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if let Some(sc) = self.editing_shortcut.as_ref().filter(|s| s.id == id)
            && let Ok(json) = serde_json::to_string_pretty(sc)
        {
            cx.write_to_clipboard(ClipboardItem::new_string(json));
            self.status_banner = Some(StatusBanner::ExportedClipboard);
            cx.notify();
            return;
        }
        cx.spawn(async move |this, cx| {
            let json = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().ok()?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .ok()?;
                        let sc = client
                            .workspace_shortcut_get(tarpc::context::current(), id)
                            .await
                            .ok()?
                            .ok()?;
                        serde_json::to_string_pretty(&sc).ok()
                    })
                })
                .await;
            if let Some(text) = json {
                let _ = this.update(cx, |view, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    view.status_banner = Some(StatusBanner::ExportedClipboard);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    #[expect(
        clippy::unused_self,
        reason = "a view action called through cx.listener like its siblings that use the view"
    )]
    pub(super) fn pick_shortcut_app(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let picked = receiver
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .and_then(|paths| paths.into_iter().next());
            let Some(path) = picked else {
                return;
            };
            let is_app = super::installed_apps::is_app_bundle(&path);
            let installed = super::installed_apps::read_app(&path);
            let path_str = path.to_string_lossy().into_owned();
            let _ = this.update(cx, |view, cx| {
                let target = if is_app {
                    LaunchTarget::App {
                        app: AppRef {
                            bundle_id: installed.bundle_id,
                            name: installed.name,
                            path: Some(path_str),
                        },
                    }
                } else {
                    LaunchTarget::Open {
                        app: None,
                        location: if path.is_dir() {
                            Location::Folder(path_str)
                        } else {
                            Location::File(path_str)
                        },
                    }
                };
                view.mutate_editing_shortcut(
                    move |sc| {
                        sc.items.push(ShortcutItem {
                            id: Uuid::new_v4(),
                            target,
                            placement: None,
                            window_policy: WindowPolicy::ReuseExisting,
                        });
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    #[expect(
        clippy::unused_self,
        reason = "a view action called through cx.listener like its siblings that use the view"
    )]
    pub(super) fn pick_shortcut_folders(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let Some(paths) = receiver.await.ok().and_then(Result::ok).flatten() else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                view.mutate_editing_shortcut(
                    move |sc| {
                        for path in paths {
                            let s = path.to_string_lossy().into_owned();
                            let loc = if path.is_dir() {
                                Location::Folder(s)
                            } else {
                                Location::File(s)
                            };
                            sc.items.push(ShortcutItem {
                                id: Uuid::new_v4(),
                                target: LaunchTarget::Open {
                                    app: None,
                                    location: loc,
                                },
                                placement: None,
                                window_policy: WindowPolicy::AlwaysNew,
                            });
                        }
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    pub(super) fn add_shortcut_url_from_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw = self.shortcut_url_input.read(cx).value().trim().to_owned();
        if raw.is_empty() {
            return;
        }
        let loc = if raw.contains("://") {
            Location::Url(raw)
        } else if std::path::Path::new(&raw).is_dir() {
            Location::Folder(raw)
        } else {
            Location::File(raw)
        };
        self.shortcut_url_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.mutate_editing_shortcut(
            move |sc| {
                sc.items.push(ShortcutItem {
                    id: Uuid::new_v4(),
                    target: LaunchTarget::Open {
                        app: None,
                        location: loc,
                    },
                    placement: None,
                    window_policy: WindowPolicy::AlwaysNew,
                });
            },
            cx,
        );
    }

    pub(super) fn start_shortcut_hotkey_recording(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.mode = StudioMode::Shortcut;
        self.hotkey_conflict = None;
        self.shortcut_recording_hotkey = true;
        self.hotkey_recorder = Some(ShortcutRecorder::start(&self.hotkey_focus, window, cx));
        cx.notify();
    }

    pub(super) fn suggest_shortcut_hotkey(&mut self, cx: &mut Context<Self>) {
        let (taken, clip) = self.collect_taken_hotkeys(cx);
        let combos: Vec<_> = taken.into_iter().map(|(_, c)| c).collect();
        if let Some(free) = suggest_free_shortcut(&combos, clip.as_ref()) {
            self.hotkey_conflict = None;
            self.mutate_editing_shortcut(|sc| sc.hotkey = Some(free), cx);
        }
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "composes the inline Shortcut editor header, template chips, item rows and live mini canvas"
)]
#[expect(
    clippy::cast_possible_truncation,
    reason = "on-screen points and preview sizes, far inside f32 range"
)]
pub(super) fn render_shortcut_editor(
    view: &WorkspacesView,
    pal: &Palette,
    _canvas_w: f64,
    _canvas_h: f64,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let presets: Vec<WindowSizePreset> = AppState::try_global(cx)
        .map_or_else(default_window_size_presets, |st| {
            st.read(cx).workspace_settings().size_presets.clone()
        });
    let gaps = AppState::try_global(cx).map_or_else(WindowGaps::default, |st| {
        st.read(cx).workspace_settings().gaps
    });

    let Some(sc) = view.editing_shortcut.as_ref() else {
        return v_flex()
            .flex_1()
            .size_full()
            .bg(rgba(0x090a_0eff))
            .items_center()
            .justify_center()
            .gap_3()
            .child(
                div()
                    .text_body()
                    .text_color(pal.text_muted)
                    .child(tr!("workspaces.shortcuts.empty")),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Button::new("sc-tpl-finder")
                            .outline()
                            .small()
                            .label(tr!("workspaces.shortcuts.tpl_three_finder"))
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.create_shortcut_from_template(0, cx);
                            })),
                    )
                    .child(
                        Button::new("sc-tpl-vscode")
                            .outline()
                            .small()
                            .label(tr!("workspaces.shortcuts.tpl_vscode_d2"))
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.create_shortcut_from_template(1, cx);
                            })),
                    )
                    .child(
                        Button::new("sc-tpl-two")
                            .outline()
                            .small()
                            .label(tr!("workspaces.shortcuts.tpl_two_apps"))
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.create_shortcut_from_template(2, cx);
                            })),
                    ),
            )
            .into_any_element();
    };

    let sc_id = sc.id;
    let hotkey_label: SharedString =
        if view.hotkey_recorder.is_some() && view.shortcut_recording_hotkey {
            tr!("clipboard.hotkey_recording")
        } else if let Some(combo) = &sc.hotkey {
            SharedString::from(combo.rendered_label())
        } else {
            tr!("workspaces.inspector.hotkey_none")
        };
    let os_error = view
        .hotkey_errors
        .iter()
        .find(|e| e.target == WorkspaceHotkeyTarget::Shortcut(sc_id))
        .map(|e| e.message.clone());

    let chip = |id: (&'static str, usize), label: SharedString, active: bool| {
        div()
            .id(id)
            .px_2()
            .py_1()
            .rounded(px(6.0))
            .cursor_pointer()
            .border_1()
            .border_color(if active {
                gpui::Hsla::from(rgba(0x5c6b_f0ff))
            } else {
                pal.border
            })
            .bg(if active {
                gpui::Hsla::from(rgba(0x2830_5aff))
            } else {
                pal.control
            })
            .text_caption()
            .text_color(if active {
                gpui::white()
            } else {
                pal.text_primary
            })
            .child(label)
    };

    // Header: starter templates + Test run + Save + Delete.
    let header = h_flex()
        .w_full()
        .px_4()
        .py_2()
        .gap_2()
        .items_center()
        .border_b_1()
        .border_color(pal.border)
        .bg(rgba(0x1213_1aff))
        .child(
            div()
                .w(px(220.0))
                .child(Input::new(&view.shortcut_name_input).xsmall()),
        )
        .child(
            h_flex()
                .gap_1()
                .children(SHORTCUT_ICONS.into_iter().enumerate().map(|(idx, ico)| {
                    let active = sc.icon == ico;
                    chip(
                        ("sc-icon", idx),
                        SharedString::from(icon_glyph(ico)),
                        active,
                    )
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.mutate_editing_shortcut(|s| s.icon = ico, cx);
                    }))
                })),
        )
        .child(div().flex_1())
        .child(
            Button::new("sc-test-run")
                .outline()
                .xsmall()
                .label(tr!("workspaces.shortcuts.test_run"))
                .on_click(cx.listener(move |v, _, _, cx| {
                    if v.shortcut_dirty {
                        v.save_editing_shortcut(cx);
                    }
                    v.run_shortcut_by_id(sc_id, cx);
                })),
        )
        .child(
            Button::new("sc-save")
                .primary()
                .xsmall()
                .label(if view.shortcut_dirty {
                    tr!("workspaces.shortcuts.save_dirty")
                } else {
                    tr!("workspaces.common.save")
                })
                .on_click(cx.listener(|v, _, _, cx| v.save_editing_shortcut(cx))),
        )
        .child(
            Button::new("sc-delete")
                .danger()
                .xsmall()
                .label(tr!("workspaces.common.delete"))
                .on_click(cx.listener(move |v, _, _, cx| v.delete_shortcut_by_id(sc_id, cx))),
        );

    // Target Display + Desktop + Layout mode + Hotkey row.
    let role_choices = [
        DisplayRole::Current,
        DisplayRole::UnderPointer,
        DisplayRole::Main,
        DisplayRole::Nth(1),
    ];
    let desktop_choices = [
        (
            DesktopTarget::Current,
            tr!("workspaces.shortcuts.desk_current"),
        ),
        (DesktopTarget::Number(1), SharedString::from("D1")),
        (DesktopTarget::Number(2), SharedString::from("D2")),
        (DesktopTarget::Number(3), SharedString::from("D3")),
        (
            DesktopTarget::AllDesktops,
            tr!("workspaces.shortcuts.desk_all"),
        ),
    ];
    let layout_choices = [
        ShortcutLayoutMode::Auto(AutoLayoutPreset::Columns),
        ShortcutLayoutMode::Auto(AutoLayoutPreset::Rows),
        ShortcutLayoutMode::Auto(AutoLayoutPreset::Grid),
        ShortcutLayoutMode::Auto(AutoLayoutPreset::MainAndStack),
        ShortcutLayoutMode::Auto(AutoLayoutPreset::CenterFocus),
        ShortcutLayoutMode::PerItem,
    ];

    let config_bar = v_flex()
        .w_full()
        .px_4()
        .py_2()
        .gap_1p5()
        .border_b_1()
        .border_color(pal.border)
        .bg(rgba(0x0f10_16ff))
        .child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .items_center()
                .child(
                    h_flex()
                        .gap_1()
                        .track_focus(&view.hotkey_focus)
                        .items_center()
                        .child(
                            div()
                                .text_caption()
                                .text_color(pal.text_muted)
                                .child(tr!("workspaces.inspector.hotkey_title")),
                        )
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(4.0))
                                .bg(pal.control)
                                .text_caption()
                                .child(hotkey_label),
                        )
                        .child(
                            Button::new("sc-hk-record")
                                .outline()
                                .xsmall()
                                .label(tr!("workspaces.inspector.hotkey_set"))
                                .on_click(cx.listener(|v, _, window, cx| {
                                    v.start_shortcut_hotkey_recording(window, cx);
                                })),
                        )
                        .child(
                            Button::new("sc-hk-suggest")
                                .ghost()
                                .xsmall()
                                .label(tr!("workspaces.inspector.hotkey_suggest"))
                                .on_click(cx.listener(|v, _, _, cx| v.suggest_shortcut_hotkey(cx))),
                        )
                        .child(
                            Button::new("sc-hk-clear")
                                .ghost()
                                .xsmall()
                                .label(tr!("workspaces.inspector.hotkey_clear"))
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.hotkey_conflict = None;
                                    v.mutate_editing_shortcut(|s| s.hotkey = None, cx);
                                })),
                        ),
                )
                .child(
                    chip(
                        ("sc-switcher", 0),
                        tr!("workspaces.inspector.show_in_switcher"),
                        sc.show_in_switcher,
                    )
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.mutate_editing_shortcut(|s| s.show_in_switcher = !s.show_in_switcher, cx);
                    })),
                )
                .when_some(
                    os_error.or_else(|| view.hotkey_conflict.clone()),
                    |row, err| {
                        row.child(
                            div()
                                .text_caption()
                                .text_color(rgba(0xf871_71ff))
                                .child(err),
                        )
                    },
                ),
        )
        .child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .items_center()
                .child(
                    div()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(tr!("workspaces.shortcuts.display_label")),
                )
                .children(role_choices.into_iter().enumerate().map(|(idx, role)| {
                    let active = sc.display == role;
                    let label = display_role_label(&role);
                    chip(("sc-disp-role", idx), label, active).on_click(cx.listener(
                        move |v, _, _, cx| {
                            let r = role.clone();
                            v.mutate_editing_shortcut(|s| s.display = r, cx);
                        },
                    ))
                }))
                .child(
                    div()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .ml_2()
                        .child(tr!("workspaces.shortcuts.desktop_label")),
                )
                .children(
                    desktop_choices
                        .into_iter()
                        .enumerate()
                        .map(|(idx, (desk, label))| {
                            let active = sc.desktop == desk;
                            chip(("sc-desk-target", idx), label, active).on_click(cx.listener(
                                move |v, _, _, cx| {
                                    v.mutate_editing_shortcut(|s| s.desktop = desk, cx);
                                },
                            ))
                        }),
                ),
        )
        .child(
            h_flex()
                .gap_1p5()
                .flex_wrap()
                .items_center()
                .child(
                    div()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(tr!("workspaces.shortcuts.layout_label")),
                )
                .children(layout_choices.into_iter().enumerate().map(|(idx, mode)| {
                    let active = sc.layout == mode;
                    chip(("sc-layout-mode", idx), layout_mode_label(mode), active).on_click(
                        cx.listener(move |v, _, _, cx| {
                            v.mutate_editing_shortcut(|s| s.layout = mode, cx);
                        }),
                    )
                })),
        );

    // Items toolbar + rows + mini preview.
    let add_bar = h_flex()
        .w_full()
        .gap_1p5()
        .flex_wrap()
        .items_center()
        .child(
            Button::new("sc-add-app")
                .outline()
                .xsmall()
                .label(tr!("workspaces.shortcuts.add_app"))
                .on_click(cx.listener(|v, _, _, cx| v.pick_shortcut_app(cx))),
        )
        .child(
            Button::new("sc-add-folders")
                .outline()
                .xsmall()
                .label(tr!("workspaces.shortcuts.add_folders"))
                .on_click(cx.listener(|v, _, _, cx| v.pick_shortcut_folders(cx))),
        )
        .child(
            div()
                .w(px(210.0))
                .child(Input::new(&view.shortcut_url_input).xsmall()),
        )
        .child(
            Button::new("sc-add-url")
                .outline()
                .xsmall()
                .label(tr!("workspaces.shortcuts.add_url"))
                .on_click(cx.listener(|v, _, window, cx| {
                    v.add_shortcut_url_from_input(window, cx);
                })),
        )
        .child(div().flex_1())
        .child(
            Button::new("sc-use-tpl-finder")
                .ghost()
                .xsmall()
                .label(tr!("workspaces.shortcuts.tpl_three_finder"))
                .on_click(cx.listener(|v, _, _, cx| v.create_shortcut_from_template(0, cx))),
        )
        .child(
            Button::new("sc-use-tpl-vscode")
                .ghost()
                .xsmall()
                .label(tr!("workspaces.shortcuts.tpl_vscode_d2"))
                .on_click(cx.listener(|v, _, _, cx| v.create_shortcut_from_template(1, cx))),
        )
        .child(
            Button::new("sc-use-tpl-url")
                .ghost()
                .xsmall()
                .label(tr!("workspaces.shortcuts.tpl_url_docs"))
                .on_click(cx.listener(|v, _, _, cx| v.create_shortcut_from_template(3, cx))),
        );

    let mut items_col = v_flex().flex_1().gap_1p5().min_w_0();
    for (idx, item) in sc.items.iter().enumerate() {
        let item_id = item.id;
        let policy_label = match item.window_policy {
            WindowPolicy::ReuseExisting => tr!("workspaces.shortcuts.policy_reuse"),
            WindowPolicy::AlwaysNew => tr!("workspaces.shortcuts.policy_new"),
        };
        let current_preset_title = item
            .placement
            .as_ref()
            .and_then(|p| match p.size {
                SizeTarget::Preset(pid) => presets
                    .iter()
                    .find(|pr| pr.id == pid)
                    .map(|pr| pr.title.clone()),
                _ => None,
            })
            .unwrap_or_else(|| tr!("workspaces.shortcuts.size_auto").to_string());
        let presets_for_cycle = presets.clone();
        let sc_display_clone = sc.display.clone();
        let sc_desktop_val = sc.desktop;
        items_col = items_col.child(
            h_flex()
                .w_full()
                .p_2()
                .gap_2()
                .items_center()
                .rounded(px(7.0))
                .border_1()
                .border_color(pal.border)
                .bg(rgba(0x1617_20ff))
                .child(
                    div()
                        .w(px(22.0))
                        .h(px(22.0))
                        .rounded(px(5.0))
                        .bg(pal.control)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_caption()
                        .child((idx + 1).to_string()),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_body().truncate().child(item_title(item)))
                        .child(
                            div()
                                .text_caption()
                                .text_color(pal.text_muted)
                                .child(format!(
                                    "{} · {}",
                                    current_preset_title,
                                    display_role_label(
                                        item.placement.as_ref().map_or(&sc.display, |p| &p.display)
                                    )
                                )),
                        ),
                )
                .child(
                    Button::new(("sc-item-size", idx))
                        .outline()
                        .xsmall()
                        .label(current_preset_title)
                        .on_click(cx.listener(move |v, _, _, cx| {
                            let list = presets_for_cycle.clone();
                            let d_role = sc_display_clone.clone();
                            v.mutate_editing_shortcut(
                                move |s| {
                                    if let Some(it) = s.items.get_mut(idx) {
                                        let cur_pid =
                                            it.placement.as_ref().and_then(|p| match p.size {
                                                SizeTarget::Preset(id) => Some(id),
                                                _ => None,
                                            });
                                        let next_pid = cur_pid
                                            .and_then(|cur| {
                                                list.iter()
                                                    .position(|p| p.id == cur)
                                                    .and_then(|pos| list.get(pos + 1))
                                                    .map(|p| p.id)
                                            })
                                            .or_else(|| list.first().map(|p| p.id));
                                        it.placement = next_pid.map(|pid| WindowPlacement {
                                            display: it.placement.as_ref().map_or_else(
                                                || d_role.clone(),
                                                |p| p.display.clone(),
                                            ),
                                            desktop: it
                                                .placement
                                                .as_ref()
                                                .map_or(sc_desktop_val, |p| p.desktop),
                                            size: SizeTarget::Preset(pid),
                                        });
                                    }
                                },
                                cx,
                            );
                        })),
                )
                .child(
                    Button::new(("sc-item-policy", idx))
                        .ghost()
                        .xsmall()
                        .label(policy_label)
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.mutate_editing_shortcut(
                                move |s| {
                                    if let Some(it) = s.items.get_mut(idx) {
                                        it.window_policy = match it.window_policy {
                                            WindowPolicy::ReuseExisting => WindowPolicy::AlwaysNew,
                                            WindowPolicy::AlwaysNew => WindowPolicy::ReuseExisting,
                                        };
                                    }
                                },
                                cx,
                            );
                        })),
                )
                .when(idx > 0, |r| {
                    r.child(
                        Button::new(("sc-item-up", idx))
                            .ghost()
                            .xsmall()
                            .label("↑")
                            .on_click(cx.listener(move |v, _, _, cx| {
                                v.mutate_editing_shortcut(
                                    move |s| {
                                        if idx < s.items.len() && idx > 0 {
                                            s.items.swap(idx, idx - 1);
                                        }
                                    },
                                    cx,
                                );
                            })),
                    )
                })
                .child(
                    Button::new(("sc-item-rm", idx))
                        .ghost()
                        .xsmall()
                        .label("✕")
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.mutate_editing_shortcut(
                                move |s| s.items.retain(|it| it.id != item_id),
                                cx,
                            );
                        })),
                ),
        );
    }

    // Mini canvas preview directly powered by openlogi_workspaces_core::shortcut::plan_shortcut.
    let live_ctx = ShortcutLiveContext {
        displays: if view.live_displays.is_empty() {
            vec![openlogi_workspaces_core::model::DisplayIdentity {
                uuid: "MAIN".to_owned(),
                name: "Display 1".to_owned(),
                frame: openlogi_workspaces_core::model::Rect::new(0.0, 0.0, 1440.0, 900.0),
                visible_frame: openlogi_workspaces_core::model::Rect::new(0.0, 25.0, 1440.0, 875.0),
                vendor_id: 0,
                model_id: 0,
                serial: 0,
                is_main: true,
                is_built_in: true,
                scale: 2.0,
            }]
        } else {
            view.live_displays.clone()
        },
        pointer: None,
        current_display_uuid: view.active_monitor_uuid.clone(),
        stage: view.live_stage.clone(),
        gaps,
        size_presets: presets,
        layouts: vec![ZoneLayout::from_preset(
            Uuid::nil(),
            openlogi_workspaces_core::layout::LayoutPreset::Halves,
            "Halves",
            None,
            f64::from(gaps.inner_pt),
        )],
    };
    let plan = plan_shortcut(sc, &live_ctx);
    let preview_disp = plan
        .items
        .first()
        .and_then(|pi| live_ctx.displays.iter().find(|d| d.uuid == pi.display_uuid))
        .unwrap_or(&live_ctx.displays[0]);
    let disp_stage = live_ctx
        .stage
        .iter()
        .find(|s| s.display_uuid == preview_disp.uuid);
    let _usable = usable_frame(preview_disp, disp_stage);
    let preview_w = 290.0_f64;
    let preview_h = (preview_w * preview_disp.frame.height / preview_disp.frame.width.max(1.0))
        .clamp(120.0, 220.0);
    let scale = (preview_w / preview_disp.frame.width.max(1.0))
        .min(preview_h / preview_disp.frame.height.max(1.0));
    let mut mini_canvas = div()
        .relative()
        .w(px(preview_w as f32))
        .h(px(preview_h as f32))
        .rounded(px(8.0))
        .border_1()
        .border_color(pal.border)
        .bg(rgba(0x1112_19ff));
    for (idx, pitem) in plan.items.iter().enumerate() {
        let (_, border) = canvas::app_tint_colors(None, &item_title_for_color(pitem), None, false);
        let x = ((pitem.target_frame.x - preview_disp.frame.x) * scale) as f32;
        let y = ((pitem.target_frame.y - preview_disp.frame.y) * scale) as f32;
        let w = (pitem.target_frame.width * scale).max(16.0) as f32;
        let h = (pitem.target_frame.height * scale).max(14.0) as f32;
        mini_canvas = mini_canvas.child(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(h))
                .rounded(px(4.0))
                .border_1()
                .border_color(border)
                .bg(rgba(0x2832_5cff))
                .flex()
                .items_center()
                .justify_center()
                .text_caption()
                .text_color(gpui::white())
                .child(format!("{}", idx + 1)),
        );
    }

    let preview_card = v_flex()
        .w(px(318.0))
        .p_3()
        .gap_2()
        .rounded(px(9.0))
        .border_1()
        .border_color(pal.border)
        .bg(rgba(0x1314_1cff))
        .child(div().text_caption().text_color(pal.text_muted).child(tr!(
            "workspaces.shortcuts.preview_title",
            display => preview_disp.name.clone()
        )))
        .child(mini_canvas)
        .when(!plan.fallbacks.is_empty(), |col| {
            col.child(v_flex().gap_0p5().children(plan.fallbacks.iter().map(|fb| {
                div()
                    .text_caption()
                    .text_color(rgba(0xf59e_0bff))
                    .child(fb.clone())
            })))
        });

    v_flex()
        .flex_1()
        .size_full()
        .bg(rgba(0x090a_0eff))
        .child(header)
        .child(config_bar)
        .child(
            v_flex()
                .flex_1()
                .min_h_0()
                .p_4()
                .gap_3()
                .child(add_bar)
                .child(
                    h_flex()
                        .flex_1()
                        .min_h_0()
                        .gap_4()
                        .items_start()
                        .child(
                            div()
                                .id("sc-items-scroll")
                                .flex_1()
                                .h_full()
                                .overflow_y_scroll()
                                .child(items_col),
                        )
                        .child(preview_card),
                ),
        )
        .into_any_element()
}

fn item_title_for_color(p: &openlogi_workspaces_core::shortcut::ShortcutPlannedItem) -> String {
    match &p.target {
        LaunchTarget::App { app } => app.name.clone(),
        LaunchTarget::Open { location, .. } => {
            location.last_path_component().unwrap_or("Open").to_owned()
        }
    }
}
