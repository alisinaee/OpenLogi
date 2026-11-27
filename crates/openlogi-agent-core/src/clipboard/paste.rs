//! Safe paste coordinator for `ClipboardManager`.
//!
//! Sequence enforced on paste:
//! 1. Caller already wrote the selected item's representations (or plain text)
//!    to `NSPasteboard` and closed the overlay panel, obtaining the exact
//!    `ForegroundApp` the panel had been opened over.
//! 2. Verify Accessibility permission and that macOS Secure Event Input is off;
//!    otherwise return [`PasteOutcome::CopiedOnly`] without synthesizing keys.
//! 3. Confirm within a bounded `400 ms` window that the exact application the
//!    panel opened over is frontmost again. If a **different** non-OpenLogi app
//!    is frontmost at any point, abort immediately without sending `Cmd+V`.
//! 4. Synthesize `Cmd+V` through `openlogi_inject::execute(&Action::Paste)`.

use std::time::{Duration, Instant};

use openlogi_core::app::ForegroundApp;
use openlogi_core::binding::Action;
use openlogi_core::brand::is_openlogi_foreground_id;
use openlogi_core::clipboard::{CopyOnlyReason, PasteOutcome};
use openlogi_hook::Hook;

/// Maximum bounded wait for the underlying target application to be confirmed
/// frontmost after hiding the clipboard panel.
pub const PASTE_TARGET_WAIT_BUDGET: Duration = Duration::from_millis(400);

/// Poll cadence inside [`PASTE_TARGET_WAIT_BUDGET`].
const PASTE_POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Brief settle when the overlay panel was visible so AppKit finishes ordering
/// out the non-activating key panel before `Cmd+V` is posted.
const PANEL_ORDER_OUT_SETTLE: Duration = Duration::from_millis(20);

/// Execute the production paste check and `Cmd+V` synthesis after the item has
/// been written to `NSPasteboard` and the panel has been closed.
#[must_use]
pub fn finish_paste_to_target(
    expected_target: Option<&ForegroundApp>,
    panel_was_visible: bool,
) -> PasteOutcome {
    if panel_was_visible {
        std::thread::sleep(PANEL_ORDER_OUT_SETTLE);
    }
    coordinate_paste_with(
        expected_target,
        PASTE_TARGET_WAIT_BUDGET.saturating_sub(if panel_was_visible {
            PANEL_ORDER_OUT_SETTLE
        } else {
            Duration::ZERO
        }),
        Hook::has_accessibility,
        openlogi_hook::secure_input_enabled,
        openlogi_hook::frontmost_application,
        || std::thread::sleep(PASTE_POLL_INTERVAL),
        || openlogi_inject::execute(&Action::Paste),
    )
}

/// Testable core of the bounded target-app verification and paste synthesis.
pub fn coordinate_paste_with(
    expected_target: Option<&ForegroundApp>,
    budget: Duration,
    mut has_accessibility: impl FnMut() -> bool,
    mut is_secure_input: impl FnMut() -> bool,
    mut current_frontmost: impl FnMut() -> Option<ForegroundApp>,
    mut sleep_step: impl FnMut(),
    mut inject_paste: impl FnMut(),
) -> PasteOutcome {
    if !has_accessibility() {
        return PasteOutcome::CopiedOnly(CopyOnlyReason::AccessibilityMissing);
    }
    if is_secure_input() {
        return PasteOutcome::CopiedOnly(CopyOnlyReason::SecureInputActive);
    }

    let Some(expected) = expected_target.filter(|app| !is_openlogi_app_id(&app.id)) else {
        return PasteOutcome::CopiedOnly(CopyOnlyReason::NoTargetApp);
    };

    let started = Instant::now();
    loop {
        if is_secure_input() {
            return PasteOutcome::CopiedOnly(CopyOnlyReason::SecureInputActive);
        }

        match current_frontmost() {
            Some(front) if front.id == expected.id => {
                inject_paste();
                return PasteOutcome::Pasted;
            }
            Some(front) if is_openlogi_app_id(&front.id) => {
                // Our own overlay/helper is still yielding focus; keep waiting within budget.
            }
            Some(other) => {
                // Never paste into a different app than the one the panel opened over!
                return PasteOutcome::CopiedOnly(CopyOnlyReason::FrontmostAppChanged {
                    expected: app_label(expected),
                    actual: Some(app_label(&other)),
                });
            }
            None => {
                // Window server is momentarily transitioning between frontmost apps.
            }
        }

        if started.elapsed() >= budget {
            return PasteOutcome::CopiedOnly(CopyOnlyReason::TargetAppTimedOut);
        }
        sleep_step();
    }
}

fn is_openlogi_app_id(id: &str) -> bool {
    is_openlogi_foreground_id(id) || id.starts_with("org.openlogi.")
}

fn app_label(app: &ForegroundApp) -> String {
    if app.display_name.trim().is_empty() {
        app.id.clone()
    } else {
        app.display_name.clone()
    }
}
