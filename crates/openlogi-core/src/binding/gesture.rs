//! Gesture-button direction slots (swipe + click).

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use super::action::Action;

/// One of the five sub-bindings on the gesture button: hold + swipe up/down/
/// left/right or a plain click without movement. Logi ships these as
/// independent assignments (`SLOT_NAME_GESTURE_*_BUTTON` in the
/// `device_gesture_buttons_image` metadata block) — OpenLogi mirrors the
/// same shape.
///
/// Variant identifiers are TOML-stable: renames are migration events.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum GestureDirection {
    /// Hold + swipe up (negative raw-XY `dy`).
    Up,
    /// Hold + swipe down (positive raw-XY `dy`).
    Down,
    /// Hold + swipe left (negative raw-XY `dx`).
    Left,
    /// Hold + swipe right (positive raw-XY `dx`).
    Right,
    /// A press-and-release that never committed a swipe — the gesture
    /// button's plain-click slot.
    Click,
    /// A press held past [`LONG_PRESS_THRESHOLD`](crate::binding::LONG_PRESS_THRESHOLD)
    /// and released without committing a swipe. Optional: an unbound hold
    /// falls back to [`Click`](Self::Click). Appended last, so the wire
    /// encoding of the other directions is unchanged.
    Hold,
}

impl GestureDirection {
    /// All five direction slots, swipes first and [`Click`](Self::Click) last.
    /// Iterated to seed or complete a full gesture map — see
    /// [`Binding::fill_gesture_defaults`](crate::binding::Binding::fill_gesture_defaults)
    /// and [`default_binding_for`](crate::binding::default_binding_for).
    pub const ALL: [GestureDirection; 5] = [
        GestureDirection::Up,
        GestureDirection::Down,
        GestureDirection::Left,
        GestureDirection::Right,
        GestureDirection::Click,
    ];

    /// Every slot the editor lists: [`ALL`](Self::ALL), then the optional
    /// [`Hold`](Self::Hold). `Hold` is not in `ALL`, so a seeded map never
    /// binds it and a hold keeps clicking until the user chooses otherwise.
    pub const LISTED: [GestureDirection; 6] = [
        GestureDirection::Up,
        GestureDirection::Down,
        GestureDirection::Left,
        GestureDirection::Right,
        GestureDirection::Click,
        GestureDirection::Hold,
    ];

    /// The action `map` binds to this slot. An unbound [`Hold`](Self::Hold)
    /// resolves to the [`Click`](Self::Click) slot's action.
    #[must_use]
    pub fn bound_in(self, map: &BTreeMap<GestureDirection, Action>) -> Option<&Action> {
        map.get(&self).or_else(|| match self {
            GestureDirection::Hold => map.get(&GestureDirection::Click),
            _ => None,
        })
    }

    /// Human-readable label for popovers and tooltips.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            GestureDirection::Up => "Up",
            GestureDirection::Down => "Down",
            GestureDirection::Left => "Left",
            GestureDirection::Right => "Right",
            GestureDirection::Click => "Click",
            GestureDirection::Hold => "Hold",
        }
    }

    /// Stable catalog key for the localized direction label.
    #[must_use]
    pub fn translation_key(self) -> &'static str {
        match self {
            GestureDirection::Up => "common.up",
            GestureDirection::Down => "common.down",
            GestureDirection::Left => "common.left",
            GestureDirection::Right => "common.right",
            GestureDirection::Click => "common.click",
            GestureDirection::Hold => "common.hold",
        }
    }
}

impl fmt::Display for GestureDirection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unbound_hold_falls_back_to_the_click() {
        let map = BTreeMap::from([(GestureDirection::Click, Action::AppSwitcher)]);
        assert_eq!(
            GestureDirection::Hold.bound_in(&map),
            Some(&Action::AppSwitcher)
        );
        assert_eq!(GestureDirection::Up.bound_in(&map), None);
    }

    #[test]
    fn a_bound_hold_keeps_its_own_action() {
        let map = BTreeMap::from([
            (GestureDirection::Click, Action::MissionControl),
            (GestureDirection::Hold, Action::AppSwitcher),
        ]);
        assert_eq!(
            GestureDirection::Hold.bound_in(&map),
            Some(&Action::AppSwitcher)
        );
        assert_eq!(
            GestureDirection::Click.bound_in(&map),
            Some(&Action::MissionControl)
        );
    }

    #[test]
    fn hold_is_listed_but_never_seeded() {
        assert!(!GestureDirection::ALL.contains(&GestureDirection::Hold));
        assert_eq!(
            GestureDirection::LISTED.last(),
            Some(&GestureDirection::Hold)
        );
    }
}
