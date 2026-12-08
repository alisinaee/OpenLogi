//! Positional-bincode-safe DTOs and error/status enums shared across IPC,
//! `openlogi-agent-core`, `openlogi-overlay`, `openlogi-desktop`, and
//! `openlogi-cli`.
//!
//! **Wire invariant:** Every type in this module crosses tarpc/bincode IPC.
//! Never add `skip_serializing_if`, `serde(untagged)`, `flatten`, or internal
//! `tag` attributes here, and append new enum variants or struct fields only at
//! the end.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::index::{ClipIndexStats, ClipSearchHit};
use super::settings::{ClipSearchMode, PinsPosition, PopupPosition};
use super::text::{MatchSpan, TextDirection, text_direction, truncate_graphemes};
use super::{ClipId, ClipKind, ClipMeta, ImageSize, MAX_PREVIEW_CHARS};
use crate::switcher_layout::{Appearance, Rgb};

/// Pasteboard permission state as reported by macOS 15.4+ `accessBehavior` or
/// inferred after a denied programmatic read.
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PasteboardPermission {
    /// Access is allowed (or the OS predates per-app pasteboard prompts).
    #[default]
    Allowed,
    /// macOS will prompt on the first programmatic read, or has not yet settled.
    Ask,
    /// The user denied pasteboard access in the alert or System Settings;
    /// content polling remains stopped so OpenLogi never prompts in a loop.
    Denied,
    /// Platform does not implement clipboard history.
    Unsupported,
}

/// How clipboard payloads are currently backed at runtime.
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StorageBacking {
    /// Disabled (`clipboard.enabled == false`): no store is open.
    #[default]
    Disabled,
    /// Encrypted SQLite + external encrypted image blobs backed by Keychain.
    EncryptedSqlite,
    /// Keychain was refused or unavailable; items live in RAM only for this run.
    InMemoryKeychainRefused {
        /// Explanation shown in Settings.
        reason: String,
    },
    /// Platform does not support clipboard history.
    UnsupportedPlatform,
}

/// Which items a clear operation removes.
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClearScope {
    /// Remove unpinned items only; pinned items survive.
    #[default]
    UnpinnedOnly,
    /// Remove every item, pinned and unpinned alike.
    All,
}

/// Availability of a local Maccy store for Settings' "Import from Maccy" row.
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaccyPresence {
    /// True only when `~/Library/Containers/org.p0deje.Maccy/` holds a store file.
    pub store_available: bool,
    /// True when `org.p0deje.Maccy` is currently running.
    pub maccy_running: bool,
}

/// Polite failure modes when reading a Maccy store.
///
/// Append-only: crosses positional bincode IPC.
#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize, Deserialize)]
pub enum MaccyImportError {
    /// No Maccy container exists at `~/Library/Containers/org.p0deje.Maccy/`.
    #[error("Maccy store was not found in ~/Library/Containers/org.p0deje.Maccy/")]
    NotFound,
    /// Could not copy the store files to a temporary read-only workspace.
    #[error("could not copy Maccy database for read-only inspection: {0}")]
    CopyFailed(String),
    /// Database schema is from an unrecognized version or format.
    #[error("Maccy store uses an unknown database format")]
    UnknownFormat,
    /// macOS keeps other apps' data from the agent until it has Full Disk
    /// Access.
    #[error(
        "macOS blocked reading Maccy's data: allow OpenLogi in Full Disk Access, then import again"
    )]
    PermissionDenied,
}

/// Complete runtime status snapshot of the clipboard subsystem.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "status DTO reporting independent runtime facts to Settings, overlay, and CLI"
)]
pub struct ClipboardRuntimeStatus {
    /// True on macOS, false elsewhere.
    pub supported: bool,
    /// Master preference from `config.toml`.
    pub enabled: bool,
    /// True when the user paused capture from Settings, CLI, or menu bar.
    pub paused: bool,
    /// True when the next external copy will be skipped once.
    pub ignore_next_copy: bool,
    /// Current pasteboard permission status.
    pub permission: PasteboardPermission,
    /// Active storage backend (encrypted SQLite vs Keychain-refused RAM).
    pub storage: StorageBacking,
    /// True if a corrupt or wrong-key store was moved aside on open.
    pub recovered_corrupt_store: bool,
    /// Item counts and payload byte sum.
    pub stats: ClipIndexStats,
    /// Approximate on-disk store size in bytes (`0` when disabled or in-memory).
    pub disk_bytes: u64,
    /// Non-empty when the configured global hotkey conflicted or could not register.
    pub hotkey_error: Option<String>,
    /// Local Maccy presence and dual-manager conflict state.
    pub maccy: MaccyPresence,
}

/// Why a paste request degraded to copying onto the clipboard without
/// synthesizing `Cmd+V`.
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CopyOnlyReason {
    /// Accessibility permission is missing, so OpenLogi cannot synthesize keystrokes.
    AccessibilityMissing,
    /// macOS Secure Event Input is active, so synthesized keystrokes are suppressed.
    SecureInputActive,
    /// No non-OpenLogi target application was recorded when the panel opened.
    NoTargetApp,
    /// Another application came to the front after the panel opened; paste was aborted.
    FrontmostAppChanged {
        /// Bundle id or display name of the app the panel was opened over.
        expected: String,
        /// Bundle id or display name of the app now in front, when known.
        actual: Option<String>,
    },
    /// Bounded wait (400 ms) elapsed without confirming the target app in front.
    TargetAppTimedOut,
}

/// Outcome of choosing an item with paste.
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PasteOutcome {
    /// Item was written to `NSPasteboard` and `Cmd+V` was synthesized into the target app.
    Pasted,
    /// Item was written to `NSPasteboard`, and `Cmd+V` was intentionally skipped.
    CopiedOnly(CopyOnlyReason),
}

/// Typed errors returned by clipboard item RPCs.
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Debug, PartialEq, Eq, Error, Serialize, Deserialize)]
pub enum ClipboardError {
    /// Clipboard history is disabled in Settings.
    #[error("clipboard history is disabled")]
    Disabled,
    /// Host OS does not support clipboard history.
    #[error("clipboard history is not supported on this platform")]
    UnsupportedPlatform,
    /// Requested item id is not in the index.
    #[error("clipboard item {0} was not found")]
    NotFound(ClipId),
    /// Writing to the system pasteboard failed.
    #[error("could not write to system clipboard: {0}")]
    PasteboardFailed(String),
}

/// Lightweight wire summary of one clipboard row for the overlay list and CLI.
///
/// Never carries full clipboard payloads; `preview` is capped at
/// [`MAX_PREVIEW_CHARS`] extended grapheme clusters, and images are referenced
/// by local `0600` thumbnail file path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipSummary {
    /// Unique item id.
    pub id: ClipId,
    /// Semantic kind.
    pub kind: ClipKind,
    /// Grapheme-safe preview (at most [`MAX_PREVIEW_CHARS`] graphemes).
    pub preview: String,
    /// Per-row base paragraph direction (RTL for Persian/Arabic, LTR otherwise).
    pub direction: TextDirection,
    /// Source app bundle id.
    pub source_app_id: Option<String>,
    /// Source app display name.
    pub source_app_name: Option<String>,
    /// First copied Unix timestamp in ms.
    pub first_copied_ms: i64,
    /// Most recently copied Unix timestamp in ms.
    pub last_copied_ms: i64,
    /// Copy count.
    pub copy_count: u32,
    /// Total byte size across representations.
    pub byte_size: u64,
    /// Pin shortcut letter if pinned.
    pub pin_key: Option<char>,
    /// Optional user-assigned custom title.
    pub custom_title: Option<String>,
    /// Pixel dimensions if `Image`.
    pub image_size: Option<ImageSize>,
    /// File count if `Files`.
    pub file_count: u32,
    /// Parsed RGB swatch if `Color`.
    pub swatch: Option<Rgb>,
    /// Ephemeral `0600` PNG thumbnail file path if `Image`.
    pub thumbnail_path: Option<String>,
    /// UTF-8 byte highlight spans inside `preview`.
    pub preview_matches: Vec<MatchSpan>,
    /// UTF-8 byte highlight spans inside `custom_title`.
    pub title_matches: Vec<MatchSpan>,
    /// When OpenLogi last pasted or copied this item, in Unix ms.
    pub last_used_ms: Option<i64>,
}

impl ClipSummary {
    /// Build a wire summary from a search hit and optional thumbnail path,
    /// enforcing the [`MAX_PREVIEW_CHARS`] grapheme ceiling.
    #[must_use]
    pub fn from_search_hit(hit: ClipSearchHit, thumbnail_path: Option<String>) -> Self {
        let meta = hit.meta;
        let preview = truncate_graphemes(&meta.preview, MAX_PREVIEW_CHARS);
        let swatch = meta.swatch_color();
        let display = meta.custom_title.as_deref().unwrap_or(&preview);
        let direction = text_direction(display);
        let preview_byte_len = u32::try_from(preview.len()).unwrap_or(u32::MAX);
        let preview_matches = hit
            .preview_matches
            .into_iter()
            .filter(|m| m.end <= preview_byte_len)
            .collect();
        Self {
            id: meta.id,
            kind: meta.kind,
            preview,
            direction,
            source_app_id: meta.source_app_id,
            source_app_name: meta.source_app_name,
            first_copied_ms: meta.first_copied_ms,
            last_copied_ms: meta.last_copied_ms,
            copy_count: meta.copy_count,
            byte_size: meta.byte_size,
            pin_key: meta.pin_key,
            custom_title: meta.custom_title,
            image_size: meta.image_size,
            file_count: meta.file_count,
            swatch,
            thumbnail_path,
            preview_matches,
            title_matches: hit.title_matches,
            last_used_ms: meta.last_used_ms,
        }
    }
}

/// One paginated search/list response from the agent.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardPage {
    /// Matching summary rows for the requested `[offset .. offset + limit)`.
    pub items: Vec<ClipSummary>,
    /// Total number of matching items across the whole index (up to 999).
    pub total_matches: u32,
    /// Human-readable error when `ClipSearchMode::Regex` received an invalid pattern.
    pub regex_error: Option<String>,
}

/// On-demand full preview of a single selected item for the overlay's preview pane.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardPreviewData {
    /// Item metadata (dates, source app, copy count, byte size, dimensions).
    pub meta: ClipMeta,
    /// Full UTF-8 text (fetched only for this single item).
    pub full_text: Option<String>,
    /// Full file path list when `meta.kind == ClipKind::Files`.
    pub file_paths: Vec<String>,
    /// Ephemeral `0600` PNG file path for full-size image preview.
    pub image_path: Option<String>,
}

/// Complete state of an open clipboard panel pushed to `openlogi-overlay`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "panel presentation snapshot mirrors independent user appearance preferences"
)]
pub struct ClipboardPanelView {
    /// Shared switcher palette, material, radius, accent, and density.
    pub appearance: Appearance,
    /// Shared UI scale percentage (`50..=150`, matching `CanvasView::window_scale`).
    pub window_scale: u8,
    /// Whether reduced motion is active (`app_switcher_reduced_motion` or OS).
    pub reduced_motion: bool,
    /// Configured placement rule (cursor, screen centre, menu bar, last position).
    pub popup_position: PopupPosition,
    /// Pointer coordinates `(x, y)` in global screen points when opened, if known.
    pub cursor_origin: Option<(i32, i32)>,
    /// Last panel origin `(x, y)` in global screen points for `PopupPosition::LastPosition`.
    pub last_origin: Option<(i32, i32)>,
    /// Where pinned rows appear.
    pub pins_position: PinsPosition,
    /// Default search mode.
    pub search_mode: ClipSearchMode,
    /// Delay in ms before automatic preview opens (`0` = manual via `Space`).
    pub preview_delay_ms: u16,
    /// Image thumbnail row height in logical px.
    pub image_row_height: u16,
    /// Whether each row shows the source application's icon.
    pub show_app_icon: bool,
    /// Whether the panel header title bar is shown.
    pub show_title: bool,
    /// Whether the panel shortcut footer bar is shown.
    pub show_footer: bool,
    /// Whether `Return` pastes immediately instead of only copying.
    pub paste_on_select: bool,
    /// Whether default selection strips formatting.
    pub paste_plain_by_default: bool,
    /// Whether capture is currently paused.
    pub paused: bool,
    /// Current pasteboard permission state.
    pub permission: PasteboardPermission,
    /// Current storage backing state.
    pub storage: StorageBacking,
    /// Initial unfiltered page (all items up to 999, lightweight summaries only).
    pub initial_page: ClipboardPage,
    /// Cached PNG icon file paths keyed by source app bundle identifier.
    pub app_icons: BTreeMap<String, String>,
}
