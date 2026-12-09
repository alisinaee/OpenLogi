//! OS input-event synthesis split out of openlogi-core so the core stays platform- and IO-free.

mod inject;
#[cfg(target_os = "linux")]
pub mod uinput;

pub use inject::{
    DesktopObserver, DesktopPosition, DesktopSwitch, HeldChord, HeldMouseButton,
    SYNTHETIC_EVENT_USER_DATA, SmoothScrollPhase, activate_app, activate_pid, app_icons,
    app_is_running, app_names, app_statuses, ax_navigate_browser, dock_badges, execute,
    flush_media, focus_window, hide_app, input_source_name, launch_app, natural_scrolling,
    open_windows, post_phased_scroll, post_scroll, post_smooth_scroll, press_hold,
    press_hold_modifier, press_mouse_hold, quit_app, reveal_app, select_next_input_source,
    set_desktop_observer, set_desktop_schema, set_desktop_switch,
};

#[cfg(target_os = "linux")]
pub use inject::action_device_path;
#[doc(hidden)]
pub use inject::{MouseEdge, record_mouse_edges};
#[cfg(target_os = "macos")]
pub use inject::{
    VirtualKeyboard, is_virtual_keyboard_product, macos_virtual_keycode, prepare_menu_shortcuts,
    zoom_gesture_engaged,
};

/// Shared macOS private-SPI (`SkyLight`, `ApplicationServices`) and typed
/// `AXUIElement` helpers exported so sibling host crates (such as
/// `openlogi-workspaces`) share a single `dlopen` handle and `_AXUIElementGetWindow`
/// resolver.
#[cfg(target_os = "macos")]
pub mod macos_platform {
    pub use crate::inject::macos::app_services::{
        sky_light_is_loaded, sky_light_load_error, sky_light_symbol, symbol as app_services_symbol,
    };
    pub use crate::inject::macos::ax::{
        attr_bool, attr_i64, attr_string, children, copy_attr, elements, window_id as ax_window_id,
    };

    #[cfg(test)]
    mod tests {
        use super::{sky_light_is_loaded, sky_light_symbol};

        #[test]
        fn sky_light_loads_and_exports_main_connection() {
            assert!(sky_light_is_loaded());
            assert!(sky_light_symbol(c"SLSMainConnectionID").is_some());
        }
    }
}
