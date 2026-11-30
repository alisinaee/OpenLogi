//! `openlogi workspace backup create|list`: snapshots of the macOS Space
//! bindings (`com.apple.spaces`), stored under the Workspace store directory.
//!
//! Backups are always local: there is no agent RPC for them, so `--via` does
//! not apply.

use std::path::{Path, PathBuf};

use clap::Subcommand;
use openlogi_workspaces::space_backup::{SpaceBackupMeta, create_backup, list_backups};
use openlogi_workspaces::store::WorkspaceStore;
use openlogi_workspaces_core::wire::WorkspaceError;

use super::{now_millis, report, report_ws_error};

/// Directory under the Workspace store that holds the backups.
const SPACE_BACKUP_DIR: &str = "space-backups";

/// `openlogi workspace backup` subcommands.
#[derive(Debug, Subcommand)]
pub enum BackupCmd {
    /// Save the current Space bindings as a new backup.
    Create {
        /// Label stored with the backup.
        #[arg(long, default_value = "manual")]
        label: String,
    },
    /// List saved backups, newest first.
    List,
}

/// Run a `backup` subcommand and return its exit code.
pub fn run(cmd: BackupCmd, json: bool) -> u8 {
    let dir = match backup_dir() {
        Ok(dir) => dir,
        Err(e) => return report_ws_error(json, &e),
    };
    match cmd {
        BackupCmd::Create { label } => report(json, create(&dir, &label, now_millis()), |meta| {
            println!(
                "Saved backup {} ('{}', {} bytes).",
                meta.id, meta.label, meta.byte_len
            );
        }),
        BackupCmd::List => report(json, list(&dir), |metas| {
            if metas.is_empty() {
                println!("No Space backups saved.");
            }
            for meta in metas {
                println!(
                    "{}  {}  {}  ({} bytes)",
                    meta.id, meta.created_at_ms, meta.label, meta.byte_len
                );
            }
        }),
    }
}

fn backup_dir() -> Result<PathBuf, WorkspaceError> {
    let store = WorkspaceStore::default_for_openlogi()
        .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
    Ok(store.root().join(SPACE_BACKUP_DIR))
}

fn create(dir: &Path, label: &str, now_ms: i64) -> Result<SpaceBackupMeta, WorkspaceError> {
    let payload = read_spaces_payload()?;
    let id = format!("backup-{now_ms}");
    create_backup(dir, &id, label, now_ms, &payload).map_err(WorkspaceError::Runtime)
}

fn list(dir: &Path) -> Result<Vec<SpaceBackupMeta>, WorkspaceError> {
    list_backups(dir).map_err(WorkspaceError::Runtime)
}

/// Export `com.apple.spaces` as a property list through the system `defaults` tool.
#[cfg(target_os = "macos")]
fn read_spaces_payload() -> Result<Vec<u8>, WorkspaceError> {
    let output = std::process::Command::new("/usr/bin/defaults")
        .args(["export", "com.apple.spaces", "-"])
        .output()
        .map_err(|e| WorkspaceError::Runtime(format!("failed to run defaults: {e}")))?;
    if !output.status.success() {
        return Err(WorkspaceError::Runtime(format!(
            "defaults export com.apple.spaces failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(output.stdout)
}

#[cfg(not(target_os = "macos"))]
fn read_spaces_payload() -> Result<Vec<u8>, WorkspaceError> {
    Err(WorkspaceError::UnsupportedPlatform)
}
