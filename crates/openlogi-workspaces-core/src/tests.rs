use bincode::Options as _;
use openlogi_core::config::Config;
use openlogi_core::workspaces::{SnapModifier, WorkspaceSettings};
use uuid::Uuid;

use crate::model::{AppRef, DisplaySpaces, Rect, SpaceInfo, SpaceKind, SpacePlacement};
use crate::profile::{LaunchItem, TitleMatch, WindowOrigin, WindowSnapshot, WorkspaceProfile};

#[test]
fn workspace_settings_defaults_and_toml_round_trip() {
    let cfg = Config::default();
    let ws = &cfg.app_settings.workspaces;
    assert!(ws.is_default());
    assert!(ws.snap.enabled);
    assert_eq!(ws.snap.modifier, SnapModifier::Option);
    assert_eq!(ws.snap.minimum_drag_distance_px, 8);
    assert_eq!(ws.snap.debounce_ms, 50);
    assert_eq!(ws.snap.gap_px, 0);
    assert!(!ws.space_guard.watch_enabled);
    assert!(!ws.virtual_workspaces.enabled);
    assert!(ws.virtual_workspaces.natural_swipe);
    assert_eq!(ws.studio.sidebar_width_px, 240);

    let mut custom = Config::default();
    custom.app_settings.workspaces.snap.gap_px = 12;
    custom.app_settings.workspaces.virtual_workspaces.enabled = true;
    let toml_str = toml::to_string(&custom).expect("serialize config");
    let parsed: Config = toml::from_str(&toml_str).expect("deserialize config");
    assert_eq!(
        parsed.app_settings.workspaces,
        custom.app_settings.workspaces
    );
    assert_ne!(parsed.app_settings.workspaces, WorkspaceSettings::default());
}

#[test]
fn profile_round_trips_through_default_positional_bincode() {
    let mut profile = WorkspaceProfile::new(
        Uuid::from_u128(0x0123_4567_89ab_cdef_0123_4567_89ab_cdef),
        "Work",
        "display-a+display-b",
        1_700_000_000_000,
    );
    profile.windows.push(WindowSnapshot {
        id: Uuid::from_u128(42),
        app: AppRef::new(Some("com.apple.Safari"), "Safari"),
        title: Some("OpenLogi".into()),
        title_match: TitleMatch::Contains("OpenLogi".into()),
        document_path: None,
        index_in_app: 0,
        display_uuid: "DISPLAY-1".into(),
        frame: Rect::new(0.0, 25.0, 1280.0, 775.0),
        relative_frame: Rect::new(0.0, 0.0, 0.5, 1.0),
        placement: SpacePlacement::Desktop { number: 2 },
        is_full_screen: false,
        is_minimized: false,
        z_index: 0,
        restore: true,
        origin: WindowOrigin::Captured,
        zone_name: Some("Left Half".into()),
        stage: None,
        resize_limits: None,
        locked: false,
    });

    let bytes = bincode::DefaultOptions::new()
        .serialize(&profile)
        .expect("bincode serialize");
    let decoded: WorkspaceProfile = bincode::DefaultOptions::new()
        .deserialize(&bytes)
        .expect("bincode deserialize");
    assert_eq!(decoded, profile);
}

#[test]
fn launch_item_clamps_delay_and_timeout() {
    let item = LaunchItem::new(AppRef::new(Some("com.apple.Safari"), "Safari"))
        .with_delay_after(999.0)
        .with_timeout(Some(1.0));
    assert!((item.delay_after_secs() - 60.0).abs() < f64::EPSILON);
    assert_eq!(item.timeout_secs(), Some(5.0));

    let nan_item = LaunchItem::new(AppRef::new(None, "Notes"))
        .with_delay_after(f64::NAN)
        .with_timeout(Some(f64::INFINITY));
    assert!((nan_item.delay_after_secs() - 0.0).abs() < f64::EPSILON);
    assert_eq!(nan_item.timeout_secs(), None);
}

#[test]
fn display_spaces_numbers_only_desktop_spaces() {
    let ds = DisplaySpaces {
        display_identifier: "Main".into(),
        display_name: Some("Built-in".into()),
        current_space_id: 30,
        spaces: vec![
            SpaceInfo {
                id: 10,
                uuid: String::new(),
                kind: SpaceKind::Desktop,
                index: 0,
                is_current: false,
                full_screen_owner_pid: None,
                full_screen_window_ids: Vec::new(),
                owner_app_names: Vec::new(),
            },
            SpaceInfo {
                id: 20,
                uuid: "fs-1".into(),
                kind: SpaceKind::Fullscreen,
                index: 1,
                is_current: false,
                full_screen_owner_pid: Some(123),
                full_screen_window_ids: vec![500],
                owner_app_names: vec!["Safari".into()],
            },
            SpaceInfo {
                id: 30,
                uuid: "desk-2".into(),
                kind: SpaceKind::Desktop,
                index: 2,
                is_current: true,
                full_screen_owner_pid: None,
                full_screen_window_ids: Vec::new(),
                owner_app_names: Vec::new(),
            },
        ],
    };
    assert_eq!(ds.desktop_number(10), Some(1));
    assert_eq!(ds.desktop_number(20), None);
    assert_eq!(ds.desktop_number(30), Some(2));
}

#[test]
fn only_openlogis_own_processes_count_as_openlogi() {
    assert!(AppRef::new(Some("org.openlogi.overlay"), "openlogi-overlay").is_openlogi());
    assert!(AppRef::new(None, "OpenLogi").is_openlogi());
    assert!(!AppRef::new(Some("com.apple.Safari"), "Safari").is_openlogi());
    assert!(
        !AppRef::new(Some("org.openlogistics.app"), "Logistics").is_openlogi(),
        "a lookalike prefix without the dot is someone else's app"
    );
}
