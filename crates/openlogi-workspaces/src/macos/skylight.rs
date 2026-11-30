//! Read-only SkyLight Space inspection, `CGWindowListCopyWindowInfo` catalog
//! (explicitly never reading `kCGWindowName`), and Space-move helpers built
//! exclusively over [`openlogi_inject::macos_platform::sky_light_symbol`].

use std::collections::HashMap;
use std::ffi::{c_int, c_void};
use std::ptr::NonNull;
use std::sync::LazyLock;

use objc2_core_foundation::{
    CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType, Type as _,
};
use objc2_core_graphics::{CGWindowListCopyWindowInfo, CGWindowListOption};
use openlogi_inject::macos_platform::{
    sky_light_is_loaded, sky_light_load_error, sky_light_symbol,
};
use openlogi_workspaces_core::model::{CatalogWindow, DisplaySpaces, Rect, SpaceInfo, SpaceKind};
use openlogi_workspaces_core::wire::{SkyLightHealth, SkyLightHealthLevel};

use crate::platform::{PlatformError, StepActionOutcome};

type MainConnectionFn = unsafe extern "C" fn() -> c_int;
type CopyManagedDisplaySpacesFn = unsafe extern "C" fn(c_int) -> *mut CFArray;
type CopySpacesForWindowsFn = unsafe extern "C" fn(c_int, c_int, *const CFArray) -> *mut CFArray;
type MoveWindowsToManagedSpaceFn = unsafe extern "C" fn(c_int, *const CFArray, u64);
type SpaceSetCompatIdFn = unsafe extern "C" fn(c_int, u64, c_int) -> c_int;
type SetWindowListWorkspaceFn = unsafe extern "C" fn(c_int, *const u32, c_int, c_int) -> c_int;

struct SkyLightApi {
    main_connection: Option<MainConnectionFn>,
    copy_managed_display_spaces: Option<CopyManagedDisplaySpacesFn>,
    copy_spaces_for_windows: Option<CopySpacesForWindowsFn>,
    move_windows_to_managed_space: Option<MoveWindowsToManagedSpaceFn>,
    space_set_compat_id: Option<SpaceSetCompatIdFn>,
    set_window_list_workspace: Option<SetWindowListWorkspaceFn>,
}

static API: LazyLock<SkyLightApi> = LazyLock::new(|| {
    // SAFETY: each resolved SkyLight SPI matches its documented C ABI.
    unsafe {
        SkyLightApi {
            main_connection: sky_light_symbol(c"SLSMainConnectionID")
                .map(|p| std::mem::transmute::<*mut c_void, MainConnectionFn>(p)),
            copy_managed_display_spaces: sky_light_symbol(c"SLSCopyManagedDisplaySpaces")
                .map(|p| std::mem::transmute::<*mut c_void, CopyManagedDisplaySpacesFn>(p)),
            copy_spaces_for_windows: sky_light_symbol(c"SLSCopySpacesForWindows")
                .map(|p| std::mem::transmute::<*mut c_void, CopySpacesForWindowsFn>(p)),
            move_windows_to_managed_space: sky_light_symbol(c"SLSMoveWindowsToManagedSpace")
                .map(|p| std::mem::transmute::<*mut c_void, MoveWindowsToManagedSpaceFn>(p)),
            space_set_compat_id: sky_light_symbol(c"SLSSpaceSetCompatID")
                .map(|p| std::mem::transmute::<*mut c_void, SpaceSetCompatIdFn>(p)),
            set_window_list_workspace: sky_light_symbol(c"SLSSetWindowListWorkspace")
                .map(|p| std::mem::transmute::<*mut c_void, SetWindowListWorkspaceFn>(p)),
        }
    }
});

/// Evaluate SkyLight health diagnostics for Settings → Diagnostics and `openlogi workspace doctor`.
#[must_use]
pub fn probe_health() -> SkyLightHealth {
    let loaded = sky_light_is_loaded();
    let api = &*API;
    let mut missing = Vec::new();
    let has_conn = api.main_connection.is_some();
    let has_spaces = api.copy_managed_display_spaces.is_some();
    let has_win_spaces = api.copy_spaces_for_windows.is_some();
    let has_move = api.move_windows_to_managed_space.is_some()
        || (api.space_set_compat_id.is_some() && api.set_window_list_workspace.is_some());

    if !has_conn {
        missing.push("SLSMainConnectionID".to_owned());
    }
    if !has_spaces {
        missing.push("SLSCopyManagedDisplaySpaces".to_owned());
    }
    if !has_win_spaces {
        missing.push("SLSCopySpacesForWindows".to_owned());
    }
    if !has_move {
        missing.push("SLSMoveWindowsToManagedSpace".to_owned());
    }

    let can_read_spaces = loaded && has_conn && has_spaces;
    let can_move_windows = loaded && has_conn && has_move;
    let can_read_window_spaces = loaded && has_conn && has_win_spaces;
    let overall = if can_read_spaces && can_move_windows && can_read_window_spaces {
        SkyLightHealthLevel::Ok
    } else if can_read_spaces {
        SkyLightHealthLevel::Degraded
    } else {
        SkyLightHealthLevel::Unavailable
    };

    let mut fallbacks = Vec::new();
    if !loaded {
        fallbacks.push(
            sky_light_load_error()
                .unwrap_or("SkyLight framework failed to load")
                .to_owned(),
        );
    } else if !can_move_windows {
        fallbacks.push(
            "Window-to-Space movement unavailable; falling back to frame-only restore".to_owned(),
        );
    }

    SkyLightHealth {
        os_version: "macOS".to_owned(),
        overall,
        can_read_spaces,
        can_move_windows,
        can_read_window_spaces,
        missing,
        fallbacks,
    }
}

fn main_connection() -> Option<c_int> {
    let f = API.main_connection?;
    // SAFETY: `SLSMainConnectionID` takes no arguments and returns the session connection ID.
    let conn = unsafe { f() };
    (conn != 0).then_some(conn)
}

/// Enumerate live Spaces per display via `SLSCopyManagedDisplaySpaces`.
///
/// # Errors
/// Returns [`PlatformError::Failed`] if SkyLight is unavailable or returns null.
pub fn read_display_spaces() -> Result<Vec<DisplaySpaces>, PlatformError> {
    let conn = main_connection()
        .ok_or_else(|| PlatformError::Failed("SLSMainConnectionID unavailable".into()))?;
    let copy_fn = API
        .copy_managed_display_spaces
        .ok_or_else(|| PlatformError::Failed("SLSCopyManagedDisplaySpaces unavailable".into()))?;

    // SAFETY: `copy_fn` returns a Copy-rule `CFArrayRef` of display dictionaries.
    let raw = unsafe { copy_fn(conn) };
    let ptr = NonNull::new(raw)
        .ok_or_else(|| PlatformError::Failed("SLSCopyManagedDisplaySpaces returned null".into()))?;
    // SAFETY: Copy-rule CFArray adopted once.
    let arr: CFRetained<CFArray<CFType>> =
        unsafe { CFRetained::cast_unchecked(CFRetained::from_raw(ptr)) };

    // Names come from the same source as `live_displays`; an unreadable display list
    // leaves every name `None` rather than failing the Space read.
    let displays = super::displays::live_displays().unwrap_or_default();
    let mut out = Vec::new();
    for item in arr {
        let Ok(dict) = item.downcast::<CFDictionary>() else {
            continue;
        };
        let display_identifier = dict_string(&dict, "Display Identifier").unwrap_or_default();
        let current_space_id = dict_dict(&dict, "Current Space")
            .and_then(|cur| dict_u64(&cur, "id64").or_else(|| dict_u64(&cur, "ManagedSpaceID")))
            .unwrap_or(0);

        let mut spaces = Vec::new();
        if let Some(raw_spaces) = dict_array(&dict, "Spaces") {
            for (pos, sp_item) in raw_spaces.into_iter().enumerate() {
                let Ok(sp_dict) = sp_item.downcast::<CFDictionary>() else {
                    continue;
                };
                let Some(id) =
                    dict_u64(&sp_dict, "id64").or_else(|| dict_u64(&sp_dict, "ManagedSpaceID"))
                else {
                    continue;
                };
                let raw_type = dict_i64(&sp_dict, "type")
                    .and_then(|v| i32::try_from(v).ok())
                    .unwrap_or(0);
                let kind = SpaceKind::from_raw(raw_type);
                let uuid = dict_string(&sp_dict, "uuid").unwrap_or_default();
                let is_current = current_space_id == id;
                spaces.push(SpaceInfo {
                    id,
                    uuid,
                    kind,
                    index: u32::try_from(pos).unwrap_or(u32::MAX),
                    is_current,
                    full_screen_owner_pid: None,
                    full_screen_window_ids: Vec::new(),
                    owner_app_names: Vec::new(),
                });
            }
        }
        let display_name =
            super::displays::display_name_for_identifier(&displays, &display_identifier);
        out.push(DisplaySpaces {
            display_identifier,
            display_name,
            current_space_id,
            spaces,
        });
    }
    Ok(out)
}

/// Query which Space IDs each window ID currently belongs to.
///
/// Returns `None` when SkyLight (or its `SLSCopySpacesForWindows` symbol) is
/// unavailable, so callers can tell "unknown" apart from "on no Space".
#[must_use]
pub fn spaces_for_windows(window_ids: &[u32]) -> Option<HashMap<u32, Vec<u64>>> {
    let mut map = HashMap::new();
    let (Some(conn), Some(copy_fn)) = (main_connection(), API.copy_spaces_for_windows) else {
        return None;
    };
    for &wid in window_ids {
        let num = CFNumber::new_i64(i64::from(wid));
        let vals: [CFRetained<CFType>; 1] = [num.into()];
        let refs: [&CFType; 1] = [&vals[0]];
        let input = CFArray::from_objects(&refs);
        // SAFETY: `input` is a valid CFArray of CFNumber window IDs; mask `0x7`
        // queries all spaces (current, other, and fullscreen).
        let raw = unsafe { copy_fn(conn, 0x7, std::ptr::from_ref(&*input).cast()) };
        if let Some(ptr) = NonNull::new(raw) {
            // SAFETY: Copy-rule CFArray adopted once.
            let arr: CFRetained<CFArray<CFType>> =
                unsafe { CFRetained::cast_unchecked(CFRetained::from_raw(ptr)) };
            let mut ids = Vec::new();
            for item in arr {
                if let Ok(n) = item.downcast::<CFNumber>()
                    && let Some(v) = n.as_i64()
                    && let Ok(u) = u64::try_from(v)
                {
                    ids.push(u);
                }
            }
            map.insert(wid, ids);
        }
    }
    Some(map)
}

/// Move `window_id` to `target_space_id` using compatID fallback + legacy move,
/// verified by `SLSCopySpacesForWindows` read-back.
#[must_use]
pub fn move_window_to_space(window_id: u32, target_space_id: u64) -> StepActionOutcome {
    let Some(conn) = main_connection() else {
        return StepActionOutcome::Failed("SLSMainConnectionID unavailable".into());
    };

    // Method 1: compatID workspace assignment (works across macOS 14.5+ without SIP disable).
    if let (Some(set_compat), Some(set_ws)) =
        (API.space_set_compat_id, API.set_window_list_workspace)
    {
        const COMPAT_TAG: c_int = 0x7961_6265; // 'yabe'
        // SAFETY: SkyLight SPIs taking connection, space ID, compat tag, and window ID slice.
        unsafe {
            let _ = set_compat(conn, target_space_id, COMPAT_TAG);
            let _ = set_ws(conn, &raw const window_id, 1, COMPAT_TAG);
            let _ = set_compat(conn, target_space_id, 0);
        }
        if window_is_on_space(window_id, target_space_id) {
            return StepActionOutcome::ok();
        }
    }

    // Method 2: legacy SLSMoveWindowsToManagedSpace.
    if let Some(move_fn) = API.move_windows_to_managed_space {
        let num = CFNumber::new_i64(i64::from(window_id));
        let vals: [CFRetained<CFType>; 1] = [num.into()];
        let refs: [&CFType; 1] = [&vals[0]];
        let input = CFArray::from_objects(&refs);
        // SAFETY: `input` is a valid CFArray of CFNumber window IDs.
        unsafe {
            move_fn(conn, std::ptr::from_ref(&*input).cast(), target_space_id);
        }
        if window_is_on_space(window_id, target_space_id) {
            return StepActionOutcome::ok();
        }
    }

    StepActionOutcome::Failed(format!(
        "could not verify window {window_id} moved to space {target_space_id}"
    ))
}

fn window_is_on_space(window_id: u32, target_space_id: u64) -> bool {
    spaces_for_windows(&[window_id]).is_some_and(|map| {
        map.get(&window_id)
            .is_some_and(|s| s.contains(&target_space_id))
    })
}

/// Enumerate standard layer-0 windows via `CGWindowListCopyWindowInfo`.
///
/// Explicitly **never** reads `kCGWindowName` so macOS never prompts for
/// Screen Recording permission.
///
/// # Errors
/// Returns [`PlatformError::Failed`] if `CGWindowListCopyWindowInfo` returns null.
pub fn window_catalog() -> Result<Vec<CatalogWindow>, PlatformError> {
    let options = CGWindowListOption::OptionAll | CGWindowListOption::ExcludeDesktopElements;
    let raw = CGWindowListCopyWindowInfo(options, 0)
        .ok_or_else(|| PlatformError::Failed("CGWindowListCopyWindowInfo returned null".into()))?;
    // SAFETY: `CGWindowListCopyWindowInfo` returns a CFArray of CFDictionary entries.
    let arr: CFRetained<CFArray<CFType>> = unsafe { CFRetained::cast_unchecked(raw) };

    let mut out = Vec::new();
    for item in arr {
        let Ok(dict) = item.downcast::<CFDictionary>() else {
            continue;
        };
        let layer = dict_i64(&dict, "kCGWindowLayer").unwrap_or(-1);
        if layer != 0 {
            continue;
        }
        let Some(wid) = dict_u64(&dict, "kCGWindowNumber").and_then(|v| u32::try_from(v).ok())
        else {
            continue;
        };
        let Some(pid) = dict_i64(&dict, "kCGWindowOwnerPID").and_then(|v| i32::try_from(v).ok())
        else {
            continue;
        };
        let alpha = dict_f64(&dict, "kCGWindowAlpha").unwrap_or(1.0);
        if alpha <= 0.01 {
            continue;
        }
        let owner_name = dict_string(&dict, "kCGWindowOwnerName").unwrap_or_default();
        let bounds = dict_dict(&dict, "kCGWindowBounds").map_or_else(Rect::default, |b| {
            Rect::new(
                dict_f64(&b, "X").unwrap_or(0.0),
                dict_f64(&b, "Y").unwrap_or(0.0),
                dict_f64(&b, "Width").unwrap_or(0.0),
                dict_f64(&b, "Height").unwrap_or(0.0),
            )
        });
        if bounds.width < 1.0 || bounds.height < 1.0 {
            continue;
        }
        let on_screen = dict_i64(&dict, "kCGWindowIsOnscreen").unwrap_or(0) != 0;
        out.push(CatalogWindow {
            window_id: wid,
            pid,
            bundle_id: None,
            app_name: owner_name,
            frame: bounds,
            layer: i32::try_from(layer).unwrap_or(0),
            on_screen,
            space_ids: Vec::new(),
        });
    }
    Ok(out)
}

fn dict_get(dict: &CFDictionary, key: &'static str) -> Option<CFRetained<CFType>> {
    let cf_key = CFString::from_static_str(key);
    let key_ptr: *const c_void = std::ptr::from_ref(&*cf_key).cast();
    // SAFETY: `dict` is a valid CFDictionary; `value` borrows from `dict` and is retained before return.
    let val = unsafe { dict.value(key_ptr) };
    let ptr: NonNull<CFType> = NonNull::new(val.cast_mut())?.cast();
    // SAFETY: retaining a live CFTypeRef from a CFDictionary.
    let borrowed: &CFType = unsafe { ptr.as_ref() };
    Some(borrowed.retain())
}

fn dict_string(dict: &CFDictionary, key: &'static str) -> Option<String> {
    Some(
        dict_get(dict, key)?
            .downcast::<CFString>()
            .ok()?
            .to_string(),
    )
}

fn dict_i64(dict: &CFDictionary, key: &'static str) -> Option<i64> {
    dict_get(dict, key)?.downcast::<CFNumber>().ok()?.as_i64()
}

fn dict_u64(dict: &CFDictionary, key: &'static str) -> Option<u64> {
    dict_i64(dict, key).and_then(|v| u64::try_from(v).ok())
}

fn dict_f64(dict: &CFDictionary, key: &'static str) -> Option<f64> {
    dict_get(dict, key)?.downcast::<CFNumber>().ok()?.as_f64()
}

fn dict_dict(dict: &CFDictionary, key: &'static str) -> Option<CFRetained<CFDictionary>> {
    dict_get(dict, key)?.downcast::<CFDictionary>().ok()
}

fn dict_array(dict: &CFDictionary, key: &'static str) -> Option<CFRetained<CFArray<CFType>>> {
    let raw = dict_get(dict, key)?.downcast::<CFArray>().ok()?;
    // SAFETY: CFArray elements are CFTypeRef objects.
    Some(unsafe { CFRetained::cast_unchecked(raw) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_probe_loads_skylight() {
        let h = probe_health();
        assert!(h.can_read_spaces);
        assert_ne!(h.overall, SkyLightHealthLevel::Unavailable);
    }
}
