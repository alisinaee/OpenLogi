//! Native Workspaces & Window Management settings page (`AppSettings::workspaces`).

mod auto_profile;
mod pins;

use openlogi_core::binding::KeyCombo;
use openlogi_core::workspaces::{
    DisplayDirection, SnapModifier, WindowSizeDirection, WorkspaceHotkeySlot,
};
use openlogi_workspaces_core::rules::check_shortcut_conflict;
use openlogi_workspaces_core::wire::{WorkspaceHotkeyError, WorkspaceHotkeyTarget};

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
    conflict_notice: Option<String>,
    hotkey_errors: Vec<WorkspaceHotkeyError>,
    profile_hotkeys: Vec<(String, KeyCombo)>,
}

impl WorkspacesSettingsPanel {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        let state_entity = AppState::global(cx);
        let mut last_hotkeys = state_entity
            .read(cx)
            .workspace_settings()
            .hotkeys
            .clone();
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
            conflict_notice: None,
            hotkey_errors: Vec::new(),
            profile_hotkeys: Vec::new(),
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
        self.recording_slot = Some(slot);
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
        if let (Some(slot), Recording::Chord(combo)) = (slot, recording) {
            let mut existing = self.profile_hotkeys.clone();
            let clip = AppState::try_read(cx).and_then(|s| s.clipboard_settings().hotkey.clone());
            if let Some(state) = AppState::try_read(cx) {
                for (&other_slot, other_combo) in &state.workspace_settings().hotkeys {
                    if other_slot != slot {
                        existing.push((slot_label(other_slot), other_combo.clone()));
                    }
                }
            }
            self.conflict_notice =
                check_shortcut_conflict(&combo, &existing, clip.as_ref()).map(|c| c.conflict_with);
            AppState::global(cx).update(cx, |state, cx| {
                state
                    .commit_workspace_settings(|ws| {
                        ws.hotkeys.insert(slot, combo);
                    })
                    .emit(cx);
            });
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
        .group(restore_group())
        .group(spaces_group())
        .group(auto_profile_group())
        .group(pins::pins_group())
        .group(virtual_workspaces_group())
        .group(hotkeys_group(panel))
        .group(mcp_group())
        .group(diagnostics_group())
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
