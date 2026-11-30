//! Native workspaces and window management configuration and shared vocabulary.
//!
//! Pure data — no I/O, no platform APIs, `wasm32-unknown-unknown`-portable.
//! Every type here avoids `skip_serializing_if`, `untagged`, `flatten`, and
//! internal serde tags so positional bincode IPC frames remain deterministic.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::binding::KeyCombo;

/// Direction for cyclic window sizing (`1/2 → 2/3 → 1/3` along an edge or centered).
///
/// Append-only: crosses positional bincode IPC inside [`crate::binding::Action`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowSizeDirection {
    /// Anchor to the left edge of the display's visible area.
    Left,
    /// Anchor to the right edge of the display's visible area.
    Right,
    /// Anchor to the top edge of the display's visible area.
    Top,
    /// Anchor to the bottom edge of the display's visible area.
    Bottom,
    /// Center within the display's visible area.
    Center,
}

impl WindowSizeDirection {
    /// Every supported sizing direction, in display order.
    pub const ALL: [Self; 5] = [
        Self::Left,
        Self::Right,
        Self::Top,
        Self::Bottom,
        Self::Center,
    ];
}

/// Direction for moving the focused window to another connected display.
///
/// Append-only: crosses positional bincode IPC inside [`crate::binding::Action`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayDirection {
    /// Move to the next display in spatial order (wrapping around).
    Next,
    /// Move to the previous display in spatial order (wrapping around).
    Previous,
}

/// Modifier key held while dragging a window to reveal Snap Zones.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapModifier {
    /// macOS Option / Alt key.
    #[default]
    Option,
    /// Control key.
    Control,
    /// Command / Super key.
    Command,
    /// Shift key.
    Shift,
}

impl SnapModifier {
    /// All supported snap modifiers, in UI selector order.
    pub const ALL: [Self; 4] = [Self::Option, Self::Control, Self::Command, Self::Shift];
}

/// Global hotkey slot owned by the native Workspaces subsystem.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceHotkeySlot {
    /// Switch to the next virtual workspace.
    WorkspaceNext,
    /// Switch to the previous virtual workspace.
    WorkspacePrevious,
    /// Switch directly to 1-based virtual workspace `1..=9`.
    WorkspaceIndex(u8),
    /// Snap the frontmost window to 1-based zone `1..=9` of its display layout.
    SnapZone(u8),
    /// Cycle the frontmost window's size along a direction.
    WindowSize(WindowSizeDirection),
    /// Move the frontmost window to another display.
    MoveDisplay(DisplayDirection),
}

/// Snap-on-drag zone overlay settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SnapSettings {
    /// Whether holding [`Self::modifier`] while dragging shows snap zones.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Modifier key that activates snap zones during a window drag.
    #[serde(default)]
    pub modifier: SnapModifier,
    /// Minimum pointer travel (in points) before a press counts as a drag.
    #[serde(default = "default_min_drag_distance_px")]
    pub minimum_drag_distance_px: u16,
    /// Dwell time (in milliseconds) in a zone before switching highlight.
    #[serde(default = "default_debounce_ms")]
    pub debounce_ms: u16,
    /// Outer/inner gap (in points) between snapped windows.
    #[serde(default)]
    pub gap_px: u16,
}

impl Default for SnapSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            modifier: SnapModifier::Option,
            minimum_drag_distance_px: default_min_drag_distance_px(),
            debounce_ms: default_debounce_ms(),
            gap_px: 0,
        }
    }
}

/// Space Guard drift detection and auto-repair settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SpaceGuardSettings {
    /// Watch macOS Desktop (Space) order for unexpected rearrangement.
    #[serde(default)]
    pub watch_enabled: bool,
    /// Prompt or automatically repair when confirmed Space drift is detected.
    #[serde(default)]
    pub auto_fix: bool,
}

/// Virtual Workspaces (hide / corner-park) preferences.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct VirtualWorkspacesSettings {
    /// Opt-in toggle for Virtual Workspaces (off by default).
    #[serde(default)]
    pub enabled: bool,
    /// Use natural swipe direction on multi-finger trackpad gestures.
    #[serde(default = "default_true")]
    pub natural_swipe: bool,
    /// Automatically switch workspaces when activating an app belonging to another workspace.
    #[serde(default = "default_true")]
    pub follow_app_switch: bool,
}

impl Default for VirtualWorkspacesSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            natural_swipe: true,
            follow_app_switch: true,
        }
    }
}

/// Persisted Workspace Studio layout geometry inside the `Workspaces` tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StudioLayoutSettings {
    /// Whether the left profile sidebar is visible.
    #[serde(default = "default_true")]
    pub sidebar_visible: bool,
    /// Preferred sidebar width in logical pixels (`100..=1000`).
    #[serde(default = "default_sidebar_width_px")]
    pub sidebar_width_px: u16,
    /// Whether the right inspector panel is collapsed.
    #[serde(default)]
    pub inspector_collapsed: bool,
    /// Preferred inspector height (when docked) in logical pixels.
    #[serde(default = "default_inspector_height_px")]
    pub inspector_height_px: u16,
    /// Preferred inspector width in logical pixels.
    #[serde(default = "default_inspector_width_px")]
    pub inspector_width_px: u16,
}

impl Default for StudioLayoutSettings {
    fn default() -> Self {
        Self {
            sidebar_visible: true,
            sidebar_width_px: default_sidebar_width_px(),
            inspector_collapsed: false,
            inspector_height_px: default_inspector_height_px(),
            inspector_width_px: default_inspector_width_px(),
        }
    }
}

/// Diagnostics and debug harness switches for Workspaces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WorkspaceDebugSettings {
    /// Expose the live Workspace Debug scenario runner in Settings → Diagnostics.
    #[serde(default)]
    pub debug_mode: bool,
    /// Write verbose workspace engine diagnostics to disk.
    #[serde(default)]
    pub debug_log_enabled: bool,
}

/// One explicit monitor-set → profile mapping for Auto Profile.
///
/// Owned here because it is persisted in `config.toml`; `openlogi-workspaces-core`
/// re-exports it for its decision rules.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoProfileMapping {
    /// Canonical monitor-set key (`monitor_set_key` in `openlogi-workspaces-core`).
    pub monitor_set_key: String,
    /// Saved profile restored when this monitor set is active.
    pub profile_id: Uuid,
}

/// Auto Profile: restore a saved profile when the connected monitor set changes.
#[expect(
    clippy::struct_excessive_bools,
    reason = "auto-profile config carries independent master and trigger switches"
)]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoProfileConfig {
    /// Master enable switch.
    #[serde(default)]
    pub enabled: bool,
    /// Trigger on display connect/disconnect.
    #[serde(default)]
    pub on_monitor_change: bool,
    /// Trigger on wake from sleep (not wired yet).
    #[serde(default)]
    pub on_wake: bool,
    /// Trigger on screen unlock (not wired yet).
    #[serde(default)]
    pub on_unlock: bool,
    /// Seconds a changed monitor set must stay stable before Auto Profile fires.
    #[serde(default)]
    pub delay_seconds: u16,
    /// Minimum seconds between two automatic restores.
    #[serde(default)]
    pub cooldown_seconds: u16,
    /// Explicit monitor-set → profile mappings.
    #[serde(default)]
    pub mappings: Vec<AutoProfileMapping>,
}

/// Target Desktop for a [`PinRule`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PinTarget {
    /// Pin to 1-based Desktop `number` on `display_uuid` (main display when `None`).
    Desktop {
        /// Optional display UUID.
        display_uuid: Option<String>,
        /// 1-based Desktop number.
        number: u32,
    },
    /// Assign to all Desktops.
    AllDesktops,
}

/// Automatic Space-pinning rule for newly seen windows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinRule {
    /// Stable rule UUID.
    pub id: Uuid,
    /// Target bundle ID (case-insensitive).
    pub bundle_id: String,
    /// Optional case-insensitive title substring filter.
    pub title_contains: Option<String>,
    /// Target Desktop placement.
    pub target: PinTarget,
    /// Whether this rule is active.
    pub enabled: bool,
}

/// App-wide native Workspaces & Window Management preferences stored in
/// `config.toml` under `[app_settings.workspaces]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSettings {
    /// Option-drag snap overlay settings.
    #[serde(default)]
    pub snap: SnapSettings,
    /// Space order drift watcher settings.
    #[serde(default)]
    pub space_guard: SpaceGuardSettings,
    /// Virtual Workspaces preferences.
    #[serde(default)]
    pub virtual_workspaces: VirtualWorkspacesSettings,
    /// Workspace Studio panel layout preferences.
    #[serde(default)]
    pub studio: StudioLayoutSettings,
    /// Live debug and diagnostic switches.
    #[serde(default)]
    pub debug: WorkspaceDebugSettings,
    /// Global keyboard shortcuts for workspace & window controls.
    #[serde(default)]
    pub hotkeys: BTreeMap<WorkspaceHotkeySlot, KeyCombo>,
    /// Allow profile restore to create missing macOS Desktops via Mission Control (max 8/run).
    #[serde(default)]
    pub add_missing_desktops: bool,
    /// Opt-in AppleScript capture of Safari/Chrome tab URLs during profile capture.
    #[serde(default)]
    pub capture_browser_tabs: bool,
    /// Show a dedicated Workspaces page inside the App Switcher overlay.
    #[serde(default = "default_true")]
    pub switcher_page: bool,
    /// Auto Profile: restore a saved profile when the monitor set changes.
    #[serde(default)]
    pub auto_profile: AutoProfileConfig,
    /// Automatic Space-pinning rules for newly opened windows.
    #[serde(default)]
    pub pins: Vec<PinRule>,
}

impl Default for WorkspaceSettings {
    fn default() -> Self {
        Self {
            snap: SnapSettings::default(),
            space_guard: SpaceGuardSettings::default(),
            virtual_workspaces: VirtualWorkspacesSettings::default(),
            studio: StudioLayoutSettings::default(),
            debug: WorkspaceDebugSettings::default(),
            hotkeys: BTreeMap::new(),
            add_missing_desktops: false,
            capture_browser_tabs: false,
            switcher_page: true,
            auto_profile: AutoProfileConfig::default(),
            pins: Vec::new(),
        }
    }
}

impl WorkspaceSettings {
    /// Returns `true` when every setting equals its default value (used to keep
    /// `config.toml` clean until the user customizes a setting).
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

const fn default_true() -> bool {
    true
}

const fn default_min_drag_distance_px() -> u16 {
    8
}

const fn default_debounce_ms() -> u16 {
    50
}

const fn default_sidebar_width_px() -> u16 {
    240
}

const fn default_inspector_height_px() -> u16 {
    150
}

const fn default_inspector_width_px() -> u16 {
    260
}
