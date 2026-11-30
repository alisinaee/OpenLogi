//! Non-macOS stub backend reporting clipboard history as unsupported so Linux
//! and Windows compile cleanly.

use openlogi_core::clipboard::ClipboardSettings;

use super::{PasteboardPermission, PasteboardRead};
use crate::clipboard::payload::CapturedClipboard;

pub(super) fn change_count() -> i64 {
    0
}

pub(super) fn permission_state() -> PasteboardPermission {
    PasteboardPermission::Unsupported
}

pub(super) fn read_pasteboard(
    _settings: &ClipboardSettings,
    _last_self_write_count: i64,
) -> PasteboardRead {
    PasteboardRead::Unsupported
}

pub(super) fn write_pasteboard(
    _payload: &CapturedClipboard,
    _plain_only: bool,
) -> Result<i64, String> {
    Err("clipboard history is not supported on this platform".to_owned())
}

pub(super) fn clear_pasteboard() -> Result<i64, String> {
    Err("clipboard history is not supported on this platform".to_owned())
}

pub(super) fn play_copy_sound() {}

pub(super) fn is_maccy_running() -> bool {
    false
}
