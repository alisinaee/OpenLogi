//! Pure Auto-Profile decision rules, per-app Window Rules, and shortcut conflict checks.

use openlogi_core::binding::KeyCombo;
use openlogi_core::workspaces::WorkspaceHotkeySlot;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Trigger that can fire an automatic workspace profile restore.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AutoProfileTrigger {
    /// Connected monitor set changed (dock plugged/unplugged).
    MonitorChange,
    /// System woke from sleep.
    Wake,
    /// Screen unlocked.
    Unlock,
}

pub use openlogi_core::workspaces::{AutoProfileConfig, AutoProfileMapping};

/// Decide whether an automatic restore should fire for `trigger` and `monitor_set_key`.
#[must_use]
pub fn decide_auto_profile(
    cfg: &AutoProfileConfig,
    trigger: AutoProfileTrigger,
    monitor_set_key: &str,
    last_run_ms: Option<i64>,
    now_ms: i64,
) -> Option<Uuid> {
    if !cfg.enabled {
        return None;
    }
    let trigger_allowed = match trigger {
        AutoProfileTrigger::MonitorChange => cfg.on_monitor_change,
        AutoProfileTrigger::Wake => cfg.on_wake,
        AutoProfileTrigger::Unlock => cfg.on_unlock,
    };
    if !trigger_allowed {
        return None;
    }
    if let Some(last) = last_run_ms {
        let cooldown_ms = i64::from(cfg.cooldown_seconds) * 1000;
        if now_ms.saturating_sub(last) < cooldown_ms {
            return None;
        }
    }
    cfg.mappings
        .iter()
        .find(|m| m.monitor_set_key.eq_ignore_ascii_case(monitor_set_key))
        .map(|m| m.profile_id)
}

/// Behavior override applied to matching windows during capture and restore.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WindowRuleAction {
    /// Never move, resize, hide, or quit matching windows.
    Ignore,
    /// Exclude from snap-on-drag tiling.
    AlwaysFloat,
    /// Always include even when minimized or hidden.
    ForceRestore,
}

/// Per-application (and optional title-substring) window rule.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowRule {
    /// Stable rule UUID.
    pub id: Uuid,
    /// Target app bundle ID (case-insensitive).
    pub bundle_id: String,
    /// Optional case-insensitive title substring filter.
    pub title_contains: Option<String>,
    /// Rule action.
    pub action: WindowRuleAction,
    /// Whether this rule is active.
    pub enabled: bool,
}

impl WindowRule {
    /// Whether this rule matches a window with `(bundle_id, title)`.
    #[must_use]
    pub fn matches(&self, bundle_id: Option<&str>, title: Option<&str>) -> bool {
        if !self.enabled {
            return false;
        }
        let Some(bid) = bundle_id else {
            return false;
        };
        if !bid.eq_ignore_ascii_case(&self.bundle_id) {
            return false;
        }
        if let Some(sub) = self.title_contains.as_deref()
            && !sub.is_empty()
        {
            return title
                .is_some_and(|t| t.to_ascii_lowercase().contains(&sub.to_ascii_lowercase()));
        }
        true
    }
}

/// Logical owner of a global keyboard shortcut checked for collisions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShortcutOwner {
    /// OpenLogi Clipboard History toggle hotkey.
    Clipboard,
    /// Global workspace or window-management hotkey slot.
    GlobalSlot(WorkspaceHotkeySlot),
    /// Saved workspace profile hotkey.
    Workspace {
        /// Workspace profile UUID.
        id: Uuid,
        /// Workspace display name.
        name: String,
    },
    /// Saved launch shortcut hotkey.
    LaunchShortcut {
        /// Launch shortcut UUID.
        id: Uuid,
        /// Shortcut display name.
        name: String,
    },
    /// Saved window size preset hotkey.
    WindowSizePreset {
        /// Preset UUID.
        id: Uuid,
        /// Preset title.
        title: String,
    },
}

/// Conflict detected when binding a workspace global shortcut.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutConflict {
    /// Conflicting shortcut combination.
    pub combo: KeyCombo,
    /// Human-readable description of what already owns `combo`.
    pub conflict_with: String,
}

/// Check whether `candidate` collides with another workspace slot, profile hotkey,
/// or the OpenLogi clipboard panel hotkey.
#[must_use]
pub fn check_shortcut_conflict(
    candidate: &KeyCombo,
    existing_bindings: &[(String, KeyCombo)],
    clipboard_hotkey: Option<&KeyCombo>,
) -> Option<ShortcutConflict> {
    if let Some(clip) = clipboard_hotkey
        && clip == candidate
    {
        return Some(ShortcutConflict {
            combo: candidate.clone(),
            conflict_with: "Clipboard History".to_owned(),
        });
    }
    for (owner, combo) in existing_bindings {
        if combo == candidate {
            return Some(ShortcutConflict {
                combo: candidate.clone(),
                conflict_with: owner.clone(),
            });
        }
    }
    None
}

/// Suggest the first unused `Ctrl+Alt+1`..`Ctrl+Alt+9` combination that is not
/// in `taken` and does not match `clipboard_hotkey`.
#[must_use]
pub fn suggest_free_shortcut(
    taken: &[KeyCombo],
    clipboard_hotkey: Option<&KeyCombo>,
) -> Option<KeyCombo> {
    for digit in 1..=9 {
        let Ok(candidate) = format!("Ctrl+Alt+{digit}").parse::<KeyCombo>() else {
            continue;
        };
        if clipboard_hotkey == Some(&candidate) {
            continue;
        }
        if !taken.iter().any(|existing| existing == &candidate) {
            return Some(candidate);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_profile_respects_trigger_and_cooldown() {
        let pid = Uuid::from_u128(42);
        let cfg = AutoProfileConfig {
            enabled: true,
            on_monitor_change: true,
            on_wake: false,
            on_unlock: true,
            delay_seconds: 2,
            cooldown_seconds: 10,
            mappings: vec![AutoProfileMapping {
                monitor_set_key: "A+B".to_owned(),
                profile_id: pid,
            }],
        };
        assert_eq!(
            decide_auto_profile(&cfg, AutoProfileTrigger::MonitorChange, "a+b", None, 10_000),
            Some(pid)
        );
        assert_eq!(
            decide_auto_profile(
                &cfg,
                AutoProfileTrigger::MonitorChange,
                "A+B",
                Some(5_000),
                10_000
            ),
            None
        );
        assert_eq!(
            decide_auto_profile(&cfg, AutoProfileTrigger::Wake, "A+B", None, 20_000),
            None
        );
    }

    #[test]
    fn window_rule_matches_bundle_and_optional_title() {
        let rule = WindowRule {
            id: Uuid::nil(),
            bundle_id: "com.apple.Finder".to_owned(),
            title_contains: Some("Downloads".to_owned()),
            action: WindowRuleAction::Ignore,
            enabled: true,
        };
        assert!(rule.matches(Some("com.apple.finder"), Some("My Downloads Folder")));
        assert!(!rule.matches(Some("com.apple.finder"), Some("Desktop")));
        assert!(!rule.matches(Some("com.apple.Safari"), Some("Downloads")));
    }

    #[test]
    fn shortcut_conflict_detects_clipboard_and_existing_slots() {
        let combo: KeyCombo = "Ctrl+Alt+1".parse().expect("valid combo");
        let clip: KeyCombo = "Ctrl+Alt+1".parse().expect("valid combo");
        let c = check_shortcut_conflict(&combo, &[], Some(&clip)).expect("must conflict");
        assert_eq!(c.conflict_with, "Clipboard History");

        let other: KeyCombo = "Ctrl+Alt+2".parse().expect("valid combo");
        let bindings = vec![("Workspace: Work".to_owned(), other.clone())];
        let c2 = check_shortcut_conflict(&other, &bindings, Some(&clip)).expect("must conflict");
        assert_eq!(c2.conflict_with, "Workspace: Work");
    }

    #[test]
    fn suggest_free_shortcut_picks_first_available_ctrl_alt_digit() {
        assert_eq!(
            suggest_free_shortcut(&[], None),
            Some("Ctrl+Alt+1".parse().expect("valid"))
        );
        let taken = vec![
            "Ctrl+Alt+1".parse().expect("valid"),
            "Ctrl+Alt+2".parse().expect("valid"),
        ];
        let clip: KeyCombo = "Ctrl+Alt+3".parse().expect("valid");
        assert_eq!(
            suggest_free_shortcut(&taken, Some(&clip)),
            Some("Ctrl+Alt+4".parse().expect("valid"))
        );
        let all_nine: Vec<KeyCombo> = (1..=9)
            .map(|n| format!("Ctrl+Alt+{n}").parse().expect("valid"))
            .collect();
        assert_eq!(suggest_free_shortcut(&all_nine, None), None);
    }
}
