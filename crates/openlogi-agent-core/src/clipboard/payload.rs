//! Lossless multi-item, multi-representation clipboard payload framing and
//! semantic classification.

use std::path::Path;

use openlogi_core::clipboard::{
    ClipKind, ContentHash, ImageSize, MAX_PREVIEW_CHARS, collapse_preview, content_hash,
    truncate_graphemes,
};
use thiserror::Error;

use crate::clipboard::thumbnails::probe_image_size;

const PAYLOAD_MAGIC: &[u8; 5] = b"OLCP\x01";
const MAX_DECODE_ITEMS: usize = 4_096;
const MAX_DECODE_REPS: usize = 256;

/// Standard UTI strings used across macOS `NSPasteboard` items.
pub const UTI_UTF8_TEXT: &str = "public.utf8-plain-text";
/// Legacy NeXT plain string pasteboard type fallback.
pub const UTI_NSSTRING_LEGACY: &str = "NSStringPboardType";
/// Rich Text Format UTI.
pub const UTI_RTF: &str = "public.rtf";
/// Flat RTFD archive UTI.
pub const UTI_RTFD: &str = "com.apple.flat-rtfd";
/// HTML fragment UTI.
pub const UTI_HTML: &str = "public.html";
/// PNG image UTI.
pub const UTI_PNG: &str = "public.png";
/// TIFF image UTI.
pub const UTI_TIFF: &str = "public.tiff";
/// File URL UTI (`file:///...`).
pub const UTI_FILE_URL: &str = "public.file-url";
/// Generic URL UTI.
pub const UTI_URL: &str = "public.url";
/// Private marker added to pasteboard writes originating from OpenLogi itself.
pub const UTI_OPENLOGI_MARKER: &str = "org.openlogi.ClipboardWrite";

/// One `(UTI, bytes)` representation belonging to a pasteboard item.
#[derive(Clone, PartialEq, Eq)]
pub struct PasteboardRepresentation {
    /// Uniform Type Identifier or pasteboard type name.
    pub uti: String,
    /// Raw representation bytes.
    pub data: Vec<u8>,
}

impl std::fmt::Debug for PasteboardRepresentation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never include payload bytes in Debug output.
        f.debug_struct("PasteboardRepresentation")
            .field("uti", &self.uti)
            .field("len", &self.data.len())
            .finish()
    }
}

/// All representations of a single `NSPasteboardItem`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PasteboardItemData {
    /// Ordered representations of this item.
    pub representations: Vec<PasteboardRepresentation>,
}

impl std::fmt::Debug for PasteboardItemData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasteboardItemData")
            .field("representation_count", &self.representations.len())
            .finish()
    }
}

/// Complete multi-item clipboard snapshot for lossless restoration.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct CapturedClipboard {
    /// Items on the pasteboard in order.
    pub items: Vec<PasteboardItemData>,
}

impl std::fmt::Debug for CapturedClipboard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CapturedClipboard")
            .field("item_count", &self.items.len())
            .field("total_bytes", &self.total_bytes())
            .finish()
    }
}

/// Malformed binary clipboard payload.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PayloadDecodeError {
    /// Header magic or version did not match.
    #[error("unrecognized clipboard payload header")]
    BadHeader,
    /// Truncated or out-of-bounds length prefix.
    #[error("truncated clipboard payload frame")]
    Truncated,
    /// Invalid UTF-8 in a UTI identifier.
    #[error("invalid UTF-8 in clipboard representation UTI")]
    InvalidUti,
}

/// Extracted summary facts from a [`CapturedClipboard`].
pub struct PayloadSummary {
    /// Classified [`ClipKind`].
    pub kind: ClipKind,
    /// Content hash for deduplication.
    pub content_hash: ContentHash,
    /// Grapheme-safe preview (capped at [`MAX_PREVIEW_CHARS`]).
    pub preview: String,
    /// Total byte size across representations.
    pub byte_size: u64,
    /// Image dimensions when `kind == ClipKind::Image`.
    pub image_size: Option<ImageSize>,
    /// File count when `kind == ClipKind::Files`.
    pub file_count: u32,
}

impl CapturedClipboard {
    /// Construct a plain-text single-item payload (used by tests and plain imports).
    #[must_use]
    pub fn from_plain_text(text: &str) -> Self {
        Self {
            items: vec![PasteboardItemData {
                representations: vec![PasteboardRepresentation {
                    uti: UTI_UTF8_TEXT.to_owned(),
                    data: text.as_bytes().to_vec(),
                }],
            }],
        }
    }

    /// Construct a single-PNG-image payload.
    #[must_use]
    pub fn from_png_bytes(png: Vec<u8>) -> Self {
        Self {
            items: vec![PasteboardItemData {
                representations: vec![PasteboardRepresentation {
                    uti: UTI_PNG.to_owned(),
                    data: png,
                }],
            }],
        }
    }

    /// Total byte count across every representation of every item.
    #[must_use]
    pub fn total_bytes(&self) -> u64 {
        self.items
            .iter()
            .flat_map(|item| &item.representations)
            .fold(0u64, |acc, rep| acc.saturating_add(rep.data.len() as u64))
    }

    /// Collect all distinct UTI type strings present across items.
    #[must_use]
    pub fn all_types(&self) -> Vec<String> {
        let mut out = Vec::new();
        for item in &self.items {
            for rep in &item.representations {
                if !out.iter().any(|seen| seen == &rep.uti) {
                    out.push(rep.uti.clone());
                }
            }
        }
        out
    }

    /// Extract plain UTF-8 text across items (joined by `\n` for multi-item copies),
    /// or decoded file paths when the copy holds file URLs.
    #[must_use]
    pub fn plain_text(&self) -> Option<String> {
        let mut texts = Vec::new();
        for item in &self.items {
            if let Some(rep) = item
                .representations
                .iter()
                .find(|r| r.uti == UTI_UTF8_TEXT || r.uti == UTI_NSSTRING_LEGACY)
                && let Ok(s) = std::str::from_utf8(&rep.data)
                && !s.is_empty()
            {
                texts.push(s.to_owned());
                continue;
            }
            if let Some(rep) = item.representations.iter().find(|r| r.uti == UTI_URL)
                && let Ok(s) = std::str::from_utf8(&rep.data)
                && !s.is_empty()
            {
                texts.push(s.to_owned());
            }
        }
        if !texts.is_empty() {
            return Some(texts.join("\n"));
        }
        let files = self.file_paths();
        (!files.is_empty()).then(|| files.join("\n"))
    }

    /// Whether any item carries RTF, RTFD, or HTML formatting alongside text.
    #[must_use]
    pub fn has_rich_formatting(&self) -> bool {
        self.items.iter().any(|item| {
            item.representations
                .iter()
                .any(|r| matches!(r.uti.as_str(), UTI_RTF | UTI_RTFD | UTI_HTML))
        })
    }

    /// Decoded filesystem paths (or raw `file://` URLs if non-local) from
    /// `public.file-url` representations.
    #[must_use]
    pub fn file_paths(&self) -> Vec<String> {
        let mut out = Vec::new();
        for item in &self.items {
            for rep in &item.representations {
                if rep.uti == UTI_FILE_URL
                    && let Ok(raw) = std::str::from_utf8(&rep.data)
                {
                    let trimmed = raw.trim();
                    if !trimmed.is_empty() {
                        out.push(decode_file_url(trimmed));
                    }
                }
            }
        }
        out
    }

    /// Return PNG image bytes when present, else TIFF image bytes.
    #[must_use]
    pub fn primary_image(&self) -> Option<(&str, &[u8])> {
        for preferred in [UTI_PNG, UTI_TIFF] {
            for item in &self.items {
                if let Some(rep) = item
                    .representations
                    .iter()
                    .find(|r| r.uti == preferred && !r.data.is_empty())
                {
                    return Some((rep.uti.as_str(), rep.data.as_slice()));
                }
            }
        }
        None
    }

    /// Classify this snapshot and derive its preview and canonical content hash.
    /// Returns `None` if no usable content representation exists.
    #[must_use]
    pub fn summarize(&self) -> Option<PayloadSummary> {
        let byte_size = self.total_bytes();
        if byte_size == 0 {
            return None;
        }

        let files = self.file_paths();
        if !files.is_empty() {
            let first_name = Path::new(&files[0])
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&files[0]);
            let preview = if files.len() == 1 {
                truncate_graphemes(first_name, MAX_PREVIEW_CHARS)
            } else {
                truncate_graphemes(
                    &format!("{first_name} (+{} more)", files.len() - 1),
                    MAX_PREVIEW_CHARS,
                )
            };
            let refs: Vec<&[u8]> = files.iter().map(String::as_bytes).collect();
            let hash = content_hash(ClipKind::Files, &refs);
            let file_count = u32::try_from(files.len()).unwrap_or(u32::MAX);
            return Some(PayloadSummary {
                kind: ClipKind::Files,
                content_hash: hash,
                preview,
                byte_size,
                image_size: None,
                file_count,
            });
        }

        // Prefer image classification when an item carries bitmap data and has
        // no plain text (or is purely an image copy).
        let text = self.plain_text();
        if text.is_none()
            && let Some((_, img_bytes)) = self.primary_image()
        {
            let size = probe_image_size(img_bytes);
            let preview = match size {
                Some(sz) => format!("Image {}×{}", sz.width, sz.height),
                None => "Image".to_owned(),
            };
            let hash = content_hash(ClipKind::Image, &[img_bytes]);
            return Some(PayloadSummary {
                kind: ClipKind::Image,
                content_hash: hash,
                preview,
                byte_size,
                image_size: size,
                file_count: 0,
            });
        }

        let text = text?;
        if text.trim().is_empty() && text.is_empty() {
            return None;
        }
        let has_rich = self.has_rich_formatting();
        let kind = ClipKind::classify_text(&text, has_rich);
        let preview = match kind {
            ClipKind::Color | ClipKind::Link => truncate_graphemes(text.trim(), MAX_PREVIEW_CHARS),
            _ => {
                let collapsed = collapse_preview(&text, MAX_PREVIEW_CHARS);
                if collapsed.is_empty() {
                    truncate_graphemes(&text, MAX_PREVIEW_CHARS)
                } else {
                    collapsed
                }
            }
        };
        let hash = content_hash(kind, &[text.as_bytes()]);
        Some(PayloadSummary {
            kind,
            content_hash: hash,
            preview,
            byte_size,
            image_size: None,
            file_count: 0,
        })
    }

    /// Encode all items and representations into deterministic binary framing.
    #[must_use]
    pub fn encode_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64 + usize::try_from(self.total_bytes()).unwrap_or(0));
        out.extend_from_slice(PAYLOAD_MAGIC);
        let item_count = u32::try_from(self.items.len()).unwrap_or(u32::MAX);
        out.extend_from_slice(&item_count.to_le_bytes());
        for item in self.items.iter().take(item_count as usize) {
            let rep_count = u32::try_from(item.representations.len()).unwrap_or(u32::MAX);
            out.extend_from_slice(&rep_count.to_le_bytes());
            for rep in item.representations.iter().take(rep_count as usize) {
                let uti_bytes = rep.uti.as_bytes();
                let uti_len = u32::try_from(uti_bytes.len()).unwrap_or(u32::MAX);
                out.extend_from_slice(&uti_len.to_le_bytes());
                out.extend_from_slice(uti_bytes);
                let data_len = rep.data.len() as u64;
                out.extend_from_slice(&data_len.to_le_bytes());
                out.extend_from_slice(&rep.data);
            }
        }
        out
    }

    /// Decode binary framing produced by [`Self::encode_bytes`].
    pub fn decode_bytes(bytes: &[u8]) -> Result<Self, PayloadDecodeError> {
        if bytes.len() < PAYLOAD_MAGIC.len() + 4 || &bytes[..PAYLOAD_MAGIC.len()] != PAYLOAD_MAGIC {
            return Err(PayloadDecodeError::BadHeader);
        }
        let mut cursor = PAYLOAD_MAGIC.len();
        let item_count = read_u32(bytes, &mut cursor)? as usize;
        if item_count > MAX_DECODE_ITEMS {
            return Err(PayloadDecodeError::Truncated);
        }
        let mut items = Vec::with_capacity(item_count.min(16));
        for _ in 0..item_count {
            let rep_count = read_u32(bytes, &mut cursor)? as usize;
            if rep_count > MAX_DECODE_REPS {
                return Err(PayloadDecodeError::Truncated);
            }
            let mut representations = Vec::with_capacity(rep_count.min(8));
            for _ in 0..rep_count {
                let uti_len = read_u32(bytes, &mut cursor)? as usize;
                let uti_slice = read_slice(bytes, &mut cursor, uti_len)?;
                let uti = std::str::from_utf8(uti_slice)
                    .map_err(|_| PayloadDecodeError::InvalidUti)?
                    .to_owned();
                let data_len_u64 = read_u64(bytes, &mut cursor)?;
                let data_len =
                    usize::try_from(data_len_u64).map_err(|_| PayloadDecodeError::Truncated)?;
                let data = read_slice(bytes, &mut cursor, data_len)?.to_vec();
                representations.push(PasteboardRepresentation { uti, data });
            }
            items.push(PasteboardItemData { representations });
        }
        Ok(Self { items })
    }
}

fn read_u32(bytes: &[u8], cursor: &mut usize) -> Result<u32, PayloadDecodeError> {
    let slice = read_slice(bytes, cursor, 4)?;
    let mut arr = [0u8; 4];
    arr.copy_from_slice(slice);
    Ok(u32::from_le_bytes(arr))
}

fn read_u64(bytes: &[u8], cursor: &mut usize) -> Result<u64, PayloadDecodeError> {
    let slice = read_slice(bytes, cursor, 8)?;
    let mut arr = [0u8; 8];
    arr.copy_from_slice(slice);
    Ok(u64::from_le_bytes(arr))
}

fn read_slice<'a>(
    bytes: &'a [u8],
    cursor: &mut usize,
    len: usize,
) -> Result<&'a [u8], PayloadDecodeError> {
    let end = cursor
        .checked_add(len)
        .ok_or(PayloadDecodeError::Truncated)?;
    let slice = bytes
        .get(*cursor..end)
        .ok_or(PayloadDecodeError::Truncated)?;
    *cursor = end;
    Ok(slice)
}

fn decode_file_url(url: &str) -> String {
    let without_scheme = url
        .strip_prefix("file://localhost")
        .or_else(|| url.strip_prefix("file://"))
        .unwrap_or(url);
    percent_decode_utf8(without_scheme)
}

fn percent_decode_utf8(input: &str) -> String {
    let raw = input.as_bytes();
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%'
            && i + 2 < raw.len()
            && let (Some(hi), Some(lo)) = (hex_val(raw[i + 1]), hex_val(raw[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(raw[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_owned())
}

const fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
