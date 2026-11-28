//! macOS display enumeration and global top-left coordinate normalization.

use core_graphics::display::CGDisplay;
use objc2_core_foundation::{CFRetained, CFString, CFUUID};
use openlogi_workspaces_core::model::{DisplayIdentity, Rect};

use crate::platform::PlatformError;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGDisplayCreateUUIDFromDisplayID(display: u32) -> *const CFUUID;
}

/// Convert an AppKit bottom-left origin rectangle into CoreGraphics / AX
/// global top-left coordinates given the primary display's full height.
#[must_use]
pub fn appkit_to_top_left_rect(appkit_rect: Rect, primary_height: f64) -> Rect {
    Rect::new(
        appkit_rect.x,
        primary_height - appkit_rect.y - appkit_rect.height,
        appkit_rect.width,
        appkit_rect.height,
    )
}

/// Enumerate all active macOS displays in global top-left coordinates.
///
/// # Errors
/// Returns [`PlatformError::Failed`] if `CGGetActiveDisplayList` fails.
pub fn live_displays() -> Result<Vec<DisplayIdentity>, PlatformError> {
    let ids = CGDisplay::active_displays()
        .map_err(|code| PlatformError::Failed(format!("CGGetActiveDisplayList failed ({code})")))?;

    let mut out = Vec::with_capacity(ids.len());
    for (idx, display_id) in ids.into_iter().enumerate() {
        let cg = CGDisplay::new(display_id);
        let bounds = cg.bounds();
        let frame = Rect::new(
            bounds.origin.x,
            bounds.origin.y,
            bounds.size.width,
            bounds.size.height,
        );
        // Approximate visible frame from full bounds (25pt menu bar on primary
        // display when NSScreen is unavailable off the main thread).
        let is_main = cg.is_main();
        let is_built_in = cg.is_builtin();
        let visible_frame = if is_main && frame.height > 30.0 {
            Rect::new(frame.x, frame.y + 25.0, frame.width, frame.height - 25.0)
        } else {
            frame
        };

        let uuid = display_uuid(display_id).unwrap_or_else(|| format!("DISPLAY-{display_id}"));
        let vendor_id = cg.vendor_number();
        let model_id = cg.model_number();
        let serial = cg.serial_number();
        let name = if is_main {
            "Primary Display".to_owned()
        } else {
            format!("Display {}", idx + 1)
        };

        out.push(DisplayIdentity {
            uuid,
            name,
            vendor_id,
            model_id,
            serial,
            frame,
            visible_frame,
            is_main,
            is_built_in,
            scale: 2.0,
        });
    }
    Ok(out)
}

fn display_uuid(display_id: u32) -> Option<String> {
    // SAFETY: `CGDisplayCreateUUIDFromDisplayID` returns a Create-rule `CFUUIDRef`
    // or NULL if the display ID is invalid.
    let raw = unsafe { CGDisplayCreateUUIDFromDisplayID(display_id) };
    let ptr = std::ptr::NonNull::new(raw.cast_mut())?;
    // SAFETY: Create-rule ownership adopted into `CFRetained`.
    let uuid = unsafe { CFRetained::from_raw(ptr) };
    let cf_str: CFRetained<CFString> = CFUUID::new_string(None, Some(&uuid))?;
    Some(cf_str.to_string())
}

/// Find the display UUID containing the center of `frame` (or the primary display).
#[must_use]
pub fn display_uuid_for_frame(displays: &[DisplayIdentity], frame: Rect) -> String {
    let cx = frame.x + frame.width * 0.5;
    let cy = frame.y + frame.height * 0.5;
    for d in displays {
        if cx >= d.frame.x
            && cx <= d.frame.x + d.frame.width
            && cy >= d.frame.y
            && cy <= d.frame.y + d.frame.height
        {
            return d.uuid.clone();
        }
    }
    displays
        .iter()
        .find(|d| d.is_main)
        .or_else(|| displays.first())
        .map(|d| d.uuid.clone())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appkit_bottom_left_converts_to_top_left() {
        // 1440pt tall primary display; window at bottom-left y=100, h=400 -> top-left y=940.
        let r = appkit_to_top_left_rect(Rect::new(50.0, 100.0, 800.0, 400.0), 1440.0);
        assert!((r.x - 50.0).abs() < 0.01);
        assert!((r.y - 940.0).abs() < 0.01);
        assert!((r.width - 800.0).abs() < 0.01);
        assert!((r.height - 400.0).abs() < 0.01);
    }
}
