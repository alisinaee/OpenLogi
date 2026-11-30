//! Clipboard history preferences: the app-wide [`ClipboardSettings`] the
//! Clipboard Settings page edits.

use openlogi_core::clipboard::ClipboardSettings;

use super::events::StateEvents;
use super::{AppState, StateEvent};

impl AppState {
    /// The clipboard history preferences. Read-only; change them through
    /// [`Self::commit_clipboard_settings`] so the change is persisted.
    #[must_use]
    pub fn clipboard_settings(&self) -> &ClipboardSettings {
        &self.config.app_settings.clipboard
    }

    /// Apply `edit` to the clipboard preferences, persist them, and have the
    /// agent reload the config (the hotkey and capture follow it). An edit that
    /// changes nothing writes nothing and is still reported.
    pub fn commit_clipboard_settings(
        &mut self,
        edit: impl FnOnce(&mut ClipboardSettings),
    ) -> StateEvents {
        let mut next = self.config.app_settings.clipboard.clone();
        edit(&mut next);
        if next == self.config.app_settings.clipboard {
            return StateEvent::SettingsChanged.into();
        }
        self.config
            .edit(|config| config.app_settings.clipboard = next);
        if !self.persist_and_reload("clipboard setting") {
            return StateEvent::SettingsChanged.into();
        }
        StateEvent::SettingsChanged.into()
    }
}
