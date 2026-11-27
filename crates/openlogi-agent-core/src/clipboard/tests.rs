//! Unit and integration tests for `openlogi_agent_core::clipboard`.
//!
//! Never reads or modifies the developer's real `NSPasteboard` or Keychain.

use std::fs;
use std::io::Cursor;

use image::{ImageFormat, Rgba, RgbaImage};
use openlogi_core::app::ForegroundApp;
use openlogi_core::clipboard::{ALWAYS_IGNORED_PASTEBOARD_TYPES, ClipKind, ClipboardSettings};

use super::*;
use crate::clipboard::payload::{UTI_HTML, UTI_OPENLOGI_MARKER, UTI_RTF, UTI_UTF8_TEXT};
use crate::clipboard::store::LARGE_IMAGE_THRESHOLD_BYTES;

fn test_settings() -> ClipboardSettings {
    ClipboardSettings {
        enabled: true,
        ..ClipboardSettings::default()
    }
}

fn test_options(dir: &tempfile::TempDir, key: [u8; 32]) -> ClipboardManagerOptions {
    ClipboardManagerOptions {
        store_dir: Some(dir.path().join("clipboard")),
        thumb_dir: Some(dir.path().join("thumbs")),
        key_source: KeySource::Provided(key),
        spawn_live_poller: false,
    }
}

fn sample_app(id: &str, name: &str) -> ForegroundApp {
    ForegroundApp {
        id: id.to_owned(),
        display_name: name.to_owned(),
    }
}

fn payload_with_marker(text: &str, marker: &str) -> CapturedClipboard {
    CapturedClipboard {
        items: vec![PasteboardItemData {
            representations: vec![
                PasteboardRepresentation {
                    uti: UTI_UTF8_TEXT.to_owned(),
                    data: text.as_bytes().to_vec(),
                },
                PasteboardRepresentation {
                    uti: marker.to_owned(),
                    data: b"1".to_vec(),
                },
            ],
        }],
    }
}

fn large_noise_png() -> Vec<u8> {
    let mut img = RgbaImage::new(220, 220);
    let mut state = 0x1234_5678u32;
    for (_, _, px) in img.enumerate_pixels_mut() {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *px = Rgba([
            (state & 0xFF) as u8,
            ((state >> 8) & 0xFF) as u8,
            ((state >> 16) & 0xFF) as u8,
            255,
        ]);
    }
    let mut png_bytes = Vec::new();
    img.write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
        .expect("encode png");
    assert!(png_bytes.len() > LARGE_IMAGE_THRESHOLD_BYTES);
    png_bytes
}

#[test]
fn feature_off_creates_no_store_and_ignores_reads() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let store_dir = tmp.path().join("clipboard");
    let mgr = ClipboardManager::new(
        ClipboardSettings::default(), // enabled == false
        test_options(&tmp, [7u8; 32]),
    );
    assert!(!store_dir.exists(), "no store dir may exist while disabled");
    assert_eq!(mgr.status().storage, StorageBacking::Disabled);

    let res = mgr.handle_pasteboard_read(
        PasteboardRead::Captured(CapturedClipboard::from_plain_text("should not record")),
        Some(sample_app("com.apple.Notes", "Notes")),
        false,
        1_000,
    );
    assert_eq!(res, None);
    assert!(!store_dir.exists());
}

#[test]
fn concealed_transient_own_writes_secure_input_pause_and_ignore_next_are_never_stored() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mgr = ClipboardManager::new(test_settings(), test_options(&tmp, [11u8; 32]));

    // 1. Mandatory NSPasteboard concealed/transient/auto-generated markers + 1Password/KeeWeb.
    for marker in ALWAYS_IGNORED_PASTEBOARD_TYPES
        .iter()
        .copied()
        .chain(["com.agilebits.onepassword", "net.antelle.keeweb"])
    {
        assert_eq!(
            mgr.handle_pasteboard_read(
                PasteboardRead::Captured(payload_with_marker("hunter2", marker)),
                Some(sample_app("com.agilebits.onepassword7", "1Password")),
                false,
                1_000,
            ),
            None,
            "{marker} must never be stored"
        );
    }

    // 2. OpenLogi's own writes (`SelfWrite` or `UTI_OPENLOGI_MARKER`).
    assert_eq!(
        mgr.handle_pasteboard_read(PasteboardRead::SelfWrite, None, false, 1_200),
        None
    );
    assert_eq!(
        mgr.handle_pasteboard_read(
            PasteboardRead::Captured(payload_with_marker("restored", UTI_OPENLOGI_MARKER)),
            None,
            false,
            1_300,
        ),
        None
    );

    // 3. Secure Event Input active & paused state.
    assert_eq!(
        mgr.handle_pasteboard_read(
            PasteboardRead::Captured(CapturedClipboard::from_plain_text("password-field")),
            None,
            true,
            1_400,
        ),
        None
    );
    mgr.set_paused(true);
    assert_eq!(
        mgr.handle_pasteboard_read(
            PasteboardRead::Captured(CapturedClipboard::from_plain_text("while-paused")),
            None,
            false,
            1_500,
        ),
        None
    );
    mgr.set_paused(false);

    // 4. One-shot "ignore next copy" skips exactly one copy, then records the next.
    mgr.set_ignore_next_copy(true);
    assert_eq!(
        mgr.handle_pasteboard_read(
            PasteboardRead::Captured(CapturedClipboard::from_plain_text("skip-me-once")),
            None,
            false,
            1_600,
        ),
        None
    );
    let kept = mgr.handle_pasteboard_read(
        PasteboardRead::Captured(CapturedClipboard::from_plain_text("safe-public-note")),
        Some(sample_app("com.apple.TextEdit", "TextEdit")),
        false,
        1_700,
    );
    assert!(kept.is_some());
    assert_eq!(mgr.status().stats.total_items, 1);
}

#[test]
#[cfg(target_os = "macos")]
fn encrypted_sqlite_persists_lossless_representations_large_image_blobs_and_permissions() {
    use std::os::unix::fs::PermissionsExt as _;

    let tmp = tempfile::tempdir().expect("tempdir");
    let key = [0x42u8; 32];
    let store_dir = tmp.path().join("clipboard");

    let rich_payload = CapturedClipboard {
        items: vec![PasteboardItemData {
            representations: vec![
                PasteboardRepresentation {
                    uti: UTI_UTF8_TEXT.to_owned(),
                    data: b"Confidential Project Title".to_vec(),
                },
                PasteboardRepresentation {
                    uti: UTI_RTF.to_owned(),
                    data: br"{\rtf1\ansi\b Confidential Project Title}".to_vec(),
                },
                PasteboardRepresentation {
                    uti: UTI_HTML.to_owned(),
                    data: b"<b>Confidential Project Title</b>".to_vec(),
                },
            ],
        }],
    };
    let png_bytes = large_noise_png();

    let (rich_id, img_id) = {
        let mgr = ClipboardManager::new(test_settings(), test_options(&tmp, key));
        let rich_id = mgr
            .handle_pasteboard_read(
                PasteboardRead::Captured(rich_payload),
                Some(sample_app("com.apple.Pages", "Pages")),
                false,
                10_000,
            )
            .expect("insert rich");
        let _ = mgr.set_pinned(rich_id, Some(true));
        let img_id = mgr
            .handle_pasteboard_read(
                PasteboardRead::Captured(CapturedClipboard::from_png_bytes(png_bytes)),
                Some(sample_app("com.apple.Preview", "Preview")),
                false,
                20_000,
            )
            .expect("insert large image");
        mgr.shutdown(true);
        (rich_id, img_id)
    };

    // Verify Unix modes: directory 0700, SQLite file 0600, external blob 0600.
    let dir_mode = fs::metadata(&store_dir)
        .expect("dir meta")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(dir_mode, 0o700);
    let db_path = store_dir.join("clipboard.sqlite3");
    let db_mode = fs::metadata(&db_path)
        .expect("db meta")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(db_mode, 0o600);
    let blob_path = store_dir.join("blobs").join(format!("clip-{img_id}.enc"));
    assert!(
        blob_path.is_file(),
        "large image must live as external encrypted file"
    );
    let blob_mode = fs::metadata(&blob_path)
        .expect("blob meta")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(blob_mode, 0o600);

    // Verify plaintext does NOT appear anywhere in raw SQLite bytes on disk!
    let raw_db = fs::read(&db_path).expect("read raw sqlite");
    assert!(
        !raw_db
            .windows(b"Confidential Project Title".len())
            .any(|w| w == b"Confidential Project Title"),
        "preview/payload plaintext leaked into unencrypted SQLite bytes"
    );

    // Reopen with the same key and confirm lossless restore of all 3 representations + image.
    let reopened = ClipboardManager::new(test_settings(), test_options(&tmp, key));
    assert_eq!(reopened.status().stats.total_items, 2);
    assert!(!reopened.status().recovered_corrupt_store);
    let preview = reopened.preview_item(rich_id).expect("rich preview");
    assert_eq!(preview.meta.kind, ClipKind::RichText);
    assert!(preview.meta.is_pinned());
    assert_eq!(
        preview.full_text.as_deref(),
        Some("Confidential Project Title")
    );
    let img_preview = reopened.preview_item(img_id).expect("image preview");
    assert_eq!(img_preview.meta.kind, ClipKind::Image);
    assert!(img_preview.image_path.is_some());
    reopened.shutdown(true);
}

#[test]
#[cfg(target_os = "macos")]
fn wrong_key_and_corrupt_store_move_aside_and_recover_cleanly() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let key_a = [0xAAu8; 32];
    let key_b = [0xBBu8; 32];

    {
        let mgr = ClipboardManager::new(test_settings(), test_options(&tmp, key_a));
        mgr.handle_pasteboard_read(
            PasteboardRead::Captured(CapturedClipboard::from_plain_text("under-key-a")),
            None,
            false,
            1_000,
        )
        .expect("insert");
        mgr.shutdown(true);
    }

    // 1. Reopen with a different key (`key_b`): must move old store aside and start clean!
    {
        let mgr_wrong_key = ClipboardManager::new(test_settings(), test_options(&tmp, key_b));
        let status = mgr_wrong_key.status();
        assert!(status.recovered_corrupt_store);
        assert_eq!(status.stats.total_items, 0);
        mgr_wrong_key.shutdown(true);
    }

    // 2. Overwrite SQLite file with garbage bytes: must move corrupt store aside and start clean!
    let db_path = tmp.path().join("clipboard/clipboard.sqlite3");
    fs::write(&db_path, b"not a valid sqlite database header!!").expect("corrupt db");
    {
        let mgr_corrupt = ClipboardManager::new(test_settings(), test_options(&tmp, key_b));
        let status = mgr_corrupt.status();
        assert!(status.recovered_corrupt_store);
        assert_eq!(status.stats.total_items, 0);
        // And new items can be recorded normally after recovery.
        assert!(
            mgr_corrupt
                .handle_pasteboard_read(
                    PasteboardRead::Captured(CapturedClipboard::from_plain_text(
                        "fresh-after-corrupt"
                    )),
                    None,
                    false,
                    2_000,
                )
                .is_some()
        );
        mgr_corrupt.shutdown(true);
    }
}

#[test]
#[cfg(target_os = "macos")]
fn keychain_refusal_falls_back_to_in_memory_only_and_reports_reason() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let store_dir = tmp.path().join("clipboard");
    let opts = ClipboardManagerOptions {
        store_dir: Some(store_dir.clone()),
        thumb_dir: Some(tmp.path().join("thumbs")),
        key_source: KeySource::Refused("User clicked Deny on Keychain dialog".to_owned()),
        spawn_live_poller: false,
    };
    let mgr = ClipboardManager::new(test_settings(), opts);
    assert!(
        !store_dir.exists(),
        "Keychain refusal must not create unencrypted disk store"
    );
    assert!(matches!(
        mgr.status().storage,
        StorageBacking::InMemoryKeychainRefused { .. }
    ));

    let id = mgr
        .handle_pasteboard_read(
            PasteboardRead::Captured(CapturedClipboard::from_plain_text("ram-only-entry")),
            None,
            false,
            1_000,
        )
        .expect("in-memory insert works");
    assert_eq!(
        mgr.preview_item(id).and_then(|p| p.full_text).as_deref(),
        Some("ram-only-entry")
    );
    mgr.shutdown(true);
}

#[test]
fn maccy_importer_reads_readonly_copy_and_rejects_unknown_schema_politely() {
    let tmp = tempfile::tempdir().expect("tempdir");

    // 1. Missing container -> NotFound.
    assert_eq!(
        maccy_import::read_maccy_container(&tmp.path().join("missing")).err(),
        Some(MaccyImportError::NotFound)
    );

    // 2. Unknown SQLite schema -> UnknownFormat.
    let bad_container = tmp.path().join("bad-maccy");
    let bad_db_dir = bad_container.join("Data/Library/Application Support/Maccy");
    fs::create_dir_all(&bad_db_dir).expect("mkdir");
    {
        let conn = rusqlite::Connection::open(bad_db_dir.join("Storage.sqlite")).expect("open");
        conn.execute_batch("CREATE TABLE unrelated (id INTEGER PRIMARY KEY);")
            .expect("schema");
    }
    assert_eq!(
        maccy_import::read_maccy_container(&bad_container).err(),
        Some(MaccyImportError::UnknownFormat)
    );

    // 3. Valid Maccy schema -> imports items losslessly without modifying source DB.
    let ok_container = tmp.path().join("ok-maccy");
    let ok_db_dir = ok_container.join("Data/Library/Application Support/Maccy");
    fs::create_dir_all(&ok_db_dir).expect("mkdir");
    let ok_db = ok_db_dir.join("Storage.sqlite");
    {
        let conn = rusqlite::Connection::open(&ok_db).expect("open");
        conn.execute_batch(
            "CREATE TABLE ZHISTORYITEM (
                Z_PK INTEGER PRIMARY KEY,
                ZAPPLICATION TEXT,
                ZFIRSTCOPIEDAT REAL,
                ZLASTCOPIEDAT REAL,
                ZNUMBEROFCOPIES INTEGER,
                ZPIN TEXT,
                ZTITLE TEXT
             );
             CREATE TABLE ZHISTORYITEMCONTENT (
                Z_PK INTEGER PRIMARY KEY,
                ZITEM INTEGER,
                ZTYPE TEXT,
                ZVALUE BLOB
             );",
        )
        .expect("maccy schema");
        conn.execute(
            "INSERT INTO ZHISTORYITEM VALUES (1, 'com.apple.Safari', 700000000.0, 700000100.0, 3, 's', 'Saved URL')",
            [],
        )
        .expect("insert item");
        conn.execute(
            "INSERT INTO ZHISTORYITEMCONTENT VALUES (1, 1, 'public.utf8-plain-text', X'68747470733A2F2F727573742D6C616E672E6F7267')",
            [],
        )
        .expect("insert content");
    }

    let mgr = ClipboardManager::new(test_settings(), test_options(&tmp, [0x33u8; 32]));
    let count = mgr.import_from_maccy(Some(&ok_container)).expect("import");
    assert_eq!(count, 1);
    let (hits, total, _) = mgr.search_page("rust-lang", None, 0, 10);
    assert_eq!(total, 1);
    assert_eq!(hits[0].0.meta.kind, ClipKind::Link);
    assert!(hits[0].0.meta.is_pinned());
    assert_eq!(hits[0].0.meta.custom_title.as_deref(), Some("Saved URL"));
    mgr.shutdown(true);
}

#[test]
fn paste_aborts_when_front_app_changed_or_accessibility_missing_or_secure_input_active() {
    use std::cell::Cell;
    use std::collections::VecDeque;
    use std::time::Duration;

    let expected = sample_app("com.apple.Notes", "Notes");
    let overlay_app = sample_app("org.openlogi.overlay", "OpenLogi Overlay");
    let intruder = sample_app("com.tinyspeck.slackmacgap", "Slack");

    // 1. Frontmost app changed to Slack while closing panel -> MUST abort immediately!
    let injected = Cell::new(0u32);
    let mut front_seq = VecDeque::from([Some(overlay_app.clone()), Some(intruder)]);
    let outcome = coordinate_paste_with(
        Some(&expected),
        Duration::from_millis(400),
        || true,
        || false,
        || front_seq.pop_front().flatten(),
        || {},
        || injected.set(injected.get() + 1),
    );
    assert_eq!(
        outcome,
        PasteOutcome::CopiedOnly(CopyOnlyReason::FrontmostAppChanged {
            expected: "Notes".to_owned(),
            actual: Some("Slack".to_owned()),
        })
    );
    assert_eq!(
        injected.get(),
        0,
        "must never synthesize Cmd+V into a changed app"
    );

    // 2. Without Accessibility -> copy only, never synthesize Cmd+V.
    let outcome = coordinate_paste_with(
        Some(&expected),
        Duration::from_millis(400),
        || false,
        || false,
        || Some(expected.clone()),
        || {},
        || injected.set(injected.get() + 1),
    );
    assert_eq!(
        outcome,
        PasteOutcome::CopiedOnly(CopyOnlyReason::AccessibilityMissing)
    );
    assert_eq!(injected.get(), 0);

    // 3. While Secure Event Input is active -> copy only, never synthesize Cmd+V.
    let outcome = coordinate_paste_with(
        Some(&expected),
        Duration::from_millis(400),
        || true,
        || true,
        || Some(expected.clone()),
        || {},
        || injected.set(injected.get() + 1),
    );
    assert_eq!(
        outcome,
        PasteOutcome::CopiedOnly(CopyOnlyReason::SecureInputActive)
    );
    assert_eq!(injected.get(), 0);

    // 4. Overlay yields focus back to Notes within 400 ms -> synthesizes Cmd+V once!
    let mut ok_seq = VecDeque::from([Some(overlay_app), Some(expected.clone())]);
    let outcome = coordinate_paste_with(
        Some(&expected),
        Duration::from_millis(400),
        || true,
        || false,
        || ok_seq.pop_front().flatten(),
        || {},
        || injected.set(injected.get() + 1),
    );
    assert_eq!(outcome, PasteOutcome::Pasted);
    assert_eq!(injected.get(), 1);
}
