//! Multi-slot global hotkey registry on macOS through Carbon's hot-key service:
//! it needs no permission, and pressed chords never leak to other apps.
//!
//! Carbon delivers hot-key events on the main run loop, so every registration
//! and callback runs on the main queue and owns its state in `thread_local!`
//! storage. Both Clipboard and native Workspaces share this single registry so
//! edits reconcile live without restarting the agent.

#![expect(
    unsafe_code,
    reason = "Carbon's hot-key functions are plain C FFI without a binding in the workspace"
)]

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::ptr;
use std::sync::Arc;

use dispatch2::DispatchQueue;
use openlogi_agent_core::observable::ObservableState;
use openlogi_core::binding::KeyCombo;
use openlogi_core::workspaces::WorkspaceHotkeySlot;
use tracing::warn;
use uuid::Uuid;

type OsStatus = i32;
type EventRef = *mut c_void;
type HotKeyRef = *mut c_void;

#[repr(C)]
struct EventTypeSpec {
    class: u32,
    kind: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct HotKeyId {
    signature: u32,
    id: u32,
}

const CLASS_KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
const HOT_KEY_PRESSED: u32 = 5;
const SIGNATURE: u32 = u32::from_be_bytes(*b"OLhk");
/// `kEventParamDirectObject` from `CarbonEvents.h` (`'----'`).
const PARAM_DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
/// `typeEventHotKeyID` from `CarbonEvents.h` (`'hkid'`).
const TYPE_EVENT_HOT_KEY_ID: u32 = u32::from_be_bytes(*b"hkid");
/// Refuse a combination another app registered, instead of sharing it.
const EXCLUSIVE: u32 = 1;
const HOT_KEY_EXISTS: OsStatus = -9878;
const COMMAND: u32 = 1 << 8;
const SHIFT: u32 = 1 << 9;
const OPTION: u32 = 1 << 11;
const CONTROL: u32 = 1 << 12;

/// Logical owner of one registered global hotkey slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum HotkeyTarget {
    /// Open or toggle the clipboard history panel.
    ClipboardToggle,
    /// Global workspace or window-management slot.
    Workspace(WorkspaceHotkeySlot),
    /// Saved workspace profile by UUID.
    WorkspaceProfile(Uuid),
    /// Apply a saved window-size preset by UUID.
    SizePreset(Uuid),
    /// Run a saved Launch Shortcut by UUID.
    Shortcut(Uuid),
}

impl HotkeyTarget {
    pub(crate) const fn from_workspace_target(
        target: openlogi_workspaces_core::wire::WorkspaceHotkeyTarget,
    ) -> Self {
        match target {
            openlogi_workspaces_core::wire::WorkspaceHotkeyTarget::Slot(slot) => {
                Self::Workspace(slot)
            }
            openlogi_workspaces_core::wire::WorkspaceHotkeyTarget::Profile(id) => {
                Self::WorkspaceProfile(id)
            }
            openlogi_workspaces_core::wire::WorkspaceHotkeyTarget::SizePreset(id) => {
                Self::SizePreset(id)
            }
            openlogi_workspaces_core::wire::WorkspaceHotkeyTarget::Shortcut(id) => {
                Self::Shortcut(id)
            }
        }
    }

    pub(crate) const fn to_workspace_target(
        self,
    ) -> Option<openlogi_workspaces_core::wire::WorkspaceHotkeyTarget> {
        match self {
            Self::ClipboardToggle => None,
            Self::Workspace(slot) => Some(
                openlogi_workspaces_core::wire::WorkspaceHotkeyTarget::Slot(slot),
            ),
            Self::WorkspaceProfile(id) => {
                Some(openlogi_workspaces_core::wire::WorkspaceHotkeyTarget::Profile(id))
            }
            Self::SizePreset(id) => {
                Some(openlogi_workspaces_core::wire::WorkspaceHotkeyTarget::SizePreset(id))
            }
            Self::Shortcut(id) => {
                Some(openlogi_workspaces_core::wire::WorkspaceHotkeyTarget::Shortcut(id))
            }
        }
    }

    const fn is_workspace(self) -> bool {
        matches!(
            self,
            Self::Workspace(_)
                | Self::WorkspaceProfile(_)
                | Self::SizePreset(_)
                | Self::Shortcut(_)
        )
    }
}

/// Diff between currently registered Carbon slots and a desired target set.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ReconcilePlan {
    pub(crate) to_unregister: Vec<HotkeyTarget>,
    pub(crate) to_register: Vec<(HotkeyTarget, KeyCombo)>,
}

/// Compute the minimal set of unregistrations and registrations needed to move
/// `current` to `desired` without disturbing unchanged bindings.
pub(crate) fn plan_reconcile(
    current: &BTreeMap<HotkeyTarget, (u32, KeyCombo)>,
    desired: &BTreeMap<HotkeyTarget, KeyCombo>,
) -> ReconcilePlan {
    let mut plan = ReconcilePlan::default();
    for (target, (_, existing_combo)) in current {
        match desired.get(target) {
            Some(wanted) if wanted == existing_combo => {}
            _ => plan.to_unregister.push(*target),
        }
    }
    for (target, wanted) in desired {
        match current.get(target) {
            Some((_, existing_combo)) if existing_combo == wanted => {}
            _ => plan.to_register.push((*target, wanted.clone())),
        }
    }
    plan
}

struct RegisteredSlot {
    id: u32,
    combo: KeyCombo,
    handle: HotKeyRef,
}

type WorkspaceCallback = Arc<dyn Fn(HotkeyTarget) + Send + Sync>;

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
    fn GetEventParameter(
        event: EventRef,
        name: u32,
        desired_type: u32,
        actual_type: *mut u32,
        buffer_size: usize,
        actual_size: *mut usize,
        data: *mut c_void,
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
    static NEXT_ID: Cell<u32> = const { Cell::new(1) };
    static SLOTS: RefCell<BTreeMap<HotkeyTarget, RegisteredSlot>> = const { RefCell::new(BTreeMap::new()) };
    static BY_ID: RefCell<BTreeMap<u32, HotkeyTarget>> = const { RefCell::new(BTreeMap::new()) };
    static HANDLER_INSTALLED: Cell<bool> = const { Cell::new(false) };
    static OBSERVABLE: RefCell<Option<Arc<ObservableState>>> = const { RefCell::new(None) };
    static WORKSPACE_CALLBACK: RefCell<Option<WorkspaceCallback>> = const { RefCell::new(None) };
}

extern "C" fn pressed(_: *mut c_void, event: EventRef, _: *mut c_void) -> OsStatus {
    let mut hk_id = HotKeyId {
        signature: 0,
        id: 0,
    };
    // SAFETY: `event` is the live Carbon event passed to our handler and
    // `hk_id` is a valid writable `HotKeyId` buffer.
    let status = unsafe {
        GetEventParameter(
            event,
            PARAM_DIRECT_OBJECT,
            TYPE_EVENT_HOT_KEY_ID,
            ptr::null_mut(),
            std::mem::size_of::<HotKeyId>(),
            ptr::null_mut(),
            (&raw mut hk_id).cast::<c_void>(),
        )
    };
    if status != 0 || hk_id.signature != SIGNATURE {
        return 0;
    }
    let target = BY_ID.with_borrow(|by_id| by_id.get(&hk_id.id).copied());
    match target {
        Some(HotkeyTarget::ClipboardToggle) => {
            OBSERVABLE.with_borrow(|observable| {
                if let Some(observable) = observable {
                    crate::clipboard::toggle_panel(observable);
                }
            });
        }
        Some(other) => {
            WORKSPACE_CALLBACK.with_borrow(|cb| {
                if let Some(cb) = cb {
                    cb(other);
                }
            });
        }
        None => {}
    }
    0
}

/// Make `combo` the clipboard hotkey, or have none. Callable from any thread;
/// a failure is reported on the clipboard status.
pub(crate) fn set(observable: Arc<ObservableState>, combo: Option<KeyCombo>) {
    DispatchQueue::main().exec_async(move || {
        OBSERVABLE.set(Some(Arc::clone(&observable)));
        let mut desired = BTreeMap::new();
        if let Some(combo) = combo {
            desired.insert(HotkeyTarget::ClipboardToggle, combo);
        }
        let errors = reconcile_subset(|t| !t.is_workspace(), &desired);
        let error = errors.get(&HotkeyTarget::ClipboardToggle).cloned();
        if let Some(error) = &error {
            warn!(error, "clipboard hotkey not registered");
        }
        crate::clipboard::detached(&observable, move |manager| manager.set_hotkey_error(error));
    });
}

/// Live-reconcile every workspace & profile global hotkey on the main queue
/// without disturbing the Clipboard hotkey slot.
pub(crate) fn sync_workspace_hotkeys(
    entries: BTreeMap<HotkeyTarget, KeyCombo>,
    on_fire: WorkspaceCallback,
    on_errors: impl FnOnce(BTreeMap<HotkeyTarget, String>) + Send + 'static,
) {
    DispatchQueue::main().exec_async(move || {
        WORKSPACE_CALLBACK.set(Some(on_fire));
        let desired: BTreeMap<HotkeyTarget, KeyCombo> = entries
            .into_iter()
            .filter(|(target, _)| target.is_workspace())
            .collect();
        let errors = reconcile_subset(HotkeyTarget::is_workspace, &desired);
        on_errors(errors);
    });
}

fn reconcile_subset(
    predicate: impl Fn(HotkeyTarget) -> bool,
    desired: &BTreeMap<HotkeyTarget, KeyCombo>,
) -> BTreeMap<HotkeyTarget, String> {
    let current_snapshot: BTreeMap<HotkeyTarget, (u32, KeyCombo)> = SLOTS.with_borrow(|slots| {
        slots
            .iter()
            .filter(|(t, _)| predicate(**t))
            .map(|(t, s)| (*t, (s.id, s.combo.clone())))
            .collect()
    });
    let plan = plan_reconcile(&current_snapshot, desired);

    for target in plan.to_unregister {
        let removed = SLOTS.with_borrow_mut(|slots| slots.remove(&target));
        if let Some(old) = removed {
            BY_ID.with_borrow_mut(|by_id| {
                by_id.remove(&old.id);
            });
            // SAFETY: `old.handle` came from RegisterEventHotKey and is released once.
            unsafe { UnregisterEventHotKey(old.handle) };
        }
    }

    let mut errors = BTreeMap::new();
    for (target, combo) in plan.to_register {
        let id = NEXT_ID.get();
        NEXT_ID.set(id.wrapping_add(1).max(1));
        match register_slot(id, &combo) {
            Ok(handle) => {
                SLOTS.with_borrow_mut(|slots| {
                    slots.insert(target, RegisteredSlot { id, combo, handle });
                });
                BY_ID.with_borrow_mut(|by_id| {
                    by_id.insert(id, target);
                });
            }
            Err(err) => {
                errors.insert(target, err);
            }
        }
    }
    errors
}

fn register_slot(id: u32, combo: &KeyCombo) -> Result<HotKeyRef, String> {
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
    let mut handle: HotKeyRef = ptr::null_mut();
    let hk_id = HotKeyId {
        signature: SIGNATURE,
        id,
    };
    // SAFETY: `target` is valid and `handle` is an out-pointer.
    let status = unsafe {
        RegisterEventHotKey(
            u32::from(key),
            modifiers,
            hk_id,
            target,
            EXCLUSIVE,
            &raw mut handle,
        )
    };
    if status == HOT_KEY_EXISTS {
        return Err("already in use by another app or macOS".to_owned());
    }
    if status != 0 || handle.is_null() {
        return Err(format!("macOS refused the shortcut (error {status})"));
    }
    Ok(handle)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::str::FromStr as _;

    use openlogi_core::binding::KeyCombo;
    use openlogi_core::workspaces::WorkspaceHotkeySlot;
    use uuid::Uuid;

    use super::{HotkeyTarget, plan_reconcile};

    #[test]
    fn reconcile_keeps_unchanged_slots_and_updates_changed_ones() {
        let cmd_a = KeyCombo::from_str("Cmd+Shift+V").expect("valid combo");
        let cmd_b = KeyCombo::from_str("Ctrl+Alt+1").expect("valid combo");
        let cmd_c = KeyCombo::from_str("Ctrl+Alt+2").expect("valid combo");
        let profile = HotkeyTarget::WorkspaceProfile(Uuid::from_u128(7));
        let snap1 = HotkeyTarget::Workspace(WorkspaceHotkeySlot::SnapZone(1));

        let current = BTreeMap::from([
            (HotkeyTarget::ClipboardToggle, (1, cmd_a.clone())),
            (profile, (2, cmd_b.clone())),
        ]);
        let desired = BTreeMap::from([
            (HotkeyTarget::ClipboardToggle, cmd_a),
            (profile, cmd_c.clone()),
            (snap1, cmd_b.clone()),
        ]);

        let plan = plan_reconcile(&current, &desired);
        assert_eq!(plan.to_unregister, vec![profile]);
        assert_eq!(plan.to_register, vec![(snap1, cmd_b), (profile, cmd_c)]);
    }
}
