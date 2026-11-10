//! Keyboard key triggers and the global keyboard-bindings section.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::FunctionKey;
use crate::binding::Action;

/// Letters, digits and space a trigger may name beyond [`FunctionKey`]. Each is
/// the macOS virtual keycode of its key on the US layout (a physical position,
/// not a character), which is what the OS hook reports. A second table of these
/// lives in `openlogi-inject`; this one is the config owner's, kept small so
/// parsing never depends on a platform crate.
const PLAIN_KEYS: &[(&str, u16)] = &[
    ("a", 0x00),
    ("s", 0x01),
    ("d", 0x02),
    ("f", 0x03),
    ("h", 0x04),
    ("g", 0x05),
    ("z", 0x06),
    ("x", 0x07),
    ("c", 0x08),
    ("v", 0x09),
    ("b", 0x0B),
    ("q", 0x0C),
    ("w", 0x0D),
    ("e", 0x0E),
    ("r", 0x0F),
    ("y", 0x10),
    ("t", 0x11),
    ("1", 0x12),
    ("2", 0x13),
    ("3", 0x14),
    ("4", 0x15),
    ("6", 0x16),
    ("5", 0x17),
    ("9", 0x19),
    ("7", 0x1A),
    ("8", 0x1C),
    ("0", 0x1D),
    ("o", 0x1F),
    ("u", 0x20),
    ("i", 0x22),
    ("p", 0x23),
    ("l", 0x25),
    ("j", 0x26),
    ("k", 0x28),
    ("n", 0x2D),
    ("m", 0x2E),
    ("space", 0x31),
];

/// The keycode a lowercase key name stands for, across [`FunctionKey`] and the
/// plain keys.
fn keycode_for_name(name: &str) -> Option<u16> {
    FunctionKey::from_name(name)
        .map(FunctionKey::keycode)
        .or_else(|| {
            PLAIN_KEYS
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, code)| *code)
        })
}

/// The lowercase name of a keycode, across [`FunctionKey`] and the plain keys.
fn name_for_keycode(keycode: u16) -> Option<&'static str> {
    FunctionKey::from_keycode(keycode)
        .map(FunctionKey::name)
        .or_else(|| {
            PLAIN_KEYS
                .iter()
                .find(|(_, code)| *code == keycode)
                .map(|(n, _)| *n)
        })
}

/// Detectable modifier state: what a keyboard trigger requires, and what the
/// OS hook reports with each key event (`openlogi-hook` re-exports this type).
/// `Fn` is absent: firmware-internal, never reported on non-function-row keys,
/// and so unusable as a trigger (function-key-remapper spec, Appendix A).
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "four independent modifier flags, as the OS reports them"
)]
pub struct KeyModifiers {
    /// Shift held.
    pub shift: bool,
    /// Control held.
    pub control: bool,
    /// Option/Alt held.
    pub option: bool,
    /// Command held.
    pub command: bool,
}

impl KeyModifiers {
    /// True when no modifiers are held.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        !self.shift && !self.control && !self.option && !self.command
    }

    /// True when Cmd, Ctrl or Alt is held. Shift alone does not count: a key
    /// that would otherwise be typed needs one of these to be a trigger.
    #[must_use]
    pub(crate) const fn has_command_control_or_option(self) -> bool {
        self.command || self.control || self.option
    }
}

/// A keyboard trigger: a keycode plus an optional modifier mask. The parse
/// format is `[mod+]+key`, e.g. `"f1"`, `"shift+cmd+f5"`. Modifier names:
/// `shift`, `control` (alias `ctrl`), `option` (alias `alt`), `command`
/// (alias `cmd`). Key names are [`FunctionKey`]'s: `esc`, `f1`..`f19`.
///
/// Serializes as its string form (via `Display`) so it can be a TOML map key:
/// `[keyboard.bindings]` keys are `"f1"`, `"shift+f2"`, etc.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeyTrigger {
    /// Platform virtual keycode (macOS `kVK_*`).
    pub keycode: u16,
    /// Modifier mask that must also be held.
    pub modifiers: KeyModifiers,
}

impl std::fmt::Display for KeyTrigger {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let modifiers = &self.modifiers;
        let mut separator = "";
        for (enabled, name) in [
            (modifiers.shift, "shift"),
            (modifiers.control, "control"),
            (modifiers.option, "option"),
            (modifiers.command, "command"),
        ] {
            if enabled {
                write!(f, "{separator}{name}")?;
                separator = "+";
            }
        }
        let name = name_for_keycode(self.keycode).ok_or(std::fmt::Error)?;
        write!(f, "{separator}{name}")
    }
}

// String-form serde so KeyTrigger can be a TOML map key.
impl Serialize for KeyTrigger {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}
impl<'de> Deserialize<'de> for KeyTrigger {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// Error returned by [`KeyTrigger`]'s `FromStr` impl.
#[derive(Debug, Error)]
#[error("invalid key trigger: {0}")]
pub struct ParseTriggerError(pub String);

impl std::str::FromStr for KeyTrigger {
    type Err = ParseTriggerError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut mods = KeyModifiers::default();
        let parts: Vec<&str> = s.split('+').map(str::trim).collect();
        if parts.is_empty() || parts.iter().any(|p| p.is_empty()) {
            return Err(ParseTriggerError("empty segment".into()));
        }
        // All but the last segment must be modifiers; the last is the key.
        let (mod_parts, key_part) = parts.split_at(parts.len() - 1);
        for part in mod_parts {
            match part.to_ascii_lowercase().as_str() {
                "shift" => mods.shift = true,
                "control" | "ctrl" => mods.control = true,
                "option" | "alt" => mods.option = true,
                "command" | "cmd" => mods.command = true,
                other => return Err(ParseTriggerError(format!("unknown modifier '{other}'"))),
            }
        }
        let key = key_part[0].to_ascii_lowercase();
        let keycode = keycode_for_name(&key)
            .ok_or_else(|| ParseTriggerError(format!("unknown key '{key}'")))?;
        // A letter, digit or space with no Cmd, Ctrl or Alt would swallow ordinary
        // typing. Only the function row may be bare, or carry Shift alone.
        let is_function_row = FunctionKey::from_name(&key).is_some();
        if !is_function_row && !mods.has_command_control_or_option() {
            return Err(ParseTriggerError(format!(
                "'{key}' needs cmd, ctrl or alt: a bare letter, digit or space would swallow typing"
            )));
        }
        Ok(KeyTrigger {
            keycode,
            modifiers: mods,
        })
    }
}

/// The top-level `[keyboard]` table. Bindings are keyed by [`KeyTrigger`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyboardConfig {
    /// Function-key trigger → action map for the remapper.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bindings: BTreeMap<KeyTrigger, Action>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ten_representative_triggers_round_trip_through_their_string_form() {
        for text in [
            "esc",
            "f1",
            "shift+f2",
            "f13",
            "cmd+k",
            "shift+cmd+k",
            "ctrl+alt+space",
            "option+1",
            "command+f5",
            "control+shift+z",
        ] {
            let trigger: KeyTrigger = text.parse().expect(text);
            let shown = trigger.to_string();
            let again: KeyTrigger = shown.parse().expect(&shown);
            assert_eq!(again, trigger, "{text} displays as {shown}");
        }
    }

    #[test]
    fn a_bare_letter_digit_or_space_is_rejected() {
        for text in ["k", "1", "space", "shift+k", "shift+space"] {
            assert!(
                text.parse::<KeyTrigger>().is_err(),
                "{text} would swallow typing"
            );
        }
    }

    #[test]
    fn function_row_keys_may_be_bare_or_shifted() {
        for text in ["esc", "f1", "shift+f2"] {
            text.parse::<KeyTrigger>().expect(text);
        }
    }

    #[test]
    fn cmd_ctrl_or_alt_admits_a_plain_key() {
        for text in ["cmd+k", "ctrl+space", "alt+3"] {
            text.parse::<KeyTrigger>().expect(text);
        }
    }

    #[test]
    fn unknown_keys_and_modifiers_are_rejected() {
        "cmd+notakey"
            .parse::<KeyTrigger>()
            .expect_err("unknown key");
        "hyper+k"
            .parse::<KeyTrigger>()
            .expect_err("unknown modifier");
    }
}
