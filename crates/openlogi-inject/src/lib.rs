//! OS input-event synthesis split out of openlogi-core so the core stays platform- and IO-free.

mod inject;
#[cfg(target_os = "linux")]
pub mod uinput;

pub use inject::{
    DesktopObserver, DesktopPosition, DesktopSwitch, HeldChord, SYNTHETIC_EVENT_USER_DATA,
    SmoothScrollPhase, activate_app, app_icons, app_is_running, app_names, app_statuses,
    ax_navigate_browser, dock_badges, execute, focus_window, input_source_name, launch_app,
    natural_scrolling, open_windows, post_phased_scroll, post_scroll, post_smooth_scroll,
    press_hold, select_next_input_source, set_desktop_observer, set_desktop_schema,
    set_desktop_switch,
};

#[cfg(target_os = "linux")]
pub use inject::action_device_path;
#[cfg(target_os = "macos")]
pub use inject::{
    VirtualKeyboard, is_virtual_keyboard_product, macos_virtual_keycode, prepare_menu_shortcuts,
};
