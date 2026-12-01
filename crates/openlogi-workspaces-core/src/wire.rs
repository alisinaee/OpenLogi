//! Positional-bincode-safe wire DTOs shared across `openlogi-ipc`,
//! `openlogi-agent`, `openlogi-desktop`, `openlogi-overlay`, and `openlogi-cli`.

use openlogi_core::binding::KeyCombo;
use openlogi_core::workspaces::{WindowSizePreset, WorkspaceHotkeySlot};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::arrange::ArrangeSuggestion;
use crate::model::{DisplayIdentity, Point, Rect};
use crate::profile::WorkspaceProfileSummary;
use crate::restore::RunProgress;
use crate::shortcut::LaunchShortcutSummary;
use crate::stage_manager::StageGeometry;

/// Overall SkyLight capability health on macOS.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkyLightHealthLevel {
    /// All required SkyLight symbols and classes are available.
    Ok,
    /// Reading Spaces works, but move or per-window Space lookup is degraded.
    Degraded,
    /// SkyLight could not be loaded or Space reads failed; Desktop features are off.
    #[default]
    Unavailable,
}

/// Snapshot of SkyLight bridge health and human-readable fallback explanations.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkyLightHealth {
    /// Operating system version string at probe time.
    pub os_version: String,
    /// Aggregate health status.
    pub overall: SkyLightHealthLevel,
    /// Whether Desktop list and active Space can be read.
    pub can_read_spaces: bool,
    /// Whether windows can be moved across Spaces.
    pub can_move_windows: bool,
    /// Whether per-window Space membership can be read.
    pub can_read_window_spaces: bool,
    /// Missing symbols or classes.
    pub missing: Vec<String>,
    /// User-facing fallback descriptions.
    pub fallbacks: Vec<String>,
}

/// Target of a workspace global hotkey registration.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum WorkspaceHotkeyTarget {
    /// Global workspace or window-management slot.
    Slot(WorkspaceHotkeySlot),
    /// Saved workspace profile UUID.
    Profile(Uuid),
    /// Named window-size preset UUID.
    SizePreset(Uuid),
    /// Saved Launch Shortcut UUID.
    Shortcut(Uuid),
}

/// Which OS window a placement or action targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WindowTarget {
    /// Frontmost non-OpenLogi application window.
    Frontmost,
    /// Window currently under the pointer.
    UnderPointer,
    /// Explicit `(pid, window_id)` window.
    Window {
        /// Process ID.
        pid: i32,
        /// Window ID.
        window_id: u32,
    },
}

/// One global hotkey that failed to register or conflicted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceHotkeyError {
    /// Which slot or profile failed.
    pub target: WorkspaceHotkeyTarget,
    /// The shortcut combination that failed.
    pub combo: KeyCombo,
    /// Human-readable reason.
    pub message: String,
}

/// Live state of the Workspace subsystem published through `observe_workspaces`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceSnapshot {
    /// Whether macOS Accessibility permission is granted to `openlogi-agent`.
    pub accessibility_granted: bool,
    /// Current SkyLight bridge health.
    pub skylight: SkyLightHealth,
    /// Monotonic revision bumped whenever saved profiles/layouts/rules change.
    pub data_revision: u64,
    /// Compact summaries of all saved profiles.
    pub profiles: Vec<WorkspaceProfileSummary>,
    /// Live progress when a profile restore is currently running.
    pub active_run: Option<RunProgress>,
    /// Last profile UUID that completed a restore in this session.
    pub last_restored_profile: Option<Uuid>,
    /// Currently active virtual workspace index (when virtual workspaces are enabled).
    pub active_virtual_workspace: Option<u32>,
    /// Connected displays in global top-left coordinates.
    pub live_displays: Vec<DisplayIdentity>,
    /// Global hotkey registration or conflict errors.
    pub hotkey_errors: Vec<WorkspaceHotkeyError>,
    /// Stage Manager state & reserved strip geometry per display.
    #[serde(default)]
    pub stage: Vec<StageGeometry>,
    /// Compact summaries of all saved Launch Shortcuts.
    #[serde(default)]
    pub shortcuts: Vec<LaunchShortcutSummary>,
}

/// Selector union used by selective workspace capture.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptureSelector {
    /// Include windows belonging to this bundle ID or app name.
    App(String),
    /// Include windows on this 1-based Desktop number.
    Desktop(u32),
    /// Include windows on this monitor UUID / name.
    Monitor(String),
    /// Include native full-screen windows.
    FullScreen,
    /// Include minimized windows.
    Minimized,
}

/// Per-window status returned by `workspace_live_compare` / `workspace_profile_verify`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WindowCompareStatus {
    /// Matched live window sits within tolerance of its saved frame and Space.
    Matched,
    /// Matched live window drifted in position or size.
    Moved,
    /// No live window matched this snapshot.
    Missing,
    /// Target Desktop does not exist on the live display.
    MissingDesktop,
}

/// One window entry in a [`WorkspaceCompareReport`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowCompareEntry {
    /// Saved window snapshot ID.
    pub snapshot_id: Uuid,
    /// Matched live window ID, if any.
    pub live_window_id: Option<u32>,
    /// Computed status badge.
    pub status: WindowCompareStatus,
    /// Current live frame, if matched.
    pub live_frame: Option<Rect>,
    /// Short explanation of drift or mismatch.
    pub detail: Option<String>,
}

/// Result of comparing a saved profile against live windows (read-only).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceCompareReport {
    /// Compared profile ID.
    pub profile_id: Uuid,
    /// Per-window comparison statuses.
    pub windows: Vec<WindowCompareEntry>,
    /// True when every restored window matched within tolerance.
    pub all_matched: bool,
}

/// Typed error returned by workspace RPCs and CLI operations.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkspaceError {
    /// Feature is not implemented on this host OS.
    UnsupportedPlatform,
    /// macOS Accessibility permission is required.
    PermissionDenied,
    /// Requested profile, layout, or rule was not found.
    NotFound(String),
    /// Another profile restore is already executing.
    RunAlreadyInProgress,
    /// Caller passed invalid arguments or scope.
    InvalidInput(String),
    /// Internal runtime or I/O failure.
    Runtime(String),
}

/// One live window move/resize request in global top-left display points.
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LivePlacement {
    /// Owning OS process ID.
    pub pid: i32,
    /// OS `CGWindowID`.
    pub window_id: u32,
    /// Target frame in global top-left coordinates.
    pub frame: Rect,
}

/// Overlay snapshot for the interactive on-screen Arrange HUD.
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArrangeHudState {
    /// Target display UUID.
    pub display_uuid: String,
    /// Target display frame in global top-left coordinates.
    pub display_frame: Rect,
    /// Ranked auto-layout suggestions computed for the active Desktop on that display.
    pub suggestions: Vec<ArrangeSuggestion>,
}

/// Overlay snapshot for the pointer-anchored Quick Window Action Menu.
///
/// Append-only: crosses positional bincode IPC.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowMenuState {
    /// Target OS window captured when the menu opened.
    pub target: WindowTarget,
    /// Screen pointer coordinates where the menu was summoned.
    pub pointer: Point,
    /// Host display UUID.
    pub display_uuid: String,
    /// Host display frame in global top-left coordinates (for positioning).
    pub display_frame: Rect,
    /// Owning application name.
    pub app_name: String,
    /// Optional window title.
    pub window_title: Option<String>,
    /// Whether the target window is currently native full-screen.
    pub is_full_screen: bool,
    /// Whether the target window is currently minimized.
    pub is_minimized: bool,
    /// Connected displays `(uuid, name)`.
    pub displays: Vec<(String, String)>,
    /// Available `WindowSizePreset` buttons marked `show_in_menus`.
    pub size_presets: Vec<WindowSizePreset>,
}
