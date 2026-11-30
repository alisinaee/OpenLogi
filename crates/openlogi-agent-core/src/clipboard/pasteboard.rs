//! Host pasteboard access facade.
//!
//! Dispatches to `macos` on macOS and `other` elsewhere, keeping platform-specific
//! code isolated per `.agents/rules/rust.md`.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(target_os = "macos"))]
mod other;

use openlogi_core::clipboard::ClipboardSettings;
pub use openlogi_core::clipboard::PasteboardPermission;

use crate::clipboard::payload::CapturedClipboard;

#[cfg(target_os = "macos")]
use macos as imp;
#[cfg(not(target_os = "macos"))]
use other as imp;

/// Outcome of inspecting the host pasteboard after `changeCount` moved.
#[derive(Debug)]
pub enum PasteboardRead {
    /// A valid clipboard snapshot ready for indexing.
    Captured(CapturedClipboard),
    /// The change originated from OpenLogi's own write.
    SelfWrite,
    /// Skipped because an item carried a concealed, transient, auto-generated,
    /// or configured ignored pasteboard type.
    SkippedPrivacyType,
    /// The pasteboard held no supported representations.
    Empty,
    /// macOS refused programmatic pasteboard access; stop polling contents.
    PermissionDenied,
    /// Unsupported host OS.
    Unsupported,
}

/// Whether this host platform supports clipboard capture and restoration.
pub const SUPPORTED: bool = cfg!(target_os = "macos");

/// Current monotonic pasteboard change counter.
#[must_use]
pub fn change_count() -> i64 {
    imp::change_count()
}

/// Non-prompting read of the host's pasteboard access policy.
#[must_use]
pub fn permission_state() -> PasteboardPermission {
    imp::permission_state()
}

/// Read all items and representations from the pasteboard, enforcing type-level
/// privacy exclusions before touching item data buffers.
#[must_use]
pub fn read_pasteboard(settings: &ClipboardSettings, last_self_write_count: i64) -> PasteboardRead {
    imp::read_pasteboard(settings, last_self_write_count)
}

/// Write `payload` back to the system pasteboard (all representations when
/// `plain_only` is `false`, or plain UTF-8 text only when `true`), returning
/// the resulting `changeCount`.
pub fn write_pasteboard(payload: &CapturedClipboard, plain_only: bool) -> Result<i64, String> {
    imp::write_pasteboard(payload, plain_only)
}

/// Clear the system pasteboard and return the resulting `changeCount`.
pub fn clear_pasteboard() -> Result<i64, String> {
    imp::clear_pasteboard()
}

/// Play a subtle feedback sound on copy.
pub fn play_copy_sound() {
    imp::play_copy_sound();
}

/// Check whether Maccy (`org.p0deje.Maccy`) is currently running so Settings
/// can warn when two clipboard managers are active simultaneously.
#[must_use]
pub fn is_maccy_running() -> bool {
    imp::is_maccy_running()
}
