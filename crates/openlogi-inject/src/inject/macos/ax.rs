//! Reading another app's Accessibility tree: attribute values and children,
//! each adopted into an owning Core Foundation pointer.

use std::ptr::NonNull;
use std::sync::LazyLock;

use objc2_application_services::{AXError, AXUIElement};
use objc2_core_foundation::{CFArray, CFBoolean, CFNumber, CFRetained, CFString, CFType};

use super::app_services;

/// `_AXUIElementGetWindow`: the AX element's window server id, `0` on success.
type WindowIdFn = unsafe extern "C" fn(*const AXUIElement, *mut u32) -> i32;

static WINDOW_ID: LazyLock<Option<WindowIdFn>> = LazyLock::new(|| {
    let symbol = app_services::symbol(c"_AXUIElementGetWindow")?;
    // SAFETY: the SPI has the AXError(AXUIElementRef, CGWindowID*) C ABI.
    Some(unsafe { std::mem::transmute::<*mut std::ffi::c_void, WindowIdFn>(symbol) })
});

/// Resolve the window server `CGWindowID` backing an `AXUIElement`, or `None`
/// if `_AXUIElementGetWindow` is unavailable or fails.
#[must_use]
pub fn window_id(el: &AXUIElement) -> Option<u32> {
    let window_number = (*WINDOW_ID)?;
    let mut number = 0_u32;
    // SAFETY: `el` is a live element and `number` a writable out-pointer for the
    // call; the SPI writes it only on success.
    let error = unsafe { window_number(std::ptr::from_ref(el), &raw mut number) };
    (error == 0 && number != 0).then_some(number)
}

/// Copy `attr` of `el`, adopting the Copy-rule result.
pub fn copy_attr(el: &AXUIElement, attr: &CFString) -> Option<CFRetained<CFType>> {
    let mut value = std::ptr::null();
    // SAFETY: both framework objects and the writable out-pointer remain
    // valid for the call; AX initializes the output on success.
    let error = unsafe { el.copy_attribute_value(attr, NonNull::from(&mut value)) };
    if error != AXError::Success {
        return None;
    }
    let value = NonNull::new(value.cast_mut())?;
    // SAFETY: successful AX Copy output is a valid CF object at +1 ownership.
    Some(unsafe { CFRetained::from_raw(value) })
}

/// Read a string attribute from `el`.
pub fn attr_string(el: &AXUIElement, attr: &CFString) -> Option<String> {
    Some(
        copy_attr(el, attr)?
            .downcast::<CFString>()
            .ok()?
            .to_string(),
    )
}

/// Read an `i64` attribute from `el`.
pub fn attr_i64(el: &AXUIElement, attr: &CFString) -> Option<i64> {
    copy_attr(el, attr)?.downcast::<CFNumber>().ok()?.as_i64()
}

/// Read a boolean attribute from `el`.
pub fn attr_bool(el: &AXUIElement, attr: &CFString) -> Option<bool> {
    Some(copy_attr(el, attr)?.downcast::<CFBoolean>().ok()?.as_bool())
}

/// `el`'s `AXChildren`, each retained on its own so it outlives the array,
/// read lazily so a search stops at its first match.
pub fn children(el: &AXUIElement) -> impl Iterator<Item = CFRetained<AXUIElement>> {
    elements(el, "AXChildren")
}

/// The elements of the array attribute `attr` of `el`, each retained on its own.
pub fn elements(
    el: &AXUIElement,
    attr: &'static str,
) -> impl Iterator<Item = CFRetained<AXUIElement>> {
    copy_attr(el, &CFString::from_static_str(attr))
        .and_then(|value| value.downcast::<CFArray>().ok())
        .into_iter()
        .flat_map(|children| {
            // SAFETY: the outer array type was checked; AXChildren contains CF
            // objects. Each member is downcast before it is used as an element.
            unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(children) }
        })
        .filter_map(|child| child.downcast::<AXUIElement>().ok())
}
