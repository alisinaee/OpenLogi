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
use openlogi_workspaces_core::shortcut::{LaunchShortcut, LaunchShortcutSummary};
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

    fn shortcuts_dir(&self) -> PathBuf {
        self.root.join("shortcuts")
    }

    fn shortcut_path(&self, id: Uuid) -> PathBuf {
        self.shortcuts_dir().join(format!("{id}.json"))
    }

    /// Save `shortcut` atomically under `shortcuts/<uuid>.json`.
    pub fn save_shortcut(&self, shortcut: &LaunchShortcut) -> Result<(), StoreError> {
        write_json_atomic(&self.shortcut_path(shortcut.id), shortcut)
    }

    /// Load a saved shortcut by `id`.
    pub fn load_shortcut(&self, id: Uuid) -> Result<LaunchShortcut, StoreError> {
        let path = self.shortcut_path(id);
        if !path.exists() {
            return Err(StoreError::NotFound(id));
        }
        let bytes = fs::read(path)?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    /// List all valid saved shortcuts sorted by name (case-insensitive) then UUID.
    pub fn list_shortcuts(&self) -> Result<Vec<LaunchShortcut>, StoreError> {
        let dir = self.shortcuts_dir();
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut shortcuts = Vec::new();
        for entry in fs::read_dir(&dir)? {
            let path = entry?.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            match fs::read(&path)
                .map_err(StoreError::from)
                .and_then(|bytes| Ok(serde_json::from_slice::<LaunchShortcut>(&bytes)?))
            {
                Ok(s) => shortcuts.push(s),
                Err(error) => {
                    tracing::warn!(path = %path.display(), %error, "skipping unreadable launch shortcut");
                }
            }
        }
        shortcuts.sort_by(|a, b| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(shortcuts)
    }

    /// List compact summaries for all saved launch shortcuts.
    pub fn list_shortcut_summaries(&self) -> Result<Vec<LaunchShortcutSummary>, StoreError> {
        Ok(self
            .list_shortcuts()?
            .iter()
            .map(LaunchShortcut::summary)
            .collect())
    }

    /// Soft-delete a shortcut by moving it to `trash/<uuid>.json`.
    pub fn delete_shortcut_to_trash(&self, id: Uuid) -> Result<(), StoreError> {
        let src = self.shortcut_path(id);
        if !src.exists() {
            return Err(StoreError::NotFound(id));
        }
        let trash_dir = self.trash_dir();
        fs::create_dir_all(&trash_dir)?;
        let dst = unique_trash_path(&trash_dir, id)?;
        fs::rename(src, dst)?;
        Ok(())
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
        let trash_dir = self.trash_dir();
        fs::create_dir_all(&trash_dir)?;
        let dst = unique_trash_path(&trash_dir, id)?;
        fs::rename(src, dst)?;
        Ok(())
    }

    /// Restore a previously soft-deleted profile from `trash/<uuid>.json`.
    pub fn restore_deleted_profile(&self, id: Uuid) -> Result<WorkspaceProfile, StoreError> {
        let src = newest_trash_copy(&self.trash_dir(), id)?.ok_or(StoreError::NotFound(id))?;
        let dst = self.profile_path(id);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        // Restoring must never replace a live profile: its path is keyed by id, so a
        // renamed-to-unique copy would no longer load under that id.
        if dst.exists() {
            return Err(StoreError::Io(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!("profile {id} already exists; refusing to overwrite it"),
            )));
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

/// Pick a trash path for `id` that does not overwrite an earlier trashed copy:
/// `<id>.json`, then `<id>-1.json`, `<id>-2.json`, ...
fn unique_trash_path(trash_dir: &Path, id: Uuid) -> Result<PathBuf, StoreError> {
    let first = trash_dir.join(format!("{id}.json"));
    if !first.exists() {
        return Ok(first);
    }
    (1_u32..=u32::MAX)
        .map(|n| trash_dir.join(format!("{id}-{n}.json")))
        .find(|candidate| !candidate.exists())
        .ok_or_else(|| {
            StoreError::Io(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!("no free trash name for profile {id}"),
            ))
        })
}

/// The most recently trashed copy of `id`: the highest `<id>-N.json`, or `<id>.json`
/// when that is the only copy. `unique_trash_path` fills the lowest free suffix, so the
/// highest suffix is the latest trash.
fn newest_trash_copy(trash_dir: &Path, id: Uuid) -> Result<Option<PathBuf>, StoreError> {
    if !trash_dir.is_dir() {
        return Ok(None);
    }
    let prefix = format!("{id}-");
    let mut newest: Option<(u32, PathBuf)> = None;
    for entry in fs::read_dir(trash_dir)? {
        let path = entry?.path();
        let Some(stem) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".json"))
        else {
            continue;
        };
        let rank = if stem == id.to_string() {
            0
        } else if let Some(n) = stem
            .strip_prefix(&prefix)
            .and_then(|n| n.parse::<u32>().ok())
        {
            n
        } else {
            continue;
        };
        if newest.as_ref().is_none_or(|(best, _)| rank > *best) {
            newest = Some((rank, path));
        }
    }
    Ok(newest.map(|(_, path)| path))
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
    fn trashing_same_profile_twice_keeps_both_copies_and_restores_newest() {
        let dir = TempDir::new().expect("tempdir");
        let store = WorkspaceStore::new(dir.path().to_path_buf());
        let id = Uuid::from_u128(7);
        let first = WorkspaceProfile::new(id, "First", "disp-1", 1);
        let second = WorkspaceProfile::new(id, "Second", "disp-1", 2);

        store.save_profile(&first).expect("save first");
        store.delete_profile_to_trash(id).expect("trash first");
        store.save_profile(&second).expect("save second");
        store.delete_profile_to_trash(id).expect("trash second");

        let trashed = fs::read_dir(dir.path().join("trash"))
            .expect("trash dir")
            .count();
        assert_eq!(
            trashed, 2,
            "the earlier trashed copy must not be overwritten"
        );

        let restored = store.restore_deleted_profile(id).expect("restore");
        assert_eq!(restored.name, "Second");
    }

    #[test]
    fn restore_refuses_to_overwrite_a_live_profile() {
        let dir = TempDir::new().expect("tempdir");
        let store = WorkspaceStore::new(dir.path().to_path_buf());
        let id = Uuid::from_u128(8);
        let trashed = WorkspaceProfile::new(id, "Old", "disp-1", 1);
        let live = WorkspaceProfile::new(id, "Live", "disp-1", 2);

        store.save_profile(&trashed).expect("save");
        store.delete_profile_to_trash(id).expect("trash");
        store.save_profile(&live).expect("save live copy");

        let _ = store
            .restore_deleted_profile(id)
            .expect_err("must not overwrite the live profile");
        assert_eq!(store.load_profile(id).expect("load"), live);
        assert!(dir.path().join("trash").join(format!("{id}.json")).exists());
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

    #[test]
    fn schema_v1_profile_fixture_loads_with_defaults() {
        let dir = TempDir::new().expect("tempdir");
        let store = WorkspaceStore::new(dir.path().to_path_buf());
        let id = Uuid::from_u128(0x5151);
        let win_id = Uuid::from_u128(0x5252);
        let profiles_dir = dir.path().join("profiles");
        fs::create_dir_all(&profiles_dir).expect("mkdir");
        fs::write(
            profiles_dir.join(format!("{id}.json")),
            format!(
                r#"{{
  "schema_version": 1,
  "id": "{id}",
  "name": "Legacy Schema 1",
  "icon": "Layers",
  "created_at_ms": 1700000000000,
  "updated_at_ms": 1700000000000,
  "monitor_set_key": "MAIN",
  "displays": [],
  "spaces": [],
  "windows": [
    {{
      "id": "{win_id}",
      "app": {{ "bundle_id": "com.apple.TextEdit", "name": "TextEdit", "executable_path": null }},
      "title": "Notes.txt",
      "title_match": "Any",
      "document_path": null,
      "index_in_app": 0,
      "display_uuid": "MAIN",
      "frame": {{ "x": 10.0, "y": 20.0, "width": 800.0, "height": 600.0 }},
      "relative_frame": {{ "x": 0.0, "y": 0.0, "width": 0.5, "height": 0.5 }},
      "placement": {{ "Desktop": {{ "number": 1 }} }},
      "is_full_screen": false,
      "is_minimized": false,
      "z_index": 0,
      "restore": true,
      "origin": "Captured",
      "zone_name": null,
      "stage": null,
      "resize_limits": null
    }}
  ],
  "options": {{
    "launch_missing_apps": true,
    "restore_full_screen": true,
    "restore_spaces": true,
    "restore_space_order": false,
    "other_apps": "Leave",
    "hotkey": null,
    "add_missing_desktops": false
  }},
  "notes": null,
  "stage_manager_on": null,
  "launch_plan": null,
  "workflows": []
}}"#
            ),
        )
        .expect("write v1 fixture");

        let loaded = store.load_profile(id).expect("load schema v1 fixture");
        assert_eq!(loaded.schema_version, 1);
        assert!(loaded.editor.per_display.is_empty());
        assert!(loaded.editor.gaps.is_none());
        assert!(!loaded.windows[0].locked);
        assert!(loaded.options.show_in_switcher);
        assert!(loaded.options.show_in_menu_bar);
        assert_eq!(
            loaded.options.default_scope,
            openlogi_workspaces_core::profile::DefaultRestoreScope::AllDisplays
        );
        assert!(!loaded.options.restore_minimized);
        assert_eq!(
            loaded.options.stage_manager,
            openlogi_workspaces_core::profile::StageManagerMode::AllStages
        );
    }

    #[test]
    fn profile_editor_tools_round_trip() {
        use openlogi_core::workspaces::{CanvasTools, GridSpec, WindowGaps};
        use openlogi_workspaces_core::profile::PROFILE_SCHEMA_VERSION;

        let dir = TempDir::new().expect("tempdir");
        let store = WorkspaceStore::new(dir.path().to_path_buf());
        let id = Uuid::from_u128(0x5353);
        let mut profile = WorkspaceProfile::new(id, "Editor Tools", "DISP-1", 1_700_000_000_000);
        let tools = CanvasTools {
            grid_enabled: true,
            grid: GridSpec {
                columns: 24,
                rows: 12,
                gap: 4,
            },
            link_enabled: true,
            overlap_lock: true,
            magnet_threshold_pt: 14,
            ..CanvasTools::default()
        };
        profile.editor.set_for("DISP-1", tools);
        profile.editor.gaps = Some(WindowGaps {
            inner_pt: 10,
            outer_pt: 12,
        });

        store.save_profile(&profile).expect("save");
        let loaded = store.load_profile(id).expect("load");
        assert_eq!(loaded.schema_version, PROFILE_SCHEMA_VERSION);
        assert_eq!(loaded.schema_version, 2);
        assert_eq!(loaded, profile);
        assert_eq!(loaded.editor.tools_for("disp-1"), Some(&tools));
    }

    #[test]
    fn shortcut_store_round_trip_and_trash() {
        use openlogi_workspaces_core::shortcut::template_three_finder_folders;

        let dir = TempDir::new().expect("tempdir");
        let store = WorkspaceStore::new(dir.path().to_path_buf());
        let sc = template_three_finder_folders(Uuid::from_u128(0x9999), 1_700_000_000_000);
        store.save_shortcut(&sc).expect("save shortcut");

        let loaded = store.load_shortcut(sc.id).expect("load shortcut");
        assert_eq!(loaded, sc);
        let summaries = store.list_shortcut_summaries().expect("list summaries");
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].item_count, 3);

        store
            .delete_shortcut_to_trash(sc.id)
            .expect("delete shortcut to trash");
        store.load_shortcut(sc.id).unwrap_err();
        assert!(store.list_shortcut_summaries().unwrap().is_empty());
        assert!(
            dir.path()
                .join("trash")
                .join(format!("{}.json", sc.id))
                .exists()
        );
    }
}
