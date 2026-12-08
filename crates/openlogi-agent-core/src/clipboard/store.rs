//! Encrypted SQLite + large-blob store under `data_dir()/clipboard/`.
//!
//! - Directory mode `0700`, files mode `0600`, excluded from Time Machine.
//! - SQLite WAL mode for metadata and payloads up to 64 KiB; image payloads
//!   above 64 KiB live as atomic encrypted files under `blobs/`.
//! - Batched off-thread writes via a dedicated background worker.
//! - Wrong encryption key or corrupt database moves the broken directory aside
//!   so the agent starts cleanly without data-loss loops or panics.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{SystemTime, UNIX_EPOCH};

use openlogi_core::clipboard::{ClipId, ClipKind, ClipMeta, ContentHash, ImageSize, IndexedClip};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::clipboard::crypto::ClipCipher;
use crate::clipboard::payload::CapturedClipboard;
use crate::clipboard::thumbnails::{create_dir_0700, write_atomic_0600};

/// Image payloads strictly larger than 64 KiB are written as encrypted files
/// under `blobs/` instead of inline SQLite BLOBs.
pub const LARGE_IMAGE_THRESHOLD_BYTES: usize = 64 * 1024;

const DB_FILE_NAME: &str = "clipboard.sqlite3";
const BLOBS_DIR_NAME: &str = "blobs";
const KEY_CHECK_KEY: &str = "key_check_v1";
const KEY_CHECK_AAD: &[u8] = b"openlogi-clipboard-v1:key-check";
const KEY_CHECK_PLAINTEXT: &[u8] = b"openlogi-clipboard-key-verified-v1";

/// Sensitive metadata fields encrypted together inside `clips.enc_meta`.
#[derive(Serialize, Deserialize)]
struct EncryptedMetaFields {
    content_hash: ContentHash,
    preview: String,
    source_app_id: Option<String>,
    source_app_name: Option<String>,
    custom_title: Option<String>,
    ocr_text: Option<String>,
    /// Absent in rows written before use was recorded.
    #[serde(default)]
    last_used_ms: Option<i64>,
}

fn meta_aad(id: ClipId) -> [u8; 16] {
    let mut aad = [0u8; 16];
    aad[..8].copy_from_slice(b"OLMETA01");
    aad[8..].copy_from_slice(&id.to_le_bytes());
    aad
}

fn payload_aad(id: ClipId) -> [u8; 16] {
    let mut aad = [0u8; 16];
    aad[..8].copy_from_slice(b"OLPAYL01");
    aad[8..].copy_from_slice(&id.to_le_bytes());
    aad
}

/// Mutations queued onto the background SQLite writer thread.
pub enum StoreCommand {
    /// Insert or update both metadata and full payload for an item.
    UpsertFull {
        entry: IndexedClip,
        payload: CapturedClipboard,
    },
    /// Update metadata only (dedupe count/timestamp, pin, rename, OCR text).
    UpdateMeta { entry: IndexedClip },
    /// Delete specific item IDs and unlink any external blob files.
    DeleteIds { ids: Vec<ClipId> },
    /// Wipe all rows and external blob files.
    ClearAll,
    /// Barrier used by tests and graceful shutdown to wait for queued writes.
    Flush(mpsc::SyncSender<()>),
    /// Flush and exit the writer thread.
    Shutdown(mpsc::SyncSender<()>),
}

/// Handle to the off-main-thread batched SQLite store, plus synchronous payload
/// decryption for on-demand restore/preview.
pub struct PersistentStore {
    dir: PathBuf,
    cipher: ClipCipher,
    tx: mpsc::Sender<StoreCommand>,
}

/// Result of opening [`PersistentStore`].
pub struct OpenedStore {
    /// Store handle.
    pub store: PersistentStore,
    /// Decrypted index entries loaded from disk.
    pub entries: Vec<IndexedClip>,
    /// True if a corrupt or wrong-key store was moved aside during open.
    pub recovered_corrupt_store: bool,
}

impl PersistentStore {
    /// Open or initialize the encrypted store at `dir`.
    ///
    /// If an existing store at `dir` is corrupt or encrypted under a different
    /// key, moves `dir` aside to a sibling `clipboard-corrupt-<ms>` directory
    /// and initializes a clean store so startup always succeeds unless the
    /// filesystem itself is unwritable.
    pub fn open(dir: PathBuf, cipher: ClipCipher) -> Result<OpenedStore, String> {
        let mut recovered_corrupt_store = false;
        let entries = if dir.join(DB_FILE_NAME).exists() {
            match load_existing(&dir, &cipher) {
                Ok(loaded) => loaded,
                Err(reason) => {
                    warn!(reason = %reason, "clipboard store unreadable or key mismatch — moving aside and starting fresh");
                    move_corrupt_dir_aside(&dir)?;
                    recovered_corrupt_store = true;
                    initialize_fresh_dir(&dir, &cipher)?;
                    Vec::new()
                }
            }
        } else {
            initialize_fresh_dir(&dir, &cipher)?;
            Vec::new()
        };

        let worker_dir = dir.clone();
        let worker_cipher = cipher.clone();
        let (tx, rx) = mpsc::channel::<StoreCommand>();
        std::thread::Builder::new()
            .name("openlogi-clipboard-store".into())
            .spawn(move || run_writer_loop(&worker_dir, &worker_cipher, &rx))
            .map_err(|e| format!("could not spawn clipboard store writer: {e}"))?;

        Ok(OpenedStore {
            store: Self { dir, cipher, tx },
            entries,
            recovered_corrupt_store,
        })
    }

    /// Directory path on disk.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Enqueue an asynchronous batched mutation.
    pub fn send(&self, command: StoreCommand) {
        let _ = self.tx.send(command);
    }

    /// Block until all previously queued mutations have been committed.
    pub fn flush(&self) {
        let (ack_tx, ack_rx) = mpsc::sync_channel(1);
        if self.tx.send(StoreCommand::Flush(ack_tx)).is_ok() {
            let _ = ack_rx.recv();
        }
    }

    /// Flush pending mutations and stop the background writer thread.
    pub fn shutdown(&self) {
        let (ack_tx, ack_rx) = mpsc::sync_channel(1);
        if self.tx.send(StoreCommand::Shutdown(ack_tx)).is_ok() {
            let _ = ack_rx.recv();
        }
    }

    /// Read and decrypt the full [`CapturedClipboard`] payload of `id` on demand
    /// (for choose/paste or preview). Flushes queued writes first if needed so
    /// a brand-new item is always readable immediately.
    pub fn read_payload(&self, id: ClipId) -> Result<Option<CapturedClipboard>, String> {
        self.flush();
        let db_path = self.dir.join(DB_FILE_NAME);
        let conn = Connection::open_with_flags(
            &db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| format!("sqlite open failed: {e}"))?;
        let _ = conn.busy_timeout(std::time::Duration::from_secs(2));

        let row: Option<(Option<Vec<u8>>, Option<String>)> = conn
            .query_row(
                "SELECT enc_payload, blob_file FROM clips WHERE id = ?1",
                params![i64::try_from(id).unwrap_or(i64::MAX)],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| format!("sqlite payload query failed: {e}"))?;

        let Some((inline_blob, blob_file)) = row else {
            return Ok(None);
        };
        let ciphertext = if let Some(rel) = blob_file {
            let safe_name = Path::new(&rel)
                .file_name()
                .ok_or_else(|| "invalid blob filename".to_owned())?;
            fs::read(self.dir.join(BLOBS_DIR_NAME).join(safe_name))
                .map_err(|e| format!("could not read external clipboard blob: {e}"))?
        } else if let Some(bytes) = inline_blob {
            bytes
        } else {
            return Ok(None);
        };

        let plain = self
            .cipher
            .decrypt(&payload_aad(id), &ciphertext)
            .map_err(|_| "payload authentication failed".to_owned())?;
        let decoded = CapturedClipboard::decode_bytes(&plain)
            .map_err(|e| format!("payload decode failed: {e}"))?;
        Ok(Some(decoded))
    }

    /// Approximate total on-disk bytes inside `dir` (SQLite + WAL + external blobs).
    #[must_use]
    pub fn disk_usage_bytes(&self) -> u64 {
        dir_bytes(&self.dir)
    }
}

fn dir_bytes(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if let Ok(meta) = entry.metadata() {
            if meta.is_dir() {
                total = total.saturating_add(dir_bytes(&path));
            } else {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

fn initialize_fresh_dir(dir: &Path, cipher: &ClipCipher) -> Result<(), String> {
    create_dir_0700(dir).map_err(|e| format!("create clipboard dir: {e}"))?;
    create_dir_0700(&dir.join(BLOBS_DIR_NAME)).map_err(|e| format!("create blobs dir: {e}"))?;
    exclude_from_time_machine(dir);

    let db_path = dir.join(DB_FILE_NAME);
    let conn = open_rw_connection(&db_path)?;
    init_schema(&conn)?;
    let check_cipher = cipher
        .encrypt(KEY_CHECK_AAD, KEY_CHECK_PLAINTEXT)
        .map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT OR REPLACE INTO store_meta (key, value) VALUES (?1, ?2)",
        params![KEY_CHECK_KEY, check_cipher],
    )
    .map_err(|e| format!("write key_check: {e}"))?;
    harden_sqlite_permissions(dir);
    Ok(())
}

fn load_existing(dir: &Path, cipher: &ClipCipher) -> Result<Vec<IndexedClip>, String> {
    create_dir_0700(dir).map_err(|e| format!("chmod clipboard dir: {e}"))?;
    create_dir_0700(&dir.join(BLOBS_DIR_NAME)).map_err(|e| format!("chmod blobs dir: {e}"))?;
    exclude_from_time_machine(dir);
    harden_sqlite_permissions(dir);

    let db_path = dir.join(DB_FILE_NAME);
    let conn = open_rw_connection(&db_path)?;

    let integrity: String = conn
        .query_row("PRAGMA quick_check(1)", [], |r| r.get(0))
        .map_err(|e| format!("quick_check failed: {e}"))?;
    if !integrity.eq_ignore_ascii_case("ok") {
        return Err(format!("sqlite quick_check reported: {integrity}"));
    }

    let check_blob: Vec<u8> = conn
        .query_row(
            "SELECT value FROM store_meta WHERE key = ?1",
            params![KEY_CHECK_KEY],
            |r| r.get(0),
        )
        .map_err(|e| format!("missing key_check sentinel: {e}"))?;
    let check_plain = cipher
        .decrypt(KEY_CHECK_AAD, &check_blob)
        .map_err(|_| "encryption key mismatch on store_meta".to_owned())?;
    if check_plain != KEY_CHECK_PLAINTEXT {
        return Err("invalid key_check plaintext".to_owned());
    }

    let mut stmt = conn
        .prepare(
            "SELECT id, kind, first_copied_ms, last_copied_ms, copy_count, byte_size, \
                    pin_key, image_width, image_height, file_count, enc_meta \
             FROM clips ORDER BY last_copied_ms DESC, id DESC",
        )
        .map_err(|e| format!("prepare clips select: {e}"))?;

    let mut rows = stmt
        .query([])
        .map_err(|e| format!("query clips failed: {e}"))?;
    let mut loaded = Vec::new();
    while let Some(row) = rows.next().map_err(|e| format!("read clip row: {e}"))? {
        let id_i64: i64 = row.get(0).map_err(|e| e.to_string())?;
        let id = ClipId::try_from(id_i64).map_err(|_| "negative clip id".to_owned())?;
        let kind_code: i64 = row.get(1).map_err(|e| e.to_string())?;
        let kind = kind_from_code(kind_code).ok_or_else(|| "unknown clip kind code".to_owned())?;
        let first_copied_ms: i64 = row.get(2).map_err(|e| e.to_string())?;
        let last_copied_ms: i64 = row.get(3).map_err(|e| e.to_string())?;
        let copy_count: u32 = row.get(4).map_err(|e| e.to_string())?;
        let byte_size_i64: i64 = row.get(5).map_err(|e| e.to_string())?;
        let byte_size = u64::try_from(byte_size_i64).unwrap_or(0);
        let pin_str: Option<String> = row.get(6).map_err(|e| e.to_string())?;
        let pin_key = pin_str.and_then(|s| s.chars().next());
        let img_w: Option<u32> = row.get(7).map_err(|e| e.to_string())?;
        let img_h: Option<u32> = row.get(8).map_err(|e| e.to_string())?;
        let image_size = match (img_w, img_h) {
            (Some(width), Some(height)) if width > 0 && height > 0 => {
                Some(ImageSize { width, height })
            }
            _ => None,
        };
        let file_count: u32 = row.get(9).map_err(|e| e.to_string())?;
        let enc_meta: Vec<u8> = row.get(10).map_err(|e| e.to_string())?;

        let plain_meta = cipher
            .decrypt(&meta_aad(id), &enc_meta)
            .map_err(|_| format!("clip {id} metadata authentication failed"))?;
        let fields: EncryptedMetaFields = serde_json::from_slice(&plain_meta)
            .map_err(|e| format!("clip {id} metadata parse failed: {e}"))?;

        loaded.push(IndexedClip {
            meta: ClipMeta {
                id,
                kind,
                preview: fields.preview,
                source_app_id: fields.source_app_id,
                source_app_name: fields.source_app_name,
                first_copied_ms,
                last_copied_ms,
                copy_count,
                byte_size,
                pin_key,
                custom_title: fields.custom_title,
                image_size,
                ocr_text: fields.ocr_text,
                file_count,
                last_used_ms: fields.last_used_ms,
            },
            content_hash: fields.content_hash,
        });
    }
    Ok(loaded)
}

fn move_corrupt_dir_aside(dir: &Path) -> Result<(), String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let parent = dir
        .parent()
        .ok_or_else(|| "clipboard dir has no parent".to_owned())?;
    let aside = parent.join(format!("clipboard-corrupt-{stamp}"));
    fs::rename(dir, &aside).map_err(|e| format!("could not move corrupt store aside: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = fs::set_permissions(&aside, fs::Permissions::from_mode(0o700));
    }
    exclude_from_time_machine(&aside);
    info!("moved unreadable clipboard store aside to backup folder");
    Ok(())
}

fn open_rw_connection(db_path: &Path) -> Result<Connection, String> {
    let conn = Connection::open(db_path).map_err(|e| format!("open sqlite: {e}"))?;
    let _ = conn.busy_timeout(std::time::Duration::from_secs(5));
    conn.pragma_update(None, "journal_mode", "WAL")
        .map_err(|e| format!("enable WAL: {e}"))?;
    conn.pragma_update(None, "synchronous", "NORMAL")
        .map_err(|e| format!("set synchronous: {e}"))?;
    conn.pragma_update(None, "temp_store", "MEMORY")
        .map_err(|e| format!("set temp_store: {e}"))?;
    Ok(conn)
}

fn init_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS store_meta (
            key TEXT PRIMARY KEY,
            value BLOB NOT NULL
         );
         CREATE TABLE IF NOT EXISTS clips (
            id INTEGER PRIMARY KEY,
            kind INTEGER NOT NULL,
            first_copied_ms INTEGER NOT NULL,
            last_copied_ms INTEGER NOT NULL,
            copy_count INTEGER NOT NULL,
            byte_size INTEGER NOT NULL,
            pin_key TEXT,
            image_width INTEGER,
            image_height INTEGER,
            file_count INTEGER NOT NULL DEFAULT 0,
            enc_meta BLOB NOT NULL,
            enc_payload BLOB,
            blob_file TEXT
         );
         CREATE INDEX IF NOT EXISTS idx_clips_last_copied ON clips(last_copied_ms DESC);",
    )
    .map_err(|e| format!("init clipboard schema: {e}"))
}

fn harden_sqlite_permissions(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        for suffix in ["", "-wal", "-shm"] {
            let path = dir.join(format!("{DB_FILE_NAME}{suffix}"));
            if path.exists() {
                let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
            }
        }
    }
    #[cfg(not(unix))]
    let _ = dir;
}

fn run_writer_loop(dir: &Path, cipher: &ClipCipher, rx: &mpsc::Receiver<StoreCommand>) {
    let db_path = dir.join(DB_FILE_NAME);
    let Ok(mut conn) = open_rw_connection(&db_path) else {
        warn!("clipboard writer could not open sqlite database");
        return;
    };
    harden_sqlite_permissions(dir);

    while let Ok(first) = rx.recv() {
        let mut batch = Vec::with_capacity(16);
        batch.push(first);
        while batch.len() < 64 {
            match rx.try_recv() {
                Ok(cmd) => batch.push(cmd),
                Err(_) => break,
            }
        }

        let mut flush_acks = Vec::new();
        let mut shutdown_ack = None;
        let mut blobs_to_unlink: Vec<String> = Vec::new();

        if let Ok(tx) = conn.transaction() {
            for cmd in batch {
                match cmd {
                    StoreCommand::UpsertFull { entry, payload } => {
                        if let Err(e) = apply_upsert_full(
                            dir,
                            cipher,
                            &tx,
                            &entry,
                            &payload,
                            &mut blobs_to_unlink,
                        ) {
                            warn!(id = entry.meta.id, error = %e, "clipboard store upsert failed");
                        }
                    }
                    StoreCommand::UpdateMeta { entry } => {
                        if let Err(e) = apply_update_meta(cipher, &tx, &entry) {
                            warn!(id = entry.meta.id, error = %e, "clipboard store meta update failed");
                        }
                    }
                    StoreCommand::DeleteIds { ids } => {
                        for id in ids {
                            if let Ok(Some(rel)) = tx
                                .query_row(
                                    "SELECT blob_file FROM clips WHERE id = ?1",
                                    params![i64::try_from(id).unwrap_or(i64::MAX)],
                                    |r| r.get::<_, Option<String>>(0),
                                )
                                .optional()
                                .map(Option::flatten)
                            {
                                blobs_to_unlink.push(rel);
                            }
                            let _ = tx.execute(
                                "DELETE FROM clips WHERE id = ?1",
                                params![i64::try_from(id).unwrap_or(i64::MAX)],
                            );
                        }
                    }
                    StoreCommand::ClearAll => {
                        if let Ok(mut stmt) =
                            tx.prepare("SELECT blob_file FROM clips WHERE blob_file IS NOT NULL")
                            && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0))
                        {
                            for rel in rows.flatten() {
                                blobs_to_unlink.push(rel);
                            }
                        }
                        let _ = tx.execute("DELETE FROM clips", []);
                    }
                    StoreCommand::Flush(ack) => flush_acks.push(ack),
                    StoreCommand::Shutdown(ack) => {
                        shutdown_ack = Some(ack);
                        break;
                    }
                }
            }
            let _ = tx.commit();
        }

        harden_sqlite_permissions(dir);
        let blobs_dir = dir.join(BLOBS_DIR_NAME);
        for rel in blobs_to_unlink {
            if let Some(name) = Path::new(&rel).file_name() {
                let _ = fs::remove_file(blobs_dir.join(name));
            }
        }

        for ack in flush_acks {
            let _ = ack.send(());
        }
        if let Some(ack) = shutdown_ack {
            let _ = conn.pragma_update(None, "wal_checkpoint", "TRUNCATE");
            let _ = ack.send(());
            return;
        }
    }
}

fn encode_encrypted_meta(cipher: &ClipCipher, entry: &IndexedClip) -> Result<Vec<u8>, String> {
    let fields = EncryptedMetaFields {
        content_hash: entry.content_hash,
        preview: entry.meta.preview.clone(),
        source_app_id: entry.meta.source_app_id.clone(),
        source_app_name: entry.meta.source_app_name.clone(),
        custom_title: entry.meta.custom_title.clone(),
        ocr_text: entry.meta.ocr_text.clone(),
        last_used_ms: entry.meta.last_used_ms,
    };
    let json = serde_json::to_vec(&fields).map_err(|e| e.to_string())?;
    cipher
        .encrypt(&meta_aad(entry.meta.id), &json)
        .map_err(|e| e.to_string())
}

fn apply_upsert_full(
    dir: &Path,
    cipher: &ClipCipher,
    tx: &rusqlite::Transaction<'_>,
    entry: &IndexedClip,
    payload: &CapturedClipboard,
    blobs_to_unlink: &mut Vec<String>,
) -> Result<(), String> {
    let id = entry.meta.id;
    let enc_meta = encode_encrypted_meta(cipher, entry)?;
    let raw_payload = payload.encode_bytes();
    let enc_payload_bytes = cipher
        .encrypt(&payload_aad(id), &raw_payload)
        .map_err(|e| e.to_string())?;

    // Check if an older external blob existed for this ID.
    let old_blob: Option<String> = tx
        .query_row(
            "SELECT blob_file FROM clips WHERE id = ?1",
            params![i64::try_from(id).unwrap_or(i64::MAX)],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?
        .flatten();

    let use_external_file =
        entry.meta.kind == ClipKind::Image && raw_payload.len() > LARGE_IMAGE_THRESHOLD_BYTES;

    let (inline_col, blob_col) = if use_external_file {
        let file_name = format!("clip-{id}.enc");
        let full_path = dir.join(BLOBS_DIR_NAME).join(&file_name);
        write_atomic_0600(&full_path, &enc_payload_bytes)
            .map_err(|e| format!("write encrypted image blob: {e}"))?;
        if let Some(old) = old_blob
            && old != file_name
        {
            blobs_to_unlink.push(old);
        }
        (None, Some(file_name))
    } else {
        if let Some(old) = old_blob {
            blobs_to_unlink.push(old);
        }
        (Some(enc_payload_bytes), None)
    };

    let pin_str = entry.meta.pin_key.map(|c| c.to_string());
    let (img_w, img_h) = entry
        .meta
        .image_size
        .map_or((None, None), |sz| (Some(sz.width), Some(sz.height)));

    tx.execute(
        "INSERT INTO clips (
            id, kind, first_copied_ms, last_copied_ms, copy_count, byte_size,
            pin_key, image_width, image_height, file_count, enc_meta, enc_payload, blob_file
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
         ON CONFLICT(id) DO UPDATE SET
            kind = excluded.kind,
            first_copied_ms = excluded.first_copied_ms,
            last_copied_ms = excluded.last_copied_ms,
            copy_count = excluded.copy_count,
            byte_size = excluded.byte_size,
            pin_key = excluded.pin_key,
            image_width = excluded.image_width,
            image_height = excluded.image_height,
            file_count = excluded.file_count,
            enc_meta = excluded.enc_meta,
            enc_payload = excluded.enc_payload,
            blob_file = excluded.blob_file",
        params![
            i64::try_from(id).unwrap_or(i64::MAX),
            kind_to_code(entry.meta.kind),
            entry.meta.first_copied_ms,
            entry.meta.last_copied_ms,
            entry.meta.copy_count,
            i64::try_from(entry.meta.byte_size).unwrap_or(i64::MAX),
            pin_str,
            img_w,
            img_h,
            entry.meta.file_count,
            enc_meta,
            inline_col,
            blob_col,
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn apply_update_meta(
    cipher: &ClipCipher,
    tx: &rusqlite::Transaction<'_>,
    entry: &IndexedClip,
) -> Result<(), String> {
    let enc_meta = encode_encrypted_meta(cipher, entry)?;
    let pin_str = entry.meta.pin_key.map(|c| c.to_string());
    let (img_w, img_h) = entry
        .meta
        .image_size
        .map_or((None, None), |sz| (Some(sz.width), Some(sz.height)));
    tx.execute(
        "UPDATE clips SET
            kind = ?2,
            first_copied_ms = ?3,
            last_copied_ms = ?4,
            copy_count = ?5,
            byte_size = ?6,
            pin_key = ?7,
            image_width = ?8,
            image_height = ?9,
            file_count = ?10,
            enc_meta = ?11
         WHERE id = ?1",
        params![
            i64::try_from(entry.meta.id).unwrap_or(i64::MAX),
            kind_to_code(entry.meta.kind),
            entry.meta.first_copied_ms,
            entry.meta.last_copied_ms,
            entry.meta.copy_count,
            i64::try_from(entry.meta.byte_size).unwrap_or(i64::MAX),
            pin_str,
            img_w,
            img_h,
            entry.meta.file_count,
            enc_meta,
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

const fn kind_to_code(kind: ClipKind) -> i64 {
    match kind {
        ClipKind::Text => 0,
        ClipKind::RichText => 1,
        ClipKind::Link => 2,
        ClipKind::Image => 3,
        ClipKind::Files => 4,
        ClipKind::Color => 5,
    }
}

const fn kind_from_code(code: i64) -> Option<ClipKind> {
    match code {
        0 => Some(ClipKind::Text),
        1 => Some(ClipKind::RichText),
        2 => Some(ClipKind::Link),
        3 => Some(ClipKind::Image),
        4 => Some(ClipKind::Files),
        5 => Some(ClipKind::Color),
        _ => None,
    }
}

/// Mark `path` excluded from macOS Time Machine backups via both the `backupd`
/// extended attribute and `NSURLIsExcludedFromBackupKey`.
pub(crate) fn exclude_from_time_machine(path: &Path) {
    #[cfg(target_os = "macos")]
    macos_time_machine::exclude(path);
    #[cfg(not(target_os = "macos"))]
    let _ = path;
}

#[cfg(target_os = "macos")]
mod macos_time_machine {
    #![expect(
        unsafe_code,
        reason = "setxattr and NSURLIsExcludedFromBackupKey FFI for Time Machine exclusion"
    )]

    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt as _;
    use std::path::Path;

    use objc2_foundation::{NSNumber, NSString, NSURL};

    /// Binary plist encoding `"com.apple.backupd"` used by `tmutil addexclusion`.
    const BACKUPD_BPLIST: &[u8] =
        b"bplist00_\x10\x11com.apple.backupd\x08\0\0\0\0\0\0\x01\x01\0\0\0\0\0\0\0\x01\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\x1a";
    const XATTR_NAME: &[u8] = b"com.apple.metadata:com_apple_backup_excludeItem\0";

    pub(super) fn exclude(path: &Path) {
        if let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) {
            // SAFETY: `c_path` and `XATTR_NAME` are NUL-terminated valid pointers,
            // and `BACKUPD_BPLIST` is valid for its static slice length.
            let _ = unsafe {
                libc::setxattr(
                    c_path.as_ptr(),
                    XATTR_NAME.as_ptr().cast::<libc::c_char>(),
                    BACKUPD_BPLIST.as_ptr().cast::<libc::c_void>(),
                    BACKUPD_BPLIST.len(),
                    0,
                    0,
                )
            };
        }
        objc2::rc::autoreleasepool(|_| {
            if let Some(path_str) = path.to_str() {
                let ns_path = NSString::from_str(path_str);
                let url = NSURL::fileURLWithPath(&ns_path);
                let key = NSString::from_str("NSURLIsExcludedFromBackupKey");
                let yes = NSNumber::new_bool(true);
                // SAFETY: `setResourceValue:forKey:error:` accepts an `NSNumber`
                // boolean for `NSURLIsExcludedFromBackupKey` since macOS 10.8.
                let _ = unsafe { url.setResourceValue_forKey_error(Some(&yes), &key) };
            }
        });
    }
}
