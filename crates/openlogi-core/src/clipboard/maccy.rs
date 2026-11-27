//! Where an installed Maccy keeps its history, and how to copy that store
//! without touching the original. Shared by the agent, which imports it, and
//! the CLI, which can stage a copy the agent is allowed to read: macOS keeps
//! another app's container from the agent until it has Full Disk Access, while
//! a terminal often already holds that access.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Maccy's container, `~/Library/Containers/org.p0deje.Maccy`.
#[must_use]
pub fn default_maccy_container() -> Option<PathBuf> {
    crate::paths::home_dir()
        .ok()
        .map(|home| home.join("Library/Containers/org.p0deje.Maccy"))
}

/// The SQLite store inside `container_dir` (`Storage.sqlite`, used by both
/// the SwiftData Maccy 2.x and the CoreData Maccy 1.x), or one staged
/// directly in it.
#[must_use]
pub fn find_maccy_sqlite(container_dir: &Path) -> Option<PathBuf> {
    let candidates = [
        container_dir.join("Data/Library/Application Support/Maccy/Storage.sqlite"),
        container_dir.join("Data/Library/Application Support/org.p0deje.Maccy/Storage.sqlite"),
        container_dir.join("Storage.sqlite"),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

/// Copy the store `src_db` and its `-wal`/`-shm` sidecars to `dst_db`, so the
/// copy holds every committed item. A missing sidecar is skipped; failing to
/// copy the main file is the error.
///
/// # Errors
///
/// The I/O error of copying `src_db`.
pub fn copy_maccy_store(src_db: &Path, dst_db: &Path) -> io::Result<()> {
    fs::copy(src_db, dst_db)?;
    for suffix in ["-wal", "-shm"] {
        let mut src = src_db.as_os_str().to_os_string();
        src.push(suffix);
        let src = PathBuf::from(src);
        if src.is_file() {
            let mut dst = dst_db.as_os_str().to_os_string();
            dst.push(suffix);
            let _ = fs::copy(&src, PathBuf::from(dst));
        }
    }
    Ok(())
}
