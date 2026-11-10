//! The "Any mouse" page's state: the generic-mouse switch, its button bindings
//! and chord, and keyboard shortcut triggers. Every commit goes through the same
//! edit-and-persist path as the mouse bindings, so a failed write rolls back and
//! the agent reloads only a file that actually landed.

use openlogi_core::binding::{Action, Binding, ButtonId};
use openlogi_core::config::{GenericMouseConfig, KeyTrigger, MouseChord};

use super::events::StateEvents;
use super::{AppState, StateEvent};

impl AppState {
    /// The generic-mouse table as stored.
    #[must_use]
    pub(crate) fn generic_mouse(&self) -> &GenericMouseConfig {
        &self.config.generic_mouse
    }

    /// The keyboard shortcut triggers as stored, keyed by trigger.
    #[must_use]
    pub(crate) fn keyboard_shortcuts(&self) -> &std::collections::BTreeMap<KeyTrigger, Action> {
        &self.config.keyboard.bindings
    }

    /// Turn the generic-mouse bindings on or off. Other mice are never touched
    /// while off.
    pub fn commit_generic_enabled(&mut self, enabled: bool) -> StateEvents {
        self.config
            .edit(|config| config.generic_mouse.enabled = enabled);
        self.persist_and_reload("any-mouse switch");
        StateEvent::SettingsChanged.into()
    }

    /// Set or remove the generic binding of one button. `None` removes it, so
    /// the button stops being remapped on other mice.
    pub fn commit_generic_binding(
        &mut self,
        button: ButtonId,
        binding: Option<Binding>,
    ) -> StateEvents {
        self.config.edit(|config| match binding {
            Some(binding) => {
                config.generic_mouse.bindings.insert(button, binding);
            }
            None => {
                config.generic_mouse.bindings.remove(&button);
            }
        });
        self.persist_and_reload("any-mouse binding");
        StateEvent::SettingsChanged.into()
    }

    /// Set or remove the left + right chord's action. `None` removes it.
    pub fn commit_generic_chord(&mut self, action: Option<Action>) -> StateEvents {
        self.config.edit(|config| match action {
            Some(action) => {
                config
                    .generic_mouse
                    .chords
                    .insert(MouseChord::LeftRight, action);
            }
            None => {
                config.generic_mouse.chords.remove(&MouseChord::LeftRight);
            }
        });
        self.persist_and_reload("any-mouse chord");
        StateEvent::SettingsChanged.into()
    }

    /// Bind a keyboard trigger to an action, or remove it when `action` is
    /// `None`. The trigger is already parsed, so only valid triggers get here.
    pub fn commit_keyboard_shortcut(
        &mut self,
        trigger: KeyTrigger,
        action: Option<Action>,
    ) -> StateEvents {
        self.config.edit(|config| match action {
            Some(action) => {
                config.keyboard.bindings.insert(trigger, action);
            }
            None => {
                config.keyboard.bindings.remove(&trigger);
            }
        });
        self.persist_and_reload("keyboard shortcut");
        StateEvent::SettingsChanged.into()
    }
}
