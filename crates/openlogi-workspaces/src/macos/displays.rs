//! macOS display enumeration and global top-left coordinate normalization.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::LazyLock;

use core_graphics::display::CGDisplay;
use objc2_core_foundation::{CFDictionary, CFRetained, CFString, CFType, CFUUID, Type as _};
use openlogi_workspaces_core::model::{DisplayIdentity, Rect};

use crate::platform::PlatformError;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGDisplayCreateUUIDFromDisplayID(display: u32) -> *const CFUUID;
}

unsafe extern "C" {
    fn dlopen(filename: *const std::ffi::c_char, flags: std::ffi::c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const std::ffi::c_char) -> *mut c_void;
}

type CoreDisplayInfoFn = unsafe extern "C" fn(u32) -> *mut CFDictionary;

static CORE_DISPLAY_INFO: LazyLock<Option<CoreDisplayInfoFn>> = LazyLock::new(|| {
    const RTLD_LAZY: std::ffi::c_int = 0x1;
    const RTLD_LOCAL: std::ffi::c_int = 0x4;
    // SAFETY: dlopen + dlsym on Apple's CoreDisplay framework for read-only EDID display names.
    unsafe {
        let handle = dlopen(
            c"/System/Library/Frameworks/CoreDisplay.framework/CoreDisplay".as_ptr(),
            RTLD_LAZY | RTLD_LOCAL,
        );
        if handle.is_null() {
            return None;
        }
        let sym = dlsym(handle, c"CoreDisplay_DisplayCreateInfoDictionary".as_ptr());
        if sym.is_null() {
            return None;
        }
        Some(std::mem::transmute::<*mut c_void, CoreDisplayInfoFn>(sym))
    }
});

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

/// Enumerate all active macOS displays in global top-left coordinates with their
/// real hardware names (`Built-in Retina Display`, `PHL 271V8B`, `PA248QV`, etc.).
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
        let scale = cg
            .display_mode()
            .filter(|m| m.width() > 0)
            .map_or(2.0, |m| {
                let pw = f64::from(u32::try_from(m.pixel_width()).unwrap_or(u32::MAX));
                let lw = f64::from(u32::try_from(m.width()).unwrap_or(1));
                (pw / lw).clamp(1.0, 3.0)
            });
        let name = hardware_display_name(display_id, is_built_in, is_main, idx);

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
            scale,
        });
    }
    Ok(out)
}

fn hardware_display_name(display_id: u32, is_built_in: bool, is_main: bool, idx: usize) -> String {
    if is_built_in {
        return "Built-in Retina Display".to_owned();
    }
    if let Some(name) = core_display_product_name(display_id)
        && !name.is_empty()
    {
        return name;
    }
    if is_main {
        "Primary Display".to_owned()
    } else {
        format!("Display {}", idx + 1)
    }
}

fn core_display_product_name(display_id: u32) -> Option<String> {
    let info_fn = (*CORE_DISPLAY_INFO)?;
    // SAFETY: `CoreDisplay_DisplayCreateInfoDictionary` returns a Create-rule CFDictionary or NULL.
    let raw = unsafe { info_fn(display_id) };
    let ptr = NonNull::new(raw)?;
    // SAFETY: Create-rule ownership adopted into `CFRetained`.
    let dict: CFRetained<CFDictionary> = unsafe { CFRetained::from_raw(ptr) };
    let key = CFString::from_static_str("DisplayProductName");
    let key_ptr: *const c_void = std::ptr::from_ref(&*key).cast();
    // SAFETY: `dict` is a valid CFDictionary; value is borrowed and retained immediately.
    let val = unsafe { dict.value(key_ptr) };
    let val_ptr: NonNull<CFType> = NonNull::new(val.cast_mut())?.cast();
    // SAFETY: retaining live CFType from CFDictionary.
    let val_ref: &CFType = unsafe { val_ptr.as_ref() };
    let names_dict = val_ref.retain().downcast::<CFDictionary>().ok()?;

    // Try en_US first, then fall back to the first localized entry in the dictionary.
    for locale in ["en_US", "en"] {
        let loc_key = CFString::from_static_str(locale);
        let loc_ptr: *const c_void = std::ptr::from_ref(&*loc_key).cast();
        // SAFETY: `names_dict` is a valid CFDictionary.
        let v = unsafe { names_dict.value(loc_ptr) };
        if let Some(p) = NonNull::new(v.cast_mut()) {
            // SAFETY: `p` is a non-null CFType value borrowed from `names_dict` and retained below.
            let cf_val: &CFType = unsafe { p.cast::<CFType>().as_ref() };
            if let Ok(s) = cf_val.retain().downcast::<CFString>() {
                let text = s.to_string();
                if !text.trim().is_empty() {
                    return Some(text);
                }
            }
        }
    }
    None
}

fn display_uuid(display_id: u32) -> Option<String> {
    // SAFETY: `CGDisplayCreateUUIDFromDisplayID` returns a Create-rule `CFUUIDRef`
    // or NULL if the display ID is invalid.
    let raw = unsafe { CGDisplayCreateUUIDFromDisplayID(display_id) };
    let ptr = NonNull::new(raw.cast_mut())?;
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
