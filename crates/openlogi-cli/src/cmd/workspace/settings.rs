//! `openlogi workspace pins|auto-profile|hotkeys`: Workspace settings stored in
//! `config.toml` under `[app_settings.workspaces]`.
//!
//! Edits load the config file, change only the Workspace settings, save it
//! atomically through [`ConfigEdit`], and ask a running agent to reload, the
//! same way `openlogi config set` does.

use std::path::PathBuf;

use clap::Subcommand;
use openlogi_core::binding::KeyCombo;
use openlogi_core::config::{ConfigEdit, ConfigFile};
use openlogi_core::workspaces::{AutoProfileConfig, WorkspaceSettings};
use openlogi_workspaces_core::wire::WorkspaceError;
use serde::Serialize;
use tarpc::context;
use uuid::Uuid;

use super::edit::{
    hotkey_rows, map_monitor_set, new_desktop_pin, parse_slot, remove_pin, slot_name,
    unmap_monitor_set,
};
use super::{Backend, ViaMode, open_backend, report, resolve_profile_id};
use crate::agent;

/// `openlogi workspace pins` subcommands.
#[derive(Debug, Subcommand)]
pub enum PinsCmd {
    /// List the pin rules.
    List,
    /// Add a rule that moves new windows of an app to one Desktop.
    Add {
        /// Target bundle ID (case-insensitive).
        #[arg(long)]
        bundle: String,
        /// 1-based Desktop number.
        #[arg(long)]
        desktop: u32,
        /// UUID of the display that holds the Desktop (main display when omitted).
        #[arg(long)]
        display: Option<String>,
        /// Only windows whose title contains this text (case-insensitive).
        #[arg(long)]
        title: Option<String>,
    },
    /// Remove a pin rule by its UUID.
    Remove {
        /// Rule UUID, as printed by `pins list`.
        rule_id: Uuid,
    },
}

/// `openlogi workspace auto-profile` subcommands.
#[derive(Debug, Subcommand)]
pub enum AutoProfileCmd {
    /// Show Auto Profile settings and the monitor-set mappings.
    Show,
    /// Turn Auto Profile on.
    Enable,
    /// Turn Auto Profile off.
    Disable,
    /// Restore `profile` whenever the currently connected monitor set appears.
    MapCurrent {
        /// Profile UUID or case-insensitive name.
        profile: String,
    },
    /// Remove the mapping for a monitor-set key, as printed by `show`.
    Unmap {
        /// Monitor-set key.
        key: String,
    },
}

/// `openlogi workspace hotkeys` subcommands.
#[derive(Debug, Subcommand)]
pub enum HotkeysCmd {
    /// List the bound Workspace shortcuts.
    List,
    /// Bind a shortcut such as `ctrl+opt+3` to a slot.
    Set {
        /// Slot name, e.g. `workspace_next` or `workspace_index:3`.
        slot: String,
        /// Shortcut, e.g. `ctrl+opt+3`.
        combo: String,
    },
    /// Remove the shortcut bound to a slot.
    Clear {
        /// Slot name, e.g. `workspace_next` or `workspace_index:3`.
        slot: String,
    },
}

#[derive(Debug, Serialize)]
struct HotkeyRow {
    slot: String,
    combo: KeyCombo,
}

/// Run a `pins` subcommand and return its exit code.
pub async fn pins(cmd: PinsCmd, json: bool) -> u8 {
    match cmd {
        PinsCmd::List => report(json, load_settings().map(|s| s.pins), |rules| {
            if rules.is_empty() {
                println!("No pin rules.");
            }
            for rule in rules {
                println!(
                    "{}  {}  {}  {}",
                    rule.id,
                    rule.bundle_id,
                    describe_target(&rule.target),
                    if rule.enabled { "enabled" } else { "disabled" }
                );
            }
        }),
        PinsCmd::Add {
            bundle,
            desktop,
            display,
            title,
        } => {
            let result = match new_desktop_pin(
                Uuid::new_v4(),
                &bundle,
                desktop,
                display.as_deref(),
                title.as_deref(),
            ) {
                Ok(rule) => {
                    let saved = rule.clone();
                    edit_settings(move |ws| {
                        ws.pins.push(rule);
                        Ok(())
                    })
                    .await
                    .map(|()| saved)
                }
                Err(e) => Err(e),
            };
            report(json, result, |rule| {
                println!("Added pin rule {} for {}.", rule.id, rule.bundle_id);
            })
        }
        PinsCmd::Remove { rule_id } => {
            let result = edit_settings(move |ws| remove_pin(&mut ws.pins, rule_id)).await;
            report(json, result, |rule| {
                println!("Removed pin rule {} ({}).", rule.id, rule.bundle_id);
            })
        }
    }
}

/// Run an `auto-profile` subcommand and return its exit code.
pub async fn auto_profile(cmd: AutoProfileCmd, via: ViaMode, json: bool) -> u8 {
    match cmd {
        AutoProfileCmd::Show => report(json, load_settings().map(|s| s.auto_profile), print_auto),
        AutoProfileCmd::Enable => set_auto_enabled(true, json).await,
        AutoProfileCmd::Disable => set_auto_enabled(false, json).await,
        AutoProfileCmd::MapCurrent { profile } => {
            let result = map_current(via, &profile).await;
            report(json, result, |(key, previous)| {
                let note = if previous.is_some() {
                    " (replaced the earlier mapping)"
                } else {
                    ""
                };
                println!("Mapped monitor set {key}{note}.");
            })
        }
        AutoProfileCmd::Unmap { key } => {
            let result =
                edit_settings(move |ws| unmap_monitor_set(&mut ws.auto_profile, &key)).await;
            report(json, result, |mapping| {
                println!(
                    "Removed mapping for monitor set {}.",
                    mapping.monitor_set_key
                );
            })
        }
    }
}

/// Run a `hotkeys` subcommand and return its exit code.
pub async fn hotkeys(cmd: HotkeysCmd, json: bool) -> u8 {
    match cmd {
        HotkeysCmd::List => {
            let result = load_settings().map(|ws| {
                hotkey_rows(&ws.hotkeys)
                    .into_iter()
                    .map(|(slot, combo)| HotkeyRow { slot, combo })
                    .collect::<Vec<_>>()
            });
            report(json, result, |rows| {
                if rows.is_empty() {
                    println!("No Workspace shortcuts bound.");
                }
                for row in rows {
                    println!("{}  {}", row.slot, row.combo.rendered_label());
                }
            })
        }
        HotkeysCmd::Set { slot, combo } => {
            let parsed = parse_slot(&slot).and_then(|slot| {
                let combo: KeyCombo =
                    combo
                        .parse()
                        .map_err(|e: openlogi_core::binding::KeyComboParseError| {
                            WorkspaceError::InvalidInput(e.to_string())
                        })?;
                Ok((slot, combo))
            });
            let result = match parsed {
                Ok((slot, combo)) => {
                    edit_settings(move |ws| {
                        let row = HotkeyRow {
                            slot: slot_name(slot),
                            combo: combo.clone(),
                        };
                        ws.hotkeys.insert(slot, combo);
                        Ok(row)
                    })
                    .await
                }
                Err(e) => Err(e),
            };
            report(json, result, |row| {
                println!("Bound {} to {}.", row.slot, row.combo.rendered_label());
            })
        }
        HotkeysCmd::Clear { slot } => {
            let result = match parse_slot(&slot) {
                Ok(slot) => {
                    edit_settings(move |ws| Ok((slot_name(slot), ws.hotkeys.remove(&slot)))).await
                }
                Err(e) => Err(e),
            };
            report(json, result, |(slot, previous)| match previous {
                Some(combo) => println!("Cleared {slot} (was {}).", combo.rendered_label()),
                None => println!("{slot} was not bound."),
            })
        }
    }
}

fn describe_target(target: &openlogi_core::workspaces::PinTarget) -> String {
    match target {
        openlogi_core::workspaces::PinTarget::Desktop {
            display_uuid,
            number,
        } => match display_uuid {
            Some(display) => format!("Desktop {number} on {display}"),
            None => format!("Desktop {number} (main display)"),
        },
        openlogi_core::workspaces::PinTarget::AllDesktops => "all Desktops".to_owned(),
    }
}

fn print_auto(config: &AutoProfileConfig) {
    println!(
        "Auto Profile: {}\nOn monitor change: {}\nDelay: {}s  Cooldown: {}s",
        if config.enabled { "on" } else { "off" },
        if config.on_monitor_change {
            "yes"
        } else {
            "no"
        },
        config.delay_seconds,
        config.cooldown_seconds
    );
    if config.mappings.is_empty() {
        println!("No monitor-set mappings.");
    }
    for mapping in &config.mappings {
        println!("{} -> {}", mapping.monitor_set_key, mapping.profile_id);
    }
}

async fn set_auto_enabled(enabled: bool, json: bool) -> u8 {
    let result = edit_settings(move |ws| {
        ws.auto_profile.enabled = enabled;
        Ok(ws.auto_profile.clone())
    })
    .await;
    report(json, result, print_auto)
}

/// Map the monitor set currently connected to `query`'s profile. Returns the
/// monitor-set key and the profile it previously pointed at.
async fn map_current(via: ViaMode, query: &str) -> Result<(String, Option<Uuid>), WorkspaceError> {
    let backend: Backend = open_backend(via)
        .await
        .map_err(|(_, message)| WorkspaceError::Runtime(message))?;
    let id = resolve_profile_id(&backend, query).await?;
    let displays = live_display_identities(&backend).await?;
    let key = openlogi_workspaces_core::display_map::monitor_set_key(&displays);
    if key.is_empty() {
        return Err(WorkspaceError::Runtime("no displays are connected".into()));
    }
    let key_for_edit = key.clone();
    let previous =
        edit_settings(move |ws| map_monitor_set(&mut ws.auto_profile, &key_for_edit, id)).await?;
    Ok((key, previous))
}

async fn live_display_identities(
    backend: &Backend,
) -> Result<Vec<openlogi_workspaces_core::model::DisplayIdentity>, WorkspaceError> {
    match backend {
        Backend::Agent(client) => agent::call(client.workspace_status(context::current()))
            .await
            .map(|snapshot| snapshot.live_displays)
            .map_err(WorkspaceError::from),
        Backend::Direct(manager) => manager
            .platform()
            .live_displays()
            .map_err(|e| WorkspaceError::Runtime(e.to_string())),
    }
}

fn config_path() -> Result<PathBuf, WorkspaceError> {
    openlogi_core::paths::config_path().map_err(|e| WorkspaceError::Runtime(e.to_string()))
}

fn load_settings() -> Result<WorkspaceSettings, WorkspaceError> {
    let (config, _file) = ConfigFile::load_from_path(&config_path()?)
        .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
    Ok(config.app_settings.workspaces)
}

/// Load the config, apply `edit` to its Workspace settings, save, and reload
/// the agent. Nothing is written when `edit` fails.
async fn edit_settings<T>(
    edit: impl FnOnce(&mut WorkspaceSettings) -> Result<T, WorkspaceError>,
) -> Result<T, WorkspaceError> {
    let mut config_edit =
        ConfigEdit::load(&config_path()?).map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
    let value = edit(&mut config_edit.config_mut().app_settings.workspaces)?;
    config_edit
        .commit()
        .map_err(|e| WorkspaceError::Runtime(format!("failed to save config: {e}")))?;
    reload_agent().await;
    Ok(value)
}

async fn reload_agent() {
    match agent::connect().await {
        Ok(client) => match agent::call(client.reload_config(context::current())).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => eprintln!(
                "warning: saved, but the agent rejected the reload: {}",
                error.message
            ),
            Err(_) => eprintln!("warning: saved, but the agent did not acknowledge the reload"),
        },
        Err(_) => eprintln!("note: no agent is running; the change applies when it starts"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describe_target_names_display_and_main() {
        let main = openlogi_core::workspaces::PinTarget::Desktop {
            display_uuid: None,
            number: 1,
        };
        assert_eq!(describe_target(&main), "Desktop 1 (main display)");
        let ext = openlogi_core::workspaces::PinTarget::Desktop {
            display_uuid: Some("ABC".into()),
            number: 3,
        };
        assert_eq!(describe_target(&ext), "Desktop 3 on ABC");
    }
}
