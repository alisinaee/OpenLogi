//! Read-only importer for an existing Maccy store at
//! `~/Library/Containers/org.p0deje.Maccy/`.
//!
//! Copies Maccy's SQLite files to a private temporary `0700` directory before
//! opening them read-only, so OpenLogi never locks or modifies Maccy's database.
//! Fails politely when the store is absent or uses an unrecognized schema.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use openlogi_core::clipboard::maccy::copy_maccy_store;
pub use openlogi_core::clipboard::maccy::{default_maccy_container, find_maccy_sqlite};
pub use openlogi_core::clipboard::{MaccyImportError, MaccyPresence};
use rusqlite::Connection;

use crate::clipboard::pasteboard::is_maccy_running;
use crate::clipboard::payload::{CapturedClipboard, PasteboardItemData, PasteboardRepresentation};
use crate::clipboard::thumbnails::create_dir_0700;

/// Apple CoreData / Cocoa reference epoch (`2001-01-01T00:00:00Z`) in Unix seconds.
const APPLE_REFERENCE_EPOCH_SECS: f64 = 978_307_200.0;

/// One item decoded from Maccy's database.
pub struct ImportedMaccyClip {
    /// Captured representations.
    pub payload: CapturedClipboard,
    /// Source application bundle identifier.
    pub application: Option<String>,
    /// First copied Unix timestamp in milliseconds.
    pub first_copied_ms: i64,
    /// Last copied Unix timestamp in milliseconds.
    pub last_copied_ms: i64,
    /// Copy count (`>= 1`).
    pub copy_count: u32,
    /// Custom title if set.
    pub title: Option<String>,
    /// Pin shortcut character if pinned.
    pub pin: Option<char>,
}

/// Probe whether Maccy's store is present and whether Maccy is running.
#[must_use]
pub fn probe_maccy() -> MaccyPresence {
    let store_available = default_maccy_container()
        .as_deref()
        .and_then(find_maccy_sqlite)
        .is_some();
    MaccyPresence {
        store_available,
        maccy_running: is_maccy_running(),
    }
}

/// Read items from a temporary read-only copy of the Maccy database inside
/// `container_dir`.
pub fn read_maccy_container(
    container_dir: &Path,
) -> Result<Vec<ImportedMaccyClip>, MaccyImportError> {
    let src_db = find_maccy_sqlite(container_dir).ok_or(MaccyImportError::NotFound)?;

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let temp_dir = std::env::temp_dir().join(format!(
        "openlogi-maccy-import-{}-{stamp}",
        std::process::id()
    ));
    create_dir_0700(&temp_dir).map_err(|e| MaccyImportError::CopyFailed(e.to_string()))?;

    let copied_db = temp_dir.join("Storage.sqlite");
    let copy_result = copy_sqlite_family(&src_db, &copied_db)
        .and_then(|()| parse_copied_maccy_sqlite(&copied_db));
    let _ = fs::remove_dir_all(&temp_dir);
    copy_result
}

fn copy_sqlite_family(src_db: &Path, dst_db: &Path) -> Result<(), MaccyImportError> {
    copy_maccy_store(src_db, dst_db).map_err(|e| match e.kind() {
        std::io::ErrorKind::PermissionDenied => MaccyImportError::PermissionDenied,
        _ => MaccyImportError::CopyFailed(e.to_string()),
    })
}

fn parse_copied_maccy_sqlite(db_path: &Path) -> Result<Vec<ImportedMaccyClip>, MaccyImportError> {
    let conn = Connection::open_with_flags(
        db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|_| MaccyImportError::UnknownFormat)?;

    // Both CoreData (Maccy 1.x) and SwiftData (Maccy 2.x) store `ZHISTORYITEM`
    // and `ZHISTORYITEMCONTENT` tables. Verify both tables exist before querying.
    let has_tables: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' \
             AND name IN ('ZHISTORYITEM', 'ZHISTORYITEMCONTENT')",
            [],
            |r| r.get(0),
        )
        .map_err(|_| MaccyImportError::UnknownFormat)?;
    if has_tables < 2 {
        return Err(MaccyImportError::UnknownFormat);
    }

    let mut content_stmt = conn
        .prepare("SELECT ZITEM, ZTYPE, ZVALUE FROM ZHISTORYITEMCONTENT WHERE ZITEM IS NOT NULL")
        .map_err(|_| MaccyImportError::UnknownFormat)?;
    let mut by_item: HashMap<i64, Vec<PasteboardRepresentation>> = HashMap::new();
    let content_rows = content_stmt
        .query_map([], |r| {
            let item_pk: i64 = r.get(0)?;
            let uti: Option<String> = r.get(1)?;
            let val: Option<Vec<u8>> = r.get(2)?;
            Ok((item_pk, uti, val))
        })
        .map_err(|_| MaccyImportError::UnknownFormat)?;
    for row in content_rows {
        let (item_pk, Some(uti), Some(data)) = row.map_err(|_| MaccyImportError::UnknownFormat)?
        else {
            continue;
        };
        if !uti.is_empty() && !data.is_empty() {
            by_item
                .entry(item_pk)
                .or_default()
                .push(PasteboardRepresentation { uti, data });
        }
    }

    let mut item_stmt = conn
        .prepare(
            "SELECT Z_PK, ZAPPLICATION, ZFIRSTCOPIEDAT, ZLASTCOPIEDAT, ZNUMBEROFCOPIES, ZPIN, ZTITLE \
             FROM ZHISTORYITEM ORDER BY ZLASTCOPIEDAT ASC",
        )
        .map_err(|_| MaccyImportError::UnknownFormat)?;
    let rows = item_stmt
        .query_map([], |r| {
            let pk: i64 = r.get(0)?;
            let app: Option<String> = r.get(1)?;
            let first_at: Option<f64> = r.get(2)?;
            let last_at: Option<f64> = r.get(3)?;
            let copies: Option<i64> = r.get(4)?;
            let pin: Option<String> = r.get(5)?;
            let title: Option<String> = r.get(6)?;
            Ok((pk, app, first_at, last_at, copies, pin, title))
        })
        .map_err(|_| MaccyImportError::UnknownFormat)?;

    let mut imported = Vec::new();
    for row in rows {
        let (pk, application, first_at, last_at, copies, pin_str, title) =
            row.map_err(|_| MaccyImportError::UnknownFormat)?;
        let Some(representations) = by_item.remove(&pk) else {
            continue;
        };
        if representations.is_empty() {
            continue;
        }
        let first_copied_ms = apple_timestamp_to_unix_ms(first_at.unwrap_or(0.0));
        let last_copied_ms =
            apple_timestamp_to_unix_ms(last_at.unwrap_or_else(|| first_at.unwrap_or(0.0)));
        let copy_count = u32::try_from(copies.unwrap_or(1).max(1)).unwrap_or(1);
        let pin = pin_str.and_then(|s| s.trim().chars().next());
        let title = title.filter(|t| !t.trim().is_empty());

        imported.push(ImportedMaccyClip {
            payload: CapturedClipboard {
                items: vec![PasteboardItemData { representations }],
            },
            application,
            first_copied_ms,
            last_copied_ms,
            copy_count,
            title,
            pin,
        });
    }
    Ok(imported)
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "clamped finite millisecond timestamp fits inside i64"
)]
fn apple_timestamp_to_unix_ms(apple_secs: f64) -> i64 {
    const MAX_EXACT_F64_MS: f64 = 9_007_199_254_740_991.0;
    if !apple_secs.is_finite() {
        return 0;
    }
    let unix_ms = ((apple_secs + APPLE_REFERENCE_EPOCH_SECS) * 1000.0).clamp(0.0, MAX_EXACT_F64_MS);
    unix_ms as i64
}
