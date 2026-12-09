//! Non-destructive legacy importer for standalone `WindowsManager` JSON files
//! (`~/Library/Application Support/WindowsManager/`).
//!
//! Mirroring OpenLogi's Maccy importer, all legacy Swift `Codable` JSON quirks
//! (nested `[[x, y], [w, h]]` `CGRect`s, Apple Core Data `2001-01-01` epoch
//! timestamps, tagged `TitleMatch` / `SpacePlacement` enums, SF Symbol icon
//! names, and `"ctrl+opt+cmd+1"` shortcut strings) are isolated strictly here
//! and translated into native OpenLogi types.

use std::str::FromStr as _;

use openlogi_core::binding::{ActionRingIcon, KeyCombo};
use serde::Deserialize;
use thiserror::Error;
use uuid::Uuid;

use crate::model::{AppRef, DisplayIdentity, Rect, Size, SpacePlacement};
use crate::profile::{
    DEFAULT_PROFILE_ICON, LaunchItem, LaunchMode, LaunchPlan, LaunchWait, OtherAppsPolicy,
    PROFILE_SCHEMA_VERSION, ProfileOptions, SavedSpaceKind, SavedStage, SpaceSnapshot, TitleMatch,
    WindowOrigin, WindowResizeLimits, WindowSnapshot, WorkspaceProfile,
};

/// Seconds between Unix epoch (`1970-01-01`) and Apple Core Data reference date (`2001-01-01`).
const APPLE_REFERENCE_EPOCH_OFFSET_SECS: f64 = 978_307_200.0;

/// Failure decoding a legacy `WindowsManager` JSON file.
#[derive(Debug, Error)]
pub enum LegacyImportError {
    /// Input was not valid JSON or did not match the legacy schema.
    #[error("invalid legacy WindowsManager JSON: {0}")]
    Json(#[from] serde_json::Error),
}

/// Summary of one non-destructive import pass from a legacy folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LegacyImportReport {
    /// Number of profiles newly imported.
    pub profiles_imported: u32,
    /// Number of profiles skipped because their UUID already existed.
    pub profiles_skipped: u32,
    /// Profile names whose legacy hotkey collided with an existing OpenLogi
    /// shortcut and was cleared during import.
    pub cleared_hotkey_profiles: Vec<String>,
    /// Non-fatal per-file warnings encountered while reading legacy files.
    pub warnings: Vec<String>,
}

/// Parse one legacy `WindowsManager` `Profiles/<uuid>.json` file into a native
/// [`WorkspaceProfile`].
pub fn parse_legacy_profile_json(bytes: &[u8]) -> Result<WorkspaceProfile, LegacyImportError> {
    let raw: RawLegacyProfile = serde_json::from_slice(bytes)?;
    let created_at_ms = raw.created_at.into_unix_ms();
    let updated_at_ms = raw
        .updated_at
        .map_or(created_at_ms, RawLegacyDate::into_unix_ms);

    let displays = raw
        .displays
        .into_iter()
        .map(RawDisplayIdentity::into_native)
        .collect();

    let spaces = raw
        .spaces
        .into_iter()
        .map(|s| SpaceSnapshot {
            display_uuid: s.display_uuid,
            position: s.position,
            kind: match s.kind.as_str() {
                "desktop" => SavedSpaceKind::Desktop,
                "fullScreen" | "fullscreen" => SavedSpaceKind::FullScreen,
                _ => SavedSpaceKind::Other,
            },
            desktop_number: s.desktop_number,
            full_screen_window_ids: s.full_screen_window_ids,
        })
        .collect();

    let windows = raw
        .windows
        .into_iter()
        .map(RawWindowSnapshot::into_native)
        .collect();

    let options = raw.options.map_or_else(ProfileOptions::default, |o| {
        let hotkey = o.hotkey.as_deref().and_then(parse_legacy_hotkey);
        ProfileOptions {
            launch_missing_apps: o.launch_missing_apps.unwrap_or(true),
            restore_full_screen: o.restore_full_screen.unwrap_or(true),
            restore_spaces: o.restore_spaces.unwrap_or(true),
            restore_space_order: o.restore_space_order.unwrap_or(true),
            other_apps: match o.other_apps.as_deref() {
                Some("hide") => OtherAppsPolicy::Hide,
                Some("quit") => OtherAppsPolicy::Quit,
                _ => OtherAppsPolicy::Leave,
            },
            hotkey,
            add_missing_desktops: o.add_missing_desktops.unwrap_or(false),
            restore_minimized: false,
            stage_manager: crate::profile::StageManagerMode::AllStages,
            show_in_switcher: true,
            show_in_menu_bar: true,
            default_scope: crate::profile::DefaultRestoreScope::AllDisplays,
        }
    });

    let launch_plan = raw.launch_plan.map(|lp| LaunchPlan {
        mode: match lp.mode.as_deref() {
            Some("parallel") => LaunchMode::Parallel,
            _ => LaunchMode::Sequential,
        },
        items: lp
            .items
            .into_iter()
            .map(|item| {
                let mut native = LaunchItem::new(item.app.into_native())
                    .with_delay_after(item.delay_after.unwrap_or(0.0))
                    .with_timeout(item.timeout);
                native.enabled = item.enabled.unwrap_or(true);
                native.wait = match item.wait.as_deref() {
                    Some("appReady") => LaunchWait::AppReady,
                    _ => LaunchWait::Windows,
                };
                native.activates = item.activates.unwrap_or(false);
                native.without_windows = item.without_windows.unwrap_or(false);
                native
            })
            .collect(),
    });

    Ok(WorkspaceProfile {
        schema_version: PROFILE_SCHEMA_VERSION,
        id: raw.id,
        name: raw.name,
        icon: raw
            .icon
            .as_deref()
            .map_or(DEFAULT_PROFILE_ICON, map_sf_symbol_to_icon),
        created_at_ms,
        updated_at_ms,
        monitor_set_key: raw.monitor_set_key,
        displays,
        spaces,
        windows,
        options,
        notes: raw.notes,
        stage_manager_on: raw.stage_manager_on,
        launch_plan,
        workflows: Vec::new(),
        editor: crate::profile::ProfileEditorSettings::default(),
    })
}

/// Map a legacy macOS SF Symbol name to a native OpenLogi [`ActionRingIcon`].
#[must_use]
pub fn map_sf_symbol_to_icon(symbol: &str) -> ActionRingIcon {
    match symbol {
        "display" | "display.2" | "macbook" | "laptopcomputer" => ActionRingIcon::Monitor,
        "square.grid.2x2" | "square.grid.3x3" => ActionRingIcon::Grid,
        "app.badge" | "apps.iphone" => ActionRingIcon::Applications,
        "keyboard" => ActionRingIcon::Keyboard,
        "play.fill" | "play.circle" => ActionRingIcon::Play,
        "magnifyingglass" => ActionRingIcon::Search,
        "lock" | "lock.fill" => ActionRingIcon::Lock,
        _ => DEFAULT_PROFILE_ICON,
    }
}

/// Parse a legacy lowercase shortcut string (e.g. `"ctrl+opt+cmd+1"` or
/// `"ctrl+opt+right"`) into OpenLogi's native [`KeyCombo`]. Modifier names
/// pass through to [`KeyCombo`]'s parser, which owns them; only the legacy
/// `opt` spelling and the lowercase key names are translated here.
#[must_use]
pub fn parse_legacy_hotkey(raw: &str) -> Option<KeyCombo> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = trimmed
        .split('+')
        .map(|part| match part.trim().to_ascii_lowercase().as_str() {
            "opt" => "Alt".to_owned(),
            "return" | "enter" => "Enter".to_owned(),
            "esc" | "escape" => "Escape".to_owned(),
            "left" => "Left".to_owned(),
            "right" => "Right".to_owned(),
            "up" => "Up".to_owned(),
            "down" => "Down".to_owned(),
            "space" => "Space".to_owned(),
            "tab" => "Tab".to_owned(),
            other => other.to_ascii_uppercase(),
        })
        .collect::<Vec<_>>()
        .join("+");
    KeyCombo::from_str(&normalized).ok()
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawLegacyRect {
    SwiftArray([[f64; 2]; 2]),
    OriginSize {
        origin: RawPoint,
        size: RawSize,
    },
    Flat {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    },
}

impl RawLegacyRect {
    const fn into_native(self) -> Rect {
        match self {
            Self::SwiftArray([[x, y], [w, h]]) => Rect::new(x, y, w, h),
            Self::OriginSize { origin, size } => {
                Rect::new(origin.x, origin.y, size.width, size.height)
            }
            Self::Flat {
                x,
                y,
                width,
                height,
            } => Rect::new(x, y, width, height),
        }
    }
}

#[derive(Deserialize)]
struct RawPoint {
    x: f64,
    y: f64,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawLegacySize {
    SwiftArray([f64; 2]),
    Struct(RawSize),
}

impl RawLegacySize {
    const fn into_native(self) -> Size {
        match self {
            Self::SwiftArray([w, h]) => Size::new(w, h),
            Self::Struct(s) => Size::new(s.width, s.height),
        }
    }
}

#[derive(Deserialize)]
struct RawSize {
    width: f64,
    height: f64,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawLegacyDate {
    AppleSeconds(f64),
    IsoString(String),
}

impl RawLegacyDate {
    fn into_unix_ms(self) -> i64 {
        match self {
            Self::AppleSeconds(secs) => {
                let unix_secs = secs + APPLE_REFERENCE_EPOCH_OFFSET_SECS;
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "timestamps in milliseconds fit comfortably inside i64"
                )]
                let ms = (unix_secs * 1000.0).round() as i64;
                ms
            }
            Self::IsoString(raw) => parse_iso8601_unix_ms(&raw).unwrap_or(0),
        }
    }
}

fn parse_iso8601_unix_ms(raw: &str) -> Option<i64> {
    let trimmed = raw.trim().strip_suffix('Z')?;
    let (date, time) = trimmed.split_once('T')?;
    let mut d = date.split('-');
    let year: i64 = d.next()?.parse().ok()?;
    let month: i64 = d.next()?.parse().ok()?;
    let day: i64 = d.next()?.parse().ok()?;
    let mut t = time.split(':');
    let hour: i64 = t.next()?.parse().ok()?;
    let min: i64 = t.next()?.parse().ok()?;
    let sec_str = t.next()?;
    let sec: i64 = sec_str.split('.').next()?.parse().ok()?;
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 86_400) + hour * 3_600 + min * 60 + sec) * 1000)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawDisplayIdentity {
    uuid: String,
    name: String,
    #[serde(default, rename = "vendorID")]
    vendor_id: u32,
    #[serde(default, rename = "modelID")]
    model_id: u32,
    #[serde(default)]
    serial: u32,
    frame: RawLegacyRect,
    visible_frame: RawLegacyRect,
    #[serde(default)]
    is_main: bool,
    #[serde(default)]
    is_built_in: bool,
    #[serde(default = "default_scale")]
    scale: f64,
}

const fn default_scale() -> f64 {
    2.0
}

impl RawDisplayIdentity {
    fn into_native(self) -> DisplayIdentity {
        DisplayIdentity {
            uuid: self.uuid,
            name: self.name,
            vendor_id: self.vendor_id,
            model_id: self.model_id,
            serial: self.serial,
            frame: self.frame.into_native(),
            visible_frame: self.visible_frame.into_native(),
            is_main: self.is_main,
            is_built_in: self.is_built_in,
            scale: self.scale,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawAppRef {
    #[serde(default, rename = "bundleID")]
    bundle_id: Option<String>,
    name: String,
    #[serde(default)]
    path: Option<String>,
}

impl RawAppRef {
    fn into_native(self) -> AppRef {
        AppRef {
            bundle_id: self.bundle_id,
            name: self.name,
            path: self.path,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawSpaceSnapshot {
    #[serde(rename = "displayUUID")]
    display_uuid: String,
    position: u32,
    kind: String,
    #[serde(default)]
    desktop_number: Option<u32>,
    #[serde(default, rename = "fullScreenWindowIDs")]
    full_screen_window_ids: Vec<Uuid>,
}

#[derive(Deserialize)]
struct RawTitleMatch {
    kind: String,
    #[serde(default)]
    value: Option<String>,
}

impl RawTitleMatch {
    fn into_native(self) -> TitleMatch {
        match (self.kind.as_str(), self.value) {
            ("exact", Some(v)) => TitleMatch::Exact(v),
            ("contains", Some(v)) => TitleMatch::Contains(v),
            ("regex", Some(v)) => TitleMatch::Regex(v),
            _ => TitleMatch::Any,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum RawSpacePlacement {
    Desktop { number: u32 },
    FullScreen { position: u32 },
    AllDesktops {},
    Unknown {},
}

impl RawSpacePlacement {
    const fn into_native(self) -> SpacePlacement {
        match self {
            Self::Desktop { number } => SpacePlacement::Desktop { number },
            Self::FullScreen { position } => SpacePlacement::FullScreen { position },
            Self::AllDesktops {} => SpacePlacement::AllDesktops,
            Self::Unknown {} => SpacePlacement::Unknown,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawSavedStage {
    group: u32,
    is_active: bool,
    is_heuristic: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawResizeLimits {
    #[serde(default)]
    min_size: Option<RawLegacySize>,
    #[serde(default)]
    max_size: Option<RawLegacySize>,
    #[serde(default)]
    fixed_size: bool,
    #[serde(default)]
    probed: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawWindowSnapshot {
    id: Uuid,
    app: RawAppRef,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    title_match: Option<RawTitleMatch>,
    #[serde(default)]
    document_path: Option<String>,
    #[serde(default)]
    index_in_app: u32,
    #[serde(rename = "displayUUID")]
    display_uuid: String,
    frame: RawLegacyRect,
    relative_frame: RawLegacyRect,
    placement: RawSpacePlacement,
    #[serde(default)]
    is_full_screen: bool,
    #[serde(default)]
    is_minimized: bool,
    #[serde(default)]
    z_index: u32,
    #[serde(default = "default_true")]
    restore: bool,
    #[serde(default)]
    origin: Option<String>,
    #[serde(default)]
    zone_name: Option<String>,
    #[serde(default)]
    stage: Option<RawSavedStage>,
    #[serde(default)]
    resize_limits: Option<RawResizeLimits>,
}

const fn default_true() -> bool {
    true
}

impl RawWindowSnapshot {
    fn into_native(self) -> WindowSnapshot {
        WindowSnapshot {
            id: self.id,
            app: self.app.into_native(),
            title: self.title,
            title_match: self
                .title_match
                .map_or(TitleMatch::Any, RawTitleMatch::into_native),
            document_path: self.document_path,
            index_in_app: self.index_in_app,
            display_uuid: self.display_uuid,
            frame: self.frame.into_native(),
            relative_frame: self.relative_frame.into_native(),
            placement: self.placement.into_native(),
            is_full_screen: self.is_full_screen,
            is_minimized: self.is_minimized,
            z_index: self.z_index,
            restore: self.restore,
            origin: match self.origin.as_deref() {
                Some("planned") => WindowOrigin::Planned,
                _ => WindowOrigin::Captured,
            },
            zone_name: self.zone_name,
            stage: self.stage.map(|s| SavedStage {
                group: s.group,
                is_active: s.is_active,
                is_heuristic: s.is_heuristic,
            }),
            resize_limits: self.resize_limits.map(|l| WindowResizeLimits {
                min_size: l.min_size.map(RawLegacySize::into_native),
                max_size: l.max_size.map(RawLegacySize::into_native),
                fixed_size: l.fixed_size,
                probed: l.probed,
            }),
            locked: false,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawProfileOptions {
    #[serde(default)]
    launch_missing_apps: Option<bool>,
    #[serde(default)]
    restore_full_screen: Option<bool>,
    #[serde(default)]
    restore_spaces: Option<bool>,
    #[serde(default)]
    restore_space_order: Option<bool>,
    #[serde(default)]
    other_apps: Option<String>,
    #[serde(default)]
    hotkey: Option<String>,
    #[serde(default)]
    add_missing_desktops: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawLaunchItem {
    app: RawAppRef,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    wait: Option<String>,
    #[serde(default)]
    delay_after: Option<f64>,
    #[serde(default)]
    timeout: Option<f64>,
    #[serde(default)]
    activates: Option<bool>,
    #[serde(default)]
    without_windows: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawLaunchPlan {
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    items: Vec<RawLaunchItem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawLegacyProfile {
    id: Uuid,
    name: String,
    #[serde(default)]
    icon: Option<String>,
    created_at: RawLegacyDate,
    #[serde(default)]
    updated_at: Option<RawLegacyDate>,
    monitor_set_key: String,
    #[serde(default)]
    displays: Vec<RawDisplayIdentity>,
    #[serde(default)]
    spaces: Vec<RawSpaceSnapshot>,
    #[serde(default)]
    windows: Vec<RawWindowSnapshot>,
    #[serde(default)]
    options: Option<RawProfileOptions>,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    stage_manager_on: Option<bool>,
    #[serde(default)]
    launch_plan: Option<RawLaunchPlan>,
}

#[cfg(test)]
mod tests {
    use openlogi_core::binding::ActionRingIcon;

    use super::{parse_legacy_hotkey, parse_legacy_profile_json};
    use crate::model::{Rect, SpacePlacement};
    use crate::profile::{OtherAppsPolicy, TitleMatch, WindowOrigin};

    #[test]
    fn parses_swift_codable_profile_fixture() {
        let json = br#"{
            "schemaVersion": 1,
            "id": "11111111-2222-3333-4444-555555555555",
            "name": "Work Setup",
            "icon": "display.2",
            "createdAt": 750000000.0,
            "updatedAt": 750000100.0,
            "monitorSetKey": "AAA+BBB",
            "displays": [{
                "uuid": "AAA",
                "name": "Studio Display",
                "vendorID": 1552,
                "modelID": 4096,
                "serial": 99,
                "frame": [[0, 0], [2560, 1440]],
                "visibleFrame": [[0, 25], [2560, 1415]],
                "isMain": true,
                "isBuiltIn": false,
                "scale": 2.0
            }],
            "spaces": [{
                "displayUUID": "AAA",
                "position": 0,
                "kind": "desktop",
                "desktopNumber": 1,
                "fullScreenWindowIDs": []
            }],
            "windows": [{
                "id": "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
                "app": { "bundleID": "com.apple.Safari", "name": "Safari" },
                "title": "Docs",
                "titleMatch": { "kind": "contains", "value": "Docs" },
                "indexInApp": 0,
                "displayUUID": "AAA",
                "frame": [[10, 35], [1200, 900]],
                "relativeFrame": [[0.0, 0.0], [0.5, 0.65]],
                "placement": { "desktop": { "number": 1 } },
                "isFullScreen": false,
                "isMinimized": false,
                "zIndex": 0,
                "restore": true,
                "origin": "planned"
            }],
            "options": {
                "launchMissingApps": true,
                "otherApps": "hide",
                "hotkey": "ctrl+opt+cmd+1",
                "addMissingDesktops": true
            }
        }"#;

        let profile = parse_legacy_profile_json(json).expect("decode legacy profile");
        assert_eq!(profile.name, "Work Setup");
        assert_eq!(profile.icon, ActionRingIcon::Monitor);
        assert_eq!(profile.created_at_ms, 1_728_307_200_000);
        assert_eq!(
            profile.displays[0].frame,
            Rect::new(0.0, 0.0, 2560.0, 1440.0)
        );
        assert_eq!(
            profile.windows[0].title_match,
            TitleMatch::Contains("Docs".into())
        );
        assert_eq!(
            profile.windows[0].placement,
            SpacePlacement::Desktop { number: 1 }
        );
        assert_eq!(profile.windows[0].origin, WindowOrigin::Planned);
        assert_eq!(profile.options.other_apps, OtherAppsPolicy::Hide);
        assert!(profile.options.add_missing_desktops);
        assert!(profile.options.hotkey.is_some());
    }

    #[test]
    fn parses_legacy_hotkey_strings() {
        assert!(parse_legacy_hotkey("ctrl+opt+cmd+right").is_some());
        assert!(parse_legacy_hotkey("cmd+shift+1").is_some());
        assert!(parse_legacy_hotkey("").is_none());
        assert_eq!(
            parse_legacy_hotkey("control+option+command+1"),
            parse_legacy_hotkey("ctrl+opt+cmd+1"),
        );
    }
}
