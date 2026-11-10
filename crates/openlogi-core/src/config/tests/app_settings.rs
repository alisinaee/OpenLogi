//! The `[app]` block: defaults, opt-ins, scale, gallery layout and asset source.

use super::*;
use crate::config::DesktopSwitcherSize;
use crate::update_feed::UpdateChannel;

#[test]
fn mouse_profile_target_defaults_for_old_configs_and_roundtrips() {
    for body in [
        "schema_version = 7\n",
        "schema_version = 7\n[app_settings]\nlaunch_at_login = false\n",
    ] {
        let parsed: Config = toml::from_str(body).expect("config predating mouse profile target");
        assert_eq!(
            parsed.app_settings.mouse_profile_target,
            MouseProfileTarget::Pointer
        );
    }
    assert_eq!(
        AppSettings::default().mouse_profile_target,
        MouseProfileTarget::Pointer
    );

    for (target, spelling) in [
        (MouseProfileTarget::Pointer, "pointer"),
        (MouseProfileTarget::Focused, "focused"),
    ] {
        let mut cfg = Config::default();
        cfg.app_settings.launch_at_login = false;
        cfg.app_settings.mouse_profile_target = target;
        let body = toml::to_string_pretty(&cfg).expect("serialize");
        assert!(body.contains(&format!("mouse_profile_target = \"{spelling}\"")));
        assert_eq!(
            write_and_read(&cfg).app_settings.mouse_profile_target,
            target
        );
    }
}

#[test]
fn app_settings_default_omits_block() {
    let cfg = Config::default();
    let body = toml::to_string_pretty(&cfg).expect("serialize");
    assert!(
        !body.contains("app_settings"),
        "default app_settings should be omitted: {body}"
    );
}

#[test]
fn app_settings_launch_at_login_roundtrips() {
    let mut cfg = Config::default();
    cfg.app_settings.launch_at_login = false;
    let parsed = write_and_read(&cfg);
    assert!(!parsed.app_settings.launch_at_login);
}

#[test]
fn app_settings_smooth_scroll_is_opt_in_and_roundtrips() {
    let default: Config = toml::from_str("schema_version = 5").expect("parse defaults");
    assert!(!default.app_settings.smooth_scroll);

    let mut cfg = Config::default();
    cfg.app_settings.smooth_scroll = true;
    let parsed = write_and_read(&cfg);
    assert!(parsed.app_settings.smooth_scroll);
}

#[test]
fn app_settings_vertical_scroll_sensitivity_defaults_and_roundtrips() {
    let default: Config = toml::from_str("schema_version = 5").expect("parse defaults");
    assert_eq!(
        default.app_settings.vertical_scroll_sensitivity,
        VerticalScrollSensitivity::DEFAULT
    );

    let mut cfg = Config::default();
    cfg.app_settings.vertical_scroll_sensitivity =
        VerticalScrollSensitivity::try_new(7).expect("valid sensitivity");
    let parsed = write_and_read(&cfg);
    assert_eq!(
        parsed.app_settings.vertical_scroll_sensitivity,
        VerticalScrollSensitivity::try_new(7).expect("valid sensitivity")
    );
}

#[test]
fn app_settings_ui_scale_roundtrips() {
    let mut cfg = Config::default();
    cfg.app_settings.ui_scale = UiScale::ExtraLarge;

    let body = toml::to_string_pretty(&cfg).expect("serialize");
    let parsed = write_and_read(&cfg);

    assert!(body.contains("ui_scale = \"extra_large\""));
    assert_eq!(parsed.app_settings.ui_scale, UiScale::ExtraLarge);
}

#[test]
fn config_without_ui_scale_uses_standard_scale() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    fs::write(&path, "schema_version = 4\n").expect("write v4 config");
    let parsed = Config::load_from_path(&path).expect("v4 config should load");

    assert_eq!(parsed.app_settings.ui_scale, UiScale::Normal);
}

#[test]
fn device_view_mode_roundtrips_and_defaults_to_grid() {
    let mut cfg = Config::default();
    cfg.app_settings.device_view_mode = DeviceViewMode::Carousel;

    let body = toml::to_string_pretty(&cfg).expect("serialize");
    let parsed = write_and_read(&cfg);
    let without_preference: Config =
        toml::from_str("schema_version = 4\n").expect("config predating the view preference loads");

    assert!(body.contains("device_view_mode = \"carousel\""));
    assert_eq!(
        parsed.app_settings.device_view_mode,
        DeviceViewMode::Carousel
    );
    assert_eq!(
        without_preference.app_settings.device_view_mode,
        DeviceViewMode::Grid
    );
}

#[test]
fn asset_source_preference_roundtrips() {
    let mut cfg = Config::default();
    cfg.app_settings.asset_source = AssetSourcePreference::OpenLogi;

    let body = toml::to_string_pretty(&cfg).expect("serialize");
    let parsed = write_and_read(&cfg);

    assert!(body.contains("asset_source = \"openlogi\""));
    assert_eq!(
        parsed.app_settings.asset_source,
        AssetSourcePreference::OpenLogi
    );
}

#[test]
fn config_without_asset_source_keeps_automatic_selection() {
    let parsed: Config = toml::from_str(
        r"
            schema_version = 3
            [app_settings]
            auto_download_assets = false
        ",
    )
    .expect("config predating the asset-source setting loads");

    assert_eq!(
        parsed.app_settings.asset_source,
        AssetSourcePreference::Automatic
    );
}

#[test]
fn low_battery_notifications_stay_on_unless_turned_off() {
    assert!(Config::default().app_settings.low_battery_notifications);

    let predating: Config = toml::from_str(
        r"
            schema_version = 8
            [app_settings]
            auto_download_assets = false
        ",
    )
    .expect("config predating the low-battery setting loads");
    assert!(predating.app_settings.low_battery_notifications);

    let mut cfg = Config::default();
    cfg.app_settings.low_battery_notifications = false;
    assert!(!write_and_read(&cfg).app_settings.low_battery_notifications);
}

#[test]
fn lock_key_notifications_stay_on_unless_turned_off() {
    assert!(Config::default().app_settings.lock_key_notifications);

    let predating: Config = toml::from_str(
        r"
            schema_version = 8
            [app_settings]
            low_battery_notifications = false
        ",
    )
    .expect("config predating the lock-key setting loads");
    assert!(predating.app_settings.lock_key_notifications);

    let mut cfg = Config::default();
    cfg.app_settings.lock_key_notifications = false;
    assert!(!write_and_read(&cfg).app_settings.lock_key_notifications);
}

#[test]
fn desktop_switches_slide_unless_turned_off() {
    assert!(Config::default().app_settings.animate_desktop_switch);

    let predating: Config = toml::from_str(
        r"
            schema_version = 9
            [app_settings]
            lock_key_notifications = false
        ",
    )
    .expect("config predating the desktop-switch setting loads");
    assert!(predating.app_settings.animate_desktop_switch);

    let mut cfg = Config::default();
    cfg.app_settings.animate_desktop_switch = false;
    assert!(!write_and_read(&cfg).app_settings.animate_desktop_switch);
}

#[test]
fn desktop_switcher_size_defaults_medium_and_is_left_out_of_the_file() {
    assert_eq!(
        Config::default().app_settings.desktop_switcher_size,
        DesktopSwitcherSize::Medium
    );
    let predating: Config = toml::from_str(
        r"
            schema_version = 9
            [app_settings]
            show_desktop_switcher = false
        ",
    )
    .expect("config predating the desktop switcher size loads");
    assert_eq!(
        predating.app_settings.desktop_switcher_size,
        DesktopSwitcherSize::Medium
    );

    let mut cfg = Config::default();
    assert!(
        !toml::to_string(&cfg)
            .unwrap()
            .contains("desktop_switcher_size")
    );
    cfg.app_settings.desktop_switcher_size = DesktopSwitcherSize::Large;
    let written = toml::to_string(&cfg).unwrap();
    assert!(
        written.contains("desktop_switcher_size = \"large\""),
        "{written}"
    );
    assert_eq!(
        write_and_read(&cfg).app_settings.desktop_switcher_size,
        DesktopSwitcherSize::Large
    );
}

#[test]
fn desktop_switcher_size_scales_from_small_to_maximum() {
    let scales: Vec<f32> = DesktopSwitcherSize::ALL
        .iter()
        .map(|size| size.scale())
        .collect();
    assert_eq!(scales, [0.8, 1.0, 1.3, 1.6, 2.0]);
}

#[test]
fn a_config_without_an_update_channel_writes_back_unchanged() {
    let mut cfg = Config::default();
    cfg.app_settings.check_for_updates = true;
    let body = toml::to_string_pretty(&cfg).expect("serialize");
    assert!(!body.contains("update_channel"), "{body}");

    let parsed: Config = toml::from_str(&body).expect("config predating the channel loads");
    assert_eq!(parsed.app_settings.update_channel, None);
    assert_eq!(toml::to_string_pretty(&parsed).expect("serialize"), body);
}

#[test]
fn a_picked_update_channel_roundtrips() {
    for (channel, spelling) in [
        (UpdateChannel::Stable, "stable"),
        (UpdateChannel::Beta, "beta"),
    ] {
        let mut cfg = Config::default();
        cfg.app_settings.update_channel = Some(channel);
        let body = toml::to_string_pretty(&cfg).expect("serialize");
        assert!(
            body.contains(&format!("update_channel = \"{spelling}\"")),
            "{body}"
        );
        assert_eq!(
            write_and_read(&cfg).app_settings.update_channel,
            Some(channel)
        );
    }
}

#[test]
fn an_unknown_update_channel_is_rejected() {
    let error = toml::from_str::<Config>(
        r#"
            schema_version = 9
            [app_settings]
            update_channel = "nightly"
        "#,
    )
    .expect_err("an unknown channel must not load as another one");
    assert!(error.to_string().contains("nightly"), "{error}");
}

#[test]
fn app_switcher_pages_default_empty_and_stay_out_of_the_file() {
    let parsed: Config =
        toml::from_str("schema_version = 9\n[app_settings]\nlaunch_at_login = false\n")
            .expect("config predating switcher pages");
    assert!(parsed.app_settings.app_switcher_pages.is_empty());
    let body = toml::to_string_pretty(&Config::default()).expect("serialize");
    assert!(!body.contains("app_switcher_pages"), "{body}");
}

#[test]
fn app_switcher_pages_roundtrip_in_order() {
    use crate::switcher_layout::{SwitcherLayout, SwitcherPage};
    let mut cfg = Config::default();
    cfg.app_settings.app_switcher_pages = vec![
        SwitcherPage {
            name: "Work".to_owned(),
            layout: SwitcherLayout::default_layout(),
        },
        SwitcherPage {
            name: "Media".to_owned(),
            layout: SwitcherLayout {
                columns: 6,
                ..SwitcherLayout::default_layout()
            },
        },
    ];
    let body = toml::to_string_pretty(&cfg).expect("serialize");
    assert!(body.contains("app_switcher_pages"), "{body}");
    let back = write_and_read(&cfg).app_settings.app_switcher_pages;
    assert_eq!(back, cfg.app_settings.app_switcher_pages);
}

#[test]
fn a_page_with_an_unknown_field_is_rejected() {
    let error = toml::from_str::<Config>(
        r#"
            schema_version = 9
            [[app_settings.app_switcher_pages]]
            name = "Work"
            colour = "red"
        "#,
    );
    assert!(error.is_err(), "unknown page keys must not load silently");
}

#[test]
fn app_switcher_profiles_default_empty_and_stay_out_of_the_file() {
    let parsed: Config =
        toml::from_str("schema_version = 9\n[app_settings]\nlaunch_at_login = false\n")
            .expect("config predating switcher profiles");
    assert!(parsed.app_settings.app_switcher_profiles.is_empty());
    let body = toml::to_string_pretty(&Config::default()).expect("serialize");
    assert!(!body.contains("app_switcher_profiles"), "{body}");
}

#[test]
fn app_switcher_profiles_roundtrip_in_order() {
    use crate::switcher_layout::{SwitcherLayout, SwitcherPage, SwitcherProfile};
    let mut cfg = Config::default();
    cfg.app_settings.app_switcher_profiles = vec![
        SwitcherProfile {
            name: "Work".to_owned(),
            layout: SwitcherLayout::default_layout(),
            pages: vec![SwitcherPage {
                name: "Media".to_owned(),
                layout: SwitcherLayout::default_layout(),
            }],
        },
        SwitcherProfile {
            name: "Play".to_owned(),
            layout: SwitcherLayout {
                columns: 6,
                ..SwitcherLayout::default_layout()
            },
            pages: Vec::new(),
        },
    ];
    let body = toml::to_string_pretty(&cfg).expect("serialize");
    assert!(body.contains("app_switcher_profiles"), "{body}");
    let back = write_and_read(&cfg).app_settings.app_switcher_profiles;
    assert_eq!(back, cfg.app_settings.app_switcher_profiles);
}

#[test]
fn unknown_keys_are_rejected_in_settings_and_profiles() {
    let in_settings = toml::from_str::<Config>(
        "schema_version = 9\n[app_settings]\napp_switcher_profile_typo = []\n",
    );
    assert!(in_settings.is_err(), "unknown settings keys must not load");
    let in_profile = toml::from_str::<Config>(
        r#"
            schema_version = 9
            [[app_settings.app_switcher_profiles]]
            name = "Work"
            colour = "red"
            [app_settings.app_switcher_profiles.layout]
        "#,
    );
    assert!(in_profile.is_err(), "unknown profile keys must not load");
}
