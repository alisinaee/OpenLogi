//! The app switcher's pages: the first layout and the pages after it, stored together.

use openlogi_core::switcher_layout::{SwitcherLayout, SwitcherPage, validate_pages};

use super::events::StateEvents;
use super::{AppState, StateEvent};

impl AppState {
    /// Store the first page and the pages after it as the designer left them.
    /// Pages that fail validation, or equal to what is stored, write nothing.
    pub fn commit_switcher_pages(
        &mut self,
        first: SwitcherLayout,
        extra: Vec<SwitcherPage>,
    ) -> StateEvents {
        let stored = &self.config.app_settings;
        let unchanged = stored.app_switcher_layout == first && stored.app_switcher_pages == extra;
        if unchanged || first.validate().is_err() || validate_pages(&extra).is_err() {
            return StateEvent::SettingsChanged.into();
        }
        self.config.edit(|config| {
            config.app_settings.app_switcher_layout = first;
            config.app_settings.app_switcher_pages = extra;
        });
        self.persist_and_reload("app switcher pages setting");
        StateEvent::SettingsChanged.into()
    }
}

impl AppState {
    /// Store how the switcher looks. An appearance that fails validation, or
    /// equals what is stored, writes nothing.
    pub fn commit_switcher_appearance(
        &mut self,
        appearance: openlogi_core::switcher_layout::Appearance,
    ) -> StateEvents {
        let stored = &self.config.app_settings.app_switcher_appearance;
        if *stored == appearance || appearance.validate().is_err() {
            return StateEvent::SettingsChanged.into();
        }
        self.config.edit(|config| {
            config.app_settings.app_switcher_appearance = appearance;
        });
        self.persist_and_reload("app switcher appearance setting");
        StateEvent::SettingsChanged.into()
    }
}
