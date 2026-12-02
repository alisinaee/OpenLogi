//! Workspace and profile global hotkey collection and OS registration reconciliation.

use std::collections::BTreeMap;
use std::sync::Arc;

use openlogi_agent_core::observable::ObservableState;
use openlogi_core::binding::KeyCombo;
use openlogi_core::config::Config;
use openlogi_core::workspaces::{WorkspaceHotkeySlot, WorkspaceSettings};
use openlogi_workspaces_core::profile::WorkspaceProfileSummary;
use openlogi_workspaces_core::restore::RestoreScope;
use openlogi_workspaces_core::shortcut::LaunchShortcutSummary;
use openlogi_workspaces_core::wire::{WorkspaceError, WorkspaceHotkeyError, WorkspaceHotkeyTarget};
use tracing::{info, warn};

/// A desired workspace hotkey skipped because an earlier target already claimed the combo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HotkeyConflict {
    pub(crate) target: WorkspaceHotkeyTarget,
    pub(crate) combo: KeyCombo,
    pub(crate) conflict_with: WorkspaceHotkeyTarget,
}

/// Collect the deterministic set of desired workspace, profile, shortcut & size hotkeys.
///
/// Global slots (in `BTreeMap` order) win over saved profiles, then shortcuts,
/// then window-size presets; within each group entries are sorted case-insensitively by name.
pub(crate) fn collect_desired_hotkeys(
    settings: &WorkspaceSettings,
    profiles: &[WorkspaceProfileSummary],
    shortcuts: &[LaunchShortcutSummary],
) -> (
    BTreeMap<WorkspaceHotkeyTarget, KeyCombo>,
    Vec<HotkeyConflict>,
) {
    let mut desired = BTreeMap::new();
    let mut conflicts = Vec::new();
    let mut claimed: Vec<(KeyCombo, WorkspaceHotkeyTarget)> = Vec::new();

    for (&slot, combo) in &settings.hotkeys {
        let target = WorkspaceHotkeyTarget::Slot(slot);
        if let Some((_, owner)) = claimed.iter().find(|(c, _)| c == combo) {
            conflicts.push(HotkeyConflict {
                target,
                combo: combo.clone(),
                conflict_with: *owner,
            });
            continue;
        }
        claimed.push((combo.clone(), target));
        desired.insert(target, combo.clone());
    }

    let mut ordered: Vec<&WorkspaceProfileSummary> = profiles.iter().collect();
    ordered.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });

    for prof in ordered {
        let Some(combo) = &prof.hotkey else {
            continue;
        };
        let target = WorkspaceHotkeyTarget::Profile(prof.id);
        if let Some((_, owner)) = claimed.iter().find(|(c, _)| c == combo) {
            conflicts.push(HotkeyConflict {
                target,
                combo: combo.clone(),
                conflict_with: *owner,
            });
            continue;
        }
        claimed.push((combo.clone(), target));
        desired.insert(target, combo.clone());
    }

    let mut ordered_shortcuts: Vec<&LaunchShortcutSummary> = shortcuts.iter().collect();
    ordered_shortcuts.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    for sc in ordered_shortcuts {
        let Some(combo) = &sc.hotkey else {
            continue;
        };
        let target = WorkspaceHotkeyTarget::Shortcut(sc.id);
        if let Some((_, owner)) = claimed.iter().find(|(c, _)| c == combo) {
            conflicts.push(HotkeyConflict {
                target,
                combo: combo.clone(),
                conflict_with: *owner,
            });
            continue;
        }
        claimed.push((combo.clone(), target));
        desired.insert(target, combo.clone());
    }

    let mut ordered_presets: Vec<_> = settings.size_presets.iter().collect();
    ordered_presets.sort_by(|a, b| {
        a.title
            .to_ascii_lowercase()
            .cmp(&b.title.to_ascii_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    for preset in ordered_presets {
        let Some(combo) = &preset.hotkey else {
            continue;
        };
        let target = WorkspaceHotkeyTarget::SizePreset(preset.id);
        if let Some((_, owner)) = claimed.iter().find(|(c, _)| c == combo) {
            conflicts.push(HotkeyConflict {
                target,
                combo: combo.clone(),
                conflict_with: *owner,
            });
            continue;
        }
        claimed.push((combo.clone(), target));
        desired.insert(target, combo.clone());
    }

    (desired, conflicts)
}

/// Reconcile every workspace & profile global hotkey against `settings` and the
/// current saved profiles on disk.
#[expect(
    clippy::too_many_lines,
    reason = "one exhaustive match or pipeline over its cases; each step is short and splitting would only move them apart"
)]
pub(crate) fn reconcile_all(observable: &Arc<ObservableState>, settings: &WorkspaceSettings) {
    let profiles = observable.workspaces().profiles_list().unwrap_or_default();
    let shortcuts = observable.workspaces().shortcuts_list().unwrap_or_default();
    let (desired, conflicts) = collect_desired_hotkeys(settings, &profiles, &shortcuts);
    let conflict_errors: Vec<WorkspaceHotkeyError> = conflicts
        .into_iter()
        .map(|c| WorkspaceHotkeyError {
            target: c.target,
            combo: c.combo,
            message: "conflicts with another workspace shortcut".to_owned(),
        })
        .collect();

    #[cfg(target_os = "macos")]
    {
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            warn!("skipping workspace hotkey reconciliation outside tokio runtime");
            observable.workspaces().set_hotkey_errors(conflict_errors);
            return;
        };
        let entries: BTreeMap<crate::hotkey_macos::HotkeyTarget, KeyCombo> = desired
            .iter()
            .map(|(target, combo)| {
                (
                    crate::hotkey_macos::HotkeyTarget::from_workspace_target(*target),
                    combo.clone(),
                )
            })
            .collect();
        let obs_fire = Arc::clone(observable);
        let rt_fire = rt.clone();
        let on_fire: Arc<dyn Fn(crate::hotkey_macos::HotkeyTarget) + Send + Sync> = Arc::new(
            move |target| match target {
                crate::hotkey_macos::HotkeyTarget::ClipboardToggle => {}
                crate::hotkey_macos::HotkeyTarget::Workspace(slot) => {
                    let obs = Arc::clone(&obs_fire);
                    drop(rt_fire.spawn_blocking(move || dispatch_slot(&obs, slot)));
                }
                crate::hotkey_macos::HotkeyTarget::WorkspaceProfile(id) => {
                    let ws = obs_fire.workspaces().clone();
                    rt_fire.spawn(async move {
                        info!(%id, "running workspace profile from keyboard shortcut");
                        match ws.profile_run(id, RestoreScope::whole(), false).await {
                            Ok(_) => {}
                            Err(WorkspaceError::RunAlreadyInProgress) => {
                                info!(%id, "workspace shortcut ignored: restore already in progress");
                            }
                            Err(err) => {
                                warn!(%id, ?err, "workspace profile shortcut run failed");
                            }
                        }
                    });
                }
                crate::hotkey_macos::HotkeyTarget::SizePreset(id) => {
                    let obs = Arc::clone(&obs_fire);
                    drop(rt_fire.spawn_blocking(move || {
                        let cfg = Config::load_or_default()
                            .unwrap_or_default()
                            .app_settings
                            .workspaces;
                        if let Err(err) = obs.workspaces().apply_window_size_preset(
                            id,
                            &cfg.size_presets,
                            cfg.gaps,
                        ) {
                            warn!(%id, ?err, "window size preset hotkey failed");
                        }
                    }));
                }
                crate::hotkey_macos::HotkeyTarget::Shortcut(id) => {
                    let ws = obs_fire.workspaces().clone();
                    rt_fire.spawn(async move {
                        info!(%id, "running Launch Shortcut from keyboard shortcut");
                        let cfg = Config::load_or_default()
                            .unwrap_or_default()
                            .app_settings
                            .workspaces;
                        match ws.shortcut_run(id, cfg.gaps, cfg.size_presets).await {
                            Ok(_) => {}
                            Err(WorkspaceError::RunAlreadyInProgress) => {
                                info!(%id, "shortcut hotkey ignored: run already in progress");
                            }
                            Err(err) => {
                                warn!(%id, ?err, "Launch Shortcut hotkey failed");
                            }
                        }
                    });
                }
            },
        );

        let obs_err = Arc::clone(observable);
        let desired_for_err = desired;
        crate::hotkey_macos::sync_workspace_hotkeys(entries, on_fire, move |os_errors| {
            let mut all_errors = conflict_errors;
            for (target, message) in os_errors {
                if let Some(ws_target) = target.to_workspace_target()
                    && let Some(combo) = desired_for_err.get(&ws_target)
                {
                    warn!(?ws_target, combo = %combo.rendered_label(), error = %message, "workspace hotkey not registered");
                    all_errors.push(WorkspaceHotkeyError {
                        target: ws_target,
                        combo: combo.clone(),
                        message,
                    });
                }
            }
            obs_err.workspaces().set_hotkey_errors(all_errors);
        });
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = desired;
        observable.workspaces().set_hotkey_errors(conflict_errors);
    }
}

/// Load `config.toml` and reconcile every workspace & profile global hotkey.
pub(crate) fn reconcile_saved(observable: &Arc<ObservableState>) {
    match Config::load_or_default() {
        Ok(config) => reconcile_all(observable, &config.app_settings.workspaces),
        Err(error) => warn!(%error, "could not read workspace settings for hotkeys"),
    }
}

#[cfg(target_os = "macos")]
fn dispatch_slot(observable: &Arc<ObservableState>, slot: WorkspaceHotkeySlot) {
    let ws = observable.workspaces();
    let now_ms = unix_now_ms();
    match slot {
        WorkspaceHotkeySlot::WorkspaceNext => {
            let _ = ws.virtual_ws().step(1, now_ms);
        }
        WorkspaceHotkeySlot::WorkspacePrevious => {
            let _ = ws.virtual_ws().step(-1, now_ms);
        }
        WorkspaceHotkeySlot::WorkspaceIndex(idx) => {
            let _ = ws.virtual_ws().switch_to(u32::from(idx), now_ms);
        }
        WorkspaceHotkeySlot::SnapZone(zone) => {
            if let Err(err) = ws.snap().snap_frontmost_to_zone(u16::from(zone)) {
                warn!(zone, ?err, "snap zone shortcut failed");
            }
        }
        WorkspaceHotkeySlot::WindowSize(dir) => {
            if let Err(err) = ws.snap().cycle_frontmost_size(dir) {
                warn!(?dir, ?err, "window size shortcut failed");
            }
        }
        WorkspaceHotkeySlot::MoveDisplay(dir) => {
            if let Err(err) = ws.snap().move_frontmost_to_display(dir) {
                warn!(?dir, ?err, "move display shortcut failed");
            }
        }
        WorkspaceHotkeySlot::ArrangeHud => {
            let gaps = Config::load_or_default()
                .unwrap_or_default()
                .app_settings
                .workspaces
                .gaps;
            if let Err(err) = ws.show_arrange_hud(None, gaps) {
                warn!(?err, "ArrangeHud shortcut failed");
            }
        }
        WorkspaceHotkeySlot::UndoLiveChange => {
            if let Err(err) = ws.live_undo() {
                warn!(?err, "UndoLiveChange shortcut failed");
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn unix_now_ms() -> i64 {
    let dur = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(dur.as_millis()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use openlogi_core::binding::{ActionRingIcon, KeyCombo};
    use openlogi_core::workspaces::{WindowSizeDirection, WorkspaceHotkeySlot, WorkspaceSettings};
    use openlogi_workspaces_core::profile::WorkspaceProfileSummary;
    use openlogi_workspaces_core::shortcut::LaunchShortcutSummary;
    use openlogi_workspaces_core::wire::WorkspaceHotkeyTarget;
    use uuid::Uuid;

    use super::{HotkeyConflict, collect_desired_hotkeys};

    fn combo(s: &str) -> KeyCombo {
        s.parse().expect("valid combo")
    }

    fn profile(id: u128, name: &str, hotkey: Option<&str>) -> WorkspaceProfileSummary {
        WorkspaceProfileSummary {
            id: Uuid::from_u128(id),
            name: name.to_owned(),
            icon: ActionRingIcon::Layers,
            monitor_set_key: "main".to_owned(),
            display_count: 1,
            window_count: 2,
            hotkey: hotkey.map(combo),
            updated_at_ms: 0,
        }
    }

    #[test]
    fn collects_no_hotkeys_when_empty() {
        let settings = WorkspaceSettings::default();
        let (desired, conflicts) = collect_desired_hotkeys(&settings, &[], &[]);
        assert!(desired.is_empty());
        assert!(conflicts.is_empty());
    }

    #[test]
    fn collects_global_slots_and_profile_hotkeys() {
        let mut settings = WorkspaceSettings::default();
        let slot = WorkspaceHotkeySlot::WindowSize(WindowSizeDirection::Left);
        settings.hotkeys.insert(slot, combo("Ctrl+Alt+Left"));
        let p = profile(1, "Work", Some("Ctrl+Alt+1"));

        let (desired, conflicts) = collect_desired_hotkeys(&settings, &[p], &[]);
        assert!(conflicts.is_empty());
        assert_eq!(
            desired,
            BTreeMap::from([
                (WorkspaceHotkeyTarget::Slot(slot), combo("Ctrl+Alt+Left")),
                (
                    WorkspaceHotkeyTarget::Profile(Uuid::from_u128(1)),
                    combo("Ctrl+Alt+1")
                ),
            ])
        );
    }

    #[test]
    fn duplicate_combo_keeps_global_slot_over_profile_and_reports_conflict() {
        let mut settings = WorkspaceSettings::default();
        let slot = WorkspaceHotkeySlot::SnapZone(1);
        settings.hotkeys.insert(slot, combo("Ctrl+Alt+1"));
        let p = profile(1, "Work", Some("Ctrl+Alt+1"));

        let (desired, conflicts) = collect_desired_hotkeys(&settings, &[p], &[]);
        assert_eq!(
            desired,
            BTreeMap::from([(WorkspaceHotkeyTarget::Slot(slot), combo("Ctrl+Alt+1"))])
        );
        assert_eq!(
            conflicts,
            vec![HotkeyConflict {
                target: WorkspaceHotkeyTarget::Profile(Uuid::from_u128(1)),
                combo: combo("Ctrl+Alt+1"),
                conflict_with: WorkspaceHotkeyTarget::Slot(slot),
            }]
        );
    }

    #[test]
    fn duplicate_combo_between_profiles_keeps_first_alphabetically() {
        let settings = WorkspaceSettings::default();
        let p_beta = profile(2, "Beta", Some("Ctrl+Alt+2"));
        let p_alpha = profile(1, "alpha", Some("Ctrl+Alt+2"));

        let (desired, conflicts) = collect_desired_hotkeys(&settings, &[p_beta, p_alpha], &[]);
        assert_eq!(
            desired,
            BTreeMap::from([(
                WorkspaceHotkeyTarget::Profile(Uuid::from_u128(1)),
                combo("Ctrl+Alt+2")
            )])
        );
        assert_eq!(
            conflicts,
            vec![HotkeyConflict {
                target: WorkspaceHotkeyTarget::Profile(Uuid::from_u128(2)),
                combo: combo("Ctrl+Alt+2"),
                conflict_with: WorkspaceHotkeyTarget::Profile(Uuid::from_u128(1)),
            }]
        );
    }

    #[test]
    fn deleted_profile_is_absent_from_desired_hotkeys() {
        let settings = WorkspaceSettings::default();
        let p1 = profile(1, "Work", Some("Ctrl+Alt+1"));
        let (desired, _) = collect_desired_hotkeys(&settings, &[p1], &[]);
        assert_eq!(desired.len(), 1);

        let (after_delete, conflicts) = collect_desired_hotkeys(&settings, &[], &[]);
        assert!(after_delete.is_empty());
        assert!(conflicts.is_empty());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn workspace_targets_never_map_to_clipboard_toggle() {
        use crate::hotkey_macos::HotkeyTarget;

        let slot = WorkspaceHotkeyTarget::Slot(WorkspaceHotkeySlot::WorkspaceNext);
        let prof = WorkspaceHotkeyTarget::Profile(Uuid::from_u128(9));
        assert!(!matches!(
            HotkeyTarget::from_workspace_target(slot),
            HotkeyTarget::ClipboardToggle
        ));
        assert!(!matches!(
            HotkeyTarget::from_workspace_target(prof),
            HotkeyTarget::ClipboardToggle
        ));
        let preset = WorkspaceHotkeyTarget::SizePreset(Uuid::from_u128(10));
        assert!(!matches!(
            HotkeyTarget::from_workspace_target(preset),
            HotkeyTarget::ClipboardToggle
        ));
        let sc = WorkspaceHotkeyTarget::Shortcut(Uuid::from_u128(11));
        assert!(!matches!(
            HotkeyTarget::from_workspace_target(sc),
            HotkeyTarget::ClipboardToggle
        ));
    }

    #[test]
    fn size_preset_hotkey_is_collected_and_defers_to_profiles() {
        let mut settings = WorkspaceSettings::default();
        let preset_id = settings.size_presets[0].id;
        let second_id = settings.size_presets[1].id;
        settings.size_presets[0].hotkey = Some(combo("Ctrl+Alt+R"));
        settings.size_presets[1].hotkey = Some(combo("Ctrl+Alt+1"));
        let p1 = profile(1, "Work", Some("Ctrl+Alt+1"));

        let (desired, conflicts) = collect_desired_hotkeys(&settings, &[p1], &[]);
        assert_eq!(
            desired.get(&WorkspaceHotkeyTarget::SizePreset(preset_id)),
            Some(&combo("Ctrl+Alt+R"))
        );
        assert!(conflicts.iter().any(|c| {
            c.target == WorkspaceHotkeyTarget::SizePreset(second_id)
                && c.conflict_with == WorkspaceHotkeyTarget::Profile(Uuid::from_u128(1))
        }));
    }

    #[test]
    fn shortcut_hotkey_is_collected_and_defers_to_profiles() {
        let settings = WorkspaceSettings::default();
        let p1 = profile(1, "Work", Some("Ctrl+Alt+1"));
        let sc_ok = LaunchShortcutSummary {
            id: Uuid::from_u128(20),
            name: "Finder Folders".to_owned(),
            icon: ActionRingIcon::Layers,
            hotkey: Some(combo("Ctrl+Alt+F")),
            show_in_switcher: true,
            item_count: 3,
            display: openlogi_core::workspaces::DisplayRole::Current,
            updated_at_ms: 0,
        };
        let sc_dup = LaunchShortcutSummary {
            id: Uuid::from_u128(21),
            name: "Duplicate".to_owned(),
            icon: ActionRingIcon::Layers,
            hotkey: Some(combo("Ctrl+Alt+1")),
            show_in_switcher: true,
            item_count: 1,
            display: openlogi_core::workspaces::DisplayRole::Current,
            updated_at_ms: 0,
        };

        let (desired, conflicts) = collect_desired_hotkeys(&settings, &[p1], &[sc_ok, sc_dup]);
        assert_eq!(
            desired.get(&WorkspaceHotkeyTarget::Shortcut(Uuid::from_u128(20))),
            Some(&combo("Ctrl+Alt+F"))
        );
        assert!(conflicts.iter().any(|c| {
            c.target == WorkspaceHotkeyTarget::Shortcut(Uuid::from_u128(21))
                && c.conflict_with == WorkspaceHotkeyTarget::Profile(Uuid::from_u128(1))
        }));
    }
}
