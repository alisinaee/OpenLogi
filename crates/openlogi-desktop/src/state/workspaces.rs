//! Native Workspaces preferences: the app-wide [`WorkspaceSettings`] edited by
//! the Workspaces Settings page.

use openlogi_core::workspaces::WorkspaceSettings;

use super::events::StateEvents;
use super::{AppState, StateEvent};

impl AppState {
    /// Current native Workspaces preferences (`[app_settings.workspaces]`).
    #[must_use]
    pub fn workspace_settings(&self) -> &WorkspaceSettings {
        &self.config.app_settings.workspaces
    }

    /// Apply `edit` to the Workspaces preferences, persist to `config.toml`,
    /// and ask `openlogi-agent` to reload the config.
    pub fn commit_workspace_settings(
        &mut self,
        edit: impl FnOnce(&mut WorkspaceSettings),
    ) -> StateEvents {
        let mut next = self.config.app_settings.workspaces.clone();
        edit(&mut next);
        if next == self.config.app_settings.workspaces {
            return StateEvent::SettingsChanged.into();
        }
        self.config
            .edit(|config| config.app_settings.workspaces = next);
        let _ = self.persist_and_reload("workspace setting");
        StateEvent::SettingsChanged.into()
    }
}
