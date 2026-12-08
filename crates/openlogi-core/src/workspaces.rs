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
    /// Open or toggle the Arrange HUD for the display under the pointer.
    ArrangeHud,
    /// Undo the last Live Layout / window arrange change.
    UndoLiveChange,
}

/// 9-point anchor for [`WindowSizeKind::Anchored`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Anchor9 {
    /// Top-left corner.
    TopLeft,
    /// Top center edge.
    Top,
    /// Top-right corner.
    TopRight,
    /// Left center edge.
    Left,
    /// Dead center.
    Center,
    /// Right center edge.
    Right,
    /// Bottom-left corner.
    BottomLeft,
    /// Bottom center edge.
    Bottom,
    /// Bottom-right corner.
    BottomRight,
}

/// Geometry recipe for a [`WindowSizePreset`].
///
/// Append-only: crosses positional bincode IPC inside [`WindowSizePreset`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowSizeKind {
    /// Rectangle in `0..=1000` normalized milli-units of the display's usable frame.
    RelativeRect {
        /// Left offset (`0..=1000`).
        x_milli: u16,
        /// Top offset (`0..=1000`).
        y_milli: u16,
        /// Width (`0..=1000`).
        w_milli: u16,
        /// Height (`0..=1000`).
        h_milli: u16,
    },
    /// Sized in milli-units and anchored to an edge or corner of the usable frame.
    Anchored {
        /// Width (`0..=1000`).
        w_milli: u16,
        /// Height (`0..=1000`).
        h_milli: u16,
        /// Anchor point within the usable frame.
        anchor: Anchor9,
    },
    /// Fill the display's usable frame (respecting outer window gaps).
    Maximize,
    /// Center the window at its current size without resizing (clamped to usable frame).
    CenterKeepSize,
    /// Enter native macOS full-screen (`AXFullScreen = true`).
    NativeFullScreen,
}

/// Named, editable window-size preset shared across menus, Shortcuts, pins, and hotkeys.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowSizePreset {
    /// Stable preset UUID.
    pub id: Uuid,
    /// User-visible title (e.g. `"Left Half"`, `"Reading"`).
    pub title: String,
    /// Geometry recipe.
    pub kind: WindowSizeKind,
    /// Optional target display UUID (`None` applies to active / target display).
    #[serde(default)]
    pub target_display: Option<String>,
    /// Optional global keyboard shortcut.
    #[serde(default)]
    pub hotkey: Option<KeyCombo>,
    /// Show this preset in window context menus and palettes.
    #[serde(default = "default_true")]
    pub show_in_menus: bool,
}

/// Stable UUID for built-in "Left ½" preset.
pub const PRESET_LEFT_HALF_ID: Uuid = Uuid::from_u128(0x4f50_4c47_5753_0001_8000_0000_0000_0001);
/// Stable UUID for built-in "Right ½" preset.
pub const PRESET_RIGHT_HALF_ID: Uuid = Uuid::from_u128(0x4f50_4c47_5753_0001_8000_0000_0000_0002);
/// Stable UUID for built-in "Top ½" preset.
pub const PRESET_TOP_HALF_ID: Uuid = Uuid::from_u128(0x4f50_4c47_5753_0001_8000_0000_0000_0003);
/// Stable UUID for built-in "Bottom ½" preset.
pub const PRESET_BOTTOM_HALF_ID: Uuid = Uuid::from_u128(0x4f50_4c47_5753_0001_8000_0000_0000_0004);
/// Stable UUID for built-in "Left ⅓" preset.
pub const PRESET_LEFT_THIRD_ID: Uuid = Uuid::from_u128(0x4f50_4c47_5753_0001_8000_0000_0000_0005);
/// Stable UUID for built-in "Center ⅓" preset.
pub const PRESET_CENTER_THIRD_ID: Uuid = Uuid::from_u128(0x4f50_4c47_5753_0001_8000_0000_0000_0006);
/// Stable UUID for built-in "Right ⅓" preset.
pub const PRESET_RIGHT_THIRD_ID: Uuid = Uuid::from_u128(0x4f50_4c47_5753_0001_8000_0000_0000_0007);
/// Stable UUID for built-in "Left ⅔" preset.
pub const PRESET_LEFT_TWO_THIRDS_ID: Uuid =
    Uuid::from_u128(0x4f50_4c47_5753_0001_8000_0000_0000_0008);
/// Stable UUID for built-in "Right ⅔" preset.
pub const PRESET_RIGHT_TWO_THIRDS_ID: Uuid =
    Uuid::from_u128(0x4f50_4c47_5753_0001_8000_0000_0000_0009);
/// Stable UUID for built-in "Top Left ¼" preset.
pub const PRESET_TOP_LEFT_QUARTER_ID: Uuid =
    Uuid::from_u128(0x4f50_4c47_5753_0001_8000_0000_0000_000a);
/// Stable UUID for built-in "Top Right ¼" preset.
pub const PRESET_TOP_RIGHT_QUARTER_ID: Uuid =
    Uuid::from_u128(0x4f50_4c47_5753_0001_8000_0000_0000_000b);
/// Stable UUID for built-in "Bottom Left ¼" preset.
pub const PRESET_BOTTOM_LEFT_QUARTER_ID: Uuid =
    Uuid::from_u128(0x4f50_4c47_5753_0001_8000_0000_0000_000c);
/// Stable UUID for built-in "Bottom Right ¼" preset.
pub const PRESET_BOTTOM_RIGHT_QUARTER_ID: Uuid =
    Uuid::from_u128(0x4f50_4c47_5753_0001_8000_0000_0000_000d);
/// Stable UUID for built-in "Maximize" preset.
pub const PRESET_MAXIMIZE_ID: Uuid = Uuid::from_u128(0x4f50_4c47_5753_0001_8000_0000_0000_000e);
/// Stable UUID for built-in "Almost Maximize" (90% centered) preset.
pub const PRESET_ALMOST_MAXIMIZE_ID: Uuid =
    Uuid::from_u128(0x4f50_4c47_5753_0001_8000_0000_0000_000f);
/// Stable UUID for built-in "Center" (keep size) preset.
pub const PRESET_CENTER_ID: Uuid = Uuid::from_u128(0x4f50_4c47_5753_0001_8000_0000_0000_0010);
/// Stable UUID for built-in "Full Screen" preset.
pub const PRESET_FULL_SCREEN_ID: Uuid = Uuid::from_u128(0x4f50_4c47_5753_0001_8000_0000_0000_0011);

/// Default built-in window size presets (used to seed settings and "Reset defaults").
#[must_use]
pub fn default_window_size_presets() -> Vec<WindowSizePreset> {
    let mk = |id: Uuid, title: &str, kind: WindowSizeKind| WindowSizePreset {
        id,
        title: title.to_owned(),
        kind,
        target_display: None,
        hotkey: None,
        show_in_menus: true,
    };
    let rel = |x_milli, y_milli, w_milli, h_milli| WindowSizeKind::RelativeRect {
        x_milli,
        y_milli,
        w_milli,
        h_milli,
    };
    vec![
        mk(PRESET_LEFT_HALF_ID, "Left Half", rel(0, 0, 500, 1000)),
        mk(PRESET_RIGHT_HALF_ID, "Right Half", rel(500, 0, 500, 1000)),
        mk(PRESET_TOP_HALF_ID, "Top Half", rel(0, 0, 1000, 500)),
        mk(PRESET_BOTTOM_HALF_ID, "Bottom Half", rel(0, 500, 1000, 500)),
        mk(PRESET_LEFT_THIRD_ID, "Left Third", rel(0, 0, 333, 1000)),
        mk(
            PRESET_CENTER_THIRD_ID,
            "Center Third",
            rel(333, 0, 334, 1000),
        ),
        mk(PRESET_RIGHT_THIRD_ID, "Right Third", rel(667, 0, 333, 1000)),
        mk(
            PRESET_LEFT_TWO_THIRDS_ID,
            "Left Two-Thirds",
            rel(0, 0, 667, 1000),
        ),
        mk(
            PRESET_RIGHT_TWO_THIRDS_ID,
            "Right Two-Thirds",
            rel(333, 0, 667, 1000),
        ),
        mk(PRESET_TOP_LEFT_QUARTER_ID, "Top Left", rel(0, 0, 500, 500)),
        mk(
            PRESET_TOP_RIGHT_QUARTER_ID,
            "Top Right",
            rel(500, 0, 500, 500),
        ),
        mk(
            PRESET_BOTTOM_LEFT_QUARTER_ID,
            "Bottom Left",
            rel(0, 500, 500, 500),
        ),
        mk(
            PRESET_BOTTOM_RIGHT_QUARTER_ID,
            "Bottom Right",
            rel(500, 500, 500, 500),
        ),
        mk(PRESET_MAXIMIZE_ID, "Maximize", WindowSizeKind::Maximize),
        mk(
            PRESET_ALMOST_MAXIMIZE_ID,
            "Almost Maximize",
            WindowSizeKind::Anchored {
                w_milli: 900,
                h_milli: 900,
                anchor: Anchor9::Center,
            },
        ),
        mk(PRESET_CENTER_ID, "Center", WindowSizeKind::CenterKeepSize),
        mk(
            PRESET_FULL_SCREEN_ID,
            "Full Screen",
            WindowSizeKind::NativeFullScreen,
        ),
    ]
}

/// How a target display is resolved across hardware changes (fall back to Main when missing).
///
/// Append-only: crosses positional bincode IPC inside [`WindowPlacement`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayRole {
    /// The window's current display (or Main if unknown).
    #[default]
    Current,
    /// The display currently containing the pointer.
    UnderPointer,
    /// The primary display.
    Main,
    /// The built-in laptop panel, if present.
    BuiltIn,
    /// 1-based connected display index in spatial left-to-right order.
    Nth(u8),
    /// A specific display identified by UUID with human-readable fallback name.
    Specific {
        /// Display UUID.
        uuid: String,
        /// Cached display name for UI labels.
        name: String,
    },
}

/// Target macOS Desktop (Space) for window placement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopTarget {
    /// Keep the window on whichever Desktop is currently active.
    #[default]
    Current,
    /// Move to 1-based Desktop number on the target display.
    Number(u32),
    /// Assign to all Desktops (`kCGNullWindowID`-style sticky window).
    AllDesktops,
}

/// Target size recipe for a [`WindowPlacement`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SizeTarget {
    /// Resolve from [`WorkspaceSettings::size_presets`] by UUID.
    Preset(Uuid),
    /// Explicit normalized rectangle in `0..=1000` milli-units.
    RelativeRect {
        /// Left offset (`0..=1000`).
        x_milli: u16,
        /// Top offset (`0..=1000`).
        y_milli: u16,
        /// Width (`0..=1000`).
        w_milli: u16,
        /// Height (`0..=1000`).
        h_milli: u16,
    },
    /// Snap into a zone of a saved zone layout (`ZoneLayout` in `openlogi-workspaces-core`).
    Zone {
        /// Saved layout UUID.
        layout: Uuid,
        /// 0-based zone index.
        index: u16,
    },
    /// Span `(x..x+w, y..y+h)` cells on a `cols × rows` grid.
    GridCells {
        /// Grid columns (`1..=64`).
        cols: u16,
        /// Grid rows (`1..=64`).
        rows: u16,
        /// Starting column (`0..cols`).
        x: u16,
        /// Starting row (`0..rows`).
        y: u16,
        /// Column span (`>= 1`).
        w: u16,
        /// Row span (`>= 1`).
        h: u16,
    },
    /// Move display/Desktop while keeping the window's current pixel dimensions.
    KeepCurrent,
}

/// Complete placement specification (display + Desktop + size) used by Shortcuts,
/// pinned switcher setups, and `workspace_window_apply`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WindowPlacement {
    /// Target display role.
    #[serde(default)]
    pub display: DisplayRole,
    /// Target Desktop / Space.
    #[serde(default)]
    pub desktop: DesktopTarget,
    /// Target window size recipe.
    pub size: SizeTarget,
}

/// App-keyed pinned window setup shown at the top of the App Switcher tile context menu.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TilePinnedSetup {
    /// Stable pin UUID.
    pub id: Uuid,
    /// Optional user-chosen label (`None` derives label from `placement`).
    #[serde(default)]
    pub title: Option<String>,
    /// Placement executed when this pin is chosen.
    pub placement: WindowPlacement,
}

/// Auto-layout arrangement family offered by Live mode, the Arrange HUD, and Shortcuts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoLayoutPreset {
    /// Side-by-side equal columns.
    Columns,
    /// Stacked equal horizontal rows.
    Rows,
    /// Balanced 2D grid.
    Grid,
    /// Primary focus column + stacked side column for remaining windows.
    MainAndStack,
    /// Ultrawide center-focus column + side wings.
    CenterFocus,
}

/// Per-monitor canvas grid specification (`1..=64` cells per axis).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GridSpec {
    /// Number of equal columns (`1..=64`).
    #[serde(default = "default_grid_columns")]
    pub columns: u16,
    /// Number of equal rows (`1..=64`).
    #[serde(default = "default_grid_rows")]
    pub rows: u16,
    /// Gap between grid cells in points (`0..=64`).
    #[serde(default = "default_grid_gap_pt")]
    pub gap: u16,
}

impl Default for GridSpec {
    fn default() -> Self {
        Self {
            columns: default_grid_columns(),
            rows: default_grid_rows(),
            gap: default_grid_gap_pt(),
        }
    }
}

impl GridSpec {
    /// Clamp columns and rows into `1..=64` and gap into `0..=64`.
    #[must_use]
    pub const fn clamped(self) -> Self {
        let cols = if self.columns < 1 {
            1
        } else if self.columns > 64 {
            64
        } else {
            self.columns
        };
        let rows = if self.rows < 1 {
            1
        } else if self.rows > 64 {
            64
        } else {
            self.rows
        };
        let gap = if self.gap > 64 { 64 } else { self.gap };
        Self {
            columns: cols,
            rows,
            gap,
        }
    }
}

/// Interactive drag/resize tools persisted globally per monitor and optionally per workspace.
#[expect(
    clippy::struct_excessive_bools,
    reason = "canvas editor toggles (grid, lines, magnet, link, overlap lock, keep inside, zone snap, guides)"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CanvasTools {
    /// Snap moved/resized edges to grid lines.
    #[serde(default = "default_true")]
    pub grid_enabled: bool,
    /// Grid cell counts and cell gap.
    #[serde(default)]
    pub grid: GridSpec,
    /// Draw grid lines on the canvas background.
    #[serde(default = "default_true")]
    pub show_grid_lines: bool,
    /// Snap moved/resized edges to nearby neighbour edges and display center lines.
    #[serde(default = "default_true")]
    pub magnet_enabled: bool,
    /// Magnet capture distance in points (`2..=24`, default `8`).
    #[serde(default = "default_magnet_threshold_pt")]
    pub magnet_threshold_pt: u16,
    /// Resize adjacent neighbour edges together when dragging a shared boundary.
    #[serde(default)]
    pub link_enabled: bool,
    /// Prevent overlapping sibling tiles on the same display and Desktop.
    #[serde(default)]
    pub overlap_lock: bool,
    /// Keep tiles completely inside the display's usable frame.
    #[serde(default = "default_true")]
    pub keep_inside: bool,
    /// Snap tiles to zone rectangles when zones exist.
    #[serde(default = "default_true")]
    pub snap_to_zones: bool,
    /// Show dynamic alignment guides while dragging.
    #[serde(default = "default_true")]
    pub show_guides: bool,
}

impl Default for CanvasTools {
    fn default() -> Self {
        Self {
            grid_enabled: true,
            grid: GridSpec::default(),
            show_grid_lines: true,
            magnet_enabled: true,
            magnet_threshold_pt: default_magnet_threshold_pt(),
            link_enabled: false,
            overlap_lock: false,
            keep_inside: true,
            snap_to_zones: true,
            show_guides: true,
        }
    }
}

/// Global spacing between placed windows and display edges (`0..=64` pt).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WindowGaps {
    /// Gap between adjacent windows in points.
    #[serde(default)]
    pub inner_pt: u16,
    /// Inset from display usable-frame edges in points.
    #[serde(default)]
    pub outer_pt: u16,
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
    /// Global editable list of named window-size presets.
    #[serde(default = "default_window_size_presets")]
    pub size_presets: Vec<WindowSizePreset>,
    /// Per-app pinned window setups, keyed by [`pinned_setup_key`]. Read and
    /// change them through [`pinned_setups`], [`WorkspaceSettings::pin_setup`]
    /// and [`WorkspaceSettings::unpin_setup`], which own the key and the limit.
    #[serde(default)]
    pub app_pinned_setups: BTreeMap<String, Vec<TilePinnedSetup>>,
    /// Fallback Studio canvas tools when a monitor has no per-display entry.
    #[serde(default)]
    pub canvas_defaults: CanvasTools,
    /// Per-monitor default canvas tools (keyed by display UUID).
    #[serde(default)]
    pub monitor_tools: BTreeMap<String, CanvasTools>,
    /// Global inner/outer window placement gaps.
    #[serde(default)]
    pub gaps: WindowGaps,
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
            size_presets: default_window_size_presets(),
            app_pinned_setups: BTreeMap::new(),
            canvas_defaults: CanvasTools::default(),
            monitor_tools: BTreeMap::new(),
            gaps: WindowGaps::default(),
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

    /// Pin `setup` for `app_id`: replace the pin with the same id in place, or
    /// append it while the app has fewer than [`MAX_PINNED_SETUPS`]. Appending
    /// keeps every existing pin on its number key. Returns `false` when the app
    /// is full and nothing changed.
    pub fn pin_setup(&mut self, app_id: &str, setup: TilePinnedSetup) -> bool {
        pin_setup_in(&mut self.app_pinned_setups, app_id, setup)
    }

    /// Remove the pin `setup_id` from `app_id`, dropping the app's entry once
    /// it has no pins left.
    pub fn unpin_setup(&mut self, app_id: &str, setup_id: Uuid) {
        unpin_setup_in(&mut self.app_pinned_setups, app_id, setup_id);
    }
}

/// [`WorkspaceSettings::pin_setup`] on a bare pin map, for a client keeping a
/// copy of it in step with the agent: replace the pin with the same id, keep
/// the one pin of a placement already pinned, or append while there is room.
/// Returns `false` when the app is full and nothing changed.
pub fn pin_setup_in(
    map: &mut BTreeMap<String, Vec<TilePinnedSetup>>,
    app_id: &str,
    setup: TilePinnedSetup,
) -> bool {
    let list = map.entry(pinned_setup_key(app_id)).or_default();
    if let Some(slot) = list.iter_mut().find(|s| s.id == setup.id) {
        *slot = setup;
        return true;
    }
    if list
        .iter()
        .any(|s| same_placement(&s.placement, &setup.placement))
    {
        return true;
    }
    if list.len() >= MAX_PINNED_SETUPS {
        return false;
    }
    list.push(setup);
    true
}

/// [`WorkspaceSettings::unpin_setup`] on a bare pin map.
pub fn unpin_setup_in(
    map: &mut BTreeMap<String, Vec<TilePinnedSetup>>,
    app_id: &str,
    setup_id: Uuid,
) {
    let key = pinned_setup_key(app_id);
    if let Some(list) = map.get_mut(&key) {
        list.retain(|s| s.id != setup_id);
        if list.is_empty() {
            map.remove(&key);
        }
    }
}

/// Whether two placements put a window in the same place. A specific display
/// is the same display by UUID (case-insensitive) whatever name was cached with it.
#[must_use]
pub fn same_placement(a: &WindowPlacement, b: &WindowPlacement) -> bool {
    let same_display = match (&a.display, &b.display) {
        (DisplayRole::Specific { uuid: x, .. }, DisplayRole::Specific { uuid: y, .. }) => {
            x.eq_ignore_ascii_case(y)
        }
        (x, y) => x == y,
    };
    same_display && a.desktop == b.desktop && a.size == b.size
}

/// Most pinned setups one app keeps: one per number key 1–6 in the App Switcher.
pub const MAX_PINNED_SETUPS: usize = 6;

/// Key of `app_id` (the App Switcher's app id) in
/// [`WorkspaceSettings::app_pinned_setups`]. App ids compare case-insensitively.
#[must_use]
pub fn pinned_setup_key(app_id: &str) -> String {
    app_id.to_ascii_lowercase()
}

/// The pinned setups of `app_id` in `map`, in number-key order.
#[must_use]
pub fn pinned_setups<'a>(
    map: &'a BTreeMap<String, Vec<TilePinnedSetup>>,
    app_id: &str,
) -> &'a [TilePinnedSetup] {
    map.get(&pinned_setup_key(app_id))
        .map_or(&[], Vec::as_slice)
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

const fn default_grid_columns() -> u16 {
    12
}

const fn default_grid_rows() -> u16 {
    6
}

const fn default_grid_gap_pt() -> u16 {
    8
}

const fn default_magnet_threshold_pt() -> u16 {
    8
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn default_window_size_presets_have_unique_ids_and_valid_milli_bounds() {
        let presets = default_window_size_presets();
        assert_eq!(presets.len(), 17);
        let ids: BTreeSet<Uuid> = presets.iter().map(|p| p.id).collect();
        assert_eq!(ids.len(), presets.len(), "preset UUIDs must be unique");

        for p in &presets {
            match p.kind {
                WindowSizeKind::RelativeRect {
                    x_milli,
                    y_milli,
                    w_milli,
                    h_milli,
                } => {
                    assert!(x_milli <= 1000 && y_milli <= 1000);
                    assert!(w_milli <= 1000 && h_milli <= 1000);
                    assert!(x_milli + w_milli <= 1000);
                    assert!(y_milli + h_milli <= 1000);
                }
                WindowSizeKind::Anchored {
                    w_milli, h_milli, ..
                } => {
                    assert!(w_milli <= 1000 && h_milli <= 1000);
                }
                WindowSizeKind::Maximize
                | WindowSizeKind::CenterKeepSize
                | WindowSizeKind::NativeFullScreen => {}
            }
        }
    }

    #[test]
    fn workspace_settings_toml_round_trip_with_and_without_new_keys() {
        // Legacy / minimal TOML without new keys gets populated defaults.
        let legacy: WorkspaceSettings =
            toml::from_str("switcher_page = true\n").expect("minimal TOML must parse");
        assert_eq!(legacy.size_presets, default_window_size_presets());
        assert_eq!(legacy.canvas_defaults.grid.columns, 12);
        assert_eq!(legacy.canvas_defaults.grid.rows, 6);
        assert_eq!(legacy.canvas_defaults.magnet_threshold_pt, 8);
        assert_eq!(legacy.gaps, WindowGaps::default());
        assert!(legacy.is_default());

        // Customized round trip preserves new keys.
        let mut custom = WorkspaceSettings {
            gaps: WindowGaps {
                inner_pt: 8,
                outer_pt: 12,
            },
            ..WorkspaceSettings::default()
        };
        custom.canvas_defaults.link_enabled = true;
        custom.canvas_defaults.grid = GridSpec {
            columns: 24,
            rows: 12,
            gap: 4,
        };
        custom.size_presets.push(WindowSizePreset {
            id: Uuid::from_u128(0x99),
            title: "Reading".to_owned(),
            kind: WindowSizeKind::Anchored {
                w_milli: 600,
                h_milli: 900,
                anchor: Anchor9::Center,
            },
            target_display: None,
            hotkey: None,
            show_in_menus: true,
        });
        custom.app_pinned_setups.insert(
            "com.apple.safari".to_owned(),
            vec![TilePinnedSetup {
                id: Uuid::from_u128(0x77),
                title: Some("Full screen on Display 2".to_owned()),
                placement: WindowPlacement {
                    display: DisplayRole::Nth(1),
                    desktop: DesktopTarget::Current,
                    size: SizeTarget::Preset(PRESET_FULL_SCREEN_ID),
                },
            }],
        );
        let encoded = toml::to_string(&custom).expect("serialize");
        let decoded: WorkspaceSettings = toml::from_str(&encoded).expect("deserialize");
        assert_eq!(decoded, custom);
    }

    fn pin(n: u128) -> TilePinnedSetup {
        TilePinnedSetup {
            id: Uuid::from_u128(n),
            title: None,
            placement: WindowPlacement {
                display: DisplayRole::Current,
                desktop: DesktopTarget::Number(u32::try_from(n).expect("small") + 1),
                size: SizeTarget::Preset(PRESET_FULL_SCREEN_ID),
            },
        }
    }

    #[test]
    fn pinning_a_placement_already_pinned_keeps_one_pin() {
        let mut ws = WorkspaceSettings::default();
        assert!(ws.pin_setup("a", pin(1)));
        let mut again = pin(1);
        again.id = Uuid::from_u128(40);
        again.placement.display = DisplayRole::Current;
        assert!(ws.pin_setup("a", again), "a duplicate is not a failure");
        assert_eq!(pinned_setups(&ws.app_pinned_setups, "a").len(), 1);
    }

    #[test]
    fn a_specific_display_matches_by_uuid_whatever_its_cached_name() {
        let on = |uuid: &str, name: &str| WindowPlacement {
            display: DisplayRole::Specific {
                uuid: uuid.to_owned(),
                name: name.to_owned(),
            },
            desktop: DesktopTarget::Current,
            size: SizeTarget::KeepCurrent,
        };
        assert!(same_placement(&on("ab-1", "Old"), &on("AB-1", "New")));
        assert!(!same_placement(&on("ab-1", "X"), &on("ab-2", "X")));
        let mut sized = on("ab-1", "X");
        sized.size = SizeTarget::Preset(PRESET_FULL_SCREEN_ID);
        assert!(!same_placement(&on("ab-1", "X"), &sized));
    }

    #[test]
    fn pins_append_in_key_order_case_insensitively_and_stop_at_the_limit() {
        let mut ws = WorkspaceSettings::default();
        for n in 0..6 {
            assert!(ws.pin_setup("com.Apple.Safari", pin(n)));
        }
        assert!(
            !ws.pin_setup("com.apple.safari", pin(99)),
            "a seventh pin is refused"
        );
        let ids: Vec<u128> = pinned_setups(&ws.app_pinned_setups, "COM.APPLE.SAFARI")
            .iter()
            .map(|p| p.id.as_u128())
            .collect();
        assert_eq!(ids, vec![0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn repinning_an_id_replaces_it_in_place_even_when_full() {
        let mut ws = WorkspaceSettings::default();
        for n in 0..6 {
            ws.pin_setup("a", pin(n));
        }
        let mut changed = pin(2);
        changed.title = Some("Left".to_owned());
        assert!(ws.pin_setup("A", changed.clone()));
        assert_eq!(pinned_setups(&ws.app_pinned_setups, "a")[2], changed);
    }

    #[test]
    fn unpinning_the_last_setup_drops_the_app_entry() {
        let mut ws = WorkspaceSettings::default();
        ws.pin_setup("a", pin(1));
        ws.unpin_setup("A", Uuid::from_u128(7));
        assert_eq!(pinned_setups(&ws.app_pinned_setups, "a").len(), 1);
        ws.unpin_setup("A", Uuid::from_u128(1));
        assert!(ws.app_pinned_setups.is_empty());
        assert!(ws.is_default());
    }
}
