//! Native Workspaces & Window Management settings page (`AppSettings::workspaces`).

mod auto_profile;
mod pins;
pub(crate) mod size_presets;

use openlogi_core::binding::KeyCombo;
use openlogi_core::workspaces::{
    CanvasTools, DisplayDirection, GridSpec, SnapModifier, WindowSizeDirection,
    WorkspaceHotkeySlot, WorkspaceSettings,
};
use openlogi_workspaces_core::model::DisplayIdentity;
use openlogi_workspaces_core::rules::check_shortcut_conflict;
use openlogi_workspaces_core::wire::{WorkspaceHotkeyError, WorkspaceHotkeyTarget};
use uuid::Uuid;

use super::{
    App, AppState, Axis, Button, ButtonVariants as _, ClipboardItem, Context, Disableable as _,
    Entity, FocusHandle, IconName, InteractiveElement, IntoElement, ParentElement, Render,
    SettingField, SettingGroup, SettingItem, SettingPage, SharedString, Sizable as _, Styled,
    Window, div, h_flex, v_flex,
};
use crate::features::binding_editor::{Recording, RecordsShortcut, ShortcutRecorder};
use crate::services::ipc::ReadWorkspaceStatus;
use crate::ui::theme::Typography as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{px, rgba};

/// Delay after a workspace settings edit before re-reading agent hotkey status.
const STATUS_REFRESH_DELAY: std::time::Duration = std::time::Duration::from_millis(250);

/// Live state for the Workspaces Settings page (shortcut recording and Carbon errors).
pub(super) struct WorkspacesSettingsPanel {
    hotkey_focus: FocusHandle,
    recorder: Option<ShortcutRecorder>,
    recording_slot: Option<WorkspaceHotkeySlot>,
    recording_preset: Option<Uuid>,
    conflict_notice: Option<String>,
    hotkey_errors: Vec<WorkspaceHotkeyError>,
    profile_hotkeys: Vec<(String, KeyCombo)>,
    live_displays: Vec<DisplayIdentity>,
    selected_editor_monitor: Option<String>,
}

impl WorkspacesSettingsPanel {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        let state_entity = AppState::global(cx);
        let mut last_hotkeys = state_entity.read(cx).workspace_settings().hotkeys.clone();
        cx.observe(&state_entity, move |_, app_state, cx| {
            let current = &app_state.read(cx).workspace_settings().hotkeys;
            if current != &last_hotkeys {
                last_hotkeys = current.clone();
                cx.spawn(async move |panel, cx| {
                    cx.background_executor().timer(STATUS_REFRESH_DELAY).await;
                    let _ = panel.update(cx, |_, cx| Self::refresh(cx));
                })
                .detach();
            }
        })
        .detach();
        Self {
            hotkey_focus: cx.focus_handle(),
            recorder: None,
            recording_slot: None,
            recording_preset: None,
            conflict_notice: None,
            hotkey_errors: Vec::new(),
            profile_hotkeys: Vec::new(),
            live_displays: Vec::new(),
            selected_editor_monitor: None,
        }
    }

    pub(super) fn refresh(cx: &mut Context<Self>) {
        let (reply, answer) = tokio::sync::oneshot::channel();
        let sender = AppState::global(cx).read(cx).ipc_sender();
        if sender.send(ReadWorkspaceStatus { reply }.into()).is_err() {
            return;
        }
        cx.spawn(async move |this, cx| {
            if let Ok(Some(snap)) = answer.await {
                let _ = this.update(cx, |panel, cx| {
                    panel.hotkey_errors = snap.hotkey_errors;
                    panel.live_displays = snap.live_displays;
                    panel.profile_hotkeys = snap
                        .profiles
                        .into_iter()
                        .filter_map(|p| p.hotkey.map(|h| (p.name, h)))
                        .collect();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn start_recording(
        &mut self,
        slot: WorkspaceHotkeySlot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.conflict_notice = None;
        self.recording_preset = None;
        self.recording_slot = Some(slot);
        self.recorder = Some(ShortcutRecorder::start(&self.hotkey_focus, window, cx));
        cx.notify();
    }

    pub(super) fn start_recording_preset(
        &mut self,
        preset_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.conflict_notice = None;
        self.recording_slot = None;
        self.recording_preset = Some(preset_id);
        self.recorder = Some(ShortcutRecorder::start(&self.hotkey_focus, window, cx));
        cx.notify();
    }
}

impl RecordsShortcut for WorkspacesSettingsPanel {
    fn shortcut_recorded(
        &mut self,
        recording: Recording,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.recorder = None;
        let slot = self.recording_slot.take();
        let preset_id = self.recording_preset.take();
        if let Recording::Chord(combo) = recording {
            let mut existing = self.profile_hotkeys.clone();
            let clip = AppState::try_read(cx).and_then(|s| s.clipboard_settings().hotkey.clone());
            if let Some(state) = AppState::try_read(cx) {
                for (&other_slot, other_combo) in &state.workspace_settings().hotkeys {
                    if Some(other_slot) != slot {
                        existing.push((slot_label(other_slot), other_combo.clone()));
                    }
                }
                for p in &state.workspace_settings().size_presets {
                    if Some(p.id) != preset_id
                        && let Some(c) = &p.hotkey
                    {
                        existing.push((p.title.clone(), c.clone()));
                    }
                }
            }
            self.conflict_notice =
                check_shortcut_conflict(&combo, &existing, clip.as_ref()).map(|c| c.conflict_with);
            if let Some(slot) = slot {
                AppState::global(cx).update(cx, |state, cx| {
                    state
                        .commit_workspace_settings(|ws| {
                            ws.hotkeys.insert(slot, combo);
                        })
                        .emit(cx);
                });
            } else if let Some(pid) = preset_id {
                AppState::global(cx).update(cx, |state, cx| {
                    state
                        .commit_workspace_settings(|ws| {
                            if let Some(p) = ws.size_presets.iter_mut().find(|p| p.id == pid) {
                                p.hotkey = Some(combo);
                            }
                        })
                        .emit(cx);
                });
            }
        }
        cx.notify();
    }
}

impl Render for WorkspacesSettingsPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

pub(super) fn workspaces_page(panel: &Entity<WorkspacesSettingsPanel>) -> SettingPage {
    let panel = panel.clone();
    SettingPage::new(tr!("nav.workspaces"))
        .icon(IconName::LayoutDashboard)
        .description(tr!("settings.workspaces.page_description"))
        .group(snap_group())
        .group(editor_defaults_group(&panel))
        .group(window_gaps_group())
        .group(size_presets::window_sizes_group(panel.clone()))
        .group(restore_group())
        .group(spaces_group())
        .group(auto_profile_group())
        .group(pins::pins_group())
        .group(virtual_workspaces_group())
        .group(hotkeys_group(panel))
        .group(mcp_group())
        .group(diagnostics_group())
}

fn read_editor_target(selected_monitor: Option<&str>, ws: &WorkspaceSettings) -> CanvasTools {
    if let Some(uuid) = selected_monitor
        && let Some((_, tools)) = ws
            .monitor_tools
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(uuid))
    {
        return *tools;
    }
    ws.canvas_defaults
}

fn mutate_editor_target(
    selected_monitor: Option<&str>,
    ws: &mut WorkspaceSettings,
    edit: impl FnOnce(&mut CanvasTools),
) {
    let normalize = |tools: &mut CanvasTools| {
        tools.grid = tools.grid.clamped();
        tools.magnet_threshold_pt = tools.magnet_threshold_pt.clamp(2, 24);
    };
    if let Some(uuid) = selected_monitor {
        let key = ws
            .monitor_tools
            .keys()
            .find(|k| k.eq_ignore_ascii_case(uuid))
            .cloned()
            .unwrap_or_else(|| uuid.to_owned());
        let mut next = ws
            .monitor_tools
            .get(&key)
            .copied()
            .unwrap_or(ws.canvas_defaults);
        edit(&mut next);
        normalize(&mut next);
        ws.monitor_tools.insert(key, next);
    } else {
        edit(&mut ws.canvas_defaults);
        normalize(&mut ws.canvas_defaults);
    }
}

fn has_monitor_override(selected_monitor: Option<&str>, ws: &WorkspaceSettings) -> bool {
    selected_monitor.is_some_and(|uuid| {
        ws.monitor_tools
            .keys()
            .any(|k| k.eq_ignore_ascii_case(uuid))
    })
}

fn editor_toggle_row(
    id: &'static str,
    enabled: bool,
    on_toggle: impl Fn(&mut App) + 'static,
) -> gpui::Div {
    h_flex().child(
        Button::new(id)
            .xsmall()
            .when(enabled, Button::primary)
            .when(!enabled, Button::outline)
            .label(if enabled {
                tr!("workspaces.common.on")
            } else {
                tr!("workspaces.common.off")
            })
            .on_click(move |_, _, cx| on_toggle(cx)),
    )
}

#[expect(
    clippy::too_many_lines,
    reason = "declares global and per-monitor Studio editor tool defaults in one cohesive SettingGroup"
)]
fn editor_defaults_group(panel: &Entity<WorkspacesSettingsPanel>) -> SettingGroup {
    let p_mon = panel.clone();
    let p_grid_on = panel.clone();
    let p_cols = panel.clone();
    let p_rows = panel.clone();
    let p_lines = panel.clone();
    let p_mag = panel.clone();
    let p_mag_pt = panel.clone();
    let p_link = panel.clone();
    let p_ovl = panel.clone();
    let p_inside = panel.clone();
    let p_zones = panel.clone();
    let p_guides = panel.clone();

    SettingGroup::new()
        .title(tr!("settings.workspaces.editor_defaults_title"))
        .item(
            SettingItem::new(
                tr!("settings.workspaces.editor_monitor_target"),
                SettingField::render(move |_, _, cx| {
                    let st = p_mon.read(cx);
                    let selected = st.selected_editor_monitor.clone();
                    let displays = st.live_displays.clone();
                    let ws = AppState::global(cx).read(cx).workspace_settings();
                    let has_override = has_monitor_override(selected.as_deref(), ws);
                    let mut mon_entries: Vec<(String, String)> = displays
                        .iter()
                        .map(|d| (d.uuid.clone(), d.name.clone()))
                        .collect();
                    for k in ws.monitor_tools.keys() {
                        if !mon_entries.iter().any(|(u, _)| u.eq_ignore_ascii_case(k)) {
                            mon_entries.push((k.clone(), k.clone()));
                        }
                    }

                    let mut row = h_flex().gap_1().flex_wrap().child({
                        let p = p_mon.clone();
                        Button::new("ed-mon-default")
                            .xsmall()
                            .when(selected.is_none(), Button::primary)
                            .when(selected.is_some(), Button::outline)
                            .label(tr!("settings.workspaces.editor_all_monitors"))
                            .on_click(move |_, _, cx| {
                                p.update(cx, |this, cx| {
                                    this.selected_editor_monitor = None;
                                    cx.notify();
                                });
                            })
                    });

                    for (di, (uuid, name)) in mon_entries.into_iter().enumerate() {
                        let p = p_mon.clone();
                        let active = selected
                            .as_deref()
                            .is_some_and(|s| s.eq_ignore_ascii_case(&uuid));
                        row = row.child(
                            Button::new(("ed-mon-pick", di))
                                .xsmall()
                                .when(active, Button::primary)
                                .when(!active, Button::outline)
                                .label(name)
                                .on_click(move |_, _, cx| {
                                    let uuid = uuid.clone();
                                    p.update(cx, |this, cx| {
                                        this.selected_editor_monitor = Some(uuid);
                                        cx.notify();
                                    });
                                }),
                        );
                    }

                    if let Some(sel_uuid) = selected
                        && has_override
                    {
                        row = row.child(
                            Button::new("ed-mon-reset")
                                .ghost()
                                .xsmall()
                                .label(tr!("settings.workspaces.editor_reset_monitor"))
                                .on_click(move |_, _, cx| {
                                    AppState::global(cx).update(cx, |state, cx| {
                                        state
                                            .commit_workspace_settings(|ws| {
                                                ws.monitor_tools.retain(|k, _| {
                                                    !k.eq_ignore_ascii_case(&sel_uuid)
                                                });
                                            })
                                            .emit(cx);
                                    });
                                }),
                        );
                    }
                    row
                }),
            )
            .description(tr!("settings.workspaces.editor_monitor_target_desc")),
        )
        .item(
            SettingItem::new(
                tr!("workspaces.tools.grid"),
                SettingField::render(move |_, _, cx| {
                    let sel = p_grid_on.read(cx).selected_editor_monitor.clone();
                    let tools = read_editor_target(
                        sel.as_deref(),
                        AppState::global(cx).read(cx).workspace_settings(),
                    );
                    let s_toggle = sel.clone();
                    let s_24 = sel.clone();
                    let s_12 = sel.clone();
                    let s_6 = sel;
                    h_flex()
                        .gap_1()
                        .flex_wrap()
                        .child(editor_toggle_row(
                            "ed-grid-enable",
                            tools.grid_enabled,
                            move |cx| {
                                let target = s_toggle.as_deref().map(str::to_owned);
                                AppState::global(cx).update(cx, |state, cx| {
                                    state
                                        .commit_workspace_settings(|ws| {
                                            mutate_editor_target(target.as_deref(), ws, |t| {
                                                t.grid_enabled = !t.grid_enabled;
                                            });
                                        })
                                        .emit(cx);
                                });
                            },
                        ))
                        .child(
                            Button::new("ed-grid-24x12")
                                .xsmall()
                                .when(
                                    tools.grid_enabled
                                        && tools.grid.columns == 24
                                        && tools.grid.rows == 12,
                                    Button::primary,
                                )
                                .when(
                                    !(tools.grid_enabled
                                        && tools.grid.columns == 24
                                        && tools.grid.rows == 12),
                                    Button::outline,
                                )
                                .label(tr!("workspaces.tools.grid_small"))
                                .on_click(move |_, _, cx| {
                                    let target = s_24.as_deref().map(str::to_owned);
                                    AppState::global(cx).update(cx, |state, cx| {
                                        state
                                            .commit_workspace_settings(|ws| {
                                                mutate_editor_target(target.as_deref(), ws, |t| {
                                                    t.grid_enabled = true;
                                                    t.grid = GridSpec {
                                                        columns: 24,
                                                        rows: 12,
                                                        gap: t.grid.gap,
                                                    };
                                                });
                                            })
                                            .emit(cx);
                                    });
                                }),
                        )
                        .child(
                            Button::new("ed-grid-12x6")
                                .xsmall()
                                .when(
                                    tools.grid_enabled
                                        && tools.grid.columns == 12
                                        && tools.grid.rows == 6,
                                    Button::primary,
                                )
                                .when(
                                    !(tools.grid_enabled
                                        && tools.grid.columns == 12
                                        && tools.grid.rows == 6),
                                    Button::outline,
                                )
                                .label(tr!("workspaces.tools.grid_medium"))
                                .on_click(move |_, _, cx| {
                                    let target = s_12.as_deref().map(str::to_owned);
                                    AppState::global(cx).update(cx, |state, cx| {
                                        state
                                            .commit_workspace_settings(|ws| {
                                                mutate_editor_target(target.as_deref(), ws, |t| {
                                                    t.grid_enabled = true;
                                                    t.grid = GridSpec {
                                                        columns: 12,
                                                        rows: 6,
                                                        gap: t.grid.gap,
                                                    };
                                                });
                                            })
                                            .emit(cx);
                                    });
                                }),
                        )
                        .child(
                            Button::new("ed-grid-6x3")
                                .xsmall()
                                .when(
                                    tools.grid_enabled
                                        && tools.grid.columns == 6
                                        && tools.grid.rows == 3,
                                    Button::primary,
                                )
                                .when(
                                    !(tools.grid_enabled
                                        && tools.grid.columns == 6
                                        && tools.grid.rows == 3),
                                    Button::outline,
                                )
                                .label(tr!("workspaces.tools.grid_large"))
                                .on_click(move |_, _, cx| {
                                    let target = s_6.as_deref().map(str::to_owned);
                                    AppState::global(cx).update(cx, |state, cx| {
                                        state
                                            .commit_workspace_settings(|ws| {
                                                mutate_editor_target(target.as_deref(), ws, |t| {
                                                    t.grid_enabled = true;
                                                    t.grid = GridSpec {
                                                        columns: 6,
                                                        rows: 3,
                                                        gap: t.grid.gap,
                                                    };
                                                });
                                            })
                                            .emit(cx);
                                    });
                                }),
                        )
                }),
            )
            .description(tr!("settings.workspaces.editor_grid_desc")),
        )
        .item(SettingItem::new(
            tr!("workspaces.tools.columns"),
            SettingField::render(move |_, _, cx| {
                let sel = p_cols.read(cx).selected_editor_monitor.clone();
                let current = read_editor_target(
                    sel.as_deref(),
                    AppState::global(cx).read(cx).workspace_settings(),
                )
                .grid
                .columns;
                let s_dec = sel.clone();
                let s_inc = sel;
                stepper_control(
                    "ed-cols",
                    current.to_string(),
                    current > 1,
                    current < 64,
                    move |cx| {
                        let target = s_dec.as_deref().map(str::to_owned);
                        AppState::global(cx).update(cx, |state, cx| {
                            state
                                .commit_workspace_settings(|ws| {
                                    mutate_editor_target(target.as_deref(), ws, |t| {
                                        t.grid.columns = t.grid.columns.saturating_sub(1).max(1);
                                    });
                                })
                                .emit(cx);
                        });
                    },
                    move |cx| {
                        let target = s_inc.as_deref().map(str::to_owned);
                        AppState::global(cx).update(cx, |state, cx| {
                            state
                                .commit_workspace_settings(|ws| {
                                    mutate_editor_target(target.as_deref(), ws, |t| {
                                        t.grid.columns = (t.grid.columns + 1).min(64);
                                    });
                                })
                                .emit(cx);
                        });
                    },
                    cx,
                )
            }),
        ))
        .item(SettingItem::new(
            tr!("workspaces.tools.rows"),
            SettingField::render(move |_, _, cx| {
                let sel = p_rows.read(cx).selected_editor_monitor.clone();
                let current = read_editor_target(
                    sel.as_deref(),
                    AppState::global(cx).read(cx).workspace_settings(),
                )
                .grid
                .rows;
                let s_dec = sel.clone();
                let s_inc = sel;
                stepper_control(
                    "ed-rows",
                    current.to_string(),
                    current > 1,
                    current < 64,
                    move |cx| {
                        let target = s_dec.as_deref().map(str::to_owned);
                        AppState::global(cx).update(cx, |state, cx| {
                            state
                                .commit_workspace_settings(|ws| {
                                    mutate_editor_target(target.as_deref(), ws, |t| {
                                        t.grid.rows = t.grid.rows.saturating_sub(1).max(1);
                                    });
                                })
                                .emit(cx);
                        });
                    },
                    move |cx| {
                        let target = s_inc.as_deref().map(str::to_owned);
                        AppState::global(cx).update(cx, |state, cx| {
                            state
                                .commit_workspace_settings(|ws| {
                                    mutate_editor_target(target.as_deref(), ws, |t| {
                                        t.grid.rows = (t.grid.rows + 1).min(64);
                                    });
                                })
                                .emit(cx);
                        });
                    },
                    cx,
                )
            }),
        ))
        .item(SettingItem::new(
            tr!("workspaces.tools.show_grid_lines"),
            SettingField::render(move |_, _, cx| {
                let sel = p_lines.read(cx).selected_editor_monitor.clone();
                let on = read_editor_target(
                    sel.as_deref(),
                    AppState::global(cx).read(cx).workspace_settings(),
                )
                .show_grid_lines;
                editor_toggle_row("ed-grid-lines", on, move |cx| {
                    let target = sel.as_deref().map(str::to_owned);
                    AppState::global(cx).update(cx, |state, cx| {
                        state
                            .commit_workspace_settings(|ws| {
                                mutate_editor_target(target.as_deref(), ws, |t| {
                                    t.show_grid_lines = !t.show_grid_lines;
                                });
                            })
                            .emit(cx);
                    });
                })
            }),
        ))
        .item(SettingItem::new(
            tr!("workspaces.tools.magnet"),
            SettingField::render(move |_, _, cx| {
                let sel = p_mag.read(cx).selected_editor_monitor.clone();
                let on = read_editor_target(
                    sel.as_deref(),
                    AppState::global(cx).read(cx).workspace_settings(),
                )
                .magnet_enabled;
                editor_toggle_row("ed-magnet", on, move |cx| {
                    let target = sel.as_deref().map(str::to_owned);
                    AppState::global(cx).update(cx, |state, cx| {
                        state
                            .commit_workspace_settings(|ws| {
                                mutate_editor_target(target.as_deref(), ws, |t| {
                                    t.magnet_enabled = !t.magnet_enabled;
                                });
                            })
                            .emit(cx);
                    });
                })
            }),
        ))
        .item(SettingItem::new(
            tr!("workspaces.tools.magnet_threshold"),
            SettingField::render(move |_, _, cx| {
                let sel = p_mag_pt.read(cx).selected_editor_monitor.clone();
                let current = read_editor_target(
                    sel.as_deref(),
                    AppState::global(cx).read(cx).workspace_settings(),
                )
                .magnet_threshold_pt;
                let s_dec = sel.clone();
                let s_inc = sel;
                stepper_control(
                    "ed-mag-pt",
                    tr!("workspaces.common.points", value => current.to_string()).to_string(),
                    current > 2,
                    current < 24,
                    move |cx| {
                        let target = s_dec.as_deref().map(str::to_owned);
                        AppState::global(cx).update(cx, |state, cx| {
                            state
                                .commit_workspace_settings(|ws| {
                                    mutate_editor_target(target.as_deref(), ws, |t| {
                                        t.magnet_threshold_pt =
                                            t.magnet_threshold_pt.saturating_sub(2).max(2);
                                    });
                                })
                                .emit(cx);
                        });
                    },
                    move |cx| {
                        let target = s_inc.as_deref().map(str::to_owned);
                        AppState::global(cx).update(cx, |state, cx| {
                            state
                                .commit_workspace_settings(|ws| {
                                    mutate_editor_target(target.as_deref(), ws, |t| {
                                        t.magnet_threshold_pt = (t.magnet_threshold_pt + 2).min(24);
                                    });
                                })
                                .emit(cx);
                        });
                    },
                    cx,
                )
            }),
        ))
        .item(SettingItem::new(
            tr!("workspaces.tools.link"),
            SettingField::render(move |_, _, cx| {
                let sel = p_link.read(cx).selected_editor_monitor.clone();
                let on = read_editor_target(
                    sel.as_deref(),
                    AppState::global(cx).read(cx).workspace_settings(),
                )
                .link_enabled;
                editor_toggle_row("ed-link", on, move |cx| {
                    let target = sel.as_deref().map(str::to_owned);
                    AppState::global(cx).update(cx, |state, cx| {
                        state
                            .commit_workspace_settings(|ws| {
                                mutate_editor_target(target.as_deref(), ws, |t| {
                                    t.link_enabled = !t.link_enabled;
                                });
                            })
                            .emit(cx);
                    });
                })
            }),
        ))
        .item(SettingItem::new(
            tr!("workspaces.tools.overlap_lock"),
            SettingField::render(move |_, _, cx| {
                let sel = p_ovl.read(cx).selected_editor_monitor.clone();
                let on = read_editor_target(
                    sel.as_deref(),
                    AppState::global(cx).read(cx).workspace_settings(),
                )
                .overlap_lock;
                editor_toggle_row("ed-overlap", on, move |cx| {
                    let target = sel.as_deref().map(str::to_owned);
                    AppState::global(cx).update(cx, |state, cx| {
                        state
                            .commit_workspace_settings(|ws| {
                                mutate_editor_target(target.as_deref(), ws, |t| {
                                    t.overlap_lock = !t.overlap_lock;
                                });
                            })
                            .emit(cx);
                    });
                })
            }),
        ))
        .item(SettingItem::new(
            tr!("workspaces.tools.keep_inside"),
            SettingField::render(move |_, _, cx| {
                let sel = p_inside.read(cx).selected_editor_monitor.clone();
                let on = read_editor_target(
                    sel.as_deref(),
                    AppState::global(cx).read(cx).workspace_settings(),
                )
                .keep_inside;
                editor_toggle_row("ed-keep-inside", on, move |cx| {
                    let target = sel.as_deref().map(str::to_owned);
                    AppState::global(cx).update(cx, |state, cx| {
                        state
                            .commit_workspace_settings(|ws| {
                                mutate_editor_target(target.as_deref(), ws, |t| {
                                    t.keep_inside = !t.keep_inside;
                                });
                            })
                            .emit(cx);
                    });
                })
            }),
        ))
        .item(SettingItem::new(
            tr!("workspaces.tools.snap_to_zones"),
            SettingField::render(move |_, _, cx| {
                let sel = p_zones.read(cx).selected_editor_monitor.clone();
                let on = read_editor_target(
                    sel.as_deref(),
                    AppState::global(cx).read(cx).workspace_settings(),
                )
                .snap_to_zones;
                editor_toggle_row("ed-snap-zones", on, move |cx| {
                    let target = sel.as_deref().map(str::to_owned);
                    AppState::global(cx).update(cx, |state, cx| {
                        state
                            .commit_workspace_settings(|ws| {
                                mutate_editor_target(target.as_deref(), ws, |t| {
                                    t.snap_to_zones = !t.snap_to_zones;
                                });
                            })
                            .emit(cx);
                    });
                })
            }),
        ))
        .item(SettingItem::new(
            tr!("workspaces.tools.show_guides"),
            SettingField::render(move |_, _, cx| {
                let sel = p_guides.read(cx).selected_editor_monitor.clone();
                let on = read_editor_target(
                    sel.as_deref(),
                    AppState::global(cx).read(cx).workspace_settings(),
                )
                .show_guides;
                editor_toggle_row("ed-show-guides", on, move |cx| {
                    let target = sel.as_deref().map(str::to_owned);
                    AppState::global(cx).update(cx, |state, cx| {
                        state
                            .commit_workspace_settings(|ws| {
                                mutate_editor_target(target.as_deref(), ws, |t| {
                                    t.show_guides = !t.show_guides;
                                });
                            })
                            .emit(cx);
                    });
                })
            }),
        ))
}

fn window_gaps_group() -> SettingGroup {
    SettingGroup::new()
        .title(tr!("settings.workspaces.window_gaps_title"))
        .item(
            SettingItem::new(
                tr!("workspaces.tools.gap_inner"),
                SettingField::render(|_, _, cx| {
                    let current = AppState::global(cx)
                        .read(cx)
                        .workspace_settings()
                        .gaps
                        .inner_pt;
                    stepper_control(
                        "ws-global-gap-inner",
                        tr!("workspaces.common.points", value => current.to_string()).to_string(),
                        current > 0,
                        current < 64,
                        |cx| {
                            AppState::global(cx).update(cx, |state, cx| {
                                state
                                    .commit_workspace_settings(|ws| {
                                        ws.gaps.inner_pt = ws.gaps.inner_pt.saturating_sub(2);
                                    })
                                    .emit(cx);
                            });
                        },
                        |cx| {
                            AppState::global(cx).update(cx, |state, cx| {
                                state
                                    .commit_workspace_settings(|ws| {
                                        ws.gaps.inner_pt = (ws.gaps.inner_pt + 2).min(64);
                                    })
                                    .emit(cx);
                            });
                        },
                        cx,
                    )
                }),
            )
            .description(tr!("settings.workspaces.window_gaps_inner_desc")),
        )
        .item(
            SettingItem::new(
                tr!("workspaces.tools.gap_outer"),
                SettingField::render(|_, _, cx| {
                    let current = AppState::global(cx)
                        .read(cx)
                        .workspace_settings()
                        .gaps
                        .outer_pt;
                    stepper_control(
                        "ws-global-gap-outer",
                        tr!("workspaces.common.points", value => current.to_string()).to_string(),
                        current > 0,
                        current < 64,
                        |cx| {
                            AppState::global(cx).update(cx, |state, cx| {
                                state
                                    .commit_workspace_settings(|ws| {
                                        ws.gaps.outer_pt = ws.gaps.outer_pt.saturating_sub(2);
                                    })
                                    .emit(cx);
                            });
                        },
                        |cx| {
                            AppState::global(cx).update(cx, |state, cx| {
                                state
                                    .commit_workspace_settings(|ws| {
                                        ws.gaps.outer_pt = (ws.gaps.outer_pt + 2).min(64);
                                    })
                                    .emit(cx);
                            });
                        },
                        cx,
                    )
                }),
            )
            .description(tr!("settings.workspaces.window_gaps_outer_desc")),
        )
}

#[expect(
    clippy::too_many_lines,
    reason = "declares all Snap-on-Drag settings controls in one cohesive SettingGroup"
)]
fn snap_group() -> SettingGroup {
    SettingGroup::new()
        .title(tr!("settings.workspaces.snap_title"))
        .item(
            SettingItem::new(
                tr!("settings.workspaces.snap_enable"),
                SettingField::switch(
                    |cx| {
                        AppState::global(cx)
                            .read(cx)
                            .workspace_settings()
                            .snap
                            .enabled
                    },
                    |val, cx| {
                        AppState::global(cx).update(cx, |state, cx| {
                            state
                                .commit_workspace_settings(|ws| ws.snap.enabled = val)
                                .emit(cx);
                        });
                    },
                ),
            )
            .description(tr!("settings.workspaces.snap_enable_desc")),
        )
        .item(
            SettingItem::new(
                tr!("settings.workspaces.snap_modifier"),
                SettingField::render(|_, _, cx| modifier_picker(cx)),
            )
            .description(tr!("settings.workspaces.snap_modifier_desc")),
        )
        .item(
            SettingItem::new(
                tr!("settings.workspaces.snap_min_distance"),
                SettingField::render(|_, _, cx| {
                    let current = AppState::global(cx)
                        .read(cx)
                        .workspace_settings()
                        .snap
                        .minimum_drag_distance_px;
                    stepper_control(
                        "snap-dist",
                        tr!("workspaces.common.pixels", value => current.to_string()).to_string(),
                        current > 2,
                        current < 64,
                        |cx| {
                            AppState::global(cx).update(cx, |state, cx| {
                                state
                                    .commit_workspace_settings(|ws| {
                                        ws.snap.minimum_drag_distance_px = ws
                                            .snap
                                            .minimum_drag_distance_px
                                            .saturating_sub(2)
                                            .max(2);
                                    })
                                    .emit(cx);
                            });
                        },
                        |cx| {
                            AppState::global(cx).update(cx, |state, cx| {
                                state
                                    .commit_workspace_settings(|ws| {
                                        ws.snap.minimum_drag_distance_px =
                                            (ws.snap.minimum_drag_distance_px + 2).min(64);
                                    })
                                    .emit(cx);
                            });
                        },
                        cx,
                    )
                }),
            )
            .description(tr!("settings.workspaces.snap_min_distance_desc")),
        )
        .item(
            SettingItem::new(
                tr!("settings.workspaces.snap_debounce"),
                SettingField::render(|_, _, cx| {
                    let current = AppState::global(cx)
                        .read(cx)
                        .workspace_settings()
                        .snap
                        .debounce_ms;
                    stepper_control(
                        "snap-debounce",
                        tr!("workspaces.common.milliseconds", value => current.to_string())
                            .to_string(),
                        current > 0,
                        current < 500,
                        |cx| {
                            AppState::global(cx).update(cx, |state, cx| {
                                state
                                    .commit_workspace_settings(|ws| {
                                        ws.snap.debounce_ms =
                                            ws.snap.debounce_ms.saturating_sub(10);
                                    })
                                    .emit(cx);
                            });
                        },
                        |cx| {
                            AppState::global(cx).update(cx, |state, cx| {
                                state
                                    .commit_workspace_settings(|ws| {
                                        ws.snap.debounce_ms = (ws.snap.debounce_ms + 10).min(500);
                                    })
                                    .emit(cx);
                            });
                        },
                        cx,
                    )
                }),
            )
            .description(tr!("settings.workspaces.snap_debounce_desc")),
        )
        .item(
            SettingItem::new(
                tr!("settings.workspaces.snap_gap"),
                SettingField::render(|_, _, cx| {
                    let current = AppState::global(cx)
                        .read(cx)
                        .workspace_settings()
                        .snap
                        .gap_px;
                    stepper_control(
                        "snap-gap",
                        tr!("workspaces.common.pixels", value => current.to_string()).to_string(),
                        current > 0,
                        current < 32,
                        |cx| {
                            AppState::global(cx).update(cx, |state, cx| {
                                state
                                    .commit_workspace_settings(|ws| {
                                        ws.snap.gap_px = ws.snap.gap_px.saturating_sub(2);
                                    })
                                    .emit(cx);
                            });
                        },
                        |cx| {
                            AppState::global(cx).update(cx, |state, cx| {
                                state
                                    .commit_workspace_settings(|ws| {
                                        ws.snap.gap_px = (ws.snap.gap_px + 2).min(32);
                                    })
                                    .emit(cx);
                            });
                        },
                        cx,
                    )
                }),
            )
            .description(tr!("settings.workspaces.snap_gap_desc")),
        )
}

fn restore_group() -> SettingGroup {
    SettingGroup::new()
        .title(tr!("settings.workspaces.capture_title"))
        .item(
            SettingItem::new(
                tr!("settings.workspaces.capture_add_desktops"),
                SettingField::switch(
                    |cx| {
                        AppState::global(cx)
                            .read(cx)
                            .workspace_settings()
                            .add_missing_desktops
                    },
                    |val, cx| {
                        AppState::global(cx).update(cx, |state, cx| {
                            state
                                .commit_workspace_settings(|ws| {
                                    ws.add_missing_desktops = val;
                                })
                                .emit(cx);
                        });
                    },
                ),
            )
            .description(tr!("settings.workspaces.capture_add_desktops_desc")),
        )
        .item(
            SettingItem::new(
                tr!("settings.workspaces.capture_tab_urls"),
                SettingField::switch(
                    |cx| {
                        AppState::global(cx)
                            .read(cx)
                            .workspace_settings()
                            .capture_browser_tabs
                    },
                    |val, cx| {
                        AppState::global(cx).update(cx, |state, cx| {
                            state
                                .commit_workspace_settings(|ws| {
                                    ws.capture_browser_tabs = val;
                                })
                                .emit(cx);
                        });
                    },
                ),
            )
            .description(tr!("settings.workspaces.capture_tab_urls_desc")),
        )
        .item(
            SettingItem::new(
                tr!("settings.workspaces.capture_overlay_page"),
                SettingField::switch(
                    |cx| {
                        AppState::global(cx)
                            .read(cx)
                            .workspace_settings()
                            .switcher_page
                    },
                    |val, cx| {
                        AppState::global(cx).update(cx, |state, cx| {
                            state
                                .commit_workspace_settings(|ws| {
                                    ws.switcher_page = val;
                                })
                                .emit(cx);
                        });
                    },
                ),
            )
            .description(tr!("settings.workspaces.capture_overlay_page_desc")),
        )
}

fn spaces_group() -> SettingGroup {
    SettingGroup::new()
        .title(tr!("settings.workspaces.spaces_title"))
        .item(
            SettingItem::new(
                tr!("settings.workspaces.spaces_watch"),
                SettingField::switch(
                    |cx| {
                        AppState::global(cx)
                            .read(cx)
                            .workspace_settings()
                            .space_guard
                            .watch_enabled
                    },
                    |val, cx| {
                        AppState::global(cx).update(cx, |state, cx| {
                            state
                                .commit_workspace_settings(|ws| {
                                    ws.space_guard.watch_enabled = val;
                                })
                                .emit(cx);
                        });
                    },
                ),
            )
            .description(tr!("settings.workspaces.spaces_watch_desc")),
        )
        .item(
            SettingItem::new(
                tr!("settings.workspaces.spaces_repair"),
                SettingField::switch(
                    |cx| {
                        AppState::global(cx)
                            .read(cx)
                            .workspace_settings()
                            .space_guard
                            .auto_fix
                    },
                    |val, cx| {
                        AppState::global(cx).update(cx, |state, cx| {
                            state
                                .commit_workspace_settings(|ws| {
                                    ws.space_guard.auto_fix = val;
                                })
                                .emit(cx);
                        });
                    },
                ),
            )
            .description(tr!("settings.workspaces.spaces_repair_desc")),
        )
}

fn auto_profile_group() -> SettingGroup {
    SettingGroup::new()
        .title(tr!("settings.workspaces.auto_title"))
        .item(
            SettingItem::new(
                tr!("settings.workspaces.auto_enable"),
                SettingField::switch(
                    |cx| {
                        AppState::global(cx)
                            .read(cx)
                            .workspace_settings()
                            .auto_profile
                            .enabled
                    },
                    |val, cx| {
                        AppState::global(cx).update(cx, |state, cx| {
                            state
                                .commit_workspace_settings(|ws| ws.auto_profile.enabled = val)
                                .emit(cx);
                        });
                    },
                ),
            )
            .description(tr!("settings.workspaces.auto_enable_desc")),
        )
        .item(
            SettingItem::new(
                tr!("settings.workspaces.auto_on_monitor"),
                SettingField::switch(
                    |cx| {
                        AppState::global(cx)
                            .read(cx)
                            .workspace_settings()
                            .auto_profile
                            .on_monitor_change
                    },
                    |val, cx| {
                        AppState::global(cx).update(cx, |state, cx| {
                            state
                                .commit_workspace_settings(|ws| {
                                    ws.auto_profile.on_monitor_change = val;
                                })
                                .emit(cx);
                        });
                    },
                ),
            )
            .description(tr!("settings.workspaces.auto_on_monitor_desc")),
        )
        .item(
            SettingItem::new(
                tr!("settings.workspaces.auto_delay"),
                SettingField::render(|_, _, cx| {
                    let current = AppState::global(cx)
                        .read(cx)
                        .workspace_settings()
                        .auto_profile
                        .delay_seconds;
                    stepper_control(
                        "auto-profile-delay",
                        tr!("workspaces.common.seconds", value => current.to_string()).to_string(),
                        current > 0,
                        current < 30,
                        |cx| {
                            AppState::global(cx).update(cx, |state, cx| {
                                state
                                    .commit_workspace_settings(|ws| {
                                        ws.auto_profile.delay_seconds =
                                            ws.auto_profile.delay_seconds.saturating_sub(2);
                                    })
                                    .emit(cx);
                            });
                        },
                        |cx| {
                            AppState::global(cx).update(cx, |state, cx| {
                                state
                                    .commit_workspace_settings(|ws| {
                                        ws.auto_profile.delay_seconds =
                                            (ws.auto_profile.delay_seconds + 2).min(30);
                                    })
                                    .emit(cx);
                            });
                        },
                        cx,
                    )
                }),
            )
            .description(tr!("settings.workspaces.auto_delay_desc")),
        )
        .item(auto_profile::cooldown_item())
        .item(auto_profile::mappings_item())
}

fn virtual_workspaces_group() -> SettingGroup {
    SettingGroup::new()
        .title(tr!("settings.workspaces.vw_title"))
        .item(
            SettingItem::new(
                tr!("settings.workspaces.vw_enable"),
                SettingField::switch(
                    |cx| {
                        AppState::global(cx)
                            .read(cx)
                            .workspace_settings()
                            .virtual_workspaces
                            .enabled
                    },
                    |val, cx| {
                        AppState::global(cx).update(cx, |state, cx| {
                            state
                                .commit_workspace_settings(|ws| {
                                    ws.virtual_workspaces.enabled = val;
                                })
                                .emit(cx);
                        });
                    },
                ),
            )
            .description(tr!("settings.workspaces.vw_enable_desc")),
        )
        .item(
            SettingItem::new(
                tr!("settings.workspaces.vw_natural"),
                SettingField::switch(
                    |cx| {
                        AppState::global(cx)
                            .read(cx)
                            .workspace_settings()
                            .virtual_workspaces
                            .natural_swipe
                    },
                    |val, cx| {
                        AppState::global(cx).update(cx, |state, cx| {
                            state
                                .commit_workspace_settings(|ws| {
                                    ws.virtual_workspaces.natural_swipe = val;
                                })
                                .emit(cx);
                        });
                    },
                ),
            )
            .description(tr!("settings.workspaces.vw_natural_desc")),
        )
        .item(
            SettingItem::new(
                tr!("settings.workspaces.vw_follow"),
                SettingField::switch(
                    |cx| {
                        AppState::global(cx)
                            .read(cx)
                            .workspace_settings()
                            .virtual_workspaces
                            .follow_app_switch
                    },
                    |val, cx| {
                        AppState::global(cx).update(cx, |state, cx| {
                            state
                                .commit_workspace_settings(|ws| {
                                    ws.virtual_workspaces.follow_app_switch = val;
                                })
                                .emit(cx);
                        });
                    },
                ),
            )
            .description(tr!("settings.workspaces.vw_follow_desc")),
        )
}

fn hotkeys_group(panel: Entity<WorkspacesSettingsPanel>) -> SettingGroup {
    SettingGroup::new()
        .title(tr!("settings.workspaces.hotkeys_title"))
        .item(
            SettingItem::new(
                tr!("settings.workspaces.hotkeys_global"),
                SettingField::render(move |_, _, cx| hotkeys_panel(&panel, cx)),
            )
            .description(tr!("settings.workspaces.hotkeys_desc"))
            .layout(Axis::Vertical),
        )
}

fn mcp_group() -> SettingGroup {
    SettingGroup::new()
        .title(tr!("settings.workspaces.mcp_title"))
        .item(
            SettingItem::new(
                tr!("settings.workspaces.mcp_command"),
                SettingField::render(|_, _, cx| {
                    let pal = crate::ui::theme::palette(cx);
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .px_2p5()
                                .py_1()
                                .rounded(px(6.0))
                                .bg(pal.page)
                                .border_1()
                                .border_color(pal.border)
                                .text_caption()
                                .child("openlogi mcp"),
                        )
                        .child(
                            Button::new("ws-copy-mcp")
                                .outline()
                                .xsmall()
                                .label(tr!("settings.workspaces.copy"))
                                .on_click(|_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        "openlogi mcp".to_owned(),
                                    ));
                                }),
                        )
                }),
            )
            .description(tr!("settings.workspaces.mcp_desc")),
        )
}

fn diagnostics_group() -> SettingGroup {
    SettingGroup::new()
        .title(tr!("settings.workspaces.debug_title"))
        .item(
            SettingItem::new(
                tr!("settings.workspaces.debug_mode"),
                SettingField::switch(
                    |cx| {
                        AppState::global(cx)
                            .read(cx)
                            .workspace_settings()
                            .debug
                            .debug_mode
                    },
                    |val, cx| {
                        AppState::global(cx).update(cx, |state, cx| {
                            state
                                .commit_workspace_settings(|ws| {
                                    ws.debug.debug_mode = val;
                                })
                                .emit(cx);
                        });
                    },
                ),
            )
            .description(tr!("settings.workspaces.debug_mode_desc")),
        )
        .item(
            SettingItem::new(
                tr!("settings.workspaces.debug_verbose"),
                SettingField::switch(
                    |cx| {
                        AppState::global(cx)
                            .read(cx)
                            .workspace_settings()
                            .debug
                            .debug_log_enabled
                    },
                    |val, cx| {
                        AppState::global(cx).update(cx, |state, cx| {
                            state
                                .commit_workspace_settings(|ws| {
                                    ws.debug.debug_log_enabled = val;
                                })
                                .emit(cx);
                        });
                    },
                ),
            )
            .description(tr!("settings.workspaces.debug_verbose_desc")),
        )
}

fn modifier_picker(cx: &mut App) -> gpui::Div {
    let current = AppState::global(cx)
        .read(cx)
        .workspace_settings()
        .snap
        .modifier;
    let mut row = h_flex().gap_1();
    for (idx, modifier) in SnapModifier::ALL.into_iter().enumerate() {
        let active = modifier == current;
        let label = match modifier {
            SnapModifier::Option => tr!("settings.workspaces.mod_option"),
            SnapModifier::Control => tr!("settings.workspaces.mod_control"),
            SnapModifier::Command => tr!("settings.workspaces.mod_command"),
            SnapModifier::Shift => tr!("settings.workspaces.mod_shift"),
        };
        row = row.child(
            Button::new(("ws-mod", idx))
                .xsmall()
                .label(label)
                .when(active, Button::primary)
                .when(!active, Button::outline)
                .on_click(move |_, _, cx| {
                    AppState::global(cx).update(cx, |state, cx| {
                        state
                            .commit_workspace_settings(|ws| ws.snap.modifier = modifier)
                            .emit(cx);
                    });
                }),
        );
    }
    row
}

fn stepper_control(
    id_prefix: &'static str,
    value_label: String,
    can_dec: bool,
    can_inc: bool,
    on_dec: impl Fn(&mut App) + 'static,
    on_inc: impl Fn(&mut App) + 'static,
    cx: &mut App,
) -> gpui::Div {
    let pal = crate::ui::theme::palette(cx);
    h_flex()
        .gap_1p5()
        .items_center()
        .child(
            Button::new((id_prefix, 0usize))
                .outline()
                .xsmall()
                .label("-")
                .disabled(!can_dec)
                .on_click(move |_, _, cx| on_dec(cx)),
        )
        .child(
            div()
                .min_w(px(54.0))
                .text_center()
                .text_caption()
                .text_color(pal.text_primary)
                .child(value_label),
        )
        .child(
            Button::new((id_prefix, 1usize))
                .outline()
                .xsmall()
                .label("+")
                .disabled(!can_inc)
                .on_click(move |_, _, cx| on_inc(cx)),
        )
}

#[expect(
    clippy::too_many_lines,
    reason = "renders the interactive workspace global-shortcut table in one panel"
)]
fn hotkeys_panel(panel: &Entity<WorkspacesSettingsPanel>, cx: &mut App) -> gpui::Div {
    let pal = crate::ui::theme::palette(cx);
    let hotkeys = AppState::global(cx)
        .read(cx)
        .workspace_settings()
        .hotkeys
        .clone();
    let panel_state = panel.read(cx);
    let focus = panel_state.hotkey_focus.clone();
    let recording_slot = panel_state
        .recorder
        .is_some()
        .then_some(panel_state.recording_slot)
        .flatten();
    let conflict = panel_state.conflict_notice.clone();
    let hotkey_errors = panel_state.hotkey_errors.clone();

    let mut slots = vec![
        WorkspaceHotkeySlot::WindowSize(WindowSizeDirection::Left),
        WorkspaceHotkeySlot::WindowSize(WindowSizeDirection::Right),
        WorkspaceHotkeySlot::WindowSize(WindowSizeDirection::Top),
        WorkspaceHotkeySlot::WindowSize(WindowSizeDirection::Bottom),
        WorkspaceHotkeySlot::WindowSize(WindowSizeDirection::Center),
        WorkspaceHotkeySlot::MoveDisplay(DisplayDirection::Next),
        WorkspaceHotkeySlot::MoveDisplay(DisplayDirection::Previous),
        WorkspaceHotkeySlot::SnapZone(1),
        WorkspaceHotkeySlot::SnapZone(2),
        WorkspaceHotkeySlot::SnapZone(3),
        WorkspaceHotkeySlot::SnapZone(4),
        WorkspaceHotkeySlot::WorkspaceNext,
        WorkspaceHotkeySlot::WorkspacePrevious,
        WorkspaceHotkeySlot::ArrangeHud,
        WorkspaceHotkeySlot::UndoLiveChange,
    ];
    for &bound in hotkeys.keys() {
        if !slots.contains(&bound) {
            slots.push(bound);
        }
    }

    let mut col = v_flex().w_full().gap_2().track_focus(&focus).child(
        h_flex()
            .gap_2()
            .child(
                Button::new("ws-hk-defaults")
                    .outline()
                    .xsmall()
                    .label(tr!("settings.workspaces.hotkeys_load_defaults"))
                    .on_click(|_, _, cx| {
                        AppState::global(cx).update(cx, |state, cx| {
                            state
                                .commit_workspace_settings(|ws| {
                                    apply_recommended_hotkeys(&mut ws.hotkeys);
                                })
                                .emit(cx);
                        });
                    }),
            )
            .child(
                Button::new("ws-hk-clear")
                    .ghost()
                    .xsmall()
                    .label(tr!("settings.workspaces.hotkeys_clear_all"))
                    .disabled(hotkeys.is_empty())
                    .on_click(|_, _, cx| {
                        AppState::global(cx).update(cx, |state, cx| {
                            state
                                .commit_workspace_settings(|ws| ws.hotkeys.clear())
                                .emit(cx);
                        });
                    }),
            ),
    );

    if let Some(owner) = conflict {
        col = col.child(
            div()
                .text_caption()
                .text_color(rgba(0xf59e_0bff))
                .child(tr!("settings.workspaces.hotkey_conflict", owner => owner)),
        );
    }

    let mut list = v_flex()
        .w_full()
        .gap_1()
        .p_2()
        .rounded(px(8.0))
        .bg(pal.page)
        .border_1()
        .border_color(pal.border);

    for (idx, slot) in slots.into_iter().enumerate() {
        let combo = hotkeys.get(&slot).cloned();
        let is_recording = recording_slot == Some(slot);
        let label: SharedString = if is_recording {
            tr!("clipboard.hotkey_recording")
        } else if let Some(c) = &combo {
            SharedString::from(c.rendered_label())
        } else {
            tr!("settings.workspaces.hotkey_not_set")
        };
        let os_error = hotkey_errors
            .iter()
            .find(|e| e.target == WorkspaceHotkeyTarget::Slot(slot))
            .map(|e| e.message.clone());
        let record_panel = panel.clone();

        list = list.child(
            v_flex()
                .w_full()
                .gap_0p5()
                .py_0p5()
                .child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_caption()
                                .text_color(pal.text_primary)
                                .child(slot_label(slot)),
                        )
                        .child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .child(
                                    div()
                                        .px_2()
                                        .py_0p5()
                                        .rounded(px(4.0))
                                        .bg(pal.control)
                                        .text_caption()
                                        .text_color(if combo.is_some() || is_recording {
                                            pal.text_primary
                                        } else {
                                            pal.text_muted
                                        })
                                        .child(label),
                                )
                                .child(
                                    Button::new(("ws-hk-rec", idx))
                                        .outline()
                                        .xsmall()
                                        .label(tr!("actions.record_shortcut"))
                                        .on_click(move |_, window, cx| {
                                            record_panel.update(cx, |p, cx| {
                                                p.start_recording(slot, window, cx);
                                            });
                                        }),
                                )
                                .when(combo.is_some(), |r| {
                                    r.child(
                                        Button::new(("ws-hk-rm", idx))
                                            .ghost()
                                            .xsmall()
                                            .label(tr!("settings.workspaces.hotkey_clear"))
                                            .on_click(move |_, _, cx| {
                                                AppState::global(cx).update(cx, |state, cx| {
                                                    state
                                                        .commit_workspace_settings(|ws| {
                                                            ws.hotkeys.remove(&slot);
                                                        })
                                                        .emit(cx);
                                                });
                                            }),
                                    )
                                }),
                        ),
                )
                .when_some(os_error, |r, detail| {
                    r.child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgba(0xef44_44ff))
                            .child(tr!("settings.workspaces.hotkey_os_error", detail => detail)),
                    )
                }),
        );
    }
    col = col.child(list);

    col
}

fn slot_label(slot: WorkspaceHotkeySlot) -> String {
    match slot {
        WorkspaceHotkeySlot::WorkspaceNext => tr!("settings.workspaces.slot_next").to_string(),
        WorkspaceHotkeySlot::WorkspacePrevious => {
            tr!("settings.workspaces.slot_previous").to_string()
        }
        WorkspaceHotkeySlot::WorkspaceIndex(n) => {
            tr!("settings.workspaces.slot_workspace", number => n.to_string()).to_string()
        }
        WorkspaceHotkeySlot::SnapZone(n) => {
            tr!("settings.workspaces.slot_snap_zone", number => n.to_string()).to_string()
        }
        WorkspaceHotkeySlot::WindowSize(dir) => match dir {
            WindowSizeDirection::Left => tr!("settings.workspaces.size_left").to_string(),
            WindowSizeDirection::Right => tr!("settings.workspaces.size_right").to_string(),
            WindowSizeDirection::Top => tr!("settings.workspaces.size_top").to_string(),
            WindowSizeDirection::Bottom => tr!("settings.workspaces.size_bottom").to_string(),
            WindowSizeDirection::Center => tr!("settings.workspaces.size_center").to_string(),
        },
        WorkspaceHotkeySlot::MoveDisplay(dir) => match dir {
            DisplayDirection::Next => tr!("settings.workspaces.display_next").to_string(),
            DisplayDirection::Previous => tr!("settings.workspaces.display_previous").to_string(),
        },
        WorkspaceHotkeySlot::ArrangeHud => tr!("settings.workspaces.slot_arrange_hud").to_string(),
        WorkspaceHotkeySlot::UndoLiveChange => {
            tr!("settings.workspaces.slot_undo_live").to_string()
        }
    }
}

fn apply_recommended_hotkeys(map: &mut std::collections::BTreeMap<WorkspaceHotkeySlot, KeyCombo>) {
    let presets = [
        (
            WorkspaceHotkeySlot::WindowSize(WindowSizeDirection::Left),
            "Ctrl+Alt+Left",
        ),
        (
            WorkspaceHotkeySlot::WindowSize(WindowSizeDirection::Right),
            "Ctrl+Alt+Right",
        ),
        (
            WorkspaceHotkeySlot::WindowSize(WindowSizeDirection::Top),
            "Ctrl+Alt+Up",
        ),
        (
            WorkspaceHotkeySlot::WindowSize(WindowSizeDirection::Bottom),
            "Ctrl+Alt+Down",
        ),
        (
            WorkspaceHotkeySlot::WindowSize(WindowSizeDirection::Center),
            "Ctrl+Alt+C",
        ),
        (
            WorkspaceHotkeySlot::MoveDisplay(DisplayDirection::Next),
            "Ctrl+Alt+Cmd+Right",
        ),
        (
            WorkspaceHotkeySlot::MoveDisplay(DisplayDirection::Previous),
            "Ctrl+Alt+Cmd+Left",
        ),
        (WorkspaceHotkeySlot::SnapZone(1), "Ctrl+Alt+1"),
        (WorkspaceHotkeySlot::SnapZone(2), "Ctrl+Alt+2"),
        (WorkspaceHotkeySlot::SnapZone(3), "Ctrl+Alt+3"),
        (WorkspaceHotkeySlot::SnapZone(4), "Ctrl+Alt+4"),
    ];
    for (slot, chord) in presets {
        if let Ok(combo) = chord.parse::<KeyCombo>() {
            map.insert(slot, combo);
        }
    }
}
