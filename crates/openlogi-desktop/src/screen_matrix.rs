//! The screen matrix (plan 1.3): every window in the inventory, drawn at its
//! minimum and default size, at each UI scale Settings offers, in `en`, `de`
//! and `ru`. Each frame asserts the window's tagged main regions lie inside
//! their parents and inside the window.
//!
//! One test per window keeps a failure attributable. Each frame prints its
//! label first, so the last line of a failing test's output names the frame.

use std::{cell::RefCell, rc::Rc};

use gpui::{
    AppContext as _, Context, Entity, Pixels, Render, Size, TestAppContext, VisualTestContext, Window,
    px, size,
};
use gpui_component::Root;
use openlogi_core::config::{Config, UiScale};
use openlogi_core::device::DeviceInventory;

use crate::app::AppView;
use crate::services::assets::AssetResolver;
use crate::services::i18n::LOCALE_LOCK;
use crate::state::tests::direct_inventory;
use crate::state::{AgentLink, AppState, Sources};
use crate::test_support::{assert_in_window, assert_inside};
use crate::ui::theme;

/// The locales every frame is drawn in.
const LOCALES: [&str; 3] = ["en", "de", "ru"];

/// The main window's default and minimum client sizes (plan table, 1.3).
const MAIN_SIZES: [Size<Pixels>; 2] = [
    Size {
        width: px(1280.),
        height: px(820.),
    },
    Size {
        width: px(720.),
        height: px(680.),
    },
];

/// The designer's floor (`windows/switcher_designer.rs`) and the plan's
/// 1240×780 minimum for it.
const DESIGNER_SIZES: [Size<Pixels>; 2] = [
    Size {
        width: px(1240.),
        height: px(780.),
    },
    Size {
        width: px(1000.),
        height: px(640.),
    },
];

/// The mouse fixture the detail frames open, as the other window tests use it.
const MOUSE_UNIT: [u8; 4] = [0xa3, 0x93, 0xca, 0xe0];

/// A running agent with nothing wrong, so the pages draw their normal content.
fn connected_agent() -> openlogi_ipc::AgentStatus {
    openlogi_ipc::AgentStatus {
        accessibility_granted: true,
        hook_installed: true,
        launch_at_login: false,
        inventory: openlogi_ipc::InventoryHealth::Ready,
        protocol_version: openlogi_ipc::PROTOCOL_VERSION,
        agent_version: "screen-matrix".to_string(),
        input_monitoring_granted: true,
        hid_open_failures: false,
        secure_input: openlogi_ipc::SecureInput::Off,
        virtual_keyboard: openlogi_ipc::VirtualKeyboardStatus::Unsupported,
    }
}

/// Installs a fresh `AppState` at `scale`, with one device when asked.
fn install_state(cx: &mut TestAppContext, scale: UiScale, with_device: bool) {
    cx.update(|cx| {
        gpui_component::init(cx);
        theme::register_builtin_themes(cx);
        let mut config = Config::ephemeral();
        config.app_settings.ui_scale = scale;
        let inventories: Vec<DeviceInventory> = if with_device {
            vec![direct_inventory(MOUSE_UNIT)]
        } else {
            Vec::new()
        };
        let (commands, _receiver) = tokio::sync::mpsc::unbounded_channel();
        let resolver = AssetResolver::new();
        let state = cx.new(|_| {
            let mut state = AppState::new(Sources {
                inventories: &inventories,
                ..Sources::in_memory(config, &resolver, commands)
            });
            let _ = state.set_agent_link(AgentLink::Ready(connected_agent()));
            state
        });
        AppState::set_global(state, cx);
    });
}

/// Hosts `build`'s view in a new test window, returning the view and its context.
fn host<V: Render + 'static>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) -> (Entity<V>, VisualTestContext) {
    let hosted = Rc::new(RefCell::new(None));
    let slot = Rc::clone(&hosted);
    let (_, cx) = cx.add_window_view(move |window, cx| {
        let view = cx.new(|cx| build(window, cx));
        *slot.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = hosted.borrow_mut().take().expect("the window hosts the view");
    (view, cx.clone())
}

/// Sizes the window, applies the scale the way the views do, and draws twice:
/// the second frame lays out against the room the first one measured.
fn draw_at(cx: &mut VisualTestContext, scale: UiScale, client: Size<Pixels>) {
    cx.simulate_resize(client);
    for _ in 0..2 {
        cx.update(|window, cx| {
            theme::apply_scale(window, scale);
            window.draw(cx).clear(cx);
        });
    }
}

/// Prints the frame's label so a failing assertion names it.
fn frame(window: &str, locale: &str, scale: UiScale, client: Size<Pixels>) {
    eprintln!("frame: {window} {locale} {scale:?} {client:?}");
}

#[gpui::test]
fn the_main_window_keeps_its_header_inside_at_every_frame(cx: &mut TestAppContext) {
    let _locale = LOCALE_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    for locale in LOCALES {
        rust_i18n::set_locale(locale);
        for scale in UiScale::ALL {
            for client in MAIN_SIZES {
                frame("main-home", locale, scale, client);
                install_state(cx, scale, false);
                let (_, mut visual) = host(cx, AppView::new);
                draw_at(&mut visual, scale, client);
                assert_inside(
                    &mut visual,
                    "home-header",
                    &["home-flow", "home-settings", "header-add-device"],
                );
                assert_in_window(&mut visual, &["home-header"]);
            }
        }
    }
    rust_i18n::set_locale("en");
}

#[gpui::test]
fn the_device_detail_keeps_its_tabs_inside_at_every_frame(cx: &mut TestAppContext) {
    let _locale = LOCALE_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    for locale in LOCALES {
        rust_i18n::set_locale(locale);
        for scale in UiScale::ALL {
            for client in MAIN_SIZES {
                frame("main-detail", locale, scale, client);
                install_state(cx, scale, true);
                let (view, mut visual) = host(cx, AppView::new);
                visual.update(|window, cx| {
                    let record_key = AppState::try_read(cx)
                        .expect("state is installed")
                        .devices()[0]
                        .record_key()
                        .clone();
                    view.update(cx, |view, cx| view.open_device(record_key, cx));
                    window.draw(cx).clear(cx);
                });
                draw_at(&mut visual, scale, client);
                // The Device tab is selected at open; Buttons has no scrolling
                // `tab_body`, so its root carries the body tag instead.
                let buttons = visual
                    .debug_bounds("detail-navigation-Buttons")
                    .expect("the rail lists the Buttons tab");
                visual.simulate_click(buttons.center(), gpui::Modifiers::none());
                draw_at(&mut visual, scale, client);
                assert_in_window(
                    &mut visual,
                    &["detail-navigation-Buttons", "detail-tab-body"],
                );
            }
        }
    }
    rust_i18n::set_locale("en");
}

#[gpui::test]
fn the_switcher_designer_keeps_its_toolbar_and_sidebar_inside(cx: &mut TestAppContext) {
    use crate::windows::switcher_designer::SwitcherDesignerView;

    let _locale = LOCALE_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    for locale in LOCALES {
        rust_i18n::set_locale(locale);
        for scale in UiScale::ALL {
            for client in DESIGNER_SIZES {
                frame("switcher-designer", locale, scale, client);
                install_state(cx, scale, false);
                let (_, mut visual) = host(cx, SwitcherDesignerView::new);
                draw_at(&mut visual, scale, client);
                assert_inside(
                    &mut visual,
                    "designer-toolbar",
                    &["designer-history", "designer-preview", "designer-status"],
                );
                // The left group keeps its View button and Add row in the bar; the
                // movable items are inside it when they are drawn, and move to the
                // View popover (not drawn) when they do not fit.
                assert_inside(
                    &mut visual,
                    "designer-toolbar-left",
                    &["designer-view", "designer-row-add"],
                );
                for movable in ["designer-templates", "designer-profiles", "designer-width"] {
                    if visual.debug_bounds(movable).is_some() {
                        assert_inside(&mut visual, "designer-toolbar-left", &[movable]);
                    }
                }
                assert_in_window(&mut visual, &["designer-sidebar", "designer-stage"]);
            }
        }
    }
    rust_i18n::set_locale("en");
}

#[gpui::test]
fn the_settings_window_stays_inside_at_every_frame(cx: &mut TestAppContext) {
    use crate::windows::settings::{SettingsPage, SettingsView};

    let _locale = LOCALE_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let client = size(px(920.), px(640.));
    for locale in LOCALES {
        rust_i18n::set_locale(locale);
        for scale in UiScale::ALL {
            frame("settings", locale, scale, client);
            install_state(cx, scale, false);
            let (_, mut visual) = host(cx, |window, cx| {
                SettingsView::new(SettingsPage::General, window, cx)
            });
            draw_at(&mut visual, scale, client);
            assert_in_window(&mut visual, &["settings-window"]);
        }
    }
    rust_i18n::set_locale("en");
}

#[gpui::test]
fn the_add_device_window_stays_inside_at_every_frame(cx: &mut TestAppContext) {
    use crate::windows::add_device::AddDeviceView;

    let _locale = LOCALE_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let client = size(px(520.), px(400.));
    for locale in LOCALES {
        rust_i18n::set_locale(locale);
        for scale in UiScale::ALL {
            frame("add-device", locale, scale, client);
            install_state(cx, scale, false);
            let (_, mut visual) = host(cx, AddDeviceView::new);
            draw_at(&mut visual, scale, client);
            assert_in_window(&mut visual, &["add-device-window", "pairing-cancel"]);
            assert_inside(&mut visual, "add-device-window", &["pairing-cancel"]);
        }
    }
    rust_i18n::set_locale("en");
}

#[gpui::test]
fn the_flow_window_keeps_its_toolbar_and_footer_inside(cx: &mut TestAppContext) {
    use crate::windows::flow::FlowView;

    let _locale = LOCALE_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let client = size(px(980.), px(640.));
    for locale in LOCALES {
        rust_i18n::set_locale(locale);
        for scale in UiScale::ALL {
            frame("flow", locale, scale, client);
            install_state(cx, scale, false);
            let (_, mut visual) = host(cx, FlowView::new);
            draw_at(&mut visual, scale, client);
            assert_in_window(&mut visual, &["flow-toolbar", "flow-footer"]);
            assert_inside(&mut visual, "flow-toolbar", &["flow-enabled", "flow-add"]);
        }
    }
    rust_i18n::set_locale("en");
}

#[gpui::test]
fn the_any_mouse_window_stays_inside_at_every_frame(cx: &mut TestAppContext) {
    use crate::features::generic_input::view::GenericInputView;

    let _locale = LOCALE_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let client = size(px(620.), px(640.));
    for locale in LOCALES {
        rust_i18n::set_locale(locale);
        for scale in UiScale::ALL {
            frame("any-mouse", locale, scale, client);
            install_state(cx, scale, false);
            let (_, mut visual) = host(cx, GenericInputView::new);
            draw_at(&mut visual, scale, client);
            assert_in_window(&mut visual, &["any-mouse-window", "any-mouse-shortcut-field"]);
            assert_inside(&mut visual, "any-mouse-window", &["any-mouse-shortcut-field"]);
        }
    }
    rust_i18n::set_locale("en");
}

#[gpui::test]
fn the_update_consent_window_keeps_its_buttons_inside(cx: &mut TestAppContext) {
    use crate::windows::update_consent::UpdateConsentView;

    let _locale = LOCALE_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let client = size(px(380.), px(320.));
    for locale in LOCALES {
        rust_i18n::set_locale(locale);
        for scale in UiScale::ALL {
            frame("update-consent", locale, scale, client);
            install_state(cx, scale, false);
            let (_, mut visual) = host(cx, |window, cx| {
                UpdateConsentView::new(crate::platform::updater::manifest_host(), window, cx)
            });
            draw_at(&mut visual, scale, client);
            assert_in_window(
                &mut visual,
                &["update-consent-decline", "update-consent-accept"],
            );
        }
    }
    rust_i18n::set_locale("en");
}
