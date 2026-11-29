//! Atomic JSON persistence for OpenLogi native Workspaces under
//! `<openlogi_data_dir>/workspaces/`.
//!
//! Honors OpenLogi's XDG and dev/prod profile isolation (`openlogi_core::paths`)
//! so local dev builds never mutate production profiles.

use std::collections::HashSet;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use atomic_write_file::AtomicWriteFile;
use openlogi_core::binding::KeyCombo;
use openlogi_core::paths::{PathsError, data_dir};
use openlogi_workspaces_core::legacy_import::{LegacyImportReport, parse_legacy_profile_json};
use openlogi_workspaces_core::profile::{WorkspaceProfile, WorkspaceProfileSummary};
use thiserror::Error;
use uuid::Uuid;

/// Failure reading or writing the workspace store on disk.
#[derive(Debug, Error)]
pub enum StoreError {
    /// Failed to resolve OpenLogi's XDG data directory.
    #[error("could not resolve OpenLogi data directory: {0}")]
    Paths(#[from] PathsError),
    /// Filesystem I/O failed.
    #[error("workspace store I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// JSON serialization or deserialization failed.
    #[error("workspace store JSON error: {0}")]
    Json(#[from] serde_json::Error),
    /// Requested profile does not exist.
    #[error("workspace profile {0} not found")]
    NotFound(Uuid),
}

/// On-disk store rooted at `<openlogi_data_dir>/workspaces/`.
#[derive(Clone, Debug)]
pub struct WorkspaceStore {
    root: PathBuf,
}

impl WorkspaceStore {
    /// Create a store at an explicit root directory (used by tests and custom paths).
    #[must_use]
    pub const fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// Resolve the default store under OpenLogi's XDG data directory, honoring
    /// production vs. dev profile isolation.
    pub fn default_for_openlogi() -> Result<Self, StoreError> {
        Ok(Self::new(data_dir()?.join("workspaces")))
    }

    /// Root directory of this store.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn profiles_dir(&self) -> PathBuf {
        self.root.join("profiles")
    }

    fn trash_dir(&self) -> PathBuf {
        self.root.join("trash")
    }

    fn profile_path(&self, id: Uuid) -> PathBuf {
        self.profiles_dir().join(format!("{id}.json"))
    }

    fn trash_path(&self, id: Uuid) -> PathBuf {
        self.trash_dir().join(format!("{id}.json"))
    }

    /// Save `profile` atomically under `profiles/<uuid>.json`.
    pub fn save_profile(&self, profile: &WorkspaceProfile) -> Result<(), StoreError> {
        write_json_atomic(&self.profile_path(profile.id), profile)
    }

    /// Load a saved profile by `id`.
    pub fn load_profile(&self, id: Uuid) -> Result<WorkspaceProfile, StoreError> {
        let path = self.profile_path(id);
        if !path.exists() {
            return Err(StoreError::NotFound(id));
        }
        let bytes = fs::read(path)?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    /// Load all valid saved profiles, sorted by name (case-insensitive) then UUID.
    pub fn list_profiles(&self) -> Result<Vec<WorkspaceProfile>, StoreError> {
        let dir = self.profiles_dir();
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut profiles = Vec::new();
        for entry in fs::read_dir(&dir)? {
            let path = entry?.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            match fs::read(&path)
                .map_err(StoreError::from)
                .and_then(|bytes| Ok(serde_json::from_slice::<WorkspaceProfile>(&bytes)?))
            {
                Ok(profile) => profiles.push(profile),
                Err(error) => {
                    tracing::warn!(path = %path.display(), %error, "skipping unreadable workspace profile");
                }
            }
        }
        profiles.sort_by(|a, b| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(profiles)
    }

    /// List compact summaries for all saved profiles.
    pub fn list_profile_summaries(&self) -> Result<Vec<WorkspaceProfileSummary>, StoreError> {
        Ok(self
            .list_profiles()?
            .iter()
            .map(WorkspaceProfile::summary)
            .collect())
    }

    /// Soft-delete a profile by moving it to `trash/<uuid>.json` so Workspace
    /// Studio can offer immediate Undo.
    pub fn delete_profile_to_trash(&self, id: Uuid) -> Result<(), StoreError> {
        let src = self.profile_path(id);
        if !src.exists() {
            return Err(StoreError::NotFound(id));
        }
        let dst = self.trash_path(id);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(src, dst)?;
        Ok(())
    }

    /// Restore a previously soft-deleted profile from `trash/<uuid>.json`.
    pub fn restore_deleted_profile(&self, id: Uuid) -> Result<WorkspaceProfile, StoreError> {
        let src = self.trash_path(id);
        if !src.exists() {
            return Err(StoreError::NotFound(id));
        }
        let dst = self.profile_path(id);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(src, dst)?;
        self.load_profile(id)
    }

    /// Non-destructively import profiles from a standalone `WindowsManager`
    /// directory (typically `~/Library/Application Support/WindowsManager`).
    ///
    /// Existing profile UUIDs are skipped (idempotent). Legacy hotkeys that
    /// collide with `existing_hotkeys` are cleared and reported.
    pub fn import_legacy_dir(
        &self,
        source: &Path,
        existing_hotkeys: &HashSet<KeyCombo>,
    ) -> Result<LegacyImportReport, StoreError> {
        let mut report = LegacyImportReport::default();
        let profiles_dir = source.join("Profiles");
        if !profiles_dir.is_dir() {
            return Ok(report);
        }
        let mut used_hotkeys = existing_hotkeys.clone();
        for existing in self.list_profiles()? {
            if let Some(hk) = existing.options.hotkey {
                used_hotkeys.insert(hk);
            }
        }
        for entry in fs::read_dir(&profiles_dir)? {
            let path = entry?.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let bytes = match fs::read(&path) {
                Ok(b) => b,
                Err(err) => {
                    report.warnings.push(format!("{}: {err}", path.display()));
                    continue;
                }
            };
            let mut profile = match parse_legacy_profile_json(&bytes) {
                Ok(p) => p,
                Err(err) => {
                    report.warnings.push(format!("{}: {err}", path.display()));
                    continue;
                }
            };
            if self.profile_path(profile.id).exists() {
                report.profiles_skipped += 1;
                continue;
            }
            if let Some(hk) = profile.options.hotkey.clone() {
                if used_hotkeys.contains(&hk) {
                    profile.options.hotkey = None;
                    report.cleared_hotkey_profiles.push(profile.name.clone());
                } else {
                    used_hotkeys.insert(hk);
                }
            }
            self.save_profile(&profile)?;
            report.profiles_imported += 1;
        }
        Ok(report)
    }
}

/// Atomically serialize `value` as pretty JSON to `path`, creating parent
/// directories if necessary.
pub fn write_json_atomic<T: serde::Serialize>(path: &Path, value: &T) -> Result<(), StoreError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(value)?;
    let mut file = AtomicWriteFile::options().open(path)?;
    file.write_all(&bytes)?;
    file.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::fs;
    use std::str::FromStr as _;

    use openlogi_core::binding::KeyCombo;
    use openlogi_workspaces_core::profile::WorkspaceProfile;
    use tempfile::TempDir;
    use uuid::Uuid;

    use super::WorkspaceStore;

    #[test]
    fn save_load_trash_and_restore_profile_round_trip() {
        let dir = TempDir::new().expect("tempdir");
        let store = WorkspaceStore::new(dir.path().to_path_buf());
        let id = Uuid::from_u128(99);
        let profile = WorkspaceProfile::new(id, "Coding", "disp-1", 1_700_000_000_000);

        store.save_profile(&profile).expect("save");
        assert_eq!(store.load_profile(id).expect("load"), profile);
        assert_eq!(store.list_profile_summaries().expect("list").len(), 1);

        store.delete_profile_to_trash(id).expect("trash");
        let _ = store
            .load_profile(id)
            .expect_err("trashed profile should not load");

        let restored = store.restore_deleted_profile(id).expect("restore");
        assert_eq!(restored, profile);
    }

    #[test]
    fn legacy_import_is_idempotent_and_clears_conflicting_hotkeys() {
        let dest = TempDir::new().expect("dest");
        let legacy = TempDir::new().expect("legacy");
        let profiles_dir = legacy.path().join("Profiles");
        fs::create_dir_all(&profiles_dir).expect("mkdir");
        fs::write(
            profiles_dir.join("work.json"),
            br#"{
                "schemaVersion": 1,
                "id": "11111111-2222-3333-4444-555555555555",
                "name": "Work",
                "createdAt": 750000000.0,
                "monitorSetKey": "M1",
                "displays": [],
                "spaces": [],
                "windows": [],
                "options": { "hotkey": "ctrl+opt+cmd+1" }
            }"#,
        )
        .expect("write legacy");

        let store = WorkspaceStore::new(dest.path().to_path_buf());
        let conflicting = HashSet::from([KeyCombo::from_str("Ctrl+Alt+Cmd+1").expect("combo")]);

        let first = store
            .import_legacy_dir(legacy.path(), &conflicting)
            .expect("first import");
        assert_eq!(first.profiles_imported, 1);
        assert_eq!(first.profiles_skipped, 0);
        assert_eq!(first.cleared_hotkey_profiles, vec!["Work"]);

        let second = store
            .import_legacy_dir(legacy.path(), &conflicting)
            .expect("second import");
        assert_eq!(second.profiles_imported, 0);
        assert_eq!(second.profiles_skipped, 1);
    }

    #[test]
    fn default_store_resolves_under_openlogi_data_dir() {
        let store = WorkspaceStore::default_for_openlogi().expect("default store");
        assert!(store.root().ends_with("workspaces"));
        assert!(
            !store
                .root()
                .to_string_lossy()
                .contains("Application Support/WindowsManager")
        );
    }
}
