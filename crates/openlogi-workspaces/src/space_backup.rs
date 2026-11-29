//! Atomic Space-bindings backup storage with pre-restore validation and
//! automatic safety snapshots before modifying `com.apple.spaces`.

use std::fs;
use std::path::{Path, PathBuf};

use atomic_write_file::AtomicWriteFile;
use serde::{Deserialize, Serialize};
use std::io::Write as _;

/// Metadata for one saved Space-bindings backup.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceBackupMeta {
    /// Unique backup identifier (filename stem).
    pub id: String,
    /// Human-readable label (e.g. `"auto-pre-restore"` or `"manual"`).
    pub label: String,
    /// Creation timestamp (ms since Unix epoch).
    pub created_at_ms: i64,
    /// Size in bytes of the saved plist payload.
    pub byte_len: u64,
}

/// Validate that `bytes` look like an XML or binary Apple property list.
#[must_use]
pub fn is_valid_plist_payload(bytes: &[u8]) -> bool {
    bytes.starts_with(b"bplist00")
        || (bytes.starts_with(b"<?xml") && bytes.windows(6).any(|w| w == b"<plist"))
}

/// Write a validated backup snapshot atomically under `backup_dir`.
///
/// # Errors
/// Returns an error if `payload` fails plist validation or disk I/O fails.
pub fn create_backup(
    backup_dir: &Path,
    id: &str,
    label: &str,
    created_at_ms: i64,
    payload: &[u8],
) -> Result<SpaceBackupMeta, String> {
    if !is_valid_plist_payload(payload) {
        return Err("backup payload is not a valid binary or XML plist".to_owned());
    }
    fs::create_dir_all(backup_dir).map_err(|e| e.to_string())?;
    let plist_path = backup_dir.join(format!("{id}.plist"));
    let meta_path = backup_dir.join(format!("{id}.meta.json"));
    write_atomic(&plist_path, payload)?;
    let meta = SpaceBackupMeta {
        id: id.to_owned(),
        label: label.to_owned(),
        created_at_ms,
        byte_len: u64::try_from(payload.len()).unwrap_or(u64::MAX),
    };
    let meta_bytes = serde_json::to_vec_pretty(&meta).map_err(|e| e.to_string())?;
    write_atomic(&meta_path, &meta_bytes)?;
    Ok(meta)
}

/// List all valid Space backups in `backup_dir`, newest first.
///
/// # Errors
/// Returns an error if the directory cannot be read.
pub fn list_backups(backup_dir: &Path) -> Result<Vec<SpaceBackupMeta>, String> {
    if !backup_dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(backup_dir).map_err(|e| e.to_string())? {
        let path: PathBuf = entry.map_err(|e| e.to_string())?.path();
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(".meta.json"))
            && let Ok(raw) = fs::read(&path)
            && let Ok(meta) = serde_json::from_slice::<SpaceBackupMeta>(&raw)
        {
            out.push(meta);
        }
    }
    out.sort_by_key(|m| std::cmp::Reverse(m.created_at_ms));
    Ok(out)
}

/// Validate a saved backup and write an automatic pre-restore safety snapshot
/// of `current_payload` before returning the validated bytes to restore.
///
/// # Errors
/// Returns an error if the backup is missing, invalid, or safety backup fails.
pub fn prepare_validated_restore(
    backup_dir: &Path,
    backup_id: &str,
    current_payload: &[u8],
    now_ms: i64,
) -> Result<(SpaceBackupMeta, Vec<u8>), String> {
    let target_path = backup_dir.join(format!("{backup_id}.plist"));
    let target_bytes = fs::read(&target_path)
        .map_err(|e| format!("failed to read backup '{backup_id}': {e}"))?;
    if !is_valid_plist_payload(&target_bytes) {
        return Err(format!("backup '{backup_id}' is corrupt (invalid plist)"));
    }
    let safety_id = format!("safety-{now_ms}");
    let safety = create_backup(
        backup_dir,
        &safety_id,
        "auto-pre-restore",
        now_ms,
        current_payload,
    )?;
    Ok((safety, target_bytes))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = AtomicWriteFile::options()
        .open(path)
        .map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    file.commit().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_corrupt_plist_and_writes_safety_snapshot_before_restore() {
        let dir = tempfile::tempdir().expect("tempdir");
        let _ = create_backup(dir.path(), "bad", "corrupt", 1, b"not a plist")
            .expect_err("corrupt plist must fail");

        let valid = b"bplist00valid-data";
        let current = b"<?xml version=\"1.0\"?><plist version=\"1.0\"></plist>";
        let meta = create_backup(dir.path(), "b1", "manual", 100, valid).expect("create b1");
        assert_eq!(meta.id, "b1");

        let (safety, bytes) =
            prepare_validated_restore(dir.path(), "b1", current, 200).expect("restore");
        assert_eq!(safety.label, "auto-pre-restore");
        assert_eq!(bytes, valid);
        assert_eq!(list_backups(dir.path()).expect("list").len(), 2);
    }
}
