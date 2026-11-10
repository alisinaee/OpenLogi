//! Regression tests for OS-hook state and dispatch policy.

use super::*;
use crate::runtime::FocusBinding;
use openlogi_core::binding::{GESTURE_SWIPE_THRESHOLD, LongPressBinding};
use openlogi_core::config::{FunctionKey, KeyModifiers, KeyTrigger, MouseChord};
use openlogi_hook::KeyEvent;

fn token(id: u64, button: ButtonId) -> PressToken {
    PressToken::hook_for_test(id, button)
}

#[test]
fn senderless_buttons_follow_the_platform_source_policy() {
    assert_eq!(button_source_may_remap(None), !cfg!(target_os = "macos"));
}

#[test]
fn attributed_sources_still_follow_the_device_policy() {
    let trackpad = EventDevice {
        product_name: Some("Apple Internal Keyboard / Trackpad".into()),
        ..EventDevice::default()
    };
    let logitech_mouse = EventDevice {
        product_name: Some("Logitech MX Master 3".into()),
        ..EventDevice::default()
    };

    assert!(!button_source_may_remap(Some(&trackpad)));
    assert!(button_source_may_remap(Some(&logitech_mouse)));
}

#[test]
fn non_logitech_and_apple_sources_are_never_remapped_today() {
    let other_brand = EventDevice {
        vendor_id: Some(0x1234),
        product_name: Some("Acme Mouse".into()),
        ..EventDevice::default()
    };
    let apple = EventDevice {
        vendor_id: Some(0x05AC),
        product_name: Some("Apple Magic Mouse".into()),
        ..EventDevice::default()
    };
    assert!(!button_source_may_remap(Some(&other_brand)));
    assert!(!button_source_may_remap(Some(&apple)));
}

#[test]
fn primary_buttons_pass_through_from_any_source() {
    let logitech = EventDevice {
        vendor_id: Some(0x046d),
        product_name: Some("Logitech MX Master 3".into()),
        ..EventDevice::default()
    };
    let hooks = Arc::new(RwLock::new(HookMaps {
        bindings: BTreeMap::from([
            (ButtonId::LeftClick, Action::PreviousDesktop.into()),
            (ButtonId::RightClick, Action::PreviousDesktop.into()),
        ]),
        ..HookMaps::default()
    }));
    let (dispatcher, _owner, _events) = test_dispatcher();
    for id in [ButtonId::LeftClick, ButtonId::RightClick] {
        for device in [Some(&logitech), None] {
            assert_eq!(
                handle_button(id, true, device, &hooks, &dispatcher, || None),
                EventDisposition::PassThrough,
                "{id:?} must never be suppressed"
            );
        }
    }
}

#[test]
fn bound_middle_from_other_brand_passes_through_today() {
    let other_brand = EventDevice {
        vendor_id: Some(0x1234),
        product_name: Some("Acme Mouse".into()),
        ..EventDevice::default()
    };
    let hooks = Arc::new(RwLock::new(HookMaps {
        bindings: BTreeMap::from([(ButtonId::MiddleClick, Action::PreviousDesktop.into())]),
        ..HookMaps::default()
    }));
    let (dispatcher, _owner, _events) = test_dispatcher();
    assert_eq!(
        handle_button(
            ButtonId::MiddleClick,
            true,
            Some(&other_brand),
            &hooks,
            &dispatcher,
            || None
        ),
        EventDisposition::PassThrough
    );
}

#[test]
fn bound_middle_from_logitech_is_suppressed_today() {
    let logitech = EventDevice {
        vendor_id: Some(0x046d),
        product_name: Some("Logitech MX Master 3".into()),
        ..EventDevice::default()
    };
    let hooks = Arc::new(RwLock::new(HookMaps {
        bindings: BTreeMap::from([(ButtonId::MiddleClick, Action::PreviousDesktop.into())]),
        ..HookMaps::default()
    }));
    let (dispatcher, _owner, _events) = test_dispatcher();
    assert_eq!(
        handle_button(
            ButtonId::MiddleClick,
            true,
            Some(&logitech),
            &hooks,
            &dispatcher,
            || None
        ),
        EventDisposition::Suppress
    );
}

fn test_dispatcher() -> (
    ActionDispatcher,
    super::super::button::ButtonRuntimeOwner,
    mpsc::Receiver<super::super::button::ButtonRuntimeEvent>,
) {
    let (events, received) = mpsc::channel();
    let owner = super::super::button::ButtonRuntimeOwner::spawn(move |event| {
        events
            .send(event)
            .expect("test receiver should stay connected");
    })
    .expect("button worker should start");
    let (action_ring, _ring_events) = tokio::sync::mpsc::unbounded_channel();
    let dispatcher = ActionDispatcher {
        executor: super::super::ActionExecutor {
            dpi_cycle: Arc::new(RwLock::new(crate::DpiCycles::default())),
            pointer_speeds: Arc::default(),
            access: crate::hardware::DeviceAccess {
                channel: Arc::new(RwLock::new(None)),
                registry: openlogi_hid::ChannelRegistry::default(),
                receiver_access: crate::receiver_access::ReceiverAccess::default(),
                device_io: openlogi_hid::device_io_channel().1,
                transport_turns: crate::hardware::TransportTurns::default(),
            },
            requests: action_ring,
        },
        buttons: owner.input(),
    };
    (dispatcher, owner, received)
}

// The mid-swipe gate itself is unit-tested on `SwipeAccumulator` in
// `openlogi-core`; these cover only what `HoldState` adds on top — tagging a
// commit with the exact press and held button, and matching the release.

#[test]
fn accumulate_tags_a_committed_swipe_with_the_held_press() {
    let mut hold = HoldState::default();
    let press = token(1, ButtonId::Back);
    hold.begin(ButtonId::Back, press.clone());
    hold.swipe.backdate_hold_for_test();

    assert_eq!(
        hold.accumulate(GESTURE_SWIPE_THRESHOLD + 10, 0),
        Some((press.clone(), ButtonId::Back, GestureDirection::Right))
    );
    assert_eq!(
        hold.accumulate(50, 0),
        None,
        "continuing the same swipe does not repeat"
    );
    assert_eq!(hold.end(ButtonId::Back), Some((press, false)));
}

#[test]
fn a_same_button_repress_restarts_the_stale_hold() {
    let mut hold = HoldState::default();
    let old = token(1, ButtonId::Back);
    assert!(matches!(
        hold.prepare_begin(ButtonId::Back),
        HoldAdmission::Begin
    ));
    hold.begin(ButtonId::Back, old);

    let replacement = token(2, ButtonId::Back);
    assert!(
        matches!(hold.prepare_begin(ButtonId::Back), HoldAdmission::Begin),
        "a same-button re-press is proof of a lost release"
    );
    hold.begin(ButtonId::Back, replacement.clone());
    hold.swipe.backdate_hold_for_test();
    assert_eq!(
        hold.accumulate(GESTURE_SWIPE_THRESHOLD + 10, 0),
        Some((replacement, ButtonId::Back, GestureDirection::Right))
    );
}

#[test]
fn an_aged_hold_yields_to_a_new_buttons_press() {
    let mut hold = HoldState::default();
    hold.begin(ButtonId::Back, token(1, ButtonId::Back));
    hold.backdate_for_test();

    let replacement = token(2, ButtonId::Forward);
    let HoldAdmission::Replace(stale) = hold.prepare_begin(ButtonId::Forward) else {
        panic!("an aged hold must yield to a new press");
    };
    assert_eq!(stale, token(1, ButtonId::Back));
    hold.begin(ButtonId::Forward, replacement.clone());
    hold.swipe.backdate_hold_for_test();
    assert_eq!(
        hold.accumulate(GESTURE_SWIPE_THRESHOLD + 10, 0),
        Some((replacement, ButtonId::Forward, GestureDirection::Right))
    );
}

#[test]
fn begin_is_first_wins_while_a_hold_is_active() {
    let mut hold = HoldState::default();
    let first = token(1, ButtonId::Back);
    hold.begin(ButtonId::Back, first.clone());
    hold.swipe.backdate_hold_for_test();
    assert!(
        matches!(hold.prepare_begin(ButtonId::Forward), HoldAdmission::Refuse),
        "a second press must not hijack the active hold"
    );

    assert_eq!(
        hold.accumulate(GESTURE_SWIPE_THRESHOLD + 10, 0),
        Some((first.clone(), ButtonId::Back, GestureDirection::Right))
    );
    assert_eq!(hold.end(ButtonId::Forward), None);
    assert_eq!(hold.end(ButtonId::Back), Some((first, false)));
}

#[test]
fn end_matches_the_held_button_and_returns_its_token() {
    let mut hold = HoldState::default();
    let press = token(1, ButtonId::Back);
    hold.begin(ButtonId::Back, press.clone());
    assert_eq!(hold.end(ButtonId::Forward), None);
    assert_eq!(hold.end(ButtonId::Back), Some((press, true)));
}

#[test]
fn resolve_gesture_click_prefers_explicit_then_falls_back_to_default() {
    let gestures = BTreeMap::from([(
        ButtonId::Back,
        BTreeMap::from([(GestureDirection::Click, Action::Copy)]),
    )]);
    assert_eq!(
        resolve_gesture_click(&gestures, ButtonId::Back),
        Action::Copy
    );

    let off = BTreeMap::from([(
        ButtonId::Back,
        BTreeMap::from([(GestureDirection::Click, Action::None)]),
    )]);
    assert_eq!(resolve_gesture_click(&off, ButtonId::Back), Action::None);
}

#[test]
fn fail_open_press_pairs_release() {
    let mut fail_open = HashSet::new();
    assert_eq!(
        remapped_press_disposition(ButtonId::Back, true, &mut fail_open),
        EventDisposition::Suppress
    );
    assert_eq!(
        remapped_release_disposition(ButtonId::Back, &mut fail_open),
        EventDisposition::Suppress
    );
    assert_eq!(
        remapped_press_disposition(ButtonId::Forward, false, &mut fail_open),
        EventDisposition::PassThrough
    );
    assert_eq!(
        remapped_release_disposition(ButtonId::Forward, &mut fail_open),
        EventDisposition::PassThrough
    );
    assert_eq!(
        remapped_release_disposition(ButtonId::Forward, &mut fail_open),
        EventDisposition::PassThrough
    );
}

#[test]
fn rejected_key_edges_fail_open() {
    assert_eq!(queued_event_disposition(true), EventDisposition::Suppress);
    assert_eq!(
        queued_event_disposition(false),
        EventDisposition::PassThrough
    );
}

#[test]
fn queued_key_action_retains_its_press_time_target() {
    let (dispatcher, mut owner, _events) = test_dispatcher();
    let keycode = 0x7a;
    let modifiers = KeyModifiers::default();
    let bindings = Arc::new(RwLock::new(BTreeMap::from([(
        KeyTrigger { keycode, modifiers },
        Action::BrowserBack,
    )])));
    let (actions, queued) = mpsc::sync_channel(1);
    let target = ActionDispatchTarget::SafariProcess(417);

    assert_eq!(
        handle_key(
            KeyEvent {
                keycode,
                pressed: true,
                modifiers: KeyModifiers::default(),
            },
            &bindings,
            &actions,
            &dispatcher,
            || target,
        ),
        EventDisposition::Suppress
    );
    assert_eq!(
        queued.recv().expect("action should be queued"),
        (Action::BrowserBack, target, PressControl::Key(keycode))
    );
    assert!(owner.shutdown());
}

/// A held action needs the key's release, which the one-shot action queue
/// never delivers.
#[test]
fn dpi_shift_on_a_key_runs_as_a_held_press() {
    use super::super::button::ButtonRuntimeEvent;

    let (dispatcher, mut owner, events) = test_dispatcher();
    let keycode = 0x7a;
    let modifiers = KeyModifiers::default();
    let bindings = Arc::new(RwLock::new(BTreeMap::from([(
        KeyTrigger { keycode, modifiers },
        Action::DpiShift,
    )])));
    let (actions, queued) = mpsc::sync_channel(1);
    let key = |pressed| {
        handle_key(
            KeyEvent {
                keycode,
                pressed,
                modifiers,
            },
            &bindings,
            &actions,
            &dispatcher,
            ActionDispatchTarget::capture,
        )
    };

    assert_eq!(key(true), EventDisposition::Suppress);
    queued.try_recv().unwrap_err();
    assert!(matches!(
        events.recv_timeout(Duration::from_secs(1)),
        Ok(ButtonRuntimeEvent::Started(_))
    ));
    assert_eq!(key(false), EventDisposition::Suppress);
    assert!(matches!(
        events.recv_timeout(Duration::from_secs(1)),
        Ok(ButtonRuntimeEvent::Ended { .. })
    ));
    assert!(owner.shutdown());
}

#[test]
fn mouse_press_uses_the_target_published_with_its_binding_not_frontmost_safari() {
    use super::super::button::ButtonRuntimeEvent;
    use openlogi_hook::PointerTarget;

    let (dispatcher, mut owner, events) = test_dispatcher();
    let hooks = Arc::new(RwLock::new(HookMaps {
        bindings: BTreeMap::from([(ButtonId::Back, Action::PreviousDesktop.into())]),
        pointer: Some(PointerSelection::new(
            PointerTarget::Desktop,
            BTreeSet::from([ButtonId::Back]),
        )),
        ..HookMaps::default()
    }));
    let mouse = EventDevice {
        vendor_id: Some(0x046d),
        product_name: Some("Logitech MX Master 3".into()),
        ..EventDevice::default()
    };
    assert_eq!(
        handle_button(
            ButtonId::Back,
            true,
            Some(&mouse),
            &hooks,
            &dispatcher,
            || { panic!("pointer-scoped binding must not capture foreground Safari") }
        ),
        EventDisposition::Suppress
    );
    let ButtonRuntimeEvent::Started(press) =
        events.recv_timeout(Duration::from_secs(1)).expect("down")
    else {
        panic!("started");
    };
    assert_eq!(
        press.target(),
        ActionDispatchTarget::Pointer {
            target: PointerTarget::Desktop,
            focus: FocusBinding::Distinct,
            fallback_safari_pid: None,
        }
    );
    assert_eq!(press.start_action(), Some(&Action::PreviousDesktop));
    // Pointer movement can restore the native binding before release. The
    // suppressed down must still have a suppressed up and end its lifecycle.
    hooks
        .write()
        .expect("maps")
        .bindings
        .insert(ButtonId::Back, Action::MouseBack.into());
    assert_eq!(
        handle_button(
            ButtonId::Back,
            false,
            Some(&mouse),
            &hooks,
            &dispatcher,
            || { panic!("release does not retarget") }
        ),
        EventDisposition::Suppress
    );
    let ButtonRuntimeEvent::Ended { press: ended, .. } =
        events.recv_timeout(Duration::from_secs(1)).expect("up")
    else {
        panic!("ended");
    };
    assert_eq!(ended.token(), press.token());

    // The inverse crossing must not swallow the release of a native press.
    assert_eq!(
        handle_button(
            ButtonId::Back,
            true,
            Some(&mouse),
            &hooks,
            &dispatcher,
            || None
        ),
        EventDisposition::PassThrough
    );
    hooks
        .write()
        .expect("maps")
        .bindings
        .insert(ButtonId::Back, Action::PreviousDesktop.into());
    assert_eq!(
        handle_button(
            ButtonId::Back,
            false,
            Some(&mouse),
            &hooks,
            &dispatcher,
            || { panic!("release does not retarget") }
        ),
        EventDisposition::PassThrough
    );
    assert!(owner.shutdown());
}

#[test]
fn pointer_press_judges_the_binding_layer_that_the_press_reads() {
    use openlogi_hook::PointerTarget;

    let mut maps = HookMaps {
        bindings: BTreeMap::from([(ButtonId::Back, Action::BrowserBack.into())]),
        shift_bindings: BTreeMap::from([(ButtonId::Back, Action::Copy.into())]),
        selected_device: Some("mouse".into()),
        pointer: Some(PointerSelection::new(
            PointerTarget::Desktop,
            BTreeSet::from([ButtonId::Back]),
        )),
        ..HookMaps::default()
    };
    let focus = |maps: &HookMaps, id| maps.pointer_press(id).map(|press| press.focus);
    assert_eq!(focus(&maps, ButtonId::Back), Some(FocusBinding::Distinct));
    assert_eq!(focus(&maps, ButtonId::Forward), Some(FocusBinding::Shared));
    // No app profile changes the G-Shift layer, so focus shares its binding
    // even where the base layer differs.
    maps.shift_held.insert("mouse".into());
    assert_eq!(
        maps.press_binding(ButtonId::Back).0,
        Some(Action::Copy.into())
    );
    assert_eq!(focus(&maps, ButtonId::Back), Some(FocusBinding::Shared));
    maps.pointer = None;
    assert_eq!(maps.pointer_press(ButtonId::Back), None);
}

#[test]
fn queued_unidentified_pointer_action_retains_its_press_time_target() {
    use super::super::button::ButtonRuntimeEvent;
    use openlogi_hook::PointerTarget;
    use std::cell::Cell;

    let mouse = EventDevice {
        vendor_id: Some(0x046d),
        product_name: Some("Logitech MX Master 3".into()),
        ..EventDevice::default()
    };
    let mut routes = Vec::new();
    for (pressed_safari, later_safari, current_pointer) in [
        (Some(417), None, PointerTarget::Unavailable),
        (None, Some(518), PointerTarget::Unavailable),
        (Some(417), Some(518), PointerTarget::Unavailable),
        (Some(417), None, PointerTarget::Desktop),
    ] {
        let (dispatcher, mut owner, events) = test_dispatcher();
        let hooks = Arc::new(RwLock::new(HookMaps {
            bindings: BTreeMap::from([(ButtonId::Back, Action::BrowserBack.into())]),
            pointer: Some(PointerSelection::new(
                PointerTarget::Unavailable,
                BTreeSet::new(),
            )),
            ..HookMaps::default()
        }));
        let focused_safari = Cell::new(pressed_safari);
        assert_eq!(
            handle_button(
                ButtonId::Back,
                true,
                Some(&mouse),
                &hooks,
                &dispatcher,
                || focused_safari.get(),
            ),
            EventDisposition::Suppress
        );

        focused_safari.set(later_safari);
        let ButtonRuntimeEvent::Started(press) =
            events.recv_timeout(Duration::from_secs(1)).expect("down")
        else {
            panic!("started");
        };
        let action = press.start_action().expect("browser binding");
        let resolved = press.target().resolve_with(
            action,
            || current_pointer,
            |_| panic!("an unidentified target has no window to check"),
            || focused_safari.get(),
        );
        let mut navigation = (None, false);
        if let Some(target) = resolved {
            assert!(super::super::dispatch_browser_navigation(
                action,
                target,
                |pid, forward| {
                    assert!(!forward);
                    navigation.0 = Some(pid);
                    true
                },
                || navigation.1 = true,
            ));
        }
        routes.push(navigation);
        assert_eq!(
            handle_button(
                ButtonId::Back,
                false,
                Some(&mouse),
                &hooks,
                &dispatcher,
                || panic!("release does not retarget"),
            ),
            EventDisposition::Suppress
        );
        assert!(owner.shutdown());
    }
    assert_eq!(
        routes,
        [
            (Some(417), false),
            (None, true),
            (Some(417), false),
            (None, false)
        ]
    );
}

#[test]
fn safari_target_never_relaxes_device_isolation() {
    let (dispatcher, mut owner, events) = test_dispatcher();
    let hooks = Arc::new(RwLock::new(HookMaps {
        bindings: BTreeMap::from([
            (ButtonId::Back, Action::BrowserBack.into()),
            (ButtonId::Forward, Action::BrowserForward.into()),
        ]),
        ..HookMaps::default()
    }));
    let sources = [
        Some(EventDevice {
            vendor_id: Some(0x045e),
            product_name: Some("Microsoft Mouse".into()),
            ..EventDevice::default()
        }),
        Some(EventDevice {
            product_name: Some("Magic Trackpad".into()),
            ..EventDevice::default()
        }),
        None,
    ];
    for source in &sources {
        // Linux/Windows filter attachment upstream and permit unknown senders.
        if source.is_none() && !cfg!(target_os = "macos") {
            continue;
        }
        for id in [ButtonId::Back, ButtonId::Forward] {
            for pressed in [true, false] {
                assert_eq!(
                    handle_button(id, pressed, source.as_ref(), &hooks, &dispatcher, || {
                        Some(417)
                    }),
                    EventDisposition::PassThrough
                );
            }
        }
    }
    assert!(owner.shutdown());
    assert!(matches!(
        events.try_recv(),
        Err(mpsc::TryRecvError::Disconnected)
    ));
}

#[test]
fn scroll_interception_uses_the_button_source_safety_policy_and_skips_trackpads() {
    let logitech = EventDevice {
        vendor_id: Some(openlogi_hook::LOGITECH_VENDOR_ID),
        product_name: Some("Logitech MX Master".to_string()),
        ..EventDevice::default()
    };
    let trackpad = EventDevice {
        product_name: Some("Magic Trackpad".to_string()),
        ..EventDevice::default()
    };

    assert!(scroll_source_may_intercept(false, Some(&logitech)));
    assert!(!scroll_source_may_intercept(true, Some(&logitech)));
    assert!(!scroll_source_may_intercept(false, Some(&trackpad)));
    assert_eq!(
        scroll_source_may_intercept(false, None),
        !cfg!(target_os = "macos"),
        "only macOS requires callback-time device attribution"
    );
}

#[test]
fn long_press_never_passes_through_as_a_native_click() {
    let binding = Binding::LongPress(LongPressBinding::new(
        default_binding(ButtonId::Back),
        Action::MissionControl,
    ));
    assert!(!binding_is_native_click(ButtonId::Back, &binding));
}

#[test]
fn resolve_gesture_click_falls_back_when_click_is_absent() {
    let no_click = BTreeMap::from([(
        ButtonId::Back,
        BTreeMap::from([(GestureDirection::Up, Action::Copy)]),
    )]);
    assert_eq!(
        resolve_gesture_click(&no_click, ButtonId::Back),
        default_binding(ButtonId::Back)
    );

    let empty = BTreeMap::new();
    assert_eq!(
        resolve_gesture_click(&empty, ButtonId::Forward),
        default_binding(ButtonId::Forward)
    );
}

#[test]
fn held_gshift_replaces_a_gesture_button_with_its_shifted_binding() {
    let mut maps = HookMaps {
        selected_device: Some("g502".into()),
        ..HookMaps::default()
    };
    maps.gestures.insert(ButtonId::Back, BTreeMap::new());
    maps.shift_bindings
        .insert(ButtonId::Back, Binding::Single(Action::Copy));

    let (binding, is_gesture) = maps.press_binding(ButtonId::Back);
    assert!(is_gesture && binding.is_none());

    maps.shift_held.insert("g502".into());
    let (binding, is_gesture) = maps.press_binding(ButtonId::Back);
    assert!(!is_gesture);
    assert_eq!(binding, Some(Binding::Single(Action::Copy)));

    // A button with no shifted binding keeps its gestures under G-Shift.
    maps.gestures.insert(ButtonId::Forward, BTreeMap::new());
    assert!(maps.press_binding(ButtonId::Forward).1);
}

/// A Signature M650 L connected over Bluetooth, as evdev reports it (#2158).
fn m650_bluetooth() -> EventDevice {
    EventDevice {
        vendor_id: Some(0x046d),
        product_id: Some(0xb02a),
        product_name: Some("Signature M650 L Mouse".into()),
    }
}

fn m650_route() -> openlogi_hid::DeviceRoute {
    openlogi_hid::DeviceRoute::Direct {
        vendor_id: 0x046d,
        product_id: 0xb02a,
    }
}

fn m650_session(epoch: u64) -> crate::runtime::HidppSessionId {
    crate::runtime::HidppSessionId::with_epoch("m650", epoch)
}

#[test]
fn a_diverted_button_is_owned_only_on_its_own_direct_device() {
    let mut diverted = DivertedButtons::default();
    diverted.record(&m650_session(7), &m650_route(), ButtonId::Back);
    assert!(diverted.owns(&m650_bluetooth(), ButtonId::Back));
    assert!(
        !diverted.owns(&m650_bluetooth(), ButtonId::Forward),
        "only what the session diverted"
    );
    let other_mouse = EventDevice {
        product_id: Some(0xb034),
        ..m650_bluetooth()
    };
    assert!(
        !diverted.owns(&other_mouse, ButtonId::Back),
        "another mouse's Back is a real press"
    );
    assert!(
        !diverted.owns(&EventDevice::default(), ButtonId::Back),
        "an unattributed source is never an echo"
    );
}

#[test]
fn receiver_routes_and_hidpp_only_buttons_are_not_recorded() {
    let mut diverted = DivertedButtons::default();
    let bolt = openlogi_hid::DeviceRoute::Bolt {
        receiver_uid: "C0FFEE".into(),
        slot: 1,
    };
    diverted.record(&m650_session(7), &bolt, ButtonId::Back);
    diverted.record(&m650_session(7), &m650_route(), ButtonId::DpiToggle);
    assert!(
        !diverted.owns(&m650_bluetooth(), ButtonId::Back),
        "a receiver route names no OS input identity"
    );
    assert!(!diverted.owns(&m650_bluetooth(), ButtonId::DpiToggle));
}

#[test]
fn releasing_a_stale_epoch_keeps_its_successors_diversion() {
    let mut diverted = DivertedButtons::default();
    diverted.record(&m650_session(7), &m650_route(), ButtonId::Back);
    diverted.record(&m650_session(8), &m650_route(), ButtonId::Back);
    diverted.release(&m650_session(7));
    assert!(diverted.owns(&m650_bluetooth(), ButtonId::Back));
    diverted.release(&m650_session(8));
    assert!(!diverted.owns(&m650_bluetooth(), ButtonId::Back));
}

/// #2158: Linux 7.3 re-reports a Back the M650's capture session diverted as
/// an evdev press. The session dispatches it, so the hook must drop both
/// edges instead of running the binding a second time.
#[test]
fn an_echo_of_a_hidpp_diverted_press_is_dropped_on_both_edges() {
    use super::super::button::ButtonRuntimeEvent;
    let (dispatcher, mut owner, events) = test_dispatcher();
    let mut maps = HookMaps {
        bindings: BTreeMap::from([(ButtonId::Back, Action::NextTab.into())]),
        ..HookMaps::default()
    };
    maps.diverted_buttons
        .record(&m650_session(7), &m650_route(), ButtonId::Back);
    let hooks = Arc::new(RwLock::new(maps));
    let m650 = m650_bluetooth();
    for pressed in [true, false] {
        assert_eq!(
            handle_button(
                ButtonId::Back,
                pressed,
                Some(&m650),
                &hooks,
                &dispatcher,
                || None
            ),
            EventDisposition::Suppress,
            "pressed {pressed}"
        );
    }
    assert!(
        events.recv_timeout(Duration::from_millis(200)).is_err(),
        "the capture session dispatches this press, not the hook"
    );

    let other_mouse = EventDevice {
        product_id: Some(0xb034),
        ..m650_bluetooth()
    };
    assert_eq!(
        handle_button(
            ButtonId::Back,
            true,
            Some(&other_mouse),
            &hooks,
            &dispatcher,
            || None
        ),
        EventDisposition::Suppress
    );
    let ButtonRuntimeEvent::Started(press) =
        events.recv_timeout(Duration::from_secs(1)).expect("down")
    else {
        panic!("started");
    };
    assert_eq!(press.start_action(), Some(&Action::NextTab));
    assert_eq!(
        handle_button(
            ButtonId::Back,
            false,
            Some(&other_mouse),
            &hooks,
            &dispatcher,
            || None
        ),
        EventDisposition::Suppress
    );
    assert!(matches!(
        events.recv_timeout(Duration::from_secs(1)).expect("up"),
        ButtonRuntimeEvent::Ended { .. }
    ));
    assert!(owner.shutdown());
}

/// A release follows its press: an echo whose session ends mid-press still
/// has its release dropped, rather than a stray native Back release reaching
/// the desktop.
#[test]
fn an_echoed_press_keeps_its_release_after_the_session_ends() {
    let (dispatcher, mut owner, events) = test_dispatcher();
    let mut maps = HookMaps {
        bindings: BTreeMap::from([(ButtonId::Back, Action::NextTab.into())]),
        ..HookMaps::default()
    };
    maps.diverted_buttons
        .record(&m650_session(7), &m650_route(), ButtonId::Back);
    let hooks = Arc::new(RwLock::new(maps));
    let m650 = m650_bluetooth();
    assert_eq!(
        handle_button(
            ButtonId::Back,
            true,
            Some(&m650),
            &hooks,
            &dispatcher,
            || None
        ),
        EventDisposition::Suppress
    );
    hooks
        .write()
        .expect("maps")
        .diverted_buttons
        .release(&m650_session(7));
    assert_eq!(
        handle_button(
            ButtonId::Back,
            false,
            Some(&m650),
            &hooks,
            &dispatcher,
            || None
        ),
        EventDisposition::Suppress
    );
    assert!(
        events.recv_timeout(Duration::from_millis(200)).is_err(),
        "neither edge reached the button runtime"
    );
    assert!(owner.shutdown());
}

fn generic_mouse_source() -> EventDevice {
    EventDevice {
        vendor_id: Some(0x1234),
        product_name: Some("Acme Mouse".into()),
        ..EventDevice::default()
    }
}

fn apple_source() -> EventDevice {
    EventDevice {
        vendor_id: Some(0x05AC),
        product_name: Some("Apple Magic Mouse".into()),
        ..EventDevice::default()
    }
}

/// Maps where MiddleClick is bound in the device table, the generic table, or
/// both, with the generic switch set as given.
fn middle_maps(
    selected_device: Option<&str>,
    generic_enabled: bool,
    device_bound: bool,
    generic_bound: bool,
) -> HookMaps {
    let action: Binding = Action::PreviousDesktop.into();
    HookMaps {
        bindings: if device_bound {
            BTreeMap::from([(ButtonId::MiddleClick, action.clone())])
        } else {
            BTreeMap::new()
        },
        selected_device: selected_device.map(str::to_owned),
        generic_enabled,
        generic_bindings: if generic_bound {
            BTreeMap::from([(ButtonId::MiddleClick, action)])
        } else {
            BTreeMap::new()
        },
        ..HookMaps::default()
    }
}

/// One row of the source-policy table: a source, what is bound, and the
/// expected press disposition with the generic switch off and on.
struct SourceRow {
    name: &'static str,
    device: Option<EventDevice>,
    selected_device: Option<&'static str>,
    device_bound: bool,
    generic_bound: bool,
    off: EventDisposition,
    on: EventDisposition,
}

fn source_rows() -> Vec<SourceRow> {
    use EventDisposition::{PassThrough, Suppress};
    let logitech = EventDevice {
        vendor_id: Some(0x046d),
        product_name: Some("Logitech MX Master 3".into()),
        ..EventDevice::default()
    };
    let trackpad = EventDevice {
        product_name: Some("Apple Internal Keyboard / Trackpad".into()),
        ..EventDevice::default()
    };
    // Without device info, macOS fails closed; elsewhere the Logitech path runs.
    let (no_device_off, no_device_on) = if cfg!(target_os = "macos") {
        (PassThrough, PassThrough)
    } else {
        (Suppress, Suppress)
    };
    vec![
        SourceRow {
            name: "logitech with a selected device",
            device: Some(logitech.clone()),
            selected_device: Some("dev"),
            device_bound: true,
            generic_bound: false,
            off: Suppress,
            on: Suppress,
        },
        SourceRow {
            name: "logitech with no selected device",
            device: Some(logitech),
            selected_device: None,
            device_bound: true,
            generic_bound: false,
            off: Suppress,
            on: PassThrough,
        },
        SourceRow {
            name: "other brand",
            device: Some(generic_mouse_source()),
            selected_device: None,
            device_bound: false,
            generic_bound: true,
            off: PassThrough,
            on: Suppress,
        },
        SourceRow {
            name: "apple pointing device",
            device: Some(apple_source()),
            selected_device: None,
            device_bound: false,
            generic_bound: true,
            off: PassThrough,
            on: PassThrough,
        },
        SourceRow {
            name: "trackpad",
            device: Some(trackpad),
            selected_device: None,
            device_bound: false,
            generic_bound: true,
            off: PassThrough,
            on: PassThrough,
        },
        SourceRow {
            name: "no device info",
            device: None,
            selected_device: None,
            device_bound: true,
            generic_bound: true,
            off: no_device_off,
            on: no_device_on,
        },
    ]
}

/// Every row of the source-policy table, for the switch off and on.
#[test]
fn generic_source_decision_table() {
    for row in source_rows() {
        for (enabled, expected) in [(false, row.off), (true, row.on)] {
            let (dispatcher, _owner, _events) = test_dispatcher();
            let hooks = Arc::new(RwLock::new(middle_maps(
                row.selected_device,
                enabled,
                row.device_bound,
                row.generic_bound,
            )));
            let device = row.device.as_ref();
            let disposition = handle_button(
                ButtonId::MiddleClick,
                true,
                device,
                &hooks,
                &dispatcher,
                || None,
            );
            assert_eq!(
                disposition, expected,
                "{}, generic switch {enabled}",
                row.name
            );
            // Release the press so the next row starts from a clean pair.
            handle_button(
                ButtonId::MiddleClick,
                false,
                device,
                &hooks,
                &dispatcher,
                || None,
            );
        }
    }
}

#[test]
fn generic_middle_single_press_is_suppressed_and_its_release_follows() {
    use super::super::button::ButtonRuntimeEvent;

    let (dispatcher, _owner, events) = test_dispatcher();
    let hooks = Arc::new(RwLock::new(HookMaps {
        generic_enabled: true,
        generic_bindings: BTreeMap::from([(ButtonId::MiddleClick, Action::PreviousDesktop.into())]),
        ..HookMaps::default()
    }));
    let other = generic_mouse_source();
    assert_eq!(
        handle_button(
            ButtonId::MiddleClick,
            true,
            Some(&other),
            &hooks,
            &dispatcher,
            || None
        ),
        EventDisposition::Suppress
    );
    assert!(matches!(
        events.recv_timeout(Duration::from_secs(1)).expect("down"),
        ButtonRuntimeEvent::Started(_)
    ));
    assert_eq!(
        handle_button(
            ButtonId::MiddleClick,
            false,
            Some(&other),
            &hooks,
            &dispatcher,
            || None
        ),
        EventDisposition::Suppress,
        "the release of a suppressed press is suppressed too"
    );
}

#[test]
fn generic_long_press_on_back_is_never_a_native_click() {
    use openlogi_core::binding::LongPressBinding;

    let (dispatcher, _owner, _events) = test_dispatcher();
    let hooks = Arc::new(RwLock::new(HookMaps {
        generic_enabled: true,
        generic_bindings: BTreeMap::from([(
            ButtonId::Back,
            Binding::LongPress(LongPressBinding::new(
                Action::PreviousDesktop,
                Action::NextDesktop,
            )),
        )]),
        ..HookMaps::default()
    }));
    let other = generic_mouse_source();
    assert_eq!(
        handle_button(
            ButtonId::Back,
            true,
            Some(&other),
            &hooks,
            &dispatcher,
            || None
        ),
        EventDisposition::Suppress,
        "a long press needs the runtime to time it, so it is never passed through"
    );
    assert_eq!(
        handle_button(
            ButtonId::Back,
            false,
            Some(&other),
            &hooks,
            &dispatcher,
            || None
        ),
        EventDisposition::Suppress
    );
}

fn chord_maps(chord_bound: bool) -> HookMaps {
    HookMaps {
        generic_enabled: true,
        generic_chords: if chord_bound {
            BTreeMap::from([(MouseChord::LeftRight, Action::PreviousDesktop)])
        } else {
            BTreeMap::new()
        },
        ..HookMaps::default()
    }
}

/// Left then right, in the window: the chord fires once, the right press and
/// its release are swallowed, and the left button passes through untouched.
#[test]
fn left_then_right_fires_once_and_swallows_only_the_second_button() {
    use super::super::button::ButtonRuntimeEvent;

    let (dispatcher, _owner, events) = test_dispatcher();
    let hooks = Arc::new(RwLock::new(chord_maps(true)));
    let other = generic_mouse_source();
    let device = Some(&other);
    let pass = |id, pressed| handle_chord(id, pressed, device, &hooks, &dispatcher, || None);

    assert_eq!(
        pass(ButtonId::LeftClick, true),
        Some(EventDisposition::PassThrough)
    );
    assert_eq!(
        pass(ButtonId::RightClick, true),
        Some(EventDisposition::Suppress)
    );
    assert_eq!(
        pass(ButtonId::RightClick, false),
        Some(EventDisposition::Suppress)
    );
    assert_eq!(
        pass(ButtonId::LeftClick, false),
        Some(EventDisposition::PassThrough)
    );

    let mut started = 0;
    while let Ok(event) = events.recv_timeout(Duration::from_millis(200)) {
        if matches!(event, ButtonRuntimeEvent::Started(_)) {
            started += 1;
        }
    }
    assert_eq!(started, 1, "the chord runs its action exactly once");
}

#[test]
fn a_chord_with_no_binding_swallows_nothing() {
    let (dispatcher, _owner, _events) = test_dispatcher();
    let hooks = Arc::new(RwLock::new(chord_maps(false)));
    let other = generic_mouse_source();
    let device = Some(&other);
    assert_eq!(
        handle_chord(
            ButtonId::LeftClick,
            true,
            device,
            &hooks,
            &dispatcher,
            || None
        ),
        Some(EventDisposition::PassThrough)
    );
    assert_eq!(
        handle_chord(
            ButtonId::RightClick,
            true,
            device,
            &hooks,
            &dispatcher,
            || None
        ),
        Some(EventDisposition::PassThrough)
    );
}

#[test]
fn a_trackpad_never_completes_a_chord() {
    let (dispatcher, _owner, _events) = test_dispatcher();
    let hooks = Arc::new(RwLock::new(chord_maps(true)));
    let trackpad = EventDevice {
        product_name: Some("Apple Internal Keyboard / Trackpad".into()),
        ..EventDevice::default()
    };
    let device = Some(&trackpad);
    handle_chord(
        ButtonId::LeftClick,
        true,
        device,
        &hooks,
        &dispatcher,
        || None,
    );
    assert_eq!(
        handle_chord(
            ButtonId::RightClick,
            true,
            device,
            &hooks,
            &dispatcher,
            || None
        ),
        Some(EventDisposition::PassThrough)
    );
}

#[test]
fn a_non_primary_button_is_not_a_chord_participant() {
    let (dispatcher, _owner, _events) = test_dispatcher();
    let hooks = Arc::new(RwLock::new(chord_maps(true)));
    assert_eq!(
        handle_chord(
            ButtonId::MiddleClick,
            true,
            None,
            &hooks,
            &dispatcher,
            || None
        ),
        None
    );
}

fn key_bindings(trigger: KeyTrigger, action: Action) -> SharedKeyboardBindings {
    Arc::new(RwLock::new(BTreeMap::from([(trigger, action)])))
}

/// A bound key fires its action once: the down, its auto-repeats and its up are
/// suppressed; an unrelated key passes through.
#[test]
fn a_bound_key_fires_once_and_suppresses_its_repeats_and_up() {
    let (dispatcher, _owner, _events) = test_dispatcher();
    let keycode = FunctionKey::F13.keycode();
    let trigger = KeyTrigger {
        keycode,
        modifiers: KeyModifiers::default(),
    };
    let bindings = key_bindings(trigger, Action::PreviousDesktop);
    let (tx, queued) = mpsc::sync_channel(8);
    let key = |keycode, pressed| KeyEvent {
        keycode,
        pressed,
        modifiers: KeyModifiers::default(),
    };
    let run = |event| {
        handle_key(event, &bindings, &tx, &dispatcher, || {
            ActionDispatchTarget::Keyboard
        })
    };

    assert_eq!(run(key(keycode, true)), EventDisposition::Suppress);
    assert_eq!(
        run(key(keycode, true)),
        EventDisposition::Suppress,
        "auto-repeat"
    );
    assert_eq!(
        run(key(keycode, true)),
        EventDisposition::Suppress,
        "auto-repeat"
    );
    assert_eq!(run(key(keycode, false)), EventDisposition::Suppress);
    assert_eq!(
        run(key(FunctionKey::Esc.keycode(), true)),
        EventDisposition::PassThrough,
        "an unbound key passes through"
    );
    assert_eq!(queued.try_iter().count(), 1, "the action fired once");
}

/// A trigger's modifiers must match exactly: the bare key does not fire a
/// binding that requires command.
#[test]
fn a_modified_trigger_does_not_fire_on_the_bare_key() {
    let (dispatcher, _owner, _events) = test_dispatcher();
    let trigger = KeyTrigger {
        keycode: 0x28,
        modifiers: KeyModifiers {
            command: true,
            ..KeyModifiers::default()
        },
    };
    let bindings = key_bindings(trigger, Action::PreviousDesktop);
    let (tx, queued) = mpsc::sync_channel(8);
    let bare = KeyEvent {
        keycode: 0x28,
        pressed: true,
        modifiers: KeyModifiers::default(),
    };
    assert_eq!(
        handle_key(bare, &bindings, &tx, &dispatcher, || {
            ActionDispatchTarget::Keyboard
        }),
        EventDisposition::PassThrough
    );
    assert_eq!(queued.try_iter().count(), 0);
}

/// An app switcher bound to a generic Middle button reaches the switcher path:
/// its press carries the switcher's tunables, not a plain action.
#[test]
fn generic_app_switcher_binding_reaches_the_switcher_path() {
    use super::super::button::ButtonRuntimeEvent;
    use openlogi_core::binding::{AppSwitcherBinding, AppSwitcherParams};

    let (dispatcher, _owner, events) = test_dispatcher();
    let hooks = Arc::new(RwLock::new(HookMaps {
        generic_enabled: true,
        generic_bindings: BTreeMap::from([(
            ButtonId::MiddleClick,
            Binding::AppSwitcher(AppSwitcherBinding::new(AppSwitcherParams::default())),
        )]),
        ..HookMaps::default()
    }));
    let other = generic_mouse_source();
    assert_eq!(
        handle_button(
            ButtonId::MiddleClick,
            true,
            Some(&other),
            &hooks,
            &dispatcher,
            || None
        ),
        EventDisposition::Suppress
    );
    let ButtonRuntimeEvent::Started(press) = events
        .recv_timeout(Duration::from_secs(1))
        .expect("the press starts")
    else {
        panic!("a started press");
    };
    assert!(
        press.app_switcher().is_some(),
        "the press runs the switcher, with its tunables"
    );
}
