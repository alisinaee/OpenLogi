//! macOS Stage Manager detection via `com.apple.WindowManager` defaults.

use objc2::AnyThread as _;
use objc2_foundation::{NSString, NSUserDefaults};

/// Read whether macOS Stage Manager is currently enabled (`com.apple.WindowManager`
/// `GloballyEnabled`).
#[must_use]
pub fn is_enabled() -> Option<bool> {
    let suite = NSString::from_str("com.apple.WindowManager");
    let defaults = NSUserDefaults::initWithSuiteName(NSUserDefaults::alloc(), Some(&suite))?;
    let key = NSString::from_str("GloballyEnabled");
    Some(defaults.boolForKey(&key))
}
