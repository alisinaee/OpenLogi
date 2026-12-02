//! macOS Stage Manager detection via `com.apple.WindowManager` and `com.apple.dock` defaults.

use objc2::AnyThread as _;
use objc2_foundation::{NSString, NSUserDefaults};
use openlogi_workspaces_core::model::DisplayIdentity;
use openlogi_workspaces_core::stage_manager::{StageGeometry, StripEdge};

/// Calibrated strip width in points when Stage Manager is enabled and not auto-hidden (Q3).
const STRIP_INSET_PT: f64 = 112.0;

/// Snapshot of macOS Stage Manager preferences read from user defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StageManagerSettings {
    /// `com.apple.WindowManager` `GloballyEnabled`.
    pub enabled: bool,
    /// `com.apple.WindowManager` `AutoHide` (`true` = strip hidden until hover).
    pub auto_hide: bool,
    /// `com.apple.WindowManager` `AppWindowGroupingBehavior` (`true` = one app at a time).
    pub grouping_one_app_at_a_time: bool,
    /// Edge where the thumbnail strip appears (`Right` when Dock is left, else `Left`).
    pub strip_edge: StripEdge,
}

/// Read the current macOS Stage Manager settings without mutating defaults.
#[must_use]
pub fn read_settings() -> Option<StageManagerSettings> {
    let wm_suite = NSString::from_str("com.apple.WindowManager");
    let wm = NSUserDefaults::initWithSuiteName(NSUserDefaults::alloc(), Some(&wm_suite))?;
    let enabled = wm.boolForKey(&NSString::from_str("GloballyEnabled"));
    let auto_hide = wm.boolForKey(&NSString::from_str("AutoHide"));
    let grouping_one_app_at_a_time =
        wm.boolForKey(&NSString::from_str("AppWindowGroupingBehavior"));

    let dock_suite = NSString::from_str("com.apple.dock");
    let strip_edge =
        if NSUserDefaults::initWithSuiteName(NSUserDefaults::alloc(), Some(&dock_suite))
            .and_then(|dock| dock.stringForKey(&NSString::from_str("orientation")))
            .map(|s| s.to_string())
            .is_some_and(|o| o.eq_ignore_ascii_case("left"))
        {
            StripEdge::Right
        } else {
            StripEdge::Left
        };

    Some(StageManagerSettings {
        enabled,
        auto_hide,
        grouping_one_app_at_a_time,
        strip_edge,
    })
}

/// Read whether macOS Stage Manager is currently enabled (`com.apple.WindowManager`
/// `GloballyEnabled`).
#[must_use]
pub fn is_enabled() -> Option<bool> {
    read_settings().map(|s| s.enabled)
}

/// Build per-display [`StageGeometry`] from current macOS defaults and connected `displays`.
#[must_use]
pub fn stage_geometry_for_displays(displays: &[DisplayIdentity]) -> Vec<StageGeometry> {
    let Some(settings) = read_settings() else {
        return Vec::new();
    };
    let strip_visible = settings.enabled && !settings.auto_hide;
    let inset_pt = if strip_visible { STRIP_INSET_PT } else { 0.0 };
    displays
        .iter()
        .map(|d| StageGeometry {
            display_uuid: d.uuid.clone(),
            enabled: settings.enabled,
            strip_edge: settings.strip_edge,
            strip_visible,
            inset_pt,
        })
        .collect()
}
