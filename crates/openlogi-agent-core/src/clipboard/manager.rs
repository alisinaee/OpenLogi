//! Runtime clipboard history manager owned by the background agent.
//!
//! Enforces strict lifecycle boundaries:
//! - While `settings.enabled == false` (the default), there is **no polling
//!   thread, no SQLite database or folder, no Keychain access, and no OCR
//!   worker**.
//! - Never logs clipboard contents, previews, titles, URLs, or file names at
//!   any log level.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use openlogi_core::app::ForegroundApp;
use openlogi_core::clipboard::{
    ClearScope, ClipId, ClipIndex, ClipIndexStats, ClipKind, ClipMeta, ClipSearchHit,
    ClipSearchMode, ClipSummary, ClipboardError, ClipboardPage, ClipboardPanelView,
    ClipboardPreviewData, ClipboardRuntimeStatus, ClipboardSettings, ContentHash, IgnoreRules,
    ImportedHistory, InsertOutcome, MaccyImportError, NewClip, PasteOutcome, PasteboardPermission,
    StorageBacking,
};
use openlogi_core::switcher_layout::Appearance;
use tokio::sync::watch;
use tracing::{info, warn};

use crate::clipboard::crypto::ClipCipher;
use crate::clipboard::keychain::{KeyResolution, KeySource};
use crate::clipboard::maccy_import::{default_maccy_container, probe_maccy, read_maccy_container};
use crate::clipboard::ocr::{OcrJob, OcrWorker};
use crate::clipboard::paste::finish_paste_to_target;
use crate::clipboard::pasteboard::{self, PasteboardRead};
use crate::clipboard::payload::CapturedClipboard;
use crate::clipboard::store::{PersistentStore, StoreCommand};
use crate::clipboard::thumbnails::EphemeralThumbnailCache;

const POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Paginated search return tuple `(hits_with_thumb_paths, total_matches, regex_error)`.
pub type SearchPageResult = (Vec<(ClipSearchHit, Option<String>)>, usize, Option<String>);

struct ActiveSession {
    index: ClipIndex,
    storage_mode: StorageBacking,
    recovered_corrupt_store: bool,
    persistent: Option<PersistentStore>,
    in_memory_payloads: HashMap<ClipId, CapturedClipboard>,
    thumbnails: Option<EphemeralThumbnailCache>,
    thumb_paths: HashMap<ClipId, String>,
    ocr_worker: Option<OcrWorker>,
    poller_stop: mpsc::Sender<()>,
}

struct InnerState {
    settings: ClipboardSettings,
    /// Compiled `settings.ignored_regexes`, rebuilt only in `apply_settings`.
    ignore_rules: IgnoreRules,
    paused: bool,
    ignore_next_copy: bool,
    permission: PasteboardPermission,
    hotkey_error: Option<String>,
    /// Target application that was frontmost when the clipboard panel opened,
    /// so paste confirms focus returned to **that exact app** and never pastes
    /// elsewhere.
    panel_open_over: Option<ForegroundApp>,
    panel_visible: bool,
    last_panel_origin: Option<(i32, i32)>,
    session: Option<ActiveSession>,
}

/// Configuration for constructing [`ClipboardManager`] in production or tests.
pub struct ClipboardManagerOptions {
    /// Directory for the encrypted SQLite store (`None` resolves `data_dir()/clipboard`).
    pub store_dir: Option<PathBuf>,
    /// Ephemeral thumbnail cache directory (`None` resolves `runtime_dir()/clipboard-thumbs`).
    pub thumb_dir: Option<PathBuf>,
    /// Keychain strategy.
    pub key_source: KeySource,
    /// Whether to spawn the live `NSPasteboard` 500 ms poller thread when enabled.
    /// Tests that drive synthetic copies set this to `false` so the developer's
    /// real clipboard is never touched!
    pub spawn_live_poller: bool,
}

impl Default for ClipboardManagerOptions {
    fn default() -> Self {
        Self {
            store_dir: None,
            thumb_dir: None,
            key_source: KeySource::SystemKeychain,
            spawn_live_poller: pasteboard::SUPPORTED,
        }
    }
}

/// Thread-safe owner of clipboard capture, storage, search, OCR, and panel state.
#[derive(Clone)]
pub struct ClipboardManager {
    inner: Arc<Mutex<InnerState>>,
    options: Arc<ClipboardManagerOptions>,
    last_self_write_count: Arc<AtomicI64>,
    secure_input_override: Arc<AtomicBool>,
    revision_tx: watch::Sender<u64>,
}

impl ClipboardManager {
    /// Construct a manager with initial `settings`. When `settings.enabled` is
    /// `false`, nothing is opened or spawned.
    #[must_use]
    pub fn new(settings: ClipboardSettings, options: ClipboardManagerOptions) -> Self {
        let (revision_tx, _) = watch::channel(1u64);
        let initial_perm = if pasteboard::SUPPORTED {
            PasteboardPermission::Allowed
        } else {
            PasteboardPermission::Unsupported
        };
        let manager = Self {
            inner: Arc::new(Mutex::new(InnerState {
                settings: ClipboardSettings::default(),
                ignore_rules: IgnoreRules::default(),
                paused: false,
                ignore_next_copy: false,
                permission: initial_perm,
                hotkey_error: None,
                panel_open_over: None,
                panel_visible: false,
                last_panel_origin: None,
                session: None,
            })),
            options: Arc::new(options),
            last_self_write_count: Arc::new(AtomicI64::new(i64::MIN)),
            secure_input_override: Arc::new(AtomicBool::new(false)),
            revision_tx,
        };
        manager.apply_settings(settings);
        manager
    }

    /// Subscribe to monotonic state revisions (bumped whenever items, panel
    /// visibility, pause, permissions, or settings change).
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.revision_tx.subscribe()
    }

    /// Current monotonic revision number.
    #[must_use]
    pub fn revision(&self) -> u64 {
        *self.revision_tx.borrow()
    }

    fn bump_revision(&self) {
        self.revision_tx
            .send_modify(|rev| *rev = rev.saturating_add(1));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, InnerState> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Mirror Secure Event Input status from the agent's watcher (combined with
    /// a live `openlogi_hook::secure_input_enabled()` check at capture time).
    pub fn set_secure_input_active(&self, active: bool) {
        self.secure_input_override.store(active, Ordering::Relaxed);
    }

    /// Record whether the global hotkey registered cleanly or hit a conflict.
    pub fn set_hotkey_error(&self, error: Option<String>) {
        let mut guard = self.lock();
        if guard.hotkey_error != error {
            guard.hotkey_error = error;
            drop(guard);
            self.bump_revision();
        }
    }

    /// Current settings snapshot.
    #[must_use]
    pub fn settings(&self) -> ClipboardSettings {
        self.lock().settings.clone()
    }

    /// Apply updated [`ClipboardSettings`] on startup or `reload_config`.
    ///
    /// Starts the session when flipped on, tears everything down cleanly when
    /// flipped off, and enforces tightened retention limits live.
    pub fn apply_settings(&self, new_settings: ClipboardSettings) {
        let ignore_rules = new_settings.compiled_ignore();
        let mut guard = self.lock();
        let was_enabled = guard.session.is_some();
        let want_enabled = new_settings.enabled && pasteboard::SUPPORTED;

        if !want_enabled {
            if let Some(session) = guard.session.take() {
                teardown_session(session);
            }
            guard.panel_visible = false;
            guard.panel_open_over = None;
            guard.settings = new_settings;

            guard.ignore_rules = ignore_rules;
            if !pasteboard::SUPPORTED {
                guard.permission = PasteboardPermission::Unsupported;
            }
            drop(guard);
            self.bump_revision();
            return;
        }

        if !was_enabled {
            guard.permission = pasteboard::permission_state();
            let session = self.start_session(&new_settings);
            guard.session = Some(session);
            guard.settings = new_settings;

            guard.ignore_rules = ignore_rules;
            drop(guard);
            self.bump_revision();
            return;
        }

        // Session is already active: reconcile OCR worker and enforce new retention limits.
        let need_ocr = new_settings.ocr_images;
        if let Some(session) = guard.session.as_mut() {
            if need_ocr && session.ocr_worker.is_none() {
                session.ocr_worker = self.spawn_ocr_worker();
            } else if !need_ocr && let Some(worker) = session.ocr_worker.take() {
                worker.shutdown();
            }
            let evicted = session
                .index
                .enforce_retention(&new_settings, now_unix_ms());
            if !evicted.is_empty() {
                purge_evicted_from_session(session, &evicted);
            }
        }
        guard.settings = new_settings;

        guard.ignore_rules = ignore_rules;
        drop(guard);
        self.bump_revision();
    }

    fn start_session(&self, settings: &ClipboardSettings) -> ActiveSession {
        let (storage_mode, persistent, entries, recovered) = self.resolve_session_storage();
        let mut index = ClipIndex::from_persisted(entries);
        let evicted = index.enforce_retention(settings, now_unix_ms());
        if !evicted.is_empty()
            && let Some(store) = &persistent
        {
            store.send(StoreCommand::DeleteIds { ids: evicted });
        }

        let thumbnails = self
            .options
            .thumb_dir
            .clone()
            .and_then(EphemeralThumbnailCache::open_fresh)
            .or_else(EphemeralThumbnailCache::open_default);

        // Materialize thumbnails lazily/upfront for any persisted image entries.
        let mut thumb_paths = HashMap::new();
        if let (Some(thumbs), Some(store)) = (&thumbnails, &persistent) {
            for entry in index.entries() {
                if matches!(entry.meta.kind, ClipKind::Image | ClipKind::Files)
                    && let Ok(Some(payload)) = store.read_payload(entry.meta.id)
                    && let Some(img_bytes) = thumbnail_source(entry.meta.kind, &payload)
                    && let Some(path) = thumbs.write_thumbnail(entry.meta.id, &img_bytes)
                {
                    thumb_paths.insert(entry.meta.id, path);
                }
            }
        }

        let ocr_worker = settings
            .ocr_images
            .then(|| self.spawn_ocr_worker())
            .flatten();

        let (poller_stop, stop_rx) = mpsc::channel::<()>();
        if self.options.spawn_live_poller {
            let mgr = self.clone();
            let _ = std::thread::Builder::new()
                .name("openlogi-clipboard-poller".into())
                .spawn(move || run_poller_thread(&mgr, &stop_rx));
        }

        info!(storage = ?storage_mode, items = index.len(), "clipboard history session started");

        ActiveSession {
            index,
            storage_mode,
            recovered_corrupt_store: recovered,
            persistent,
            in_memory_payloads: HashMap::new(),
            thumbnails,
            thumb_paths,
            ocr_worker,
            poller_stop,
        }
    }

    fn resolve_session_storage(
        &self,
    ) -> (
        StorageBacking,
        Option<PersistentStore>,
        Vec<openlogi_core::clipboard::IndexedClip>,
        bool,
    ) {
        match self.options.key_source.resolve() {
            KeyResolution::Persistent(raw_key) => match ClipCipher::from_key(raw_key) {
                Ok(cipher) => {
                    let dir = self.options.store_dir.clone().or_else(|| {
                        openlogi_core::paths::data_dir()
                            .ok()
                            .map(|d| d.join("clipboard"))
                    });
                    if let Some(dir) = dir {
                        match PersistentStore::open(dir, cipher) {
                            Ok(opened) => (
                                StorageBacking::EncryptedSqlite,
                                Some(opened.store),
                                opened.entries,
                                opened.recovered_corrupt_store,
                            ),
                            Err(err) => {
                                warn!(error = %err, "clipboard sqlite store unavailable — keeping history in memory only");
                                (
                                    StorageBacking::InMemoryKeychainRefused { reason: err },
                                    None,
                                    Vec::new(),
                                    false,
                                )
                            }
                        }
                    } else {
                        (
                            StorageBacking::InMemoryKeychainRefused {
                                reason: "could not resolve application data directory".to_owned(),
                            },
                            None,
                            Vec::new(),
                            false,
                        )
                    }
                }
                Err(err) => (
                    StorageBacking::InMemoryKeychainRefused {
                        reason: err.to_string(),
                    },
                    None,
                    Vec::new(),
                    false,
                ),
            },
            KeyResolution::InMemoryOnly { reason, .. } => {
                warn!("Keychain refused or unavailable — keeping clipboard history in memory only");
                (
                    StorageBacking::InMemoryKeychainRefused { reason },
                    None,
                    Vec::new(),
                    false,
                )
            }
        }
    }

    fn spawn_ocr_worker(&self) -> Option<OcrWorker> {
        let mgr = self.clone();
        OcrWorker::spawn(move |id, expected_hash, recognized_text| {
            mgr.apply_ocr_result(id, expected_hash, recognized_text);
        })
    }

    fn apply_ocr_result(&self, id: ClipId, expected_hash: ContentHash, text: String) {
        let mut guard = self.lock();
        let Some(session) = guard.session.as_mut() else {
            return;
        };
        let Some(current) = session.index.get_indexed(id) else {
            return;
        };
        if current.content_hash != expected_hash {
            return;
        }
        if session.index.set_ocr_text(id, Some(text))
            && let Some(updated) = session.index.get_indexed(id).cloned()
            && let Some(store) = &session.persistent
        {
            store.send(StoreCommand::UpdateMeta { entry: updated });
        }
        drop(guard);
        self.bump_revision();
    }

    /// Process one external pasteboard observation (called by the 500 ms poller
    /// and directly by deterministic unit/integration tests).
    pub fn handle_pasteboard_read(
        &self,
        read: PasteboardRead,
        source_app: Option<ForegroundApp>,
        secure_input_now: bool,
        now_ms: i64,
    ) -> Option<ClipId> {
        let mut guard = self.lock();
        if !guard.settings.enabled || guard.session.is_none() {
            return None;
        }

        // One-shot "ignore next copy" consumes the very next external change,
        // regardless of its content.
        if !matches!(read, PasteboardRead::SelfWrite) && guard.ignore_next_copy {
            guard.ignore_next_copy = false;
            drop(guard);
            self.bump_revision();
            return None;
        }

        if guard.paused || secure_input_now || self.secure_input_override.load(Ordering::Relaxed) {
            return None;
        }

        let payload = match read {
            PasteboardRead::Captured(payload) => payload,
            PasteboardRead::PermissionDenied => {
                if guard.permission != PasteboardPermission::Denied {
                    warn!("pasteboard access was refused — stopping clipboard content reads");
                    guard.permission = PasteboardPermission::Denied;
                    drop(guard);
                    self.bump_revision();
                }
                return None;
            }
            PasteboardRead::SelfWrite
            | PasteboardRead::SkippedPrivacyType
            | PasteboardRead::Empty
            | PasteboardRead::Unsupported => return None,
        };

        //double-check mandatory & custom type filters even for synthetic test inputs.
        let types = payload.all_types();
        if types
            .iter()
            .any(|t| t == crate::clipboard::payload::UTI_OPENLOGI_MARKER)
            || guard.settings.should_skip_pasteboard_types(&types)
        {
            return None;
        }

        if guard.permission != PasteboardPermission::Allowed {
            guard.permission = PasteboardPermission::Allowed;
        }

        let summary = payload.summarize()?;
        let (source_app_id, source_app_name) = match source_app {
            Some(app) => (
                Some(app.id),
                (!app.display_name.is_empty()).then_some(app.display_name),
            ),
            None => (None, None),
        };

        let new_clip = NewClip {
            kind: summary.kind,
            content_hash: summary.content_hash,
            preview: summary.preview,
            source_app_id,
            source_app_name,
            byte_size: summary.byte_size,
            image_size: summary.image_size,
            ocr_text: None,
            file_count: summary.file_count,
        };

        let settings = guard.settings.clone();
        let ignore = guard.ignore_rules.clone();
        let session = guard.session.as_mut()?;
        let outcome = session.index.insert(new_clip, &settings, &ignore, now_ms);

        let recorded_id = match outcome {
            InsertOutcome::Inserted { id, evicted } => {
                persist_and_cache_item(session, id, &payload, true, &settings);
                if !evicted.is_empty() {
                    purge_evicted_from_session(session, &evicted);
                }
                Some(id)
            }
            InsertOutcome::Deduplicated { id, evicted, .. } => {
                persist_and_cache_item(session, id, &payload, false, &settings);
                if !evicted.is_empty() {
                    purge_evicted_from_session(session, &evicted);
                }
                Some(id)
            }
            InsertOutcome::Skipped(_) => None,
        };

        let play_sound =
            recorded_id.is_some() && settings.sound_on_copy && self.options.spawn_live_poller;
        drop(guard);

        if recorded_id.is_some() {
            if play_sound {
                pasteboard::play_copy_sound();
            }
            self.bump_revision();
        }
        recorded_id
    }

    /// Re-check pasteboard permission after the user adjusted System Settings.
    #[must_use]
    pub fn refresh_permission(&self) -> PasteboardPermission {
        let current = pasteboard::permission_state();
        let mut guard = self.lock();
        if guard.permission != current {
            guard.permission = current;
            drop(guard);
            self.bump_revision();
        }
        current
    }

    /// Pause or resume clipboard capture.
    pub fn set_paused(&self, paused: bool) {
        let mut guard = self.lock();
        if guard.paused != paused {
            guard.paused = paused;
            drop(guard);
            self.bump_revision();
        }
    }

    /// Toggle pause state and return the new `paused` value.
    #[must_use]
    pub fn toggle_paused(&self) -> bool {
        let mut guard = self.lock();
        guard.paused = !guard.paused;
        let now_paused = guard.paused;
        drop(guard);
        self.bump_revision();
        now_paused
    }

    /// Arm (or disarm) the one-shot "ignore next copy" flag.
    pub fn set_ignore_next_copy(&self, ignore: bool) {
        let mut guard = self.lock();
        if guard.ignore_next_copy != ignore {
            guard.ignore_next_copy = ignore;
            drop(guard);
            self.bump_revision();
        }
    }

    /// Open the overlay panel over `frontmost_app` (remembering that app as the
    /// sole permitted paste target!).
    pub fn open_panel(&self, frontmost_app: Option<ForegroundApp>) {
        let mut guard = self.lock();
        guard.panel_open_over = frontmost_app;
        guard.panel_visible = true;
        drop(guard);
        self.bump_revision();
    }

    /// Toggle the overlay panel open/closed.
    #[must_use]
    pub fn toggle_panel(&self, frontmost_app: Option<ForegroundApp>) -> bool {
        let mut guard = self.lock();
        if guard.panel_visible {
            guard.panel_visible = false;
            guard.panel_open_over = None;
            drop(guard);
            self.bump_revision();
            false
        } else {
            guard.panel_open_over = frontmost_app;
            guard.panel_visible = true;
            drop(guard);
            self.bump_revision();
            true
        }
    }

    /// Close the overlay panel and return the application it had been opened over.
    #[must_use]
    pub fn close_panel(&self, last_origin: Option<(i32, i32)>) -> Option<ForegroundApp> {
        let mut guard = self.lock();
        if let Some(pos) = last_origin {
            guard.last_panel_origin = Some(pos);
        }
        let was_visible = guard.panel_visible;
        guard.panel_visible = false;
        let target = guard.panel_open_over.take();
        drop(guard);
        if was_visible {
            self.bump_revision();
        }
        target
    }

    /// The app in front changed: close the panel unless it is still over the
    /// app it was opened over. OpenLogi's own helpers do not count.
    pub fn front_app_changed(&self, front: Option<&ForegroundApp>) {
        let left = {
            let guard = self.lock();
            guard.panel_visible
                && front.is_some_and(|front| {
                    !openlogi_core::brand::is_openlogi_foreground_id(&front.id)
                        && guard
                            .panel_open_over
                            .as_ref()
                            .is_none_or(|over| over.id != front.id)
                })
        };
        if left {
            let _ = self.close_panel(None);
        }
    }

    /// Whether the panel is currently marked visible, its remembered origin,
    /// and the target app it opened over.
    #[must_use]
    pub fn panel_state(&self) -> (bool, Option<(i32, i32)>, Option<ForegroundApp>) {
        let guard = self.lock();
        (
            guard.panel_visible,
            guard.last_panel_origin,
            guard.panel_open_over.clone(),
        )
    }

    /// `(enabled, paused, ignoring the next copy)`, for the menu bar.
    #[must_use]
    pub fn menu_state(&self) -> (bool, bool, bool) {
        let guard = self.lock();
        (
            guard.session.is_some(),
            guard.paused,
            guard.ignore_next_copy,
        )
    }

    /// Snapshot full runtime status for Settings, overlay, and CLI.
    #[must_use]
    pub fn status(&self) -> ClipboardRuntimeStatus {
        let guard = self.lock();
        let (storage, recovered, stats, disk_bytes) = match &guard.session {
            Some(session) => (
                session.storage_mode.clone(),
                session.recovered_corrupt_store,
                session.index.stats(),
                session
                    .persistent
                    .as_ref()
                    .map_or(0, PersistentStore::disk_usage_bytes),
            ),
            None => (
                if pasteboard::SUPPORTED {
                    StorageBacking::Disabled
                } else {
                    StorageBacking::UnsupportedPlatform
                },
                false,
                ClipIndexStats::default(),
                0,
            ),
        };
        ClipboardRuntimeStatus {
            supported: pasteboard::SUPPORTED,
            enabled: guard.settings.enabled,
            paused: guard.paused,
            ignore_next_copy: guard.ignore_next_copy,
            permission: guard.permission,
            storage,
            recovered_corrupt_store: recovered,
            stats,
            disk_bytes,
            hotkey_error: guard.hotkey_error.clone(),
            maccy: probe_maccy(),
        }
    }

    /// Search items with pagination, returning `(hits_page, total_matches, regex_error)`.
    #[must_use]
    pub fn search_page(
        &self,
        query: &str,
        mode_override: Option<ClipSearchMode>,
        offset: usize,
        limit: usize,
    ) -> SearchPageResult {
        let guard = self.lock();
        let Some(session) = &guard.session else {
            return (Vec::new(), 0, None);
        };
        let res = session.index.search(query, &guard.settings, mode_override);
        let total = res.hits.len();
        let page = res
            .hits
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|hit| {
                let thumb = session.thumb_paths.get(&hit.meta.id).cloned();
                (hit, thumb)
            })
            .collect();
        (page, total, res.regex_error)
    }

    /// Paginated search converted to wire-safe [`ClipboardPage`].
    #[must_use]
    pub fn search_wire_page(
        &self,
        query: &str,
        mode_override: Option<ClipSearchMode>,
        offset: u32,
        limit: u32,
    ) -> ClipboardPage {
        let capped_limit = (limit as usize).min(1000);
        let (hits, total, regex_error) =
            self.search_page(query, mode_override, offset as usize, capped_limit);
        let items = hits
            .into_iter()
            .map(|(hit, thumb)| ClipSummary::from_search_hit(hit, thumb))
            .collect();
        ClipboardPage {
            items,
            total_matches: u32::try_from(total).unwrap_or(u32::MAX),
            regex_error,
        }
    }

    /// Build the full [`ClipboardPanelView`] snapshot when `panel_visible` is true.
    #[must_use]
    pub fn build_panel_view(
        &self,
        appearance: Appearance,
        window_scale: u8,
        reduced_motion: bool,
        cursor_origin: Option<(i32, i32)>,
    ) -> Option<ClipboardPanelView> {
        let (settings, paused, permission, storage, last_origin) = {
            let guard = self.lock();
            if !guard.panel_visible {
                return None;
            }
            let storage = guard.session.as_ref().map_or(
                if pasteboard::SUPPORTED {
                    StorageBacking::Disabled
                } else {
                    StorageBacking::UnsupportedPlatform
                },
                |s| s.storage_mode.clone(),
            );
            (
                guard.settings.clone(),
                guard.paused,
                guard.permission,
                storage,
                guard.last_panel_origin,
            )
        };

        let initial_page = self.search_wire_page("", None, 0, 999);
        let app_icons = if settings.show_app_icon {
            let unique_apps: Vec<String> = initial_page
                .items
                .iter()
                .filter_map(|item| item.source_app_id.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            if unique_apps.is_empty() {
                std::collections::BTreeMap::new()
            } else {
                openlogi_inject::app_icons(&unique_apps)
            }
        } else {
            std::collections::BTreeMap::new()
        };

        Some(ClipboardPanelView {
            appearance,
            window_scale,
            reduced_motion,
            popup_position: settings.popup_position,
            cursor_origin,
            last_origin,
            pins_position: settings.pins_position,
            search_mode: settings.search_mode,
            preview_delay_ms: settings.preview_delay_ms,
            image_row_height: settings.image_row_height,
            show_app_icon: settings.show_app_icon,
            show_title: settings.show_title,
            show_footer: settings.show_footer,
            paste_on_select: settings.paste_on_select,
            paste_plain_by_default: settings.paste_plain_by_default,
            paused,
            permission,
            storage,
            initial_page,
            app_icons,
        })
    }

    /// How many items the history holds (zero while no session is open).
    #[must_use]
    pub fn item_count(&self) -> usize {
        self.lock().session.as_ref().map_or(0, |s| s.index.len())
    }

    /// Fetch recent items for the app-switcher `Widget::Clipboard` tile.
    #[must_use]
    pub fn recent_summaries(&self, limit: usize) -> (ClipboardSettings, bool, Vec<ClipMeta>) {
        let guard = self.lock();
        let paused = guard.paused;
        let settings = guard.settings.clone();
        let items = guard
            .session
            .as_ref()
            .map(|s| {
                s.index
                    .ordered(&settings)
                    .into_iter()
                    .take(limit)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        (settings, paused, items)
    }

    /// Fetch full preview details of `id` on demand (never broadcast in bulk).
    #[must_use]
    pub fn preview_item(&self, id: ClipId) -> Option<ClipboardPreviewData> {
        let (meta, payload, thumbs) = {
            let guard = self.lock();
            let session = guard.session.as_ref()?;
            let meta = session.index.get(id)?.clone();
            let payload = read_item_payload(session, id)?;
            (meta, payload, session.thumbnails.clone())
        };

        let full_text = payload.plain_text().map(|mut t| {
            const MAX_PREVIEW_PANE_BYTES: usize = 128 * 1024;
            if t.len() > MAX_PREVIEW_PANE_BYTES {
                let mut end = MAX_PREVIEW_PANE_BYTES;
                while !t.is_char_boundary(end) {
                    end -= 1;
                }
                t.truncate(end);
                t.push_str("\n…");
            }
            t
        });
        let file_paths = payload.file_paths();
        let image_path = if meta.kind == ClipKind::Image {
            match (thumbs, payload.primary_image()) {
                (Some(cache), Some((_, bytes))) => cache.write_full_preview(id, bytes),
                _ => None,
            }
        } else {
            None
        };

        Some(ClipboardPreviewData {
            meta,
            full_text,
            file_paths,
            image_path,
        })
    }

    /// Copy item `id` onto the system `NSPasteboard` (recording our own
    /// `changeCount` so the poller never re-ingests it) and apply
    /// `move_to_top_on_reuse`.
    pub fn copy_item_to_pasteboard(
        &self,
        id: ClipId,
        force_plain: Option<bool>,
    ) -> Result<(), ClipboardError> {
        if !pasteboard::SUPPORTED {
            return Err(ClipboardError::UnsupportedPlatform);
        }
        let (payload, plain_only) = {
            let mut guard = self.lock();
            let settings = guard.settings.clone();
            let session = guard.session.as_mut().ok_or(ClipboardError::Disabled)?;
            let payload = read_item_payload(session, id).ok_or(ClipboardError::NotFound(id))?;
            if session.index.record_reuse(id, &settings, now_unix_ms())
                && let Some(updated) = session.index.get_indexed(id).cloned()
                && let Some(store) = &session.persistent
            {
                store.send(StoreCommand::UpdateMeta { entry: updated });
            }
            let plain = force_plain.unwrap_or(settings.paste_plain_by_default);
            (payload, plain)
        };

        if self.options.spawn_live_poller {
            let new_count = pasteboard::write_pasteboard(&payload, plain_only)
                .map_err(ClipboardError::PasteboardFailed)?;
            self.last_self_write_count
                .store(new_count, Ordering::SeqCst);
        }
        self.bump_revision();
        Ok(())
    }

    /// Copy item `id` onto `NSPasteboard` and close the panel without pasting.
    pub fn choose_item(&self, id: ClipId, force_plain: Option<bool>) -> Result<(), ClipboardError> {
        self.copy_item_to_pasteboard(id, force_plain)?;
        let _ = self.close_panel(None);
        Ok(())
    }

    /// Copy item `id` onto `NSPasteboard`, hide the panel, verify within 400 ms
    /// that the exact opening application is frontmost again, and synthesize
    /// `Cmd+V` through `openlogi-inject`.
    pub fn paste_item(
        &self,
        id: ClipId,
        force_plain: Option<bool>,
    ) -> Result<PasteOutcome, ClipboardError> {
        let was_visible = self.lock().panel_visible;
        self.copy_item_to_pasteboard(id, force_plain)?;
        let expected_target = self.close_panel(None);
        Ok(finish_paste_to_target(
            expected_target.as_ref(),
            was_visible,
        ))
    }

    /// Copy item `id` onto `NSPasteboard` and paste into an explicit `target_app`
    /// (used by the App Switcher's Clipboard section after it closes).
    pub fn paste_item_to(
        &self,
        id: ClipId,
        force_plain: Option<bool>,
        target_app: Option<&ForegroundApp>,
        overlay_was_visible: bool,
    ) -> Result<PasteOutcome, ClipboardError> {
        self.copy_item_to_pasteboard(id, force_plain)?;
        Ok(finish_paste_to_target(target_app, overlay_was_visible))
    }

    /// How many items are pinned.
    #[must_use]
    pub fn pinned_count(&self) -> usize {
        self.lock().session.as_ref().map_or(0, |session| {
            usize::try_from(session.index.stats().pinned_items).unwrap_or(usize::MAX)
        })
    }

    /// How many unpinned items OpenLogi pasted or copied, at most
    /// [`MAX_CLIPBOARD_RECENT_ITEMS`]: the size of the clipboard page's
    /// Recently used section.
    ///
    /// [`MAX_CLIPBOARD_RECENT_ITEMS`]: openlogi_core::switcher_layout::MAX_CLIPBOARD_RECENT_ITEMS
    #[must_use]
    pub fn recently_used_count(&self) -> usize {
        self.lock().session.as_ref().map_or(0, |session| {
            session
                .index
                .entries()
                .iter()
                .filter(|entry| !entry.meta.is_pinned() && entry.meta.last_used_ms.is_some())
                .take(openlogi_core::switcher_layout::MAX_CLIPBOARD_RECENT_ITEMS)
                .count()
        })
    }

    /// The history as the switcher's Clipboard sections show it.
    #[must_use]
    pub fn switcher_row_data(&self) -> openlogi_core::switcher_layout::ClipboardRowData {
        let guard = self.lock();
        let enabled = guard.settings.enabled && pasteboard::SUPPORTED;
        let paused = guard.paused;
        let Some(session) = &guard.session else {
            return openlogi_core::switcher_layout::ClipboardRowData {
                enabled,
                paused,
                items: Vec::new(),
                total_items: 0,
            };
        };
        let total_items = u32::try_from(session.index.len()).unwrap_or(u32::MAX);
        // The whole history (at most `max_items`): a section scrolls through it.
        let items = session
            .index
            .ordered(&guard.settings)
            .into_iter()
            .map(|meta| {
                let thumb = session.thumb_paths.get(&meta.id).cloned();
                ClipSummary::from_search_hit(
                    ClipSearchHit {
                        meta: meta.clone(),
                        preview_matches: Vec::new(),
                        title_matches: Vec::new(),
                    },
                    thumb,
                )
            })
            .collect();
        openlogi_core::switcher_layout::ClipboardRowData {
            enabled,
            paused,
            items,
            total_items,
        }
    }

    /// Toggle pin on `id` (or explicitly set `pinned`), returning resulting `pin_key`.
    #[must_use]
    pub fn set_pinned(&self, id: ClipId, pinned: Option<bool>) -> Option<Option<char>> {
        let mut guard = self.lock();
        let session = guard.session.as_mut()?;
        let res = match pinned {
            Some(true) => Some(session.index.pin(id)),
            Some(false) => {
                session.index.index_exists_for_unpin(id)?;
                session.index.unpin(id);
                Some(None)
            }
            None => session.index.toggle_pin(id),
        }?;
        if let Some(updated) = session.index.get_indexed(id).cloned()
            && let Some(store) = &session.persistent
        {
            store.send(StoreCommand::UpdateMeta { entry: updated });
        }
        drop(guard);
        self.bump_revision();
        Some(res)
    }

    /// Rename item `id` (whitespace-only clears custom title).
    #[must_use]
    pub fn rename(&self, id: ClipId, title: Option<String>) -> bool {
        let mut guard = self.lock();
        let Some(session) = guard.session.as_mut() else {
            return false;
        };
        if !session.index.rename(id, title) {
            return false;
        }
        if let Some(updated) = session.index.get_indexed(id).cloned()
            && let Some(store) = &session.persistent
        {
            store.send(StoreCommand::UpdateMeta { entry: updated });
        }
        drop(guard);
        self.bump_revision();
        true
    }

    /// Add `app_id` to `ignored_apps` in memory (Settings / caller persists to config).
    #[must_use]
    pub fn source_app_of(&self, id: ClipId) -> Option<String> {
        let guard = self.lock();
        guard.session.as_ref()?.index.get(id)?.source_app_id.clone()
    }

    /// Delete one item by `id`.
    #[must_use]
    pub fn delete(&self, id: ClipId) -> bool {
        let mut guard = self.lock();
        let Some(session) = guard.session.as_mut() else {
            return false;
        };
        if !session.index.delete(id) {
            return false;
        }
        purge_evicted_from_session(session, &[id]);
        drop(guard);
        self.bump_revision();
        true
    }

    /// Clear items according to `scope`, and optionally clear the system
    /// pasteboard when `settings.clear_system_clipboard` is enabled.
    #[must_use]
    pub fn clear(&self, scope: ClearScope) -> usize {
        let (removed_count, clear_sys) = {
            let mut guard = self.lock();
            let clear_sys = guard.settings.clear_system_clipboard;
            let Some(session) = guard.session.as_mut() else {
                return 0;
            };
            let removed = match scope {
                ClearScope::UnpinnedOnly => session.index.clear_unpinned(),
                ClearScope::All => {
                    let ids = session.index.clear_all();
                    session.in_memory_payloads.clear();
                    session.thumb_paths.clear();
                    if let Some(thumbs) = &session.thumbnails {
                        thumbs.clear_all();
                    }
                    if let Some(store) = &session.persistent {
                        store.send(StoreCommand::ClearAll);
                    }
                    return {
                        let count = ids.len();
                        drop(guard);
                        if clear_sys
                            && self.options.spawn_live_poller
                            && let Ok(c) = pasteboard::clear_pasteboard()
                        {
                            self.last_self_write_count.store(c, Ordering::SeqCst);
                        }
                        self.bump_revision();
                        count
                    };
                }
            };
            let count = removed.len();
            if !removed.is_empty() {
                purge_evicted_from_session(session, &removed);
            }
            (count, clear_sys)
        };

        if clear_sys
            && self.options.spawn_live_poller
            && let Ok(c) = pasteboard::clear_pasteboard()
        {
            self.last_self_write_count.store(c, Ordering::SeqCst);
        }
        self.bump_revision();
        removed_count
    }

    /// Import items from a Maccy container (`None` uses the default container
    /// path `~/Library/Containers/org.p0deje.Maccy`). Returns imported count.
    pub fn import_from_maccy(
        &self,
        custom_container: Option<&std::path::Path>,
    ) -> Result<u32, MaccyImportError> {
        let container = match custom_container {
            Some(p) => p.to_path_buf(),
            None => default_maccy_container().ok_or(MaccyImportError::NotFound)?,
        };
        let items = read_maccy_container(&container)?;
        let app_ids: Vec<String> = items
            .iter()
            .filter_map(|item| item.application.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let app_names = openlogi_inject::app_names(&app_ids);
        let mut guard = self.lock();
        let settings = guard.settings.clone();
        let ignore = guard.ignore_rules.clone();
        let Some(session) = guard.session.as_mut() else {
            return Ok(0);
        };
        let now = now_unix_ms();
        let mut imported_count = 0u32;
        for item in items {
            let Some(summary) = item.payload.summarize() else {
                continue;
            };
            let clip = NewClip {
                kind: summary.kind,
                content_hash: summary.content_hash,
                preview: summary.preview,
                source_app_name: item
                    .application
                    .as_ref()
                    .and_then(|id| app_names.get(id).cloned()),
                source_app_id: item.application,
                byte_size: summary.byte_size,
                image_size: summary.image_size,
                ocr_text: None,
                file_count: summary.file_count,
            };
            let history = ImportedHistory {
                first_copied_ms: item.first_copied_ms,
                last_copied_ms: item.last_copied_ms,
                copy_count: item.copy_count,
                title: item.title,
                pin: item.pin,
            };
            match session
                .index
                .insert_imported(clip, history, &settings, &ignore, now)
            {
                InsertOutcome::Inserted { id, evicted }
                | InsertOutcome::Deduplicated { id, evicted, .. } => {
                    persist_and_cache_item(session, id, &item.payload, true, &settings);
                    if !evicted.is_empty() {
                        purge_evicted_from_session(session, &evicted);
                    }
                    imported_count = imported_count.saturating_add(1);
                }
                InsertOutcome::Skipped(reason) => {
                    tracing::debug!(?reason, "maccy import skipped an item");
                }
            }
        }
        tracing::info!(
            imported = imported_count,
            "imported clipboard history from Maccy"
        );
        drop(guard);
        if imported_count > 0 {
            self.bump_revision();
        }
        Ok(imported_count)
    }

    /// Flush pending writes before the agent exits. `quitting` says the user
    /// quit, which is when `clear_on_quit` (+ `clear_system_clipboard`) applies.
    pub fn shutdown(&self, quitting: bool) {
        let clear_on_quit = quitting && self.lock().settings.clear_on_quit;
        if clear_on_quit {
            let _ = self.clear(ClearScope::UnpinnedOnly);
        }
        let mut guard = self.lock();
        if let Some(session) = guard.session.take() {
            teardown_session(session);
        }
    }
}

trait IndexUnpinHelper {
    fn index_exists_for_unpin(&self, id: ClipId) -> Option<()>;
}

impl IndexUnpinHelper for ClipIndex {
    fn index_exists_for_unpin(&self, id: ClipId) -> Option<()> {
        self.get(id).map(|_| ())
    }
}

/// File types a file copy is previewed from; the decoder handles only these.
const PICTURE_EXTENSIONS: [&str; 3] = ["png", "jpg", "jpeg"];
/// The largest picture file read to draw a thumbnail.
const MAX_PICTURE_FILE_BYTES: u64 = 32 * 1024 * 1024;

/// The picture a thumbnail of an item of `kind` is drawn from: an image
/// copy's bitmap, or a file copy's first file when that file is a picture.
fn thumbnail_source(kind: ClipKind, payload: &CapturedClipboard) -> Option<Cow<'_, [u8]>> {
    match kind {
        ClipKind::Image => payload
            .primary_image()
            .map(|(_, bytes)| Cow::Borrowed(bytes)),
        ClipKind::Files => {
            let first = payload.file_paths().into_iter().next()?;
            let path = Path::new(&first);
            let ext = path.extension()?.to_str()?.to_ascii_lowercase();
            if !PICTURE_EXTENSIONS.contains(&ext.as_str())
                || std::fs::metadata(path).ok()?.len() > MAX_PICTURE_FILE_BYTES
            {
                return None;
            }
            std::fs::read(path).ok().map(Cow::Owned)
        }
        ClipKind::Text | ClipKind::RichText | ClipKind::Link | ClipKind::Color => None,
    }
}

fn persist_and_cache_item(
    session: &mut ActiveSession,
    id: ClipId,
    payload: &CapturedClipboard,
    write_payload: bool,
    settings: &ClipboardSettings,
) {
    let Some(entry) = session.index.get_indexed(id).cloned() else {
        return;
    };

    if entry.meta.kind == ClipKind::Image
        && let Some((_, img_bytes)) = payload.primary_image()
    {
        if let Some(thumbs) = &session.thumbnails
            && let Some(path) = thumbs.write_thumbnail(id, img_bytes)
        {
            session.thumb_paths.insert(id, path);
        }
        if write_payload
            && settings.ocr_images
            && entry.meta.ocr_text.is_none()
            && let Some(ocr) = &session.ocr_worker
        {
            ocr.submit(OcrJob {
                id,
                content_hash: entry.content_hash,
                image_bytes: img_bytes.to_vec(),
            });
        }
    }

    if entry.meta.kind == ClipKind::Files
        && let Some(thumbs) = &session.thumbnails
        && let Some(img_bytes) = thumbnail_source(ClipKind::Files, payload)
        && let Some(path) = thumbs.write_thumbnail(id, &img_bytes)
    {
        session.thumb_paths.insert(id, path);
    }

    if let Some(store) = &session.persistent {
        if write_payload {
            store.send(StoreCommand::UpsertFull {
                entry,
                payload: payload.clone(),
            });
        } else {
            store.send(StoreCommand::UpdateMeta { entry });
        }
    } else if write_payload {
        session.in_memory_payloads.insert(id, payload.clone());
    }
}

fn read_item_payload(session: &ActiveSession, id: ClipId) -> Option<CapturedClipboard> {
    if let Some(in_mem) = session.in_memory_payloads.get(&id) {
        return Some(in_mem.clone());
    }
    session.persistent.as_ref()?.read_payload(id).ok().flatten()
}

fn purge_evicted_from_session(session: &mut ActiveSession, ids: &[ClipId]) {
    for id in ids {
        session.in_memory_payloads.remove(id);
        session.thumb_paths.remove(id);
    }
    if let Some(thumbs) = &session.thumbnails {
        thumbs.remove_ids(ids);
    }
    if let Some(store) = &session.persistent {
        store.send(StoreCommand::DeleteIds { ids: ids.to_vec() });
    }
}

fn teardown_session(session: ActiveSession) {
    let _ = session.poller_stop.send(());
    if let Some(ocr) = session.ocr_worker {
        ocr.shutdown();
    }
    if let Some(store) = session.persistent {
        store.shutdown();
    }
    if let Some(thumbs) = session.thumbnails {
        thumbs.destroy();
    }
}

fn run_poller_thread(manager: &ClipboardManager, stop_rx: &mpsc::Receiver<()>) {
    let mut last_count = pasteboard::change_count();
    loop {
        match stop_rx.recv_timeout(POLL_INTERVAL) {
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }

        let current_count = pasteboard::change_count();
        if current_count == last_count {
            continue;
        }
        last_count = current_count;

        let self_write = manager.last_self_write_count.load(Ordering::SeqCst);
        if current_count == self_write {
            continue;
        }

        // If permission was previously denied, check non-prompting `accessBehavior`
        // before attempting any pasteboard read so we NEVER prompt in a loop!
        let (settings, prev_perm) = {
            let guard = manager.lock();
            if !guard.settings.enabled {
                return;
            }
            (guard.settings.clone(), guard.permission)
        };

        if prev_perm == PasteboardPermission::Denied {
            let live_perm = pasteboard::permission_state();
            if live_perm != PasteboardPermission::Allowed {
                continue;
            }
            let _ = manager.refresh_permission();
        }

        let secure_now = openlogi_hook::secure_input_enabled();
        if secure_now {
            continue;
        }

        let front_app = openlogi_hook::frontmost_application();
        if !settings.allows_app(front_app.as_ref().map(|a| a.id.as_str())) {
            continue;
        }

        let read = pasteboard::read_pasteboard(&settings, self_write);
        let _ = manager.handle_pasteboard_read(read, front_app, secure_now, now_unix_ms());
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "Unix epoch milliseconds fit comfortably in i64 for centuries"
)]
pub(crate) fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis().min(i64::MAX as u128) as i64)
}
