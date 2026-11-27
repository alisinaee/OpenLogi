//! The global hotkey that opens the clipboard panel, through Carbon's hot-key
//! service: it needs no permission, and the key never reaches another app.
//!
//! Carbon delivers the event on the main run loop, so everything here runs on
//! the main queue and its state is a `thread_local`.

#![expect(
    unsafe_code,
    reason = "Carbon's hot-key functions are plain C FFI without a binding in the workspace"
)]

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr;
use std::sync::Arc;

use dispatch2::DispatchQueue;
use openlogi_agent_core::observable::ObservableState;
use openlogi_core::binding::KeyCombo;
use tracing::warn;

type OsStatus = i32;
type EventRef = *mut c_void;
type HotKeyRef = *mut c_void;

#[repr(C)]
struct EventTypeSpec {
    class: u32,
    kind: u32,
}

#[repr(C)]
struct HotKeyId {
    signature: u32,
    id: u32,
}

const CLASS_KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
const HOT_KEY_PRESSED: u32 = 5;
const SIGNATURE: u32 = u32::from_be_bytes(*b"OLcb");
/// Refuse a combination another app registered, instead of sharing it.
const EXCLUSIVE: u32 = 1;
const HOT_KEY_EXISTS: OsStatus = -9878;
const COMMAND: u32 = 1 << 8;
const SHIFT: u32 = 1 << 9;
const OPTION: u32 = 1 << 11;
const CONTROL: u32 = 1 << 12;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        handler: extern "C" fn(*mut c_void, EventRef, *mut c_void) -> OsStatus,
        count: usize,
        types: *const EventTypeSpec,
        user_data: *mut c_void,
        out: *mut *mut c_void,
    ) -> OsStatus;
    fn RegisterEventHotKey(
        key_code: u32,
        modifiers: u32,
        id: HotKeyId,
        target: *mut c_void,
        options: u32,
        out: *mut HotKeyRef,
    ) -> OsStatus;
    fn UnregisterEventHotKey(hot_key: HotKeyRef) -> OsStatus;
}

thread_local! {
    static REGISTERED: Cell<Option<HotKeyRef>> = const { Cell::new(None) };
    static HANDLER_INSTALLED: Cell<bool> = const { Cell::new(false) };
    static OBSERVABLE: RefCell<Option<Arc<ObservableState>>> = const { RefCell::new(None) };
}

extern "C" fn pressed(_: *mut c_void, _: EventRef, _: *mut c_void) -> OsStatus {
    OBSERVABLE.with_borrow(|observable| {
        if let Some(observable) = observable {
            crate::clipboard::toggle_panel(observable);
        }
    });
    0
}

/// Make `combo` the hotkey, or have none. Callable from any thread; a failure
/// is reported on the clipboard status.
pub(crate) fn set(observable: Arc<ObservableState>, combo: Option<KeyCombo>) {
    DispatchQueue::main().exec_async(move || {
        OBSERVABLE.set(Some(Arc::clone(&observable)));
        if let Some(old) = REGISTERED.take() {
            // SAFETY: `old` came from RegisterEventHotKey and is released once.
            unsafe { UnregisterEventHotKey(old) };
        }
        let error = combo.and_then(|combo| register(&combo).err());
        if let Some(error) = &error {
            warn!(error, "clipboard hotkey not registered");
        }
        crate::clipboard::detached(&observable, move |manager| manager.set_hotkey_error(error));
    });
}

fn register(combo: &KeyCombo) -> Result<(), String> {
    let key = openlogi_inject::macos_virtual_keycode(combo)
        .ok_or_else(|| "this key cannot be a shortcut".to_owned())?;
    let mut modifiers = 0;
    for (held, mask) in [
        (combo.has_command() || combo.has_super(), COMMAND),
        (combo.has_shift(), SHIFT),
        (combo.has_option(), OPTION),
        (combo.has_control(), CONTROL),
    ] {
        if held {
            modifiers |= mask;
        }
    }
    if modifiers == 0 {
        return Err("a shortcut needs a modifier key".to_owned());
    }
    // SAFETY: the target is the process's own and lives as long as it.
    let target = unsafe { GetApplicationEventTarget() };
    if !HANDLER_INSTALLED.get() {
        let spec = EventTypeSpec {
            class: CLASS_KEYBOARD,
            kind: HOT_KEY_PRESSED,
        };
        // SAFETY: `spec` outlives the call, which copies it; `pressed` is a
        // static function, and no handler reference is asked for.
        let status = unsafe {
            InstallEventHandler(
                target,
                pressed,
                1,
                &raw const spec,
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if status != 0 {
            return Err(format!("macOS refused the shortcut (error {status})"));
        }
        HANDLER_INSTALLED.set(true);
    }
    let mut hot_key: HotKeyRef = ptr::null_mut();
    // SAFETY: `hot_key` is a valid out pointer, and the target is live.
    let status = unsafe {
        RegisterEventHotKey(
            u32::from(key),
            modifiers,
            HotKeyId {
                signature: SIGNATURE,
                id: 1,
            },
            target,
            EXCLUSIVE,
            &raw mut hot_key,
        )
    };
    match status {
        0 => {
            REGISTERED.set(Some(hot_key));
            Ok(())
        }
        HOT_KEY_EXISTS => Err("another app already uses this shortcut".to_owned()),
        status => Err(format!("macOS refused the shortcut (error {status})")),
    }
}
