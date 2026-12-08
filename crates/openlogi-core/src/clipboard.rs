//! Pure clipboard history model, configuration, indexing, and search.
//!
//! This module performs no OS I/O: pasteboard capture, encrypted SQLite
//! storage, Vision OCR, hotkey registration, and paste synthesis live in the
//! agent, while UI rendering lives in `openlogi-overlay`, `openlogi-ui`, and
//! `openlogi-desktop`. The only filesystem access is the Maccy importer, which
//! is gated behind the `fs` feature.
//!
//! Every wire-eligible type here avoids `skip_serializing_if`, `untagged`,
//! `flatten`, and internal tags so positional bincode IPC frames remain
//! deterministic.

mod index;
#[cfg(feature = "fs")]
pub mod maccy;
mod settings;
mod text;
mod wire;

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::switcher_layout::Rgb;

pub use index::{
    ClipIndex, ClipIndexStats, ClipSearchHit, ClipSearchResult, ImportedHistory, IndexedClip,
    InsertOutcome, InsertSkipReason, NewClip, PIN_KEYS,
};
pub use settings::{
    ALWAYS_IGNORED_PASTEBOARD_TYPES, AppFilterMode, ClipMaxItems, ClipMaxItemsError,
    ClipSearchMode, ClipSort, ClipboardSettings, DEFAULT_IGNORED_PASTEBOARD_TYPES,
    DEFAULT_IMAGE_ROW_HEIGHT, DEFAULT_MAX_AGE_DAYS, DEFAULT_MAX_ITEM_BYTES, DEFAULT_MAX_ITEMS,
    DEFAULT_MAX_STORE_BYTES, DEFAULT_PREVIEW_DELAY_MS, IgnoreRules, KeptKinds, PinsPosition,
    PopupPosition, default_clipboard_hotkey,
};
pub use text::{
    CompiledQuery, MatchSpan, TextDirection, collapse_preview, drop_last_grapheme, fold_char,
    normalize_for_search, search_field, text_direction, truncate_graphemes,
};
pub use wire::{
    ClearScope, ClipSummary, ClipboardError, ClipboardPage, ClipboardPanelView,
    ClipboardPreviewData, ClipboardRuntimeStatus, CopyOnlyReason, MaccyImportError, MaccyPresence,
    PasteOutcome, PasteboardPermission, StorageBacking,
};

/// Monotonic identifier of one stored clipboard item.
pub type ClipId = u64;

/// SHA-256 digest of a clipboard item's canonical content, used for
/// deduplication.
pub type ContentHash = [u8; 32];

/// Maximum number of extended grapheme clusters stored in [`ClipMeta::preview`]
/// and sent across IPC in summary rows.
pub const MAX_PREVIEW_CHARS: usize = 300;

/// Compute a canonical 32-byte SHA-256 content hash over tag + payload slices.
#[must_use]
pub fn content_hash(kind: ClipKind, parts: &[&[u8]]) -> ContentHash {
    let mut hasher = Sha256::new();
    hasher.update([kind.discriminant_tag()]);
    for part in parts {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    hasher.finalize().into()
}

/// Semantic kind of a recorded clipboard item.
///
/// Append-only: crosses positional bincode IPC.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ClipKind {
    /// Plain UTF-8 text.
    #[default]
    Text,
    /// Styled text carrying RTF or HTML alongside plain text.
    RichText,
    /// Single URL or `mailto:` address.
    Link,
    /// Bitmap image (PNG / TIFF).
    Image,
    /// One or more filesystem URLs.
    Files,
    /// Hexadecimal colour literal (`#RGB`, `#RGBA`, `#RRGGBB`, `#RRGGBBAA`).
    Color,
}

impl ClipKind {
    /// Every kind in declaration order.
    pub const ALL: [Self; 6] = [
        Self::Text,
        Self::RichText,
        Self::Link,
        Self::Image,
        Self::Files,
        Self::Color,
    ];

    const fn discriminant_tag(self) -> u8 {
        match self {
            Self::Text => 0,
            Self::RichText => 1,
            Self::Link => 2,
            Self::Image => 3,
            Self::Files => 4,
            Self::Color => 5,
        }
    }

    /// Classify a text copy into [`Self::Color`], [`Self::Link`],
    /// [`Self::RichText`], or [`Self::Text`].
    #[must_use]
    pub fn classify_text(text: &str, has_rich_formatting: bool) -> Self {
        if detect_hex_color(text).is_some() {
            Self::Color
        } else if is_link(text) {
            Self::Link
        } else if has_rich_formatting {
            Self::RichText
        } else {
            Self::Text
        }
    }

    /// Short human-readable fallback name for CLI and non-localized logs/tests.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::RichText => "rich_text",
            Self::Link => "link",
            Self::Image => "image",
            Self::Files => "files",
            Self::Color => "color",
        }
    }
}

/// Pixel dimensions of an image clipboard item.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ImageSize {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// Metadata of one clipboard item tracked in [`ClipIndex`].
///
/// Full clipboard payloads never live here; `preview` is capped at
/// [`MAX_PREVIEW_CHARS`] extended grapheme clusters.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipMeta {
    /// Unique monotonic identifier.
    pub id: ClipId,
    /// Semantic item kind.
    pub kind: ClipKind,
    /// Grapheme-safe preview text (at most [`MAX_PREVIEW_CHARS`] graphemes).
    pub preview: String,
    /// Bundle identifier (or platform app id) of the source application.
    pub source_app_id: Option<String>,
    /// Display name of the source application.
    pub source_app_name: Option<String>,
    /// Unix timestamp in milliseconds when this content was first copied.
    pub first_copied_ms: i64,
    /// Unix timestamp in milliseconds when this content was most recently copied.
    pub last_copied_ms: i64,
    /// Number of times this exact content has been copied.
    pub copy_count: u32,
    /// Total byte size across stored representations.
    pub byte_size: u64,
    /// Assigned unique shortcut letter while pinned, or `None` when unpinned.
    pub pin_key: Option<char>,
    /// Optional user-assigned custom title.
    pub custom_title: Option<String>,
    /// Pixel dimensions when [`Self::kind`] is [`ClipKind::Image`].
    pub image_size: Option<ImageSize>,
    /// Text recognized from an image by background OCR, used for search.
    pub ocr_text: Option<String>,
    /// Number of files when [`Self::kind`] is [`ClipKind::Files`], else `0`.
    #[serde(default)]
    pub file_count: u32,
    /// Unix timestamp in milliseconds when OpenLogi last pasted or copied this
    /// item back onto the pasteboard, or `None` when it was never used.
    #[serde(default)]
    pub last_used_ms: Option<i64>,
}

impl ClipMeta {
    /// Whether this item is pinned and exempt from retention and unpinned clears.
    #[must_use]
    pub const fn is_pinned(&self) -> bool {
        self.pin_key.is_some()
    }

    /// Parsed RGB swatch when [`Self::kind`] is [`ClipKind::Color`].
    #[must_use]
    pub fn swatch_color(&self) -> Option<Rgb> {
        (self.kind == ClipKind::Color)
            .then(|| detect_hex_color(&self.preview))
            .flatten()
    }

    /// Effective single-line label: custom title when set, otherwise `preview`.
    #[must_use]
    pub fn display_text(&self) -> &str {
        self.custom_title.as_deref().unwrap_or(&self.preview)
    }
}

/// Detect a CSS-style hex colour literal (`#RGB`, `#RGBA`, `#RRGGBB`, or
/// `#RRGGBBAA`), ignoring surrounding whitespace, and return its sRGB channels.
///
/// For `#RGBA` and `#RRGGBBAA`, fully transparent alpha (`0` / `00`) still
/// resolves its RGB channels for swatch rendering.
#[must_use]
pub fn detect_hex_color(text: &str) -> Option<Rgb> {
    let trimmed = text.trim();
    let hex = trimmed.strip_prefix('#')?;
    if !hex.is_ascii() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        3 | 4 => {
            let r = hex_nibble(hex.as_bytes()[0])? * 17;
            let g = hex_nibble(hex.as_bytes()[1])? * 17;
            let b = hex_nibble(hex.as_bytes()[2])? * 17;
            Some(Rgb { r, g, b })
        }
        6 | 8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some(Rgb { r, g, b })
        }
        _ => None,
    }
}

const fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Detect whether `text` (ignoring outer whitespace) is a single URL or
/// `mailto:` link.
#[must_use]
pub fn is_link(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty()
        || trimmed.len() > 4096
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    let lower_prefix: String = trimmed
        .chars()
        .take(10)
        .map(|c| c.to_ascii_lowercase())
        .collect();

    if lower_prefix.starts_with("mailto:") {
        let rest = &trimmed[7..];
        let Some((local, domain)) = rest.split_once('@') else {
            return false;
        };
        let domain = domain.split('?').next().unwrap_or(domain);
        return !local.is_empty() && is_valid_host_like(domain, true);
    }

    for scheme in ["https://", "http://", "ftp://", "ssh://"] {
        if lower_prefix.starts_with(scheme) {
            let after_scheme = &trimmed[scheme.len()..];
            let authority = after_scheme
                .split(['/', '?', '#'])
                .next()
                .unwrap_or(after_scheme);
            let host_port = authority.rsplit_once('@').map_or(authority, |(_, hp)| hp);
            let host = if let Some(bracketed) = host_port.strip_prefix('[') {
                let Some((ipv6, _)) = bracketed.split_once(']') else {
                    return false;
                };
                return !ipv6.is_empty() && ipv6.chars().all(|c| c.is_ascii_hexdigit() || c == ':');
            } else {
                host_port.split(':').next().unwrap_or(host_port)
            };
            let require_dot_or_local = scheme.starts_with("http");
            return is_valid_host_like(host, require_dot_or_local);
        }
    }

    false
}

fn is_valid_host_like(host: &str, require_dot_or_localhost: bool) -> bool {
    if host.is_empty() || host.starts_with('.') || host.ends_with('.') || host.contains("..") {
        return false;
    }
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let has_dot = host.contains('.');
    if require_dot_or_localhost && !has_dot {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .chars()
                .all(|c| c.is_alphanumeric() || c == '-' || !c.is_ascii())
    })
}
