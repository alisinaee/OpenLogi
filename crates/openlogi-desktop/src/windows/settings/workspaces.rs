//! Native Workspaces & Window Management settings page (`AppSettings::workspaces`).

mod auto_profile;
mod pins;

use openlogi_core::binding::KeyCombo;
use openlogi_core::workspaces::{
    DisplayDirection, SnapModifier, WindowSizeDirection, WorkspaceHotkeySlot,
};

use super::{
    App, AppState, Axis, Button, ButtonVariants as _, ClipboardItem, Disableable as _, IconName,
    ParentElement, SettingField, SettingGroup, SettingItem, SettingPage, Sizable as _, Styled, div,
    h_flex, v_flex,
};
use crate::ui::theme::Typography as _;
use gpui::prelude::FluentBuilder as _;
use gpui::px;

pub(super) fn workspaces_page() -> SettingPage {
    SettingPage::new(tr!("nav.workspaces"))
        .icon(IconName::LayoutDashboard)
        .description(
            "Configure Snap-on-Drag zones, profile capture and restore, Space Guard, Virtual Workspaces, hotkeys, and MCP access.",
        )
        .group(snap_group())
        .group(restore_group())
        .group(spaces_group())
        .group(auto_profile_group())
        .group(pins::pins_group())
        .group(virtual_workspaces_group())
        .group(hotkeys_group())
        .group(mcp_group())
        .group(diagnostics_group())
}

#[expect(
    clippy::too_many_lines,
    reason = "declares all Snap-on-Drag settings controls in one cohesive SettingGroup"
)]
fn snap_group() -> SettingGroup {
    SettingGroup::new()
        .title("Snap-on-Drag")
        .item(
            SettingItem::new(
                "Enable Snap-on-Drag",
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
            .description("Hold the modifier key while dragging a window to reveal Snap Zones."),
        )
        .item(
            SettingItem::new(
                "Activation modifier",
                SettingField::render(|_, _, cx| modifier_picker(cx)),
            )
            .description("Modifier key held during a drag to show zone targets."),
        )
        .item(
            SettingItem::new(
                "Minimum drag distance",
                SettingField::render(|_, _, cx| {
                    let current = AppState::global(cx)
                        .read(cx)
                        .workspace_settings()
                        .snap
                        .minimum_drag_distance_px;
                    stepper_control(
                        "snap-dist",
                        format!("{current} px"),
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
            .description("Pointer travel required before a drag activates the snap overlay."),
        )
        .item(
            SettingItem::new(
                "Highlight debounce",
                SettingField::render(|_, _, cx| {
                    let current = AppState::global(cx)
                        .read(cx)
                        .workspace_settings()
                        .snap
                        .debounce_ms;
                    stepper_control(
                        "snap-debounce",
                        format!("{current} ms"),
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
            .description("Dwell time before switching the active zone highlight."),
        )
        .item(
            SettingItem::new(
                "Window gap",
                SettingField::render(|_, _, cx| {
                    let current = AppState::global(cx)
                        .read(cx)
                        .workspace_settings()
                        .snap
                        .gap_px;
                    stepper_control(
                        "snap-gap",
                        format!("{current} px"),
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
            .description("Padding between snapped windows and display edges."),
        )
}

fn restore_group() -> SettingGroup {
    SettingGroup::new()
        .title("Profile Capture & Restore")
        .item(
            SettingItem::new(
                "Add missing Desktops during restore",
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
            .description(
                "Automatically create missing macOS Desktops via Mission Control (capped at 8 per restore).",
            ),
        )
        .item(
            SettingItem::new(
                "Capture browser tab URLs",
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
            .description(
                "Opt-in Safari and Chrome tab URL capture during workspace snapshots.",
            ),
        )
        .item(
            SettingItem::new(
                "Show Workspaces page in Overlay",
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
            .description(
                "Add a dedicated Workspaces page to the Overlay for one-click profile restore and capture.",
            ),
        )
}

fn spaces_group() -> SettingGroup {
    SettingGroup::new()
        .title("Spaces & Space Guard")
        .item(
            SettingItem::new(
                "Watch for Space order drift",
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
            .description("Monitor macOS Desktop ordering and alert when displays reorder Spaces."),
        )
        .item(
            SettingItem::new(
                "Auto-repair Space drift",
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
            .description("Automatically restore saved Desktop ordering when drift is confirmed."),
        )
}

fn auto_profile_group() -> SettingGroup {
    SettingGroup::new()
        .title("Auto Profile")
        .item(
            SettingItem::new(
                "Enable Auto Profile",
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
            .description("Restore a mapped Workspace profile automatically when conditions match."),
        )
        .item(
            SettingItem::new(
                "Restore on monitor change",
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
            .description("Check the monitor set when displays are connected or disconnected."),
        )
        .item(
            SettingItem::new(
                "Stable delay",
                SettingField::render(|_, _, cx| {
                    let current = AppState::global(cx)
                        .read(cx)
                        .workspace_settings()
                        .auto_profile
                        .delay_seconds;
                    stepper_control(
                        "auto-profile-delay",
                        format!("{current} s"),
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
            .description("How long a changed monitor set must stay stable before restoring."),
        )
        .item(auto_profile::cooldown_item())
        .item(auto_profile::mappings_item())
}

fn virtual_workspaces_group() -> SettingGroup {
    SettingGroup::new()
        .title("Virtual Workspaces")
        .item(
            SettingItem::new(
                "Enable Virtual Workspaces",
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
            .description(
                "Instant hide/corner-park workspace switching with automatic crash recovery on startup.",
            ),
        )
        .item(
            SettingItem::new(
                "Natural trackpad swipe",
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
            .description("Match macOS natural scrolling direction when swiping between workspaces."),
        )
        .item(
            SettingItem::new(
                "Follow app switch",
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
            .description("Automatically switch to the workspace owning a newly focused application."),
        )
}

fn hotkeys_group() -> SettingGroup {
    SettingGroup::new().title("Workspace Hotkeys").item(
        SettingItem::new(
            "Global window & workspace shortcuts",
            SettingField::render(|_, _, cx| hotkeys_panel(cx)),
        )
        .description(
            "Bind keyboard shortcuts for Snap Zones, cyclic window sizing, display moves, and Virtual Workspaces.",
        )
        .layout(Axis::Vertical),
    )
}

fn mcp_group() -> SettingGroup {
    SettingGroup::new().title("AI Agent & MCP Server").item(
        SettingItem::new(
            "Local MCP server command",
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
                            .label("Copy")
                            .on_click(|_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    "openlogi mcp".to_owned(),
                                ));
                            }),
                    )
            }),
        )
        .description(
            "Exposes workspace profiles, Spaces, snap, and restore tools over stdio JSON-RPC 2.0 (mutating calls require confirm: true).",
        ),
    )
}

fn diagnostics_group() -> SettingGroup {
    SettingGroup::new()
        .title("Diagnostics & Debug")
        .item(
            SettingItem::new(
                "Workspace Debug Mode",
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
            .description("Expose the live Workspace debug scenario runner in Diagnostics."),
        )
        .item(
            SettingItem::new(
                "Verbose workspace engine log",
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
            .description("Write detailed AX and SkyLight restore diagnostics to the local log."),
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
            SnapModifier::Option => "Option",
            SnapModifier::Control => "Control",
            SnapModifier::Command => "Command",
            SnapModifier::Shift => "Shift",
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
fn hotkeys_panel(cx: &mut App) -> gpui::Div {
    let pal = crate::ui::theme::palette(cx);
    let hotkeys = AppState::global(cx)
        .read(cx)
        .workspace_settings()
        .hotkeys
        .clone();

    let mut col = v_flex().w_full().gap_2().child(
        h_flex()
            .gap_2()
            .child(
                Button::new("ws-hk-defaults")
                    .outline()
                    .xsmall()
                    .label("Load Recommended Defaults")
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
                    .label("Clear All")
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

    if hotkeys.is_empty() {
        col = col.child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child("No workspace hotkeys configured yet. Load recommended defaults or bind actions to mouse buttons in the Devices tab."),
        );
    } else {
        let mut list = v_flex()
            .w_full()
            .gap_1()
            .p_2()
            .rounded(px(8.0))
            .bg(pal.page)
            .border_1()
            .border_color(pal.border);

        for (idx, (slot, combo)) in hotkeys.into_iter().enumerate() {
            list = list.child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .py_0p5()
                    .child(
                        div()
                            .text_caption()
                            .text_color(pal.text_primary)
                            .child(slot_label(slot)),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .bg(pal.control)
                                    .text_caption()
                                    .child(format_combo(&combo)),
                            )
                            .child(
                                Button::new(("ws-hk-rm", idx))
                                    .ghost()
                                    .xsmall()
                                    .label("×")
                                    .on_click(move |_, _, cx| {
                                        AppState::global(cx).update(cx, |state, cx| {
                                            state
                                                .commit_workspace_settings(|ws| {
                                                    ws.hotkeys.remove(&slot);
                                                })
                                                .emit(cx);
                                        });
                                    }),
                            ),
                    ),
            );
        }
        col = col.child(list);
    }

    col
}

fn slot_label(slot: WorkspaceHotkeySlot) -> String {
    match slot {
        WorkspaceHotkeySlot::WorkspaceNext => "Next Virtual Workspace".to_owned(),
        WorkspaceHotkeySlot::WorkspacePrevious => "Previous Virtual Workspace".to_owned(),
        WorkspaceHotkeySlot::WorkspaceIndex(n) => format!("Virtual Workspace {n}"),
        WorkspaceHotkeySlot::SnapZone(n) => format!("Snap Window to Zone {n}"),
        WorkspaceHotkeySlot::WindowSize(dir) => match dir {
            WindowSizeDirection::Left => "Size Cycle Left (½ → ⅔ → ⅓)".to_owned(),
            WindowSizeDirection::Right => "Size Cycle Right (½ → ⅔ → ⅓)".to_owned(),
            WindowSizeDirection::Top => "Size Cycle Top".to_owned(),
            WindowSizeDirection::Bottom => "Size Cycle Bottom".to_owned(),
            WindowSizeDirection::Center => "Size Cycle Center".to_owned(),
        },
        WorkspaceHotkeySlot::MoveDisplay(dir) => match dir {
            DisplayDirection::Next => "Move Window to Next Display".to_owned(),
            DisplayDirection::Previous => "Move Window to Previous Display".to_owned(),
        },
    }
}

fn format_combo(combo: &KeyCombo) -> String {
    match combo.rendered_modifiers() {
        Some(mods) => format!("{mods}+{}", combo.rendered_key()),
        None => combo.rendered_key(),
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
