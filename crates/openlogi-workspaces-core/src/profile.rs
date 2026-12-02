//! Workspace profile, window snapshot, launch plan, and workflow attachment
//! data models.
//!
//! All types here are positional-bincode-safe (no `skip_serializing_if`,
//! `untagged`, `flatten`, or internal tags) and `wasm32-unknown-unknown`-portable.

use std::collections::BTreeMap;

use openlogi_core::binding::{ActionRingIcon, KeyCombo, WorkflowStep};
use openlogi_core::workspaces::{CanvasTools, WindowGaps};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::model::{AppRef, DisplayIdentity, Rect, Size, SpaceKind, SpacePlacement};

/// Current on-disk schema version for [`WorkspaceProfile`].
pub const PROFILE_SCHEMA_VERSION: u32 = 2;

const fn default_true() -> bool {
    true
}

/// Default icon used for newly created workspace profiles.
pub const DEFAULT_PROFILE_ICON: ActionRingIcon = ActionRingIcon::Layers;

/// Persisted Space kind inside a [`SpaceSnapshot`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SavedSpaceKind {
    /// Normal Desktop.
    Desktop,
    /// Native full-screen or Split View Space.
    FullScreen,
    /// Any other system Space.
    Other,
}

impl From<SpaceKind> for SavedSpaceKind {
    fn from(kind: SpaceKind) -> Self {
        match kind {
            SpaceKind::Desktop => Self::Desktop,
            SpaceKind::Fullscreen => Self::FullScreen,
            SpaceKind::Other(_) => Self::Other,
        }
    }
}

/// One Space of one display saved in a [`WorkspaceProfile`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SpaceSnapshot {
    /// [`DisplayIdentity::uuid`] of the display this Space belongs to.
    pub display_uuid: String,
    /// 0-based position in Mission Control order on that display.
    pub position: u32,
    /// Desktop, full-screen, or other Space.
    pub kind: SavedSpaceKind,
    /// 1-based "Desktop N" number when `kind == SavedSpaceKind::Desktop`.
    pub desktop_number: Option<u32>,
    /// [`WindowSnapshot::id`] of the window(s) owning a full-screen / Split View Space.
    pub full_screen_window_ids: Vec<Uuid>,
}

impl SpaceSnapshot {
    /// Whether this Space holds more than one full-screen window (Split View).
    #[must_use]
    pub fn is_split_view(&self) -> bool {
        self.kind == SavedSpaceKind::FullScreen && self.full_screen_window_ids.len() > 1
    }
}

/// How a saved window title is compared with a live window title on restore.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TitleMatch {
    /// Ignore window titles during matching.
    #[default]
    Any,
    /// Exact title equality.
    Exact(String),
    /// Case-insensitive substring match.
    Contains(String),
    /// Regular expression match.
    Regex(String),
}

/// Provenance of a [`WindowSnapshot`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WindowOrigin {
    /// Recorded from a live workspace capture.
    #[default]
    Captured,
    /// Placed manually in Workspace Studio.
    Planned,
}

/// Best-effort Stage Manager classification captured with a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SavedStage {
    /// `0` = active stage; `1..` = strip stages.
    pub group: u32,
    /// Whether the window sat in the active on-screen stage.
    pub is_active: bool,
    /// Whether the grouping was inferred heuristically.
    pub is_heuristic: bool,
}

/// Observed or probed resize limits for a window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WindowResizeLimits {
    /// Minimum size the window accepted, if known.
    pub min_size: Option<Size>,
    /// Maximum size the window accepted, if known.
    pub max_size: Option<Size>,
    /// Whether `AXSize` was reported non-settable.
    pub fixed_size: bool,
    /// Whether limits were actively probed by nudging the window.
    pub probed: bool,
}

/// One window saved inside a [`WorkspaceProfile`].
#[expect(
    clippy::struct_excessive_bools,
    reason = "persisted profile format: independent captured window facts plus the user's restore and lock choices"
)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowSnapshot {
    /// Stable ID inside this profile.
    pub id: Uuid,
    /// Owning application.
    pub app: AppRef,
    /// Captured window title, if available.
    pub title: Option<String>,
    /// How `title` is matched during restore.
    pub title_match: TitleMatch,
    /// Captured `AXDocument` path, if available.
    pub document_path: Option<String>,
    /// 0-based order among this app's windows at capture time.
    pub index_in_app: u32,
    /// [`DisplayIdentity::uuid`] of the display the window sat on.
    pub display_uuid: String,
    /// Global top-left window frame.
    pub frame: Rect,
    /// Frame as normalized `0..=1` fractions of the display's `visible_frame`.
    pub relative_frame: Rect,
    /// Target Desktop / full-screen Space placement.
    pub placement: SpacePlacement,
    /// Whether the window was in native full-screen mode.
    pub is_full_screen: bool,
    /// Whether the window was minimized to the Dock.
    pub is_minimized: bool,
    /// Front-to-back stacking order (`0` = frontmost).
    pub z_index: u32,
    /// Whether this window participates in restore.
    pub restore: bool,
    /// Captured vs. manually planned in Workspace Studio.
    pub origin: WindowOrigin,
    /// Name of the layout zone this window was snapped to, if any.
    pub zone_name: Option<String>,
    /// Stage Manager state at capture time, if Stage Manager was enabled.
    pub stage: Option<SavedStage>,
    /// Known resize constraints for this window.
    pub resize_limits: Option<WindowResizeLimits>,
    /// Whether this tile's position/size is locked in Studio and skipped by auto layout.
    #[serde(default)]
    pub locked: bool,
}

/// What a restore does with running apps that are not part of the profile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OtherAppsPolicy {
    /// Leave unrelated running apps untouched.
    #[default]
    Leave,
    /// Hide unrelated running apps.
    Hide,
    /// Quit unrelated running apps.
    Quit,
}

/// Default monitor scope used when running a profile without an explicit scope override.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DefaultRestoreScope {
    /// Restore all displays stored in the profile.
    #[default]
    AllDisplays,
    /// Restore only the display currently containing the pointer.
    DisplayUnderPointer,
}

/// Per-display canvas tool override stored inside [`ProfileEditorSettings`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayTools {
    /// Target [`DisplayIdentity::uuid`].
    pub display_uuid: String,
    /// Canvas tool settings for this display in this profile.
    pub tools: CanvasTools,
}

/// Per-display saved zone layout selection stored inside [`ProfileEditorSettings`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayZoneLayout {
    /// Target [`DisplayIdentity::uuid`].
    pub display_uuid: String,
    /// Saved [`crate::layout::ZoneLayout::id`].
    pub layout_id: Uuid,
}

/// Per-workspace editor overrides (canvas tools, gaps, and active zone layouts).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileEditorSettings {
    /// Per-display canvas tool overrides; absent displays fall back to global defaults.
    #[serde(default)]
    pub per_display: Vec<DisplayTools>,
    /// Optional per-workspace inner/outer window gap override.
    #[serde(default)]
    pub gaps: Option<WindowGaps>,
    /// Optional per-display saved zone layout selection.
    #[serde(default)]
    pub zone_layouts: Vec<DisplayZoneLayout>,
}

impl ProfileEditorSettings {
    /// Return the per-workspace canvas tool override for `display_uuid`, if configured.
    #[must_use]
    pub fn tools_for(&self, display_uuid: &str) -> Option<&CanvasTools> {
        self.per_display
            .iter()
            .find(|entry| entry.display_uuid.eq_ignore_ascii_case(display_uuid))
            .map(|entry| &entry.tools)
    }

    /// Resolve effective canvas tools using the precedence chain:
    /// profile `editor.per_display` → global `monitor_tools` → global `defaults`.
    #[must_use]
    pub fn effective_tools<'a>(
        &'a self,
        display_uuid: &str,
        monitor_tools: &'a BTreeMap<String, CanvasTools>,
        defaults: &'a CanvasTools,
    ) -> &'a CanvasTools {
        if let Some(local) = self.tools_for(display_uuid) {
            return local;
        }
        if let Some((_, mon)) = monitor_tools
            .iter()
            .find(|(uuid, _)| uuid.eq_ignore_ascii_case(display_uuid))
        {
            return mon;
        }
        defaults
    }

    /// Set or update the canvas tool override for `display_uuid`.
    pub fn set_for(&mut self, display_uuid: impl Into<String>, tools: CanvasTools) {
        let uuid = display_uuid.into();
        if let Some(existing) = self
            .per_display
            .iter_mut()
            .find(|entry| entry.display_uuid.eq_ignore_ascii_case(&uuid))
        {
            existing.tools = tools;
        } else {
            self.per_display.push(DisplayTools {
                display_uuid: uuid,
                tools,
            });
        }
    }

    /// Apply the same canvas tool settings across every UUID in `display_uuids`.
    pub fn set_all(&mut self, display_uuids: &[String], tools: CanvasTools) {
        for uuid in display_uuids {
            self.set_for(uuid.clone(), tools);
        }
    }

    /// Return the workspace's effective inner/outer window gaps (or `global_gaps` when unset).
    #[must_use]
    pub const fn effective_gaps(&self, global_gaps: WindowGaps) -> WindowGaps {
        match self.gaps {
            Some(gaps) => gaps,
            None => global_gaps,
        }
    }

    /// Return the selected saved zone layout ID for `display_uuid`, if any.
    #[must_use]
    pub fn zone_layout_for(&self, display_uuid: &str) -> Option<Uuid> {
        self.zone_layouts
            .iter()
            .find(|entry| entry.display_uuid.eq_ignore_ascii_case(display_uuid))
            .map(|entry| entry.layout_id)
    }

    /// Set or clear the selected saved zone layout ID for `display_uuid`.
    pub fn set_zone_layout_for(
        &mut self,
        display_uuid: impl Into<String>,
        layout_id: Option<Uuid>,
    ) {
        let uuid = display_uuid.into();
        if let Some(id) = layout_id {
            if let Some(existing) = self
                .zone_layouts
                .iter_mut()
                .find(|entry| entry.display_uuid.eq_ignore_ascii_case(&uuid))
            {
                existing.layout_id = id;
            } else {
                self.zone_layouts.push(DisplayZoneLayout {
                    display_uuid: uuid,
                    layout_id: id,
                });
            }
        } else {
            self.zone_layouts
                .retain(|entry| !entry.display_uuid.eq_ignore_ascii_case(&uuid));
        }
    }
}

/// How profile restore handles windows captured in Stage Manager strip groups.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageManagerMode {
    /// Restore only the active stage; leave strip windows untouched.
    ActiveStageOnly,
    /// Restore strip groups by activating and placing each group before ending on the active stage.
    #[default]
    AllStages,
}

/// Per-profile restore switches and optional global shortcut.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent per-profile restore switches matching persisted profile options"
)]
pub struct ProfileOptions {
    /// Launch apps that are closed when the profile runs.
    pub launch_missing_apps: bool,
    /// Restore native full-screen Spaces.
    pub restore_full_screen: bool,
    /// Move windows onto their saved Desktops.
    pub restore_spaces: bool,
    /// Restore Desktop order when Space Guard / order data is present.
    pub restore_space_order: bool,
    /// Policy for running apps outside this profile.
    pub other_apps: OtherAppsPolicy,
    /// Optional global shortcut that runs this profile.
    pub hotkey: Option<KeyCombo>,
    /// Opt-in: create missing Desktops via Mission Control before placing windows (max 8/run).
    pub add_missing_desktops: bool,
    /// Restore minimized windows (unminimize on restore).
    #[serde(default)]
    pub restore_minimized: bool,
    /// How Stage Manager strip windows are restored when Stage Manager is enabled.
    #[serde(default)]
    pub stage_manager: StageManagerMode,
    /// Show this workspace in the App Switcher Workspaces page.
    #[serde(default = "default_true")]
    pub show_in_switcher: bool,
    /// Show this workspace in the agent tray / menu bar menu.
    #[serde(default = "default_true")]
    pub show_in_menu_bar: bool,
    /// Default monitor scope when running this workspace.
    #[serde(default)]
    pub default_scope: DefaultRestoreScope,
}

impl Default for ProfileOptions {
    fn default() -> Self {
        Self {
            launch_missing_apps: true,
            restore_full_screen: true,
            restore_spaces: true,
            restore_space_order: true,
            other_apps: OtherAppsPolicy::Leave,
            hotkey: None,
            add_missing_desktops: false,
            restore_minimized: false,
            stage_manager: StageManagerMode::AllStages,
            show_in_switcher: true,
            show_in_menu_bar: true,
            default_scope: DefaultRestoreScope::AllDisplays,
        }
    }
}

/// Whether missing apps in a [`LaunchPlan`] launch sequentially or in parallel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LaunchMode {
    /// Launch apps one by one, honoring per-item waits and delays.
    #[default]
    Sequential,
    /// Launch every missing app concurrently.
    Parallel,
}

/// When a launch step counts as ready.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LaunchWait {
    /// Wait until the app opens the expected window count (or timeout expires).
    #[default]
    Windows,
    /// Wait only until the app finishes launching.
    AppReady,
}

/// Minimum delay after launching an app (in seconds).
pub const LAUNCH_DELAY_MIN_SECS: f64 = 0.0;
/// Maximum delay after launching an app (in seconds).
pub const LAUNCH_DELAY_MAX_SECS: f64 = 60.0;
/// Minimum per-app launch timeout (in seconds).
pub const LAUNCH_TIMEOUT_MIN_SECS: f64 = 5.0;
/// Maximum per-app launch timeout (in seconds).
pub const LAUNCH_TIMEOUT_MAX_SECS: f64 = 120.0;

/// One app entry inside a profile's [`LaunchPlan`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LaunchItem {
    /// Target application.
    pub app: AppRef,
    /// `false` skips launching this app (existing windows are still placed).
    pub enabled: bool,
    /// Readiness condition before advancing.
    pub wait: LaunchWait,
    /// Seconds to pause after this app in sequential mode (clamped to `0..=60`).
    delay_after_secs: f64,
    /// Optional per-app timeout in seconds (clamped to `5..=120`).
    timeout_secs: Option<f64>,
    /// Bring the app to the front after launch.
    pub activates: bool,
    /// Launch-only app that opens no windows.
    pub without_windows: bool,
}

impl LaunchItem {
    /// Create a default enabled launch item for `app`.
    #[must_use]
    pub fn new(app: AppRef) -> Self {
        Self {
            app,
            enabled: true,
            wait: LaunchWait::Windows,
            delay_after_secs: 0.0,
            timeout_secs: None,
            activates: false,
            without_windows: false,
        }
    }

    /// Return the clamped post-launch delay in seconds (`0..=60`).
    #[must_use]
    pub const fn delay_after_secs(&self) -> f64 {
        self.delay_after_secs
    }

    /// Set the post-launch delay in seconds, clamped to `0..=60` (non-finite becomes `0`).
    #[must_use]
    pub fn with_delay_after(mut self, secs: f64) -> Self {
        self.delay_after_secs = clamp_delay(secs);
        self
    }

    /// Return the clamped optional timeout in seconds (`5..=120`).
    #[must_use]
    pub const fn timeout_secs(&self) -> Option<f64> {
        self.timeout_secs
    }

    /// Set the optional per-app timeout in seconds, clamped to `5..=120`.
    #[must_use]
    pub fn with_timeout(mut self, secs: Option<f64>) -> Self {
        self.timeout_secs = secs.and_then(clamp_timeout);
        self
    }

    /// Stable lowercase identifier derived from [`Self::app`].
    #[must_use]
    pub fn id(&self) -> String {
        self.app.identity_key()
    }
}

fn clamp_delay(secs: f64) -> f64 {
    if secs.is_finite() {
        secs.clamp(LAUNCH_DELAY_MIN_SECS, LAUNCH_DELAY_MAX_SECS)
    } else {
        0.0
    }
}

fn clamp_timeout(secs: f64) -> Option<f64> {
    secs.is_finite()
        .then(|| secs.clamp(LAUNCH_TIMEOUT_MIN_SECS, LAUNCH_TIMEOUT_MAX_SECS))
}

/// Ordered app-launch plan for a [`WorkspaceProfile`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LaunchPlan {
    /// Sequential vs. parallel launch mode.
    pub mode: LaunchMode,
    /// Explicit app order; unlisted apps launch afterwards in profile order.
    pub items: Vec<LaunchItem>,
}

/// When a [`ProfileWorkflow`] executes relative to window placement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WorkflowPhase {
    /// Run before missing apps launch and windows move.
    BeforeRestore,
    /// Run after window placement and settle pass complete.
    #[default]
    AfterRestore,
}

/// A native OpenLogi workflow attached to a [`WorkspaceProfile`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileWorkflow {
    /// Stable workflow ID.
    pub id: Uuid,
    /// User-facing name.
    pub name: String,
    /// Before-restore or after-restore execution phase.
    pub phase: WorkflowPhase,
    /// Whether this workflow runs when the profile executes.
    pub enabled: bool,
    /// Ordered native OpenLogi [`WorkflowStep`]s.
    pub steps: Vec<WorkflowStep>,
}

/// A saved OpenLogi workspace arrangement.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceProfile {
    /// Schema version (`PROFILE_SCHEMA_VERSION`).
    pub schema_version: u32,
    /// Unique profile identifier.
    pub id: Uuid,
    /// User-facing name (e.g. `"Work"`, `"Home"`).
    pub name: String,
    /// Native OpenLogi icon shown in Studio, tray, Actions Ring, and Switcher.
    pub icon: ActionRingIcon,
    /// Creation timestamp in Unix epoch milliseconds.
    pub created_at_ms: i64,
    /// Last modification timestamp in Unix epoch milliseconds.
    pub updated_at_ms: i64,
    /// Canonical monitor-set key identifying the displays this profile was captured on.
    pub monitor_set_key: String,
    /// Saved monitor descriptors.
    pub displays: Vec<DisplayIdentity>,
    /// Saved Spaces across displays in Mission Control order.
    pub spaces: Vec<SpaceSnapshot>,
    /// Saved window arrangements.
    pub windows: Vec<WindowSnapshot>,
    /// Per-profile restore switches and optional shortcut.
    pub options: ProfileOptions,
    /// Optional user notes.
    pub notes: Option<String>,
    /// Whether Stage Manager was enabled when captured.
    pub stage_manager_on: Option<bool>,
    /// Optional launch ordering and timing plan.
    pub launch_plan: Option<LaunchPlan>,
    /// Native OpenLogi workflows executed before and/or after restore.
    pub workflows: Vec<ProfileWorkflow>,
    /// Per-workspace Studio editor overrides (grid, magnet, link, overlap, gaps, zone layouts).
    #[serde(default)]
    pub editor: ProfileEditorSettings,
}

impl WorkspaceProfile {
    /// Construct an empty profile with default options.
    #[must_use]
    pub fn new(
        id: Uuid,
        name: impl Into<String>,
        monitor_set_key: impl Into<String>,
        now_ms: i64,
    ) -> Self {
        Self {
            schema_version: PROFILE_SCHEMA_VERSION,
            id,
            name: name.into(),
            icon: DEFAULT_PROFILE_ICON,
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
            monitor_set_key: monitor_set_key.into(),
            displays: Vec::new(),
            spaces: Vec::new(),
            windows: Vec::new(),
            options: ProfileOptions::default(),
            notes: None,
            stage_manager_on: None,
            launch_plan: None,
            workflows: Vec::new(),
            editor: ProfileEditorSettings::default(),
        }
    }

    /// Build a compact summary suitable for sidebars, tray menus, and IPC lists.
    #[must_use]
    pub fn summary(&self) -> WorkspaceProfileSummary {
        WorkspaceProfileSummary {
            id: self.id,
            name: self.name.clone(),
            icon: self.icon,
            monitor_set_key: self.monitor_set_key.clone(),
            display_count: u32::try_from(self.displays.len()).unwrap_or(u32::MAX),
            window_count: u32::try_from(self.windows.len()).unwrap_or(u32::MAX),
            hotkey: self.options.hotkey.clone(),
            updated_at_ms: self.updated_at_ms,
        }
    }
}

/// Lightweight profile projection for lists, tray menus, and App Switcher rows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceProfileSummary {
    /// Profile UUID.
    pub id: Uuid,
    /// Profile display name.
    pub name: String,
    /// Profile icon.
    pub icon: ActionRingIcon,
    /// Monitor-set key for auto-profile matching.
    pub monitor_set_key: String,
    /// Number of saved monitors.
    pub display_count: u32,
    /// Number of saved windows.
    pub window_count: u32,
    /// Optional global shortcut.
    pub hotkey: Option<KeyCombo>,
    /// Last updated timestamp in Unix epoch milliseconds.
    pub updated_at_ms: i64,
}
