use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::OnceLock;

/// Resolve a symbol from ApplicationServices, caching the `dlopen`
/// handle for the process lifetime. Returns `None` if the framework or
/// symbol is unavailable on this macOS version.
#[must_use]
pub fn symbol(symbol: &CStr) -> Option<*mut c_void> {
    const APP_SERVICES: &CStr =
        c"/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices";
    static HANDLE: OnceLock<Result<usize, String>> = OnceLock::new();
    resolve(APP_SERVICES, &HANDLE, symbol)
}

const SKY_LIGHT_PATH: &CStr = c"/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight";

static SKY_LIGHT_HANDLE: OnceLock<Result<usize, String>> = OnceLock::new();

fn sky_light_handle() -> &'static Result<usize, String> {
    SKY_LIGHT_HANDLE.get_or_init(|| open_framework(SKY_LIGHT_PATH))
}

/// Whether SkyLight loaded cleanly on this macOS host.
#[must_use]
pub fn sky_light_is_loaded() -> bool {
    sky_light_handle().is_ok()
}

/// The `dlerror` message captured when SkyLight failed to load, if any.
#[must_use]
pub fn sky_light_load_error() -> Option<&'static str> {
    sky_light_handle().as_ref().err().map(String::as_str)
}

/// Read-only Space SPI lives in SkyLight; resolve it without a strong link.
#[must_use]
pub fn sky_light_symbol(symbol: &CStr) -> Option<*mut c_void> {
    resolve(SKY_LIGHT_PATH, &SKY_LIGHT_HANDLE, symbol)
}

fn open_framework(framework: &CStr) -> Result<usize, String> {
    const RTLD_LAZY: c_int = 0x1;
    // SAFETY: framework is a valid NUL-terminated path. The cached handle
    // deliberately lives for the process lifetime and is never closed.
    let ptr = unsafe { dlopen(framework.as_ptr(), RTLD_LAZY) };
    if ptr.is_null() {
        // SAFETY: dlerror returns a static or thread-local C string or null.
        let err = unsafe { dlerror() };
        let msg = if err.is_null() {
            "dlopen returned null".to_owned()
        } else {
            // SAFETY: non-null dlerror result is a valid NUL-terminated string.
            unsafe { CStr::from_ptr(err) }
                .to_string_lossy()
                .into_owned()
        };
        tracing::warn!(?framework, error = %msg, "private macOS framework unavailable");
        Err(msg)
    } else {
        Ok(ptr as usize)
    }
}

fn resolve(
    framework: &CStr,
    handle: &OnceLock<Result<usize, String>>,
    symbol: &CStr,
) -> Option<*mut c_void> {
    let Ok(handle) = handle.get_or_init(|| open_framework(framework)) else {
        return None;
    };
    // SAFETY: handle is an open framework and symbol is a valid C string.
    let sym = unsafe { dlsym(*handle as *mut c_void, symbol.as_ptr()) };
    if sym.is_null() {
        tracing::warn!(?framework, ?symbol, "private macOS symbol unavailable");
    }
    (!sym.is_null()).then_some(sym)
}

unsafe extern "C" {
    fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
}
