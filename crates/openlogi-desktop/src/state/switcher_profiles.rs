//! The app switcher's saved profiles: named copies of the layout and its pages.

use openlogi_core::switcher_layout::{
    LayoutError, SwitcherLayout, SwitcherPage, SwitcherProfile, validate_profiles,
};

use super::events::StateEvents;
use super::{AppState, StateEvent};

impl AppState {
    /// Save `layout` and `pages` as the profile `name`, replacing the profile
    /// of that name (ignoring case) or adding one.
    ///
    /// # Errors
    ///
    /// Returns the rule the new profile list breaks (a bad name, too many
    /// profiles, an invalid layout); nothing is written then.
    pub fn save_switcher_profile(
        &mut self,
        name: &str,
        layout: SwitcherLayout,
        pages: Vec<SwitcherPage>,
    ) -> Result<StateEvents, LayoutError> {
        let name = name.trim().to_owned();
        let profile = SwitcherProfile {
            name,
            layout,
            pages,
        };
        let mut profiles = self.config.app_settings.app_switcher_profiles.clone();
        let lower = profile.name.to_lowercase();
        match profiles
            .iter_mut()
            .find(|stored| stored.name.to_lowercase() == lower)
        {
            Some(stored) => *stored = profile,
            None => profiles.push(profile),
        }
        self.commit_switcher_profiles(profiles)
    }

    /// Delete the profile `name`. An unknown name writes nothing.
    ///
    /// # Errors
    ///
    /// Returns an error when the remaining profiles do not validate.
    pub fn delete_switcher_profile(&mut self, name: &str) -> Result<StateEvents, LayoutError> {
        let mut profiles = self.config.app_settings.app_switcher_profiles.clone();
        profiles.retain(|stored| stored.name != name);
        self.commit_switcher_profiles(profiles)
    }

    /// Rename the profile `old` to `new`. An unknown `old` writes nothing.
    ///
    /// # Errors
    ///
    /// Returns the rule the new name breaks (empty, too long, taken by another
    /// profile); nothing is written then.
    pub fn rename_switcher_profile(
        &mut self,
        old: &str,
        new: &str,
    ) -> Result<StateEvents, LayoutError> {
        let mut profiles = self.config.app_settings.app_switcher_profiles.clone();
        if let Some(stored) = profiles.iter_mut().find(|stored| stored.name == old) {
            new.trim().clone_into(&mut stored.name);
        }
        self.commit_switcher_profiles(profiles)
    }

    /// Store `profiles` when they validate and differ from what is stored.
    fn commit_switcher_profiles(
        &mut self,
        profiles: Vec<SwitcherProfile>,
    ) -> Result<StateEvents, LayoutError> {
        validate_profiles(&profiles)?;
        if self.config.app_settings.app_switcher_profiles == profiles {
            return Ok(StateEvent::SettingsChanged.into());
        }
        self.config
            .edit(|config| config.app_settings.app_switcher_profiles = profiles);
        self.persist_and_reload("app switcher profiles setting");
        Ok(StateEvent::SettingsChanged.into())
    }
}
