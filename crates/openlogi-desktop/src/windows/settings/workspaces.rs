//! Native Workspaces & Window Management settings page (`AppSettings::workspaces`).

use super::{AppState, SettingField, SettingGroup, SettingItem, SettingPage};

pub(super) fn workspaces_page() -> SettingPage {
    SettingPage::new(tr!("nav.workspaces"))
        .group(
            SettingGroup::new()
                .title("Snap-on-Drag & Restore")
                .item(
                    SettingItem::new(
                        "Enable Snap-on-Drag",
                        SettingField::switch(
                            |cx| AppState::global(cx).read(cx).workspace_settings().snap.enabled,
                            |val, cx| {
                                AppState::global(cx).update(cx, |state, cx| {
                                    state
                                        .commit_workspace_settings(|ws| ws.snap.enabled = val)
                                        .emit(cx);
                                });
                            },
                        ),
                    )
                    .description("Hold Option while dragging a window to reveal Snap Zones."),
                )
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
                ),
        )
        .group(
            SettingGroup::new()
                .title("Spaces & Virtual Workspaces")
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
                        "Instant app/window workspace switching with unconditional crash recovery on startup.",
                    ),
                )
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
                ),
        )
}
