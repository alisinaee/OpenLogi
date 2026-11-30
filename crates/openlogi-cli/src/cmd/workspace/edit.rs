//! Pure edits behind `openlogi workspace profile|pins|auto-profile|hotkeys`.
//!
//! Nothing here touches disk or the agent: callers load the value, apply one
//! of these edits, and save it. That keeps every rule (unique names, launch
//! order bounds, slot spelling) testable without macOS or a running agent.

use std::collections::BTreeMap;

use openlogi_core::binding::KeyCombo;
use openlogi_core::workspaces::{
    AutoProfileConfig, AutoProfileMapping, PinRule, PinTarget, WorkspaceHotkeySlot,
};
use openlogi_workspaces_core::model::AppRef;
use openlogi_workspaces_core::profile::{
    LaunchItem, LaunchPlan, WorkspaceProfile, WorkspaceProfileSummary,
};
use openlogi_workspaces_core::wire::WorkspaceError;
use serde_json::{Map, Value};
use uuid::Uuid;

/// Direction an app moves within the launch order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveDirection {
    /// Swap with the entry before it.
    Up,
    /// Swap with the entry after it.
    Down,
}

/// One edit to a profile's launch order, addressed by app name or bundle ID.
#[derive(Clone, Debug, PartialEq)]
pub enum LaunchEdit {
    /// Pause after the app in sequential launch mode (clamped by the core to `0..=60`).
    SetDelay {
        /// App name or bundle ID.
        app: String,
        /// Seconds to pause after the app.
        secs: f64,
    },
    /// Move the app one position in the launch order.
    Move {
        /// App name or bundle ID.
        app: String,
        /// Direction to move.
        direction: MoveDirection,
    },
    /// Launch the app, or skip launching it (existing windows are still placed).
    SetEnabled {
        /// App name or bundle ID.
        app: String,
        /// Whether the app is launched.
        enabled: bool,
    },
}

/// Trim a profile name and reject an empty one.
///
/// # Errors
/// Returns [`WorkspaceError::InvalidInput`] when the name is blank.
pub fn normalize_name(raw: &str) -> Result<String, WorkspaceError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(WorkspaceError::InvalidInput(
            "profile name must not be empty".into(),
        ));
    }
    Ok(trimmed.to_owned())
}

/// Reject a name another profile already uses. Profiles resolve by name
/// case-insensitively, so the comparison is too; `except` skips the profile
/// being renamed.
///
/// # Errors
/// Returns [`WorkspaceError::InvalidInput`] when another profile has the name.
pub fn ensure_unique_name(
    existing: &[WorkspaceProfileSummary],
    name: &str,
    except: Option<Uuid>,
) -> Result<(), WorkspaceError> {
    let wanted = name.to_ascii_lowercase();
    match existing
        .iter()
        .find(|p| Some(p.id) != except && p.name.to_ascii_lowercase() == wanted)
    {
        Some(clash) => Err(WorkspaceError::InvalidInput(format!(
            "a profile named '{name}' already exists ({})",
            clash.id
        ))),
        None => Ok(()),
    }
}

/// Rename `profile` to `name`, stamping `now_ms` as its update time.
///
/// # Errors
/// Returns [`WorkspaceError::InvalidInput`] when the name is blank.
pub fn rename_profile(
    profile: &mut WorkspaceProfile,
    name: &str,
    now_ms: i64,
) -> Result<(), WorkspaceError> {
    profile.name = normalize_name(name)?;
    profile.updated_at_ms = now_ms;
    Ok(())
}

/// Clone `source` under a fresh id and a new name.
///
/// # Errors
/// Returns [`WorkspaceError::InvalidInput`] when the name is blank.
pub fn copy_profile(
    source: &WorkspaceProfile,
    new_id: Uuid,
    name: &str,
    now_ms: i64,
) -> Result<WorkspaceProfile, WorkspaceError> {
    let mut copy = source.clone();
    copy.id = new_id;
    copy.name = normalize_name(name)?;
    copy.created_at_ms = now_ms;
    copy.updated_at_ms = now_ms;
    Ok(copy)
}

fn app_matches(app: &AppRef, query: &str) -> bool {
    app.name.eq_ignore_ascii_case(query)
        || app
            .bundle_id
            .as_deref()
            .is_some_and(|bundle| bundle.eq_ignore_ascii_case(query))
}

fn items_mut(profile: &mut WorkspaceProfile) -> &mut Vec<LaunchItem> {
    &mut profile
        .launch_plan
        .get_or_insert_with(LaunchPlan::default)
        .items
}

/// Index of `query`'s launch item. An app the plan does not list yet is added
/// at the end when the profile captured a window for it, so it can be edited.
fn launch_item_index(profile: &mut WorkspaceProfile, query: &str) -> Result<usize, WorkspaceError> {
    let listed = profile.launch_plan.as_ref().and_then(|plan| {
        plan.items
            .iter()
            .position(|item| app_matches(&item.app, query))
    });
    if let Some(index) = listed {
        return Ok(index);
    }
    let app = profile
        .windows
        .iter()
        .map(|window| &window.app)
        .find(|app| app_matches(app, query))
        .cloned()
        .ok_or_else(|| WorkspaceError::NotFound(format!("app '{query}' is not in this profile")))?;
    let items = items_mut(profile);
    items.push(LaunchItem::new(app));
    Ok(items.len() - 1)
}

/// Apply one launch-order edit to `profile`, creating the launch plan if needed.
///
/// # Errors
/// Returns [`WorkspaceError::NotFound`] for an app the profile does not know, and
/// [`WorkspaceError::InvalidInput`] when a move would leave the list.
pub fn apply_launch_edit(
    profile: &mut WorkspaceProfile,
    edit: &LaunchEdit,
) -> Result<(), WorkspaceError> {
    match edit {
        LaunchEdit::SetDelay { app, secs } => {
            let index = launch_item_index(profile, app)?;
            let items = items_mut(profile);
            items[index] = items[index].clone().with_delay_after(*secs);
        }
        LaunchEdit::Move { app, direction } => {
            let index = launch_item_index(profile, app)?;
            let items = items_mut(profile);
            let target = match direction {
                MoveDirection::Up => index.checked_sub(1),
                MoveDirection::Down => (index + 1 < items.len()).then_some(index + 1),
            }
            .ok_or_else(|| {
                let edge = match direction {
                    MoveDirection::Up => "first",
                    MoveDirection::Down => "last",
                };
                WorkspaceError::InvalidInput(format!(
                    "'{app}' is already {edge} in the launch order"
                ))
            })?;
            items.swap(index, target);
        }
        LaunchEdit::SetEnabled { app, enabled } => {
            let index = launch_item_index(profile, app)?;
            items_mut(profile)[index].enabled = *enabled;
        }
    }
    Ok(())
}

/// Turn the raw `--set-delay`, `--move`, `--enable` and `--disable` arguments
/// into at most one [`LaunchEdit`]. `None` means the command only shows the order.
///
/// # Errors
/// Returns [`WorkspaceError::InvalidInput`] when more than one edit is given, a
/// value is malformed, or a delay is not a finite number.
pub fn parse_launch_edit(
    set_delay: Option<&[String]>,
    move_app: Option<&[String]>,
    enable: Option<&str>,
    disable: Option<&str>,
) -> Result<Option<LaunchEdit>, WorkspaceError> {
    let given = usize::from(set_delay.is_some())
        + usize::from(move_app.is_some())
        + usize::from(enable.is_some())
        + usize::from(disable.is_some());
    if given > 1 {
        return Err(WorkspaceError::InvalidInput(
            "choose one of --set-delay, --move, --enable or --disable per call".into(),
        ));
    }
    if let Some(values) = set_delay {
        let [app, secs] = values else {
            return Err(WorkspaceError::InvalidInput(
                "--set-delay takes APP SECS".into(),
            ));
        };
        let secs: f64 = secs.parse().map_err(|_| {
            WorkspaceError::InvalidInput(format!("'{secs}' is not a number of seconds"))
        })?;
        if !secs.is_finite() {
            return Err(WorkspaceError::InvalidInput(
                "delay must be a finite number".into(),
            ));
        }
        return Ok(Some(LaunchEdit::SetDelay {
            app: app.clone(),
            secs,
        }));
    }
    if let Some(values) = move_app {
        let [app, direction] = values else {
            return Err(WorkspaceError::InvalidInput(
                "--move takes APP up|down".into(),
            ));
        };
        let direction = match direction.to_ascii_lowercase().as_str() {
            "up" => MoveDirection::Up,
            "down" => MoveDirection::Down,
            other => {
                return Err(WorkspaceError::InvalidInput(format!(
                    "'{other}' is not a direction; use up or down"
                )));
            }
        };
        return Ok(Some(LaunchEdit::Move {
            app: app.clone(),
            direction,
        }));
    }
    if let Some(app) = enable {
        return Ok(Some(LaunchEdit::SetEnabled {
            app: app.to_owned(),
            enabled: true,
        }));
    }
    Ok(disable.map(|app| LaunchEdit::SetEnabled {
        app: app.to_owned(),
        enabled: false,
    }))
}

fn non_blank(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// Build an enabled pin rule that places `bundle_id`'s windows on Desktop `number`.
///
/// # Errors
/// Returns [`WorkspaceError::InvalidInput`] for a blank bundle ID or Desktop `0`.
pub fn new_desktop_pin(
    id: Uuid,
    bundle_id: &str,
    number: u32,
    display_uuid: Option<&str>,
    title_contains: Option<&str>,
) -> Result<PinRule, WorkspaceError> {
    let bundle = bundle_id.trim();
    if bundle.is_empty() {
        return Err(WorkspaceError::InvalidInput(
            "--bundle must not be empty".into(),
        ));
    }
    if number == 0 {
        return Err(WorkspaceError::InvalidInput(
            "Desktop numbers start at 1".into(),
        ));
    }
    Ok(PinRule {
        id,
        bundle_id: bundle.to_owned(),
        title_contains: non_blank(title_contains),
        target: PinTarget::Desktop {
            display_uuid: non_blank(display_uuid),
            number,
        },
        enabled: true,
    })
}

/// Remove the pin rule `id`, returning it.
///
/// # Errors
/// Returns [`WorkspaceError::NotFound`] when no rule has that id.
pub fn remove_pin(rules: &mut Vec<PinRule>, id: Uuid) -> Result<PinRule, WorkspaceError> {
    let index = rules
        .iter()
        .position(|rule| rule.id == id)
        .ok_or_else(|| WorkspaceError::NotFound(format!("pin rule {id} not found")))?;
    Ok(rules.remove(index))
}

/// Map the monitor set `key` to `profile_id`, replacing any earlier mapping for
/// the same key. Returns the profile it used to point at, if any.
///
/// # Errors
/// Returns [`WorkspaceError::InvalidInput`] when `key` is blank.
pub fn map_monitor_set(
    config: &mut AutoProfileConfig,
    key: &str,
    profile_id: Uuid,
) -> Result<Option<Uuid>, WorkspaceError> {
    let key = key.trim();
    if key.is_empty() {
        return Err(WorkspaceError::InvalidInput(
            "monitor-set key must not be empty".into(),
        ));
    }
    if let Some(existing) = config
        .mappings
        .iter_mut()
        .find(|mapping| mapping.monitor_set_key.eq_ignore_ascii_case(key))
    {
        let previous = existing.profile_id;
        existing.profile_id = profile_id;
        return Ok(Some(previous));
    }
    config.mappings.push(AutoProfileMapping {
        monitor_set_key: key.to_owned(),
        profile_id,
    });
    Ok(None)
}

/// Remove the mapping for monitor-set `key`, returning it.
///
/// # Errors
/// Returns [`WorkspaceError::NotFound`] when no mapping has that key.
pub fn unmap_monitor_set(
    config: &mut AutoProfileConfig,
    key: &str,
) -> Result<AutoProfileMapping, WorkspaceError> {
    let index = config
        .mappings
        .iter()
        .position(|mapping| mapping.monitor_set_key.eq_ignore_ascii_case(key.trim()))
        .ok_or_else(|| WorkspaceError::NotFound(format!("no Auto Profile mapping for '{key}'")))?;
    Ok(config.mappings.remove(index))
}

/// Parse a hotkey slot as written by [`slot_name`]: a bare name such as
/// `workspace_next`, or `name:N` for slots carrying a number such as
/// `workspace_index:3`, `snap_zone:1`, or `window_size:grow`.
///
/// # Errors
/// Returns [`WorkspaceError::InvalidInput`] for a name the config does not know.
pub fn parse_slot(raw: &str) -> Result<WorkspaceHotkeySlot, WorkspaceError> {
    let invalid = || WorkspaceError::InvalidInput(format!("unknown hotkey slot '{raw}'"));
    let value = match raw.split_once(':') {
        None => Value::String(raw.to_owned()),
        Some((name, payload)) => {
            let argument = payload
                .parse::<u64>()
                .map_or_else(|_| Value::String(payload.to_owned()), Value::from);
            let mut wrapped = Map::new();
            wrapped.insert(name.to_owned(), argument);
            Value::Object(wrapped)
        }
    };
    serde_json::from_value(value).map_err(|_| invalid())
}

/// The spelling [`parse_slot`] accepts for `slot`, as it appears in `config.toml`.
#[must_use]
pub fn slot_name(slot: WorkspaceHotkeySlot) -> String {
    match serde_json::to_value(slot) {
        Ok(Value::String(name)) => name,
        Ok(Value::Object(wrapped)) => {
            wrapped
                .into_iter()
                .next()
                .map_or_else(String::new, |(name, argument)| match argument {
                    Value::String(text) => format!("{name}:{text}"),
                    other => format!("{name}:{other}"),
                })
        }
        _ => String::new(),
    }
}

/// Hotkey bindings as `(slot name, combo)` pairs, in the config's order.
#[must_use]
pub fn hotkey_rows(hotkeys: &BTreeMap<WorkspaceHotkeySlot, KeyCombo>) -> Vec<(String, KeyCombo)> {
    hotkeys
        .iter()
        .map(|(slot, combo)| (slot_name(*slot), combo.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_000;

    fn profile_with_plan(names: &[&str]) -> WorkspaceProfile {
        let mut profile = WorkspaceProfile::new(Uuid::new_v4(), "Work", "KEY", NOW);
        profile.launch_plan = Some(LaunchPlan {
            mode: openlogi_workspaces_core::profile::LaunchMode::Sequential,
            items: names
                .iter()
                .map(|name| LaunchItem::new(AppRef::new(None, *name)))
                .collect(),
        });
        profile
    }

    fn order(profile: &WorkspaceProfile) -> Vec<String> {
        profile
            .launch_plan
            .as_ref()
            .map(|plan| {
                plan.items
                    .iter()
                    .map(|item| item.app.name.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn move_up_and_down_swap_neighbours() {
        let mut profile = profile_with_plan(&["A", "B", "C"]);
        apply_launch_edit(
            &mut profile,
            &LaunchEdit::Move {
                app: "b".into(),
                direction: MoveDirection::Up,
            },
        )
        .expect("move B up");
        assert_eq!(order(&profile), ["B", "A", "C"]);

        apply_launch_edit(
            &mut profile,
            &LaunchEdit::Move {
                app: "B".into(),
                direction: MoveDirection::Down,
            },
        )
        .expect("move B down");
        assert_eq!(order(&profile), ["A", "B", "C"]);
    }

    #[test]
    fn move_past_either_edge_is_rejected_and_leaves_order_alone() {
        let mut profile = profile_with_plan(&["A", "B"]);
        let first_up = apply_launch_edit(
            &mut profile,
            &LaunchEdit::Move {
                app: "A".into(),
                direction: MoveDirection::Up,
            },
        );
        assert!(matches!(first_up, Err(WorkspaceError::InvalidInput(_))));
        let last_down = apply_launch_edit(
            &mut profile,
            &LaunchEdit::Move {
                app: "B".into(),
                direction: MoveDirection::Down,
            },
        );
        assert!(matches!(last_down, Err(WorkspaceError::InvalidInput(_))));
        assert_eq!(order(&profile), ["A", "B"]);
    }

    #[test]
    fn unknown_app_is_not_found() {
        let mut profile = profile_with_plan(&["A"]);
        let result = apply_launch_edit(
            &mut profile,
            &LaunchEdit::SetEnabled {
                app: "Ghost".into(),
                enabled: false,
            },
        );
        assert!(matches!(result, Err(WorkspaceError::NotFound(_))));
    }

    #[test]
    fn set_delay_is_clamped_and_enable_toggles() {
        let mut profile = profile_with_plan(&["A"]);
        apply_launch_edit(
            &mut profile,
            &LaunchEdit::SetDelay {
                app: "A".into(),
                secs: 500.0,
            },
        )
        .expect("set delay");
        let plan = profile.launch_plan.as_ref().expect("plan");
        assert!((plan.items[0].delay_after_secs() - 60.0).abs() < f64::EPSILON);

        apply_launch_edit(
            &mut profile,
            &LaunchEdit::SetEnabled {
                app: "A".into(),
                enabled: false,
            },
        )
        .expect("disable");
        assert!(!profile.launch_plan.as_ref().expect("plan").items[0].enabled);
    }

    #[test]
    fn parse_rejects_two_edits_and_bad_values() {
        assert_eq!(parse_launch_edit(None, None, None, None), Ok(None));
        assert!(matches!(
            parse_launch_edit(None, None, Some("A"), Some("B")),
            Err(WorkspaceError::InvalidInput(_))
        ));
        assert!(matches!(
            parse_launch_edit(Some(&args(&["A", "soon"])), None, None, None),
            Err(WorkspaceError::InvalidInput(_))
        ));
        assert!(matches!(
            parse_launch_edit(Some(&args(&["A", "NaN"])), None, None, None),
            Err(WorkspaceError::InvalidInput(_))
        ));
        assert!(matches!(
            parse_launch_edit(None, Some(&args(&["A", "sideways"])), None, None),
            Err(WorkspaceError::InvalidInput(_))
        ));
        assert_eq!(
            parse_launch_edit(None, Some(&args(&["A", "UP"])), None, None),
            Ok(Some(LaunchEdit::Move {
                app: "A".into(),
                direction: MoveDirection::Up,
            }))
        );
        assert_eq!(
            parse_launch_edit(None, None, None, Some("A")),
            Ok(Some(LaunchEdit::SetEnabled {
                app: "A".into(),
                enabled: false,
            }))
        );
    }

    #[test]
    fn pin_rule_is_built_trimmed_and_added_then_removed() {
        let id = Uuid::new_v4();
        let rule = new_desktop_pin(id, " com.apple.Safari ", 2, Some("  "), Some(" Docs "))
            .expect("valid pin");
        assert_eq!(rule.bundle_id, "com.apple.Safari");
        assert_eq!(rule.title_contains.as_deref(), Some("Docs"));
        assert_eq!(
            rule.target,
            PinTarget::Desktop {
                display_uuid: None,
                number: 2,
            }
        );

        let mut rules = vec![rule];
        let other = new_desktop_pin(Uuid::new_v4(), "com.a", 1, None, None).expect("valid pin");
        rules.push(other.clone());
        let removed = remove_pin(&mut rules, id).expect("remove existing rule");
        assert_eq!(removed.id, id);
        assert_eq!(rules, vec![other]);
        assert!(matches!(
            remove_pin(&mut rules, id),
            Err(WorkspaceError::NotFound(_))
        ));
    }

    #[test]
    fn pin_rule_rejects_blank_bundle_and_desktop_zero() {
        assert!(matches!(
            new_desktop_pin(Uuid::new_v4(), "  ", 1, None, None),
            Err(WorkspaceError::InvalidInput(_))
        ));
        assert!(matches!(
            new_desktop_pin(Uuid::new_v4(), "com.a", 0, None, None),
            Err(WorkspaceError::InvalidInput(_))
        ));
    }

    #[test]
    fn profile_names_are_trimmed_unique_and_case_insensitive() {
        assert!(matches!(
            normalize_name("   "),
            Err(WorkspaceError::InvalidInput(_))
        ));
        assert_eq!(normalize_name(" Work ").expect("trim"), "Work");

        let mine = WorkspaceProfile::new(Uuid::new_v4(), "Work", "K", NOW).summary();
        let theirs = WorkspaceProfile::new(Uuid::new_v4(), "Play", "K", NOW).summary();
        let list = vec![mine.clone(), theirs];
        assert!(matches!(
            ensure_unique_name(&list, "play", None),
            Err(WorkspaceError::InvalidInput(_))
        ));
        ensure_unique_name(&list, "work", Some(mine.id)).expect("a profile keeps its own name");
    }

    #[test]
    fn copy_gets_new_id_and_name_and_rename_stamps_time() {
        let source = profile_with_plan(&["A"]);
        let new_id = Uuid::new_v4();
        let copy = copy_profile(&source, new_id, "Work copy", 42).expect("copy");
        assert_eq!(copy.id, new_id);
        assert_eq!(copy.name, "Work copy");
        assert_eq!(copy.created_at_ms, 42);
        assert_eq!(copy.launch_plan, source.launch_plan);

        let mut renamed = source.clone();
        rename_profile(&mut renamed, " Office ", 77).expect("rename");
        assert_eq!(renamed.name, "Office");
        assert_eq!(renamed.updated_at_ms, 77);
        assert!(matches!(
            rename_profile(&mut renamed, "", 78),
            Err(WorkspaceError::InvalidInput(_))
        ));
    }

    #[test]
    fn monitor_set_mapping_replaces_and_unmaps() {
        let mut config = AutoProfileConfig::default();
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        assert_eq!(
            map_monitor_set(&mut config, "KEY", first).expect("map"),
            None
        );
        assert_eq!(
            map_monitor_set(&mut config, "key", second).expect("remap"),
            Some(first)
        );
        assert_eq!(config.mappings.len(), 1);
        assert_eq!(config.mappings[0].profile_id, second);

        let removed = unmap_monitor_set(&mut config, "KEY").expect("unmap");
        assert_eq!(removed.profile_id, second);
        assert!(config.mappings.is_empty());
        assert!(matches!(
            unmap_monitor_set(&mut config, "KEY"),
            Err(WorkspaceError::NotFound(_))
        ));
        assert!(matches!(
            map_monitor_set(&mut config, " ", first),
            Err(WorkspaceError::InvalidInput(_))
        ));
    }

    #[test]
    fn hotkey_slots_round_trip_through_their_spelling() {
        for slot in [
            WorkspaceHotkeySlot::WorkspaceNext,
            WorkspaceHotkeySlot::WorkspaceIndex(3),
            WorkspaceHotkeySlot::SnapZone(9),
        ] {
            assert_eq!(parse_slot(&slot_name(slot)).expect("parse"), slot);
        }
        assert_eq!(
            slot_name(WorkspaceHotkeySlot::WorkspaceIndex(3)),
            "workspace_index:3"
        );
        assert!(matches!(
            parse_slot("bogus"),
            Err(WorkspaceError::InvalidInput(_))
        ));
        assert!(matches!(
            parse_slot("workspace_index:x"),
            Err(WorkspaceError::InvalidInput(_))
        ));
    }
}
