//! Bindings for pointing devices OpenLogi cannot identify, and the two-button
//! chords every such device shares.
//!
//! The switch is off by default. With it off, no generic binding applies and
//! behaviour is exactly what it was before this table existed.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::app::overlay_for;
use crate::binding::{Action, Binding, ButtonId, PerAppBinding};

use super::Config;

/// Bindings for pointing devices OpenLogi cannot identify.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenericMouseConfig {
    /// Master switch. `false` (the default) leaves every non-Logitech and
    /// unidentified source untouched.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub enabled: bool,
    /// Global bindings. Only the buttons the OS hook can remap alone
    /// (Middle, Back, Forward) are accepted.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bindings: BTreeMap<ButtonId, Binding>,
    /// Per-application overlays, keyed like
    /// [`DeviceConfig::per_app_bindings`](super::DeviceConfig::per_app_bindings).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub per_app_bindings: BTreeMap<String, BTreeMap<ButtonId, PerAppBinding>>,
    /// Two-button chords.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub chords: BTreeMap<MouseChord, Action>,
}

impl GenericMouseConfig {
    /// Whether this table is the default, so a config that never touched it
    /// serializes without a `[generic_mouse]` table.
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Checks that every binding is one a generic mouse can carry.
    ///
    /// # Errors
    ///
    /// Returns [`GenericMouseError::NotOsHookButton`] for a button the OS hook
    /// cannot remap alone, and [`GenericMouseError::HidOnlyBinding`] for a
    /// binding that needs HID++ (gesture or wheel-hold).
    pub fn validate(&self) -> Result<(), GenericMouseError> {
        for (button, binding) in &self.bindings {
            if !button.is_os_hook_button() {
                return Err(GenericMouseError::NotOsHookButton(*button));
            }
            if matches!(binding, Binding::Gesture(_) | Binding::WheelHold(_)) {
                return Err(GenericMouseError::HidOnlyBinding(*button));
            }
        }
        for overlays in self.per_app_bindings.values() {
            for button in overlays.keys() {
                if !button.is_os_hook_button() {
                    return Err(GenericMouseError::NotOsHookButton(*button));
                }
            }
        }
        Ok(())
    }
}

/// A two-button mouse chord.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseChord {
    /// Left and right pressed together, either order.
    LeftRight,
}

/// Why a generic-mouse table is not valid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum GenericMouseError {
    /// The button cannot be remapped alone; only Middle, Back and Forward can.
    #[error("{0:?} cannot be remapped on a generic mouse; use Middle, Back or Forward")]
    NotOsHookButton(ButtonId),
    /// The binding needs HID++ and has no meaning on a generic mouse.
    #[error("{0:?} uses a binding that needs a Logitech device; use a single action or long press")]
    HidOnlyBinding(ButtonId),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_table_is_default_and_disabled() {
        let table = GenericMouseConfig::default();
        assert!(table.is_default());
        assert!(!table.enabled);
        table.validate().expect("the default table is valid");
    }

    #[test]
    fn rejects_left_and_right_as_single_bindings() {
        for button in [ButtonId::LeftClick, ButtonId::RightClick] {
            let table = GenericMouseConfig {
                bindings: BTreeMap::from([(button, Action::PreviousDesktop.into())]),
                ..GenericMouseConfig::default()
            };
            assert_eq!(
                table.validate(),
                Err(GenericMouseError::NotOsHookButton(button))
            );
        }
    }

    #[test]
    fn rejects_gesture_and_wheel_hold_bindings() {
        let gesture = GenericMouseConfig {
            bindings: BTreeMap::from([(ButtonId::Back, Binding::Gesture(BTreeMap::new()))]),
            ..GenericMouseConfig::default()
        };
        assert_eq!(
            gesture.validate(),
            Err(GenericMouseError::HidOnlyBinding(ButtonId::Back))
        );
    }

    #[test]
    fn rejects_non_hook_button_in_per_app_overlay() {
        let table = GenericMouseConfig {
            per_app_bindings: BTreeMap::from([(
                "com.example.App".to_string(),
                BTreeMap::from([(
                    ButtonId::RightClick,
                    PerAppBinding::Single(Action::PreviousDesktop),
                )]),
            )]),
            ..GenericMouseConfig::default()
        };
        assert_eq!(
            table.validate(),
            Err(GenericMouseError::NotOsHookButton(ButtonId::RightClick))
        );
    }

    #[test]
    fn accepts_middle_back_forward_single_and_chord() {
        let table = GenericMouseConfig {
            enabled: true,
            bindings: BTreeMap::from([
                (ButtonId::MiddleClick, Action::PreviousDesktop.into()),
                (ButtonId::Forward, Action::PreviousDesktop.into()),
            ]),
            chords: BTreeMap::from([(MouseChord::LeftRight, Action::PreviousDesktop)]),
            ..GenericMouseConfig::default()
        };
        table
            .validate()
            .expect("middle, forward and a chord are valid");
    }
}

#[cfg(test)]
mod serde_tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn default_config_serializes_without_a_generic_mouse_table() {
        let text = toml::to_string(&Config::default()).expect("serialize");
        assert!(!text.contains("generic_mouse"), "{text}");
    }

    #[test]
    fn enabled_table_round_trips_through_toml() {
        let table = GenericMouseConfig {
            enabled: true,
            bindings: BTreeMap::from([(ButtonId::MiddleClick, Action::PreviousDesktop.into())]),
            chords: BTreeMap::from([(MouseChord::LeftRight, Action::PreviousDesktop)]),
            ..GenericMouseConfig::default()
        };
        let text = toml::to_string(&table).expect("serialize");
        assert!(text.contains("enabled = true"), "{text}");
        assert!(text.contains("left_right"), "{text}");
        let back: GenericMouseConfig = toml::from_str(&text).expect("deserialize");
        assert_eq!(back, table);
    }

    #[test]
    fn config_without_the_table_loads_as_default() {
        let text = format!("schema_version = {}\n", crate::config::SCHEMA_VERSION);
        let config: Config = toml::from_str(&text).expect("old config parses");
        assert!(config.generic_mouse.is_default());
    }
}

impl Config {
    /// The generic-mouse bindings that apply to a press while `app` is in
    /// front: the global bindings with the matching per-application overlay on
    /// top. Empty when the switch is off, so an off table never remaps anything.
    #[must_use]
    pub fn generic_mouse_bindings_for(&self, app: Option<&str>) -> BTreeMap<ButtonId, Binding> {
        let table = &self.generic_mouse;
        if !table.enabled {
            return BTreeMap::new();
        }
        let mut bindings = table.bindings.clone();
        if let Some(overlays) =
            app.and_then(|app| overlay_for(&table.per_app_bindings, &self.apps, app))
        {
            for (button, binding) in overlays {
                let binding = match binding {
                    PerAppBinding::Single(action) => Binding::Single(action.clone()),
                    PerAppBinding::LongPress(long) => Binding::LongPress(long.clone()),
                };
                bindings.insert(*button, binding);
            }
        }
        bindings
    }
}

#[cfg(test)]
mod resolve_tests {
    use super::*;
    use crate::config::Config;

    fn config(enabled: bool) -> Config {
        Config {
            generic_mouse: GenericMouseConfig {
                enabled,
                bindings: BTreeMap::from([(ButtonId::MiddleClick, Action::PreviousDesktop.into())]),
                per_app_bindings: BTreeMap::from([(
                    "com.example.App".to_string(),
                    BTreeMap::from([(
                        ButtonId::MiddleClick,
                        PerAppBinding::Single(Action::NextDesktop),
                    )]),
                )]),
                ..GenericMouseConfig::default()
            },
            ..Config::default()
        }
    }

    #[test]
    fn switch_off_resolves_to_nothing() {
        assert!(config(false).generic_mouse_bindings_for(None).is_empty());
    }

    #[test]
    fn per_app_overlay_wins_over_the_global_binding_for_that_app() {
        let config = config(true);
        let in_app = config.generic_mouse_bindings_for(Some("com.example.App"));
        assert_eq!(
            in_app.get(&ButtonId::MiddleClick),
            Some(&Binding::Single(Action::NextDesktop))
        );
        let elsewhere = config.generic_mouse_bindings_for(Some("com.other.App"));
        assert_eq!(
            elsewhere.get(&ButtonId::MiddleClick),
            Some(&Binding::Single(Action::PreviousDesktop))
        );
    }
}

impl Config {
    /// The generic-mouse chords in effect. Empty when the switch is off, so an
    /// off table never completes a chord.
    #[must_use]
    pub fn generic_mouse_chords(&self) -> BTreeMap<MouseChord, Action> {
        if self.generic_mouse.enabled {
            self.generic_mouse.chords.clone()
        } else {
            BTreeMap::new()
        }
    }
}
