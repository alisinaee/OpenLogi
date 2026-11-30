//! macOS `NSPasteboard` reader/writer, macOS 15.4+ `accessBehavior` check,
//! TIFF→PNG normalization, feedback sound, and running-Maccy check.

#![expect(
    unsafe_code,
    reason = "objc2 NSPasteboard, NSBitmapImageRep, and macOS 15.4+ accessBehavior selector probe"
)]

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{msg_send, sel};
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSPasteboard, NSPasteboardItem, NSRunningApplication,
    NSSound,
};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSString};
use openlogi_core::clipboard::ClipboardSettings;

use super::{PasteboardPermission, PasteboardRead};
use crate::clipboard::payload::{
    CapturedClipboard, PasteboardItemData, PasteboardRepresentation, UTI_OPENLOGI_MARKER, UTI_PNG,
    UTI_TIFF, UTI_UTF8_TEXT,
};

const ACCESS_BEHAVIOR_ASK: isize = 1;
const ACCESS_BEHAVIOR_ALWAYS_DENY: isize = 3;

pub(super) fn change_count() -> i64 {
    objc2::rc::autoreleasepool(|_| {
        let pb = NSPasteboard::generalPasteboard();
        pb.changeCount() as i64
    })
}

pub(super) fn permission_state() -> PasteboardPermission {
    objc2::rc::autoreleasepool(|_| {
        let pb = NSPasteboard::generalPasteboard();
        match raw_access_behavior(&pb) {
            Some(ACCESS_BEHAVIOR_ALWAYS_DENY) => PasteboardPermission::Denied,
            Some(ACCESS_BEHAVIOR_ASK) => PasteboardPermission::Ask,
            _ => PasteboardPermission::Allowed,
        }
    })
}

fn raw_access_behavior(pb: &NSPasteboard) -> Option<isize> {
    // `-[NSPasteboard accessBehavior]` is `API_AVAILABLE(macos(15.4))`. Guard
    // with `respondsToSelector:` so macOS 13..15.3 never receive an unknown selector.
    // SAFETY: `respondsToSelector:` is a standard `NSObject` method taking a `Sel`
    // and returning `BOOL`.
    let responds: Bool = unsafe { msg_send![pb, respondsToSelector: sel!(accessBehavior)] };
    if !responds.as_bool() {
        return None;
    }
    // SAFETY: `respondsToSelector:` confirmed `pb` implements `accessBehavior`,
    // whose Objective-C return type `NSPasteboardAccessBehavior` is `NSInteger` (`isize`).
    let behavior: isize = unsafe { msg_send![pb, accessBehavior] };
    Some(behavior)
}

pub(super) fn read_pasteboard(
    settings: &ClipboardSettings,
    last_self_write_count: i64,
) -> PasteboardRead {
    objc2::rc::autoreleasepool(|_| {
        let pb = NSPasteboard::generalPasteboard();
        let current_count = pb.changeCount() as i64;
        if current_count == last_self_write_count {
            return PasteboardRead::SelfWrite;
        }

        let behavior_before = raw_access_behavior(&pb);
        if behavior_before == Some(ACCESS_BEHAVIOR_ALWAYS_DENY) {
            return PasteboardRead::PermissionDenied;
        }

        let Some(ns_items) = pb.pasteboardItems() else {
            return PasteboardRead::Empty;
        };
        let item_count = ns_items.len();
        if item_count == 0 {
            return PasteboardRead::Empty;
        }

        // First pass: inspect UTI type names ONLY, before reading any item data!
        // This guarantees concealed/1Password copies and our own writes never
        // trigger data buffer reads or macOS pasteboard prompts.
        let mut all_type_names: Vec<String> = Vec::new();
        let mut per_item_types: Vec<Vec<String>> = Vec::with_capacity(item_count);
        for idx in 0..item_count {
            let item = ns_items.objectAtIndex(idx);
            let types = item.types();
            let t_len = types.len();
            let mut item_types = Vec::with_capacity(t_len);
            for t_idx in 0..t_len {
                let ty = types.objectAtIndex(t_idx).to_string();
                if ty == UTI_OPENLOGI_MARKER {
                    return PasteboardRead::SelfWrite;
                }
                if !all_type_names.iter().any(|s| s == &ty) {
                    all_type_names.push(ty.clone());
                }
                item_types.push(ty);
            }
            per_item_types.push(item_types);
        }

        if settings.should_skip_pasteboard_types(&all_type_names) {
            return PasteboardRead::SkippedPrivacyType;
        }

        // Second pass: read every representation of every item for lossless restore.
        let mut captured_items = Vec::with_capacity(item_count);
        let mut had_declared_types = false;
        let mut read_any_bytes = false;

        for (idx, item_types) in per_item_types.into_iter().enumerate() {
            let item = ns_items.objectAtIndex(idx);
            let mut reps = Vec::new();
            let mut has_png = false;
            let mut tiff_for_png: Option<Vec<u8>> = None;

            for uti in item_types {
                // Skip transient dynamic promise types that carry no concrete bytes.
                if uti.starts_with("dyn.") {
                    continue;
                }
                had_declared_types = true;
                let ns_uti = NSString::from_str(&uti);
                if let Some(data) = item.dataForType(&ns_uti) {
                    let bytes = data.to_vec();
                    if !bytes.is_empty() {
                        read_any_bytes = true;
                        if uti == UTI_PNG {
                            has_png = true;
                        } else if uti == UTI_TIFF && tiff_for_png.is_none() {
                            tiff_for_png = Some(bytes.clone());
                        }
                        reps.push(PasteboardRepresentation { uti, data: bytes });
                    }
                }
            }

            // Normalize TIFF-only images by synthesizing a companion PNG representation
            // while keeping the original TIFF representation intact for lossless restore.
            if !has_png
                && let Some(tiff_bytes) = tiff_for_png
                && let Some(png_bytes) = convert_tiff_to_png(&tiff_bytes)
            {
                reps.insert(
                    0,
                    PasteboardRepresentation {
                        uti: UTI_PNG.to_owned(),
                        data: png_bytes,
                    },
                );
            }

            if !reps.is_empty() {
                captured_items.push(PasteboardItemData {
                    representations: reps,
                });
            }
        }

        if !read_any_bytes {
            let behavior_after = raw_access_behavior(&pb);
            if behavior_after == Some(ACCESS_BEHAVIOR_ALWAYS_DENY)
                || (had_declared_types && behavior_after == Some(ACCESS_BEHAVIOR_ASK))
            {
                return PasteboardRead::PermissionDenied;
            }
            return PasteboardRead::Empty;
        }

        PasteboardRead::Captured(CapturedClipboard {
            items: captured_items,
        })
    })
}

fn convert_tiff_to_png(tiff: &[u8]) -> Option<Vec<u8>> {
    let ns_data = NSData::with_bytes(tiff);
    let rep = NSBitmapImageRep::imageRepWithData(&ns_data)?;
    let props: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::new();
    // SAFETY: `props` is an empty valid dictionary for PNG export.
    let png_data =
        unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &props) }?;
    let bytes = png_data.to_vec();
    (!bytes.is_empty()).then_some(bytes)
}

pub(super) fn write_pasteboard(
    payload: &CapturedClipboard,
    plain_only: bool,
) -> Result<i64, String> {
    objc2::rc::autoreleasepool(|_| {
        let pb = NSPasteboard::generalPasteboard();
        let _ = pb.clearContents();

        let marker_type = NSString::from_str(UTI_OPENLOGI_MARKER);
        let marker_data = NSData::with_bytes(b"1");

        let mut ns_items: Vec<Retained<NSPasteboardItem>> = Vec::new();
        if plain_only {
            let text = payload.plain_text().unwrap_or_default();
            let item = NSPasteboardItem::new();
            let uti = NSString::from_str(UTI_UTF8_TEXT);
            let data = NSData::with_bytes(text.as_bytes());
            let _ = item.setData_forType(&data, &uti);
            let _ = item.setData_forType(&marker_data, &marker_type);
            ns_items.push(item);
        } else {
            for (idx, src_item) in payload.items.iter().enumerate() {
                let item = NSPasteboardItem::new();
                for rep in &src_item.representations {
                    let uti = NSString::from_str(&rep.uti);
                    let data = NSData::with_bytes(&rep.data);
                    let _ = item.setData_forType(&data, &uti);
                }
                if idx == 0 {
                    let _ = item.setData_forType(&marker_data, &marker_type);
                }
                ns_items.push(item);
            }
        }

        if ns_items.is_empty() {
            return Ok(pb.changeCount() as i64);
        }

        let array = NSArray::from_retained_slice(&ns_items);
        // SAFETY: `NSPasteboardItem` conforms to `NSPasteboardWriting`; passing
        // `&NSArray<NSPasteboardItem>` to `writeObjects:` is documented in `NSPasteboard.h`.
        let ok: Bool = unsafe { msg_send![&pb, writeObjects: &*array] };
        if !ok.as_bool() {
            return Err("NSPasteboard rejected writeObjects".to_owned());
        }
        Ok(pb.changeCount() as i64)
    })
}

pub(super) fn clear_pasteboard() -> Result<i64, String> {
    objc2::rc::autoreleasepool(|_| {
        let pb = NSPasteboard::generalPasteboard();
        let count = pb.clearContents();
        Ok(count as i64)
    })
}

pub(super) fn play_copy_sound() {
    objc2::rc::autoreleasepool(|_| {
        let name = NSString::from_str("Tink");
        if let Some(sound) = NSSound::soundNamed(&name) {
            let _ = sound.play();
        }
    });
}

pub(super) fn is_maccy_running() -> bool {
    objc2::rc::autoreleasepool(|_| {
        let id = NSString::from_str("org.p0deje.Maccy");
        let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(&id);
        !apps.is_empty()
    })
}
