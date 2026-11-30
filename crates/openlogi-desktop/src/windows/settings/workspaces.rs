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
        .description(tr!("settings.workspaces.page_description"))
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

fn hotkeys_group() -> SettingGroup {
    SettingGroup::new()
        .title(tr!("settings.workspaces.hotkeys_title"))
        .item(
            SettingItem::new(
                tr!("settings.workspaces.hotkeys_global"),
                SettingField::render(|_, _, cx| hotkeys_panel(cx)),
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

    if hotkeys.is_empty() {
        col = col.child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("settings.workspaces.hotkeys_empty")),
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
