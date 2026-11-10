//! The unread counts the Dock draws on app icons, read from its Accessibility
//! tree: the Dock's list holds one item per app, and an item carries its
//! `AXStatusLabel` while a badge shows.

use std::collections::BTreeMap;

use objc2_app_kit::NSRunningApplication;
use objc2_application_services::AXUIElement;
use objc2_core_foundation::CFString;
use objc2_foundation::NSString;

use super::ax::{attr_string, children};

/// The Dock item title to its badge label, for each item that shows one. Two
/// levels deep and no recursion, so the read stays short. Empty when the Dock
/// is not running or Accessibility is not granted.
pub(crate) fn dock_badges() -> BTreeMap<String, String> {
    let id = NSString::from_str("com.apple.dock");
    let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(&id);
    let Some(dock) = apps.firstObject() else {
        return BTreeMap::new();
    };
    // SAFETY: `new_application` only creates an element for a process id; an
    // unknown pid yields an element whose attributes fail to read.
    let root = unsafe { AXUIElement::new_application(dock.processIdentifier()) };
    let title = CFString::from_static_str("AXTitle");
    let status = CFString::from_static_str("AXStatusLabel");
    let mut badges = BTreeMap::new();
    for list in children(&root) {
        for item in children(&list) {
            let Some(label) = attr_string(&item, &status).filter(|label| !label.is_empty()) else {
                continue;
            };
            if let Some(name) = attr_string(&item, &title).filter(|name| !name.is_empty()) {
                badges.insert(name, label);
            }
        }
    }
    badges
}
