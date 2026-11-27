//! Agent-side clipboard subsystem: pasteboard capture, privacy filtering,
//! AES-256-GCM SQLite + file storage, Keychain key management, Vision OCR, and
//! read-only Maccy import.

pub mod crypto;
pub mod keychain;
pub mod maccy_import;
pub mod manager;
pub mod ocr;
pub mod paste;
pub mod pasteboard;
pub mod payload;
pub mod store;
pub mod thumbnails;

#[cfg(test)]
mod tests;

pub use keychain::KeySource;
pub use manager::{ClipboardManager, ClipboardManagerOptions, SearchPageResult};
pub use openlogi_core::clipboard::{
    ClearScope, ClipSummary, ClipboardError, ClipboardPage, ClipboardPanelView,
    ClipboardPreviewData, ClipboardRuntimeStatus, CopyOnlyReason, MaccyImportError, MaccyPresence,
    PasteOutcome, PasteboardPermission, StorageBacking,
};
pub use paste::{PASTE_TARGET_WAIT_BUDGET, coordinate_paste_with, finish_paste_to_target};
pub use pasteboard::PasteboardRead;
pub use payload::{CapturedClipboard, PasteboardItemData, PasteboardRepresentation};
