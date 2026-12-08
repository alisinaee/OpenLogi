//! Single source of truth for Studio, Live Mode, and App Switcher context menus
//! and the ⌘K command palette.
//!
//! Host-free and `wasm32-unknown-unknown`-portable: returns typed [`MenuCommand`]
//! values and `openlogi-ui` translation keys so desktop and overlay never duplicate
//! menu trees or hardcode command strings.

use std::collections::BTreeMap;

use openlogi_core::binding::{ActionRingIcon, KeyCombo};
use openlogi_core::workspaces::{
    AutoLayoutPreset, CanvasTools, DesktopTarget, DisplayRole, GridSpec, MAX_PINNED_SETUPS,
    PRESET_FULL_SCREEN_ID, SizeTarget, TilePinnedSetup, WindowPlacement, WindowSizePreset,
    same_placement,
};
use uuid::Uuid;

use crate::layout::LayoutPreset;
use crate::profile::TitleMatch;

/// Target surface whose context menu is being constructed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuTarget {
    /// A window tile in Studio Canvas or row in the Apps inspector.
    WindowTile {
        /// Window snapshot UUID.
        window_id: Uuid,
    },
    /// A monitor card header, background, or `•••` button.
    Monitor {
        /// Target display UUID.
        display_uuid: String,
    },
    /// A numbered Desktop chip inside a monitor's Space strip.
    DesktopChip {
        /// Owning display UUID.
        display_uuid: String,
        /// 1-based Desktop number.
        number: u32,
    },
    /// Empty Studio canvas background outside monitor cards.
    CanvasBackground,
    /// A saved Workspace row in the Studio sidebar.
    WorkspaceRow {
        /// Profile UUID.
        profile_id: Uuid,
    },
    /// A saved Shortcut row in the Studio sidebar.
    ShortcutRow {
        /// Shortcut UUID.
        shortcut_id: Uuid,
    },
    /// Live window under the pointer or selected in Live Mode.
    LiveWindow {
        /// Owning OS process ID.
        pid: i32,
        /// OS `CGWindowID`.
        window_id: u32,
    },
    /// An app tile in the App Switcher overlay.
    SwitcherAppTile {
        /// `openlogi_core::workspaces::pinned_setup_key` of the switcher app id.
        app_key: String,
    },
    /// A Workspace card inside the App Switcher Workspaces page.
    SwitcherWorkspaceCard {
        /// Profile UUID.
        profile_id: Uuid,
    },
}

/// Title-matching strategy selectable from window menus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TitleMatchKind {
    /// Match any window of the app.
    Any,
    /// Case-insensitive substring match against captured title.
    Contains,
    /// Exact window title equality.
    Exact,
    /// Regular expression match against window title.
    Regex,
    /// Prefer matching captured `AXDocument` path.
    DocumentPath,
}

/// What a switcher tile's menu does to its app as a whole.
///
/// Rides the wire inside `SwitcherWorkspaceAction::App`: append-only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SwitcherAppCommand {
    /// Bring the app to the front, launching it when it is not running.
    Open,
    /// Hide every window of the app.
    Hide,
    /// Ask the app to quit.
    Quit,
    /// Show the app's bundle in Finder.
    Reveal,
}

/// Typed action emitted when activating a menu entry or ⌘K palette command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuCommand {
    /// Visual separator between menu sections.
    Separator,
    /// Parent item opening a child submenu.
    Submenu,

    // ── Window tile / Apps row ───────────────────────────────────────────────
    /// Select the tile and focus its monitor.
    SelectWindow(Uuid),
    /// Focus/zoom the canvas view on this window's monitor & Desktop.
    ZoomToWindow(Uuid),
    /// Resize/move the draft tile using a named [`WindowSizePreset`].
    ApplyWindowSize {
        /// Target window snapshot UUID.
        window_id: Uuid,
        /// Preset UUID.
        preset_id: Uuid,
    },
    /// Snap the tile to the nearest cell boundary on the monitor's grid.
    FitWindowToGrid(Uuid),
    /// Assign and project the tile into a numbered zone (`0`-based) of the active layout.
    AssignWindowToZone {
        /// Target window snapshot UUID.
        window_id: Uuid,
        /// 0-based zone index.
        zone_index: u16,
    },
    /// Move the tile to another monitor.
    MoveWindowToDisplay {
        /// Target window snapshot UUID.
        window_id: Uuid,
        /// Destination display UUID.
        display_uuid: String,
    },
    /// Assign the tile to a specific Desktop or All Desktops.
    MoveWindowToDesktop {
        /// Target window snapshot UUID.
        window_id: Uuid,
        /// Destination Desktop target.
        desktop: DesktopTarget,
    },
    /// Append a new Desktop on the tile's monitor and move the tile there.
    MoveWindowToNewDesktop(Uuid),
    /// Toggle native full-screen flag/Space on the tile.
    ToggleWindowFullScreen(Uuid),
    /// Toggle start-minimized flag on the tile.
    ToggleWindowMinimized(Uuid),
    /// Move the tile between the Stage Manager active stage and strip stage.
    SetWindowStage {
        /// Target window snapshot UUID.
        window_id: Uuid,
        /// `true` = active stage (`group 0`), `false` = strip stage (`group 1`).
        active: bool,
    },
    /// Toggle whether this window participates in restore.
    ToggleWindowRestore(Uuid),
    /// Choose the title-matching mode for this tile.
    SetWindowTitleMatch {
        /// Target window snapshot UUID.
        window_id: Uuid,
        /// Title matching kind.
        rule: TitleMatchKind,
    },
    /// Bring the tile to front of stacking order (`z_index = 0`).
    BringWindowToFront(Uuid),
    /// Send the tile to the back of stacking order.
    SendWindowToBack(Uuid),
    /// Duplicate the tile inside the draft.
    DuplicateWindow(Uuid),
    /// Toggle per-tile position/size lock (also excludes from auto-layout).
    ToggleWindowLocked(Uuid),
    /// Immediately apply this tile's planned frame to a matching live window.
    ApplyTileToLiveWindow(Uuid),
    /// Remove the window from the workspace (asks if captured).
    RemoveWindow(Uuid),

    // ── Monitor ──────────────────────────────────────────────────────────────
    /// Make this monitor the active target in Studio.
    FocusMonitor(String),
    /// Zoom/scroll Studio to emphasize this monitor.
    ZoomToMonitor(String),
    /// Open Add App targeting this monitor.
    AddAppOnMonitor(String),
    /// Append a new Desktop to this monitor in the draft.
    AddDesktopOnMonitor(String),
    /// Switch the monitor's canvas grid preset (`None` = Grid Off).
    SetMonitorGrid {
        /// Target display UUID.
        display_uuid: String,
        /// `(columns, rows)` or `None` for Off.
        grid: Option<(u16, u16)>,
    },
    /// Open the Grid & Canvas Tools popover for custom columns/rows.
    OpenCustomGrid(String),
    /// Toggle magnetic snapping on this monitor.
    ToggleMonitorMagnet(String),
    /// Toggle multi-neighbour linked resize on this monitor.
    ToggleMonitorLink(String),
    /// Toggle overlap lock on this monitor.
    ToggleMonitorOverlap(String),
    /// Toggle Snap-to-Zones on this monitor.
    ToggleMonitorSnapToZones(String),
    /// Apply a built-in [`LayoutPreset`] to unlocked windows on this monitor.
    ApplyMonitorLayoutPreset {
        /// Target display UUID.
        display_uuid: String,
        /// Built-in preset.
        preset: LayoutPreset,
    },
    /// Auto-layout unlocked windows on this monitor with an [`AutoLayoutPreset`].
    AutoLayoutMonitor {
        /// Target display UUID.
        display_uuid: String,
        /// Auto-layout family.
        preset: AutoLayoutPreset,
    },
    /// Capture live windows from this monitor into the workspace.
    CaptureMonitorIntoWorkspace(String),
    /// Restore only this monitor's windows in the current profile.
    RestoreOnlyMonitor(String),
    /// Remove all planned/captured windows on this monitor in the draft.
    ClearMonitor(String),

    // ── Desktop chip ─────────────────────────────────────────────────────────
    /// Switch the monitor card's active canvas Desktop.
    SelectDesktop {
        /// Owning display UUID.
        display_uuid: String,
        /// 1-based Desktop number.
        number: u32,
    },
    /// Restore only windows placed on this Desktop.
    RestoreOnlyDesktop {
        /// Owning display UUID.
        display_uuid: String,
        /// 1-based Desktop number.
        number: u32,
    },
    /// Open Add App targeting this monitor and Desktop.
    AddAppOnDesktop {
        /// Owning display UUID.
        display_uuid: String,
        /// 1-based Desktop number.
        number: u32,
    },
    /// Move this Desktop left (`-1`) or right (`1`) within its monitor.
    MoveDesktop {
        /// Owning display UUID.
        display_uuid: String,
        /// 1-based Desktop number.
        number: u32,
        /// `-1` (left) or `+1` (right).
        delta: i8,
    },
    /// Delete this Desktop in the draft (moves windows to the previous Desktop).
    DeleteDesktop {
        /// Owning display UUID.
        display_uuid: String,
        /// 1-based Desktop number.
        number: u32,
    },

    // ── Canvas background ────────────────────────────────────────────────────
    /// Open Add App popover.
    AddApp,
    /// Open OS chooser to add a folder or file window/shortcut item.
    AddFolderOrFile,
    /// Paste the last duplicated/copied tile into the active monitor & Desktop.
    PasteWindow,
    /// Sync draft from live macOS windows.
    SyncFromLive,
    /// Reset canvas zoom to fit all displays cleanly (`100%`).
    FitAll,
    /// Zoom canvas to `100%`.
    ActualSize,
    /// Toggle grid display on the active monitor.
    ToggleShowGrid,
    /// Toggle compact legend strip on the canvas bottom bar.
    ToggleShowLegend,

    // ── Workspace row ────────────────────────────────────────────────────────
    /// Restore this workspace across all displays.
    RunProfile(Uuid),
    /// Restore this workspace scoped to one display.
    RunProfileOnDisplay {
        /// Profile UUID.
        profile_id: Uuid,
        /// Target display UUID.
        display_uuid: String,
    },
    /// Open the dry-run Restore Preview modal for this profile.
    PreviewProfile(Uuid),
    /// Open this profile in Studio Edit mode.
    EditProfile(Uuid),
    /// Update this profile from the current live macOS desktop.
    UpdateProfileFromLive(Uuid),
    /// Clone this workspace profile.
    DuplicateProfile(Uuid),
    /// Select this profile and focus its Name field to rename.
    RenameProfile(Uuid),
    /// Open keyboard shortcut recording for this profile.
    SetProfileHotkey(Uuid),
    /// Jump to Devices to assign this profile to a mouse button.
    AssignProfileToMouse(Uuid),
    /// Change this profile's icon.
    SetProfileIcon {
        /// Profile UUID.
        profile_id: Uuid,
        /// Chosen icon.
        icon: ActionRingIcon,
    },
    /// Toggle `show_in_switcher` on this profile.
    ToggleProfileShowInSwitcher(Uuid),
    /// Export this profile JSON to the clipboard.
    ExportProfile(Uuid),
    /// Move this profile to trash (with undo confirmation).
    DeleteProfile(Uuid),

    // ── Shortcut row ─────────────────────────────────────────────────────────
    /// Run a launch shortcut.
    RunShortcut(Uuid),
    /// Dry-run / test-run a launch shortcut.
    TestRunShortcut(Uuid),
    /// Edit a launch shortcut.
    EditShortcut(Uuid),
    /// Duplicate a launch shortcut.
    DuplicateShortcut(Uuid),
    /// Rename a launch shortcut.
    RenameShortcut(Uuid),
    /// Record keyboard shortcut for a launch shortcut.
    SetShortcutHotkey(Uuid),
    /// Assign a launch shortcut to a mouse button.
    AssignShortcutToMouse(Uuid),
    /// Toggle `show_in_switcher` for a launch shortcut.
    ToggleShortcutShowInSwitcher(Uuid),
    /// Export a launch shortcut JSON.
    ExportShortcut(Uuid),
    /// Delete a launch shortcut.
    DeleteShortcut(Uuid),

    // ── Live window ──────────────────────────────────────────────────────────
    /// Apply a size preset to a live window.
    LiveApplySize {
        /// Process ID.
        pid: i32,
        /// Window ID.
        window_id: u32,
        /// Preset UUID.
        preset_id: Uuid,
    },
    /// Move a live window to another display.
    LiveMoveToDisplay {
        /// Process ID.
        pid: i32,
        /// Window ID.
        window_id: u32,
        /// Destination display UUID.
        display_uuid: String,
    },
    /// Move a live window to a Desktop.
    LiveMoveToDesktop {
        /// Process ID.
        pid: i32,
        /// Window ID.
        window_id: u32,
        /// Destination Desktop.
        desktop: DesktopTarget,
    },
    /// Toggle native full screen on a live window.
    LiveToggleFullScreen {
        /// Process ID.
        pid: i32,
        /// Window ID.
        window_id: u32,
    },
    /// Minimize a live window.
    LiveMinimize {
        /// Process ID.
        pid: i32,
        /// Window ID.
        window_id: u32,
    },
    /// Promote a strip-stage live window to the active stage.
    LiveBringToActiveStage {
        /// Process ID.
        pid: i32,
        /// Window ID.
        window_id: u32,
    },
    /// Arrange all eligible live windows on a display.
    LiveArrangeDisplay {
        /// Display UUID.
        display_uuid: String,
        /// Auto-layout family.
        preset: AutoLayoutPreset,
    },
    /// Add this live window into a saved workspace profile.
    LiveAddToWorkspace {
        /// Process ID.
        pid: i32,
        /// Window ID.
        window_id: u32,
        /// Destination workspace profile UUID.
        profile_id: Uuid,
    },
    /// Create a Shortcut from this live window's app/location/placement.
    LiveSaveAsShortcut {
        /// Process ID.
        pid: i32,
        /// Window ID.
        window_id: u32,
    },
    /// Save this live window's display + size as an App Switcher pinned setup.
    LivePinToSwitcher {
        /// Process ID.
        pid: i32,
        /// Window ID.
        window_id: u32,
    },
    /// Undo the last live window change.
    LiveUndo,

    // ── App Switcher App tile ────────────────────────────────────────────────
    /// Execute a pinned window setup on the app.
    SwitcherApplyPin {
        /// App identity key.
        app_key: String,
        /// Pinned setup UUID.
        pin_id: Uuid,
    },
    /// Remove a pinned setup from this app.
    SwitcherUnpinSetup {
        /// App identity key.
        app_key: String,
        /// Pinned setup UUID.
        pin_id: Uuid,
    },
    /// Pin the app's current live frame as a new pinned setup.
    SwitcherPinCurrent {
        /// App identity key.
        app_key: String,
    },
    /// Apply a named window size preset to the app.
    SwitcherApplySize {
        /// App identity key.
        app_key: String,
        /// Preset UUID.
        preset_id: Uuid,
    },
    /// Focus or open the app on `display_uuid` (optionally native full screen).
    SwitcherOpenOnDisplay {
        /// App identity key.
        app_key: String,
        /// Target display UUID.
        display_uuid: String,
        /// Whether to place in native full screen.
        full_screen: bool,
    },
    /// Pin an "Open on / Full screen on `<display>`" setup for one-click reuse.
    SwitcherPinDisplaySetup {
        /// App identity key.
        app_key: String,
        /// Target display UUID.
        display_uuid: String,
        /// Whether native full screen is enabled.
        full_screen: bool,
    },
    /// Move the app's window to a Desktop.
    SwitcherMoveToDesktop {
        /// App identity key.
        app_key: String,
        /// Destination Desktop target.
        desktop: DesktopTarget,
    },
    /// Open Settings → Pins for this app.
    SwitcherEditPins {
        /// App identity key.
        app_key: String,
    },
    /// Open, hide, quit or reveal the app.
    SwitcherApp {
        /// App identity key.
        app_key: String,
        /// What to do with the app.
        command: SwitcherAppCommand,
    },

    // ── App Switcher Workspace card ──────────────────────────────────────────
    /// Run a saved workspace from the Switcher card.
    SwitcherRunWorkspace(Uuid),
    /// Run a saved workspace on a specific display from the Switcher card.
    SwitcherRunWorkspaceOnDisplay {
        /// Profile UUID.
        profile_id: Uuid,
        /// Target display UUID.
        display_uuid: String,
    },
    /// Open the Studio in Edit mode for this workspace.
    SwitcherEditWorkspace(Uuid),
    /// Update this saved workspace from the current desktop.
    SwitcherUpdateWorkspace(Uuid),

    // ── Global ⌘K Palette Commands ───────────────────────────────────────────
    /// Apply a named window size preset directly to the frontmost macOS window.
    ApplySizeToFrontmost(Uuid),
}

/// One resolved entry in a menu or submenu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuEntry {
    /// Typed action to emit on activation.
    pub command: MenuCommand,
    /// `openlogi-ui` translation key (`""` for [`MenuCommand::Separator`] or pure dynamic labels).
    pub label_key: &'static str,
    /// Dynamic interpolation/display value (preset title, display name, Desktop number, etc.).
    pub dynamic_label: Option<String>,
    /// User-configured global shortcut associated with this entry, if any.
    pub shortcut: Option<KeyCombo>,
    /// Built-in Studio accelerator hint (e.g. `"⌘↩"`, `"⌫"`, `"1"`).
    pub key_hint: Option<String>,
    /// Checkmark state (`None` = non-checkable).
    pub checked: Option<bool>,
    /// Whether the entry can currently be activated.
    pub enabled: bool,
    /// Destructive action styling flag.
    pub danger: bool,
    /// Child entries when `command == MenuCommand::Submenu`.
    pub children: Vec<MenuEntry>,
    /// A second action on the same row, drawn as a trailing button
    /// ("Full screen" beside a display).
    pub alt: Option<Box<MenuEntry>>,
}

/// Display summary needed to populate display pickers in [`build`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuDisplayInfo {
    /// Display UUID.
    pub uuid: String,
    /// Human-readable display name.
    pub name: String,
    /// Number of Desktop Spaces currently available on this display.
    pub desktop_count: u32,
}

/// Window metadata needed to populate window-target menus in [`build`].
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts about one window read by different menu items; is_front and is_back are both true for a lone window"
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuWindowInfo {
    /// Window snapshot UUID (or `Uuid::nil()` for live-only windows).
    pub id: Uuid,
    /// Hosting display UUID.
    pub display_uuid: String,
    /// Current Desktop number if placed on a numbered Desktop.
    pub desktop_number: Option<u32>,
    /// Placed on All Desktops (`SpacePlacement::AllDesktops`).
    pub all_desktops: bool,
    /// Native full-screen state (`Size` submenu is hidden while full screen).
    pub is_full_screen: bool,
    /// Start-minimized flag.
    pub is_minimized: bool,
    /// Whether this window participates in restore.
    pub restore: bool,
    /// Tile position locked in Studio.
    pub locked: bool,
    /// Current title match rule.
    pub title_match: TitleMatch,
    /// Whether a captured `AXDocument` path is present.
    pub has_document_path: bool,
    /// Stage Manager strip state: `Some(true)` = active stage, `Some(false)` = strip stage, `None` = unknown.
    pub is_active_stage: Option<bool>,
    /// Zone index currently assigned (`zone_name` parsed if numeric or name matched).
    pub zone_name: Option<String>,
    /// Matching size preset ID if known.
    pub matched_preset_id: Option<Uuid>,
    /// Whether this entry is stacked at front (`z_index == 0`).
    pub is_front: bool,
    /// Whether this entry is stacked at back.
    pub is_back: bool,
}

/// Profile metadata needed when building [`MenuTarget::WorkspaceRow`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuProfileInfo {
    /// Profile UUID.
    pub id: Uuid,
    /// Profile name.
    pub name: String,
    /// Current profile icon.
    pub icon: ActionRingIcon,
    /// Profile hotkey, if set.
    pub hotkey: Option<KeyCombo>,
    /// `show_in_switcher` flag.
    pub show_in_switcher: bool,
}

/// Shortcut metadata needed when building [`MenuTarget::ShortcutRow`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuShortcutInfo {
    /// Shortcut UUID.
    pub id: Uuid,
    /// Shortcut name.
    pub name: String,
    /// Shortcut hotkey, if set.
    pub hotkey: Option<KeyCombo>,
    /// `show_in_switcher` flag.
    pub show_in_switcher: bool,
}

/// Live context passed into [`build`] to assemble a context menu cleanly.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent enable flags, one per menu item the caller can or cannot offer"
)]
#[derive(Clone, Debug, Default)]
pub struct MenuContext {
    /// Available displays in spatial order.
    pub displays: Vec<MenuDisplayInfo>,
    /// Window size presets (from `WorkspaceSettings::size_presets`).
    pub size_presets: Vec<WindowSizePreset>,
    /// Number of zones in the active layout (`1..=9` get key hints).
    pub zone_count: usize,
    /// Whether macOS Stage Manager is currently enabled on the target workspace/system.
    pub stage_manager_on: bool,
    /// Canvas tools keyed by display UUID (first matching or fallback `canvas_defaults`).
    pub monitor_tools: BTreeMap<String, CanvasTools>,
    /// Default canvas tools when display UUID is not in `monitor_tools`.
    pub default_tools: CanvasTools,
    /// Window info for `WindowTile` / `LiveWindow`.
    pub window: Option<MenuWindowInfo>,
    /// Profile info for `WorkspaceRow` / `SwitcherWorkspaceCard`.
    pub profile: Option<MenuProfileInfo>,
    /// All saved profile summaries for `LiveWindow`'s "Add to workspace" submenu.
    pub workspaces: Vec<MenuProfileInfo>,
    /// Shortcut info for `ShortcutRow`.
    pub shortcut: Option<MenuShortcutInfo>,
    /// App-keyed pinned setups for `SwitcherAppTile`.
    pub pinned_setups: Vec<TilePinnedSetup>,
    /// `SwitcherAppTile` in pin mode: placements toggle a pin instead of
    /// applying, and each carries `checked` = whether it is pinned.
    pub pin_mode: bool,
    /// Whether `Paste window` has a copied tile ready.
    pub can_paste_window: bool,
    /// Whether the grid is shown on the active monitor.
    pub show_grid: bool,
    /// Whether the bottom legend strip is shown.
    pub show_legend: bool,
    /// Whether live undo currently has at least 1 recorded entry.
    pub can_live_undo: bool,
    /// Whether the profile currently has live/agent connection to apply to live window.
    pub agent_connected: bool,
}

/// Flattened palette command derived from menu entries or global lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteEntry {
    /// Typed action to emit.
    pub command: MenuCommand,
    /// Translation key in `openlogi-ui`.
    pub label_key: &'static str,
    /// Dynamic display string or interpolation arg.
    pub dynamic_label: Option<String>,
    /// Section badge key in `openlogi-ui`.
    pub category_key: &'static str,
    /// Built-in Studio key hint (e.g. `"⌘↩"`).
    pub key_hint: Option<String>,
    /// Global user shortcut, if bound.
    pub shortcut: Option<KeyCombo>,
}

fn item(command: MenuCommand, label_key: &'static str) -> MenuEntry {
    MenuEntry {
        command,
        label_key,
        dynamic_label: None,
        shortcut: None,
        key_hint: None,
        checked: None,
        enabled: true,
        danger: false,
        children: Vec::new(),
        alt: None,
    }
}

fn dynamic_item(
    command: MenuCommand,
    label_key: &'static str,
    dynamic_label: impl Into<String>,
) -> MenuEntry {
    let mut e = item(command, label_key);
    e.dynamic_label = Some(dynamic_label.into());
    e
}

fn sep() -> MenuEntry {
    item(MenuCommand::Separator, "")
}

fn submenu(label_key: &'static str, children: Vec<MenuEntry>) -> MenuEntry {
    let enabled = !children.is_empty();
    MenuEntry {
        command: MenuCommand::Submenu,
        label_key,
        dynamic_label: None,
        shortcut: None,
        key_hint: None,
        checked: None,
        enabled,
        danger: false,
        children,
        alt: None,
    }
}

fn tools_for<'a>(ctx: &'a MenuContext, display_uuid: &str) -> &'a CanvasTools {
    ctx.monitor_tools
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(display_uuid))
        .map_or(&ctx.default_tools, |(_, tools)| tools)
}

fn auto_layout_label_key(preset: AutoLayoutPreset) -> &'static str {
    match preset {
        AutoLayoutPreset::Columns => "workspaces.menu.auto_columns",
        AutoLayoutPreset::Rows => "workspaces.menu.auto_rows",
        AutoLayoutPreset::Grid => "workspaces.menu.auto_grid",
        AutoLayoutPreset::MainAndStack => "workspaces.menu.auto_main_stack",
        AutoLayoutPreset::CenterFocus => "workspaces.menu.auto_center_focus",
    }
}

fn layout_preset_label_key(preset: LayoutPreset) -> &'static str {
    match preset {
        LayoutPreset::Halves => "workspaces.layout.preset_halves",
        LayoutPreset::Thirds => "workspaces.layout.preset_thirds",
        LayoutPreset::TwoThirdsLeft => "workspaces.layout.preset_two_thirds_left",
        LayoutPreset::TwoThirdsRight => "workspaces.layout.preset_two_thirds_right",
        LayoutPreset::Quarters => "workspaces.layout.preset_quarters",
        LayoutPreset::FocusCenter => "workspaces.layout.preset_focus",
    }
}

/// Build the full hierarchical context menu for `target` under `ctx`.
#[must_use]
pub fn build(target: MenuTarget, ctx: &MenuContext) -> Vec<MenuEntry> {
    match target {
        MenuTarget::WindowTile { window_id } => build_window_tile(window_id, ctx),
        MenuTarget::Monitor { display_uuid } => build_monitor(&display_uuid, ctx),
        MenuTarget::DesktopChip {
            display_uuid,
            number,
        } => build_desktop_chip(&display_uuid, number, ctx),
        MenuTarget::CanvasBackground => build_canvas_background(ctx),
        MenuTarget::WorkspaceRow { profile_id } => build_workspace_row(profile_id, ctx),
        MenuTarget::ShortcutRow { shortcut_id } => build_shortcut_row(shortcut_id, ctx),
        MenuTarget::LiveWindow { pid, window_id } => build_live_window(pid, window_id, ctx),
        MenuTarget::SwitcherAppTile { app_key } => build_switcher_app_tile(&app_key, ctx),
        MenuTarget::SwitcherWorkspaceCard { profile_id } => {
            build_switcher_workspace_card(profile_id, ctx)
        }
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "assembles all window-tile context menu sections and conditional submenus from one truth table"
)]
fn build_window_tile(window_id: Uuid, ctx: &MenuContext) -> Vec<MenuEntry> {
    let win = ctx.window.as_ref();
    let is_fs = win.is_some_and(|w| w.is_full_screen);
    let is_min = win.is_some_and(|w| w.is_minimized);
    let restore_on = win.is_none_or(|w| w.restore);
    let locked = win.is_some_and(|w| w.locked);
    let disp_uuid = win.map_or("", |w| w.display_uuid.as_str());
    let desktop_count = ctx
        .displays
        .iter()
        .find(|d| d.uuid.eq_ignore_ascii_case(disp_uuid))
        .map_or(1, |d| d.desktop_count.max(1));

    let mut out = vec![
        item(
            MenuCommand::SelectWindow(window_id),
            "workspaces.menu.select",
        ),
        item(
            MenuCommand::ZoomToWindow(window_id),
            "workspaces.menu.zoom_to_window",
        ),
        sep(),
    ];

    if !is_fs {
        let mut sizes: Vec<MenuEntry> = ctx
            .size_presets
            .iter()
            .filter(|p| p.show_in_menus)
            .map(|p| {
                let mut e = dynamic_item(
                    MenuCommand::ApplyWindowSize {
                        window_id,
                        preset_id: p.id,
                    },
                    "",
                    p.title.clone(),
                );
                e.shortcut.clone_from(&p.hotkey);
                if let Some(w) = win
                    && w.matched_preset_id == Some(p.id)
                {
                    e.checked = Some(true);
                }
                e
            })
            .collect();
        sizes.push(sep());
        sizes.push(item(
            MenuCommand::FitWindowToGrid(window_id),
            "workspaces.menu.fit_to_grid",
        ));
        out.push(submenu("workspaces.menu.size", sizes));
    }

    if ctx.zone_count > 0 && !is_fs {
        let zones: Vec<MenuEntry> = (0..ctx.zone_count)
            .map(|zi| {
                let num = zi + 1;
                let mut e = dynamic_item(
                    MenuCommand::AssignWindowToZone {
                        window_id,
                        zone_index: u16::try_from(zi).unwrap_or(u16::MAX),
                    },
                    "workspaces.menu.zone_number",
                    num.to_string(),
                );
                if num <= 9 {
                    e.key_hint = Some(num.to_string());
                }
                if let Some(w) = win
                    && w.zone_name
                        .as_deref()
                        .is_some_and(|zn| zn.ends_with(&num.to_string()))
                {
                    e.checked = Some(true);
                }
                e
            })
            .collect();
        out.push(submenu("workspaces.menu.zone", zones));
    }

    if ctx.displays.len() > 1 {
        let displays = ctx
            .displays
            .iter()
            .map(|d| {
                let mut e = dynamic_item(
                    MenuCommand::MoveWindowToDisplay {
                        window_id,
                        display_uuid: d.uuid.clone(),
                    },
                    "",
                    d.name.clone(),
                );
                if d.uuid.eq_ignore_ascii_case(disp_uuid) {
                    e.checked = Some(true);
                }
                e
            })
            .collect();
        out.push(submenu("workspaces.menu.move_to_display", displays));
    }

    let mut desktops: Vec<MenuEntry> = (1..=desktop_count)
        .map(|n| {
            let mut e = dynamic_item(
                MenuCommand::MoveWindowToDesktop {
                    window_id,
                    desktop: DesktopTarget::Number(n),
                },
                "workspaces.menu.desktop_number",
                n.to_string(),
            );
            if let Some(w) = win
                && !w.all_desktops
                && w.desktop_number == Some(n)
            {
                e.checked = Some(true);
            }
            e
        })
        .collect();
    desktops.push(sep());
    desktops.push(item(
        MenuCommand::MoveWindowToNewDesktop(window_id),
        "workspaces.menu.new_desktop",
    ));
    let mut all_d = item(
        MenuCommand::MoveWindowToDesktop {
            window_id,
            desktop: DesktopTarget::AllDesktops,
        },
        "workspaces.common.all_desktops",
    );
    all_d.checked = Some(win.is_some_and(|w| w.all_desktops));
    desktops.push(all_d);
    out.push(submenu("workspaces.menu.move_to_desktop", desktops));

    out.push(sep());

    let mut fs_entry = item(
        MenuCommand::ToggleWindowFullScreen(window_id),
        "workspaces.menu.full_screen",
    );
    fs_entry.checked = Some(is_fs);
    out.push(fs_entry);

    let mut min_entry = item(
        MenuCommand::ToggleWindowMinimized(window_id),
        "workspaces.menu.start_minimized",
    );
    min_entry.checked = Some(is_min);
    out.push(min_entry);

    if ctx.stage_manager_on {
        let active_stage = win.and_then(|w| w.is_active_stage);
        let mut st_active = item(
            MenuCommand::SetWindowStage {
                window_id,
                active: true,
            },
            "workspaces.menu.stage_active",
        );
        st_active.checked = Some(active_stage == Some(true));
        let mut st_strip = item(
            MenuCommand::SetWindowStage {
                window_id,
                active: false,
            },
            "workspaces.menu.stage_strip",
        );
        st_strip.checked = Some(active_stage == Some(false));
        out.push(submenu("workspaces.menu.stage", vec![st_active, st_strip]));
    }

    let mut restore_entry = item(
        MenuCommand::ToggleWindowRestore(window_id),
        "workspaces.menu.restore_window",
    );
    restore_entry.checked = Some(restore_on);
    out.push(restore_entry);

    let title_rule = win.map(|w| &w.title_match);
    let has_doc = win.is_some_and(|w| w.has_document_path);
    let mut tm_any = item(
        MenuCommand::SetWindowTitleMatch {
            window_id,
            rule: TitleMatchKind::Any,
        },
        "workspaces.inspector.title_any",
    );
    tm_any.checked = Some(matches!(title_rule, Some(TitleMatch::Any) | None));
    let mut tm_contains = item(
        MenuCommand::SetWindowTitleMatch {
            window_id,
            rule: TitleMatchKind::Contains,
        },
        "workspaces.inspector.title_contains",
    );
    tm_contains.checked = Some(matches!(title_rule, Some(TitleMatch::Contains(_))));
    let mut tm_exact = item(
        MenuCommand::SetWindowTitleMatch {
            window_id,
            rule: TitleMatchKind::Exact,
        },
        "workspaces.inspector.title_exact",
    );
    tm_exact.checked = Some(matches!(title_rule, Some(TitleMatch::Exact(_))));
    let mut tm_regex = item(
        MenuCommand::SetWindowTitleMatch {
            window_id,
            rule: TitleMatchKind::Regex,
        },
        "workspaces.inspector.title_regex",
    );
    tm_regex.checked = Some(matches!(title_rule, Some(TitleMatch::Regex(_))));
    let mut tm_doc = item(
        MenuCommand::SetWindowTitleMatch {
            window_id,
            rule: TitleMatchKind::DocumentPath,
        },
        "workspaces.menu.document_path",
    );
    tm_doc.enabled = has_doc;
    out.push(submenu(
        "workspaces.menu.title_match",
        vec![tm_any, tm_contains, tm_exact, tm_regex, tm_doc],
    ));

    out.push(sep());

    let mut front = item(
        MenuCommand::BringWindowToFront(window_id),
        "workspaces.menu.bring_to_front",
    );
    front.enabled = !win.is_some_and(|w| w.is_front);
    out.push(front);

    let mut back = item(
        MenuCommand::SendWindowToBack(window_id),
        "workspaces.menu.send_to_back",
    );
    back.enabled = !win.is_some_and(|w| w.is_back);
    out.push(back);

    out.push(item(
        MenuCommand::DuplicateWindow(window_id),
        "workspaces.common.duplicate",
    ));

    let mut lock_entry = item(
        MenuCommand::ToggleWindowLocked(window_id),
        "workspaces.menu.lock_position",
    );
    lock_entry.checked = Some(locked);
    out.push(lock_entry);

    let mut apply_live = item(
        MenuCommand::ApplyTileToLiveWindow(window_id),
        "workspaces.menu.apply_live_now",
    );
    apply_live.enabled = ctx.agent_connected;
    out.push(apply_live);

    out.push(sep());
    let mut rem = item(
        MenuCommand::RemoveWindow(window_id),
        "workspaces.menu.remove",
    );
    rem.key_hint = Some("⌫".to_owned());
    rem.danger = true;
    out.push(rem);

    out
}

#[expect(
    clippy::too_many_lines,
    reason = "one exhaustive match or pipeline over its cases; each step is short and splitting would only move them apart"
)]
fn build_monitor(display_uuid: &str, ctx: &MenuContext) -> Vec<MenuEntry> {
    let tools = tools_for(ctx, display_uuid);
    let du = display_uuid.to_owned();

    let is_grid = |cols: u16, rows: u16| {
        tools.grid_enabled
            && tools.grid
                == GridSpec {
                    columns: cols,
                    rows,
                    gap: tools.grid.gap,
                }
    };
    let mut grid_off = item(
        MenuCommand::SetMonitorGrid {
            display_uuid: du.clone(),
            grid: None,
        },
        "workspaces.tools.grid_off",
    );
    grid_off.checked = Some(!tools.grid_enabled);
    let mut grid_s = item(
        MenuCommand::SetMonitorGrid {
            display_uuid: du.clone(),
            grid: Some((24, 12)),
        },
        "workspaces.tools.grid_small",
    );
    grid_s.checked = Some(is_grid(24, 12));
    let mut grid_m = item(
        MenuCommand::SetMonitorGrid {
            display_uuid: du.clone(),
            grid: Some((12, 6)),
        },
        "workspaces.tools.grid_medium",
    );
    grid_m.checked = Some(is_grid(12, 6));
    let mut grid_l = item(
        MenuCommand::SetMonitorGrid {
            display_uuid: du.clone(),
            grid: Some((6, 3)),
        },
        "workspaces.tools.grid_large",
    );
    grid_l.checked = Some(is_grid(6, 3));
    let grid_custom = item(
        MenuCommand::OpenCustomGrid(du.clone()),
        "workspaces.menu.grid_custom",
    );

    let mut mag = item(
        MenuCommand::ToggleMonitorMagnet(du.clone()),
        "workspaces.menu.magnet",
    );
    mag.checked = Some(tools.magnet_enabled);
    mag.key_hint = Some("M".to_owned());

    let mut link = item(
        MenuCommand::ToggleMonitorLink(du.clone()),
        "workspaces.menu.link",
    );
    link.checked = Some(tools.link_enabled);
    link.key_hint = Some("L".to_owned());

    let mut overlap = item(
        MenuCommand::ToggleMonitorOverlap(du.clone()),
        "workspaces.menu.overlap_lock",
    );
    overlap.checked = Some(tools.overlap_lock);
    overlap.key_hint = Some("O".to_owned());

    let mut snap = item(
        MenuCommand::ToggleMonitorSnapToZones(du.clone()),
        "workspaces.menu.snap",
    );
    snap.checked = Some(tools.snap_to_zones);

    let layout_children: Vec<MenuEntry> = [
        LayoutPreset::Halves,
        LayoutPreset::Thirds,
        LayoutPreset::TwoThirdsLeft,
        LayoutPreset::TwoThirdsRight,
        LayoutPreset::Quarters,
        LayoutPreset::FocusCenter,
    ]
    .into_iter()
    .map(|preset| {
        item(
            MenuCommand::ApplyMonitorLayoutPreset {
                display_uuid: du.clone(),
                preset,
            },
            layout_preset_label_key(preset),
        )
    })
    .collect();

    let auto_children: Vec<MenuEntry> = [
        AutoLayoutPreset::Columns,
        AutoLayoutPreset::Rows,
        AutoLayoutPreset::Grid,
        AutoLayoutPreset::MainAndStack,
        AutoLayoutPreset::CenterFocus,
    ]
    .into_iter()
    .map(|preset| {
        item(
            MenuCommand::AutoLayoutMonitor {
                display_uuid: du.clone(),
                preset,
            },
            auto_layout_label_key(preset),
        )
    })
    .collect();

    let mut clear_mon = item(
        MenuCommand::ClearMonitor(du.clone()),
        "workspaces.menu.clear_monitor",
    );
    clear_mon.danger = true;

    vec![
        item(
            MenuCommand::FocusMonitor(du.clone()),
            "workspaces.menu.focus_monitor",
        ),
        item(
            MenuCommand::ZoomToMonitor(du.clone()),
            "workspaces.menu.zoom_to_monitor",
        ),
        item(
            MenuCommand::AddAppOnMonitor(du.clone()),
            "workspaces.menu.add_app_here",
        ),
        item(
            MenuCommand::AddDesktopOnMonitor(du.clone()),
            "workspaces.menu.add_desktop",
        ),
        sep(),
        submenu(
            "workspaces.tools.grid",
            vec![grid_off, grid_s, grid_m, grid_l, sep(), grid_custom],
        ),
        mag,
        link,
        overlap,
        snap,
        sep(),
        submenu("workspaces.menu.apply_layout", layout_children),
        submenu("workspaces.menu.auto_layout", auto_children),
        sep(),
        item(
            MenuCommand::CaptureMonitorIntoWorkspace(du.clone()),
            "workspaces.menu.capture_monitor",
        ),
        item(
            MenuCommand::RestoreOnlyMonitor(du),
            "workspaces.menu.restore_only_monitor",
        ),
        sep(),
        clear_mon,
    ]
}

fn build_desktop_chip(display_uuid: &str, number: u32, ctx: &MenuContext) -> Vec<MenuEntry> {
    let du = display_uuid.to_owned();
    let count = ctx
        .displays
        .iter()
        .find(|d| d.uuid.eq_ignore_ascii_case(display_uuid))
        .map_or(1, |d| d.desktop_count.max(1));

    let mut move_left = item(
        MenuCommand::MoveDesktop {
            display_uuid: du.clone(),
            number,
            delta: -1,
        },
        "workspaces.menu.move_left",
    );
    move_left.enabled = number > 1;

    let mut move_right = item(
        MenuCommand::MoveDesktop {
            display_uuid: du.clone(),
            number,
            delta: 1,
        },
        "workspaces.menu.move_right",
    );
    move_right.enabled = number < count;

    let mut delete_desk = item(
        MenuCommand::DeleteDesktop {
            display_uuid: du.clone(),
            number,
        },
        "workspaces.menu.delete_desktop",
    );
    delete_desk.enabled = count > 1;
    delete_desk.danger = true;

    vec![
        item(
            MenuCommand::SelectDesktop {
                display_uuid: du.clone(),
                number,
            },
            "workspaces.menu.select",
        ),
        item(
            MenuCommand::RestoreOnlyDesktop {
                display_uuid: du.clone(),
                number,
            },
            "workspaces.menu.restore_only_desktop",
        ),
        item(
            MenuCommand::AddAppOnDesktop {
                display_uuid: du,
                number,
            },
            "workspaces.menu.add_app_dots",
        ),
        sep(),
        move_left,
        move_right,
        sep(),
        delete_desk,
    ]
}

fn build_canvas_background(ctx: &MenuContext) -> Vec<MenuEntry> {
    let mut add_app = item(MenuCommand::AddApp, "workspaces.menu.add_app_dots");
    add_app.key_hint = Some("⇧⌘A".to_owned());

    let mut paste = item(MenuCommand::PasteWindow, "workspaces.menu.paste_window");
    paste.enabled = ctx.can_paste_window;

    let mut grid = item(MenuCommand::ToggleShowGrid, "workspaces.menu.show_grid");
    grid.checked = Some(ctx.show_grid);
    grid.key_hint = Some("G".to_owned());

    let mut legend = item(MenuCommand::ToggleShowLegend, "workspaces.menu.show_legend");
    legend.checked = Some(ctx.show_legend);

    vec![
        add_app,
        item(
            MenuCommand::AddFolderOrFile,
            "workspaces.menu.add_folder_or_file",
        ),
        paste,
        item(MenuCommand::SyncFromLive, "workspaces.menu.sync_from_live"),
        sep(),
        item(MenuCommand::FitAll, "workspaces.menu.fit_all"),
        item(MenuCommand::ActualSize, "workspaces.menu.actual_size"),
        sep(),
        grid,
        legend,
    ]
}

fn build_workspace_row(profile_id: Uuid, ctx: &MenuContext) -> Vec<MenuEntry> {
    let profile = ctx.profile.as_ref();
    let mut run = item(MenuCommand::RunProfile(profile_id), "workspaces.common.run");
    run.key_hint = Some("⌘↩".to_owned());
    if let Some(p) = profile {
        run.shortcut.clone_from(&p.hotkey);
    }

    let mut preview = item(
        MenuCommand::PreviewProfile(profile_id),
        "workspaces.common.preview",
    );
    preview.key_hint = Some("⇧⌘P".to_owned());

    let icon_children: Vec<MenuEntry> = [
        ActionRingIcon::Layers,
        ActionRingIcon::Grid,
        ActionRingIcon::Monitor,
        ActionRingIcon::Terminal,
        ActionRingIcon::Globe,
        ActionRingIcon::Folder,
        ActionRingIcon::Star,
        ActionRingIcon::Play,
    ]
    .into_iter()
    .map(|icon| {
        let mut e = item(
            MenuCommand::SetProfileIcon { profile_id, icon },
            icon.translation_key(),
        );
        e.checked = Some(profile.is_some_and(|p| p.icon == icon));
        e
    })
    .collect();

    let mut switcher = item(
        MenuCommand::ToggleProfileShowInSwitcher(profile_id),
        "workspaces.inspector.show_in_switcher",
    );
    switcher.checked = Some(profile.is_none_or(|p| p.show_in_switcher));

    let mut delete = item(
        MenuCommand::DeleteProfile(profile_id),
        "workspaces.common.delete",
    );
    delete.danger = true;

    let mut out = vec![run];
    if ctx.displays.len() > 1 {
        let on_displays = ctx
            .displays
            .iter()
            .map(|d| {
                dynamic_item(
                    MenuCommand::RunProfileOnDisplay {
                        profile_id,
                        display_uuid: d.uuid.clone(),
                    },
                    "",
                    d.name.clone(),
                )
            })
            .collect();
        out.push(submenu("workspaces.menu.run_on_display", on_displays));
    }
    out.extend([
        preview,
        item(MenuCommand::EditProfile(profile_id), "workspaces.menu.edit"),
        item(
            MenuCommand::UpdateProfileFromLive(profile_id),
            "workspaces.menu.update_from_desktop",
        ),
        sep(),
        item(
            MenuCommand::DuplicateProfile(profile_id),
            "workspaces.common.duplicate",
        ),
        item(
            MenuCommand::RenameProfile(profile_id),
            "workspaces.menu.rename",
        ),
        item(
            MenuCommand::SetProfileHotkey(profile_id),
            "workspaces.menu.keyboard_shortcut",
        ),
        item(
            MenuCommand::AssignProfileToMouse(profile_id),
            "workspaces.menu.assign_to_mouse",
        ),
        submenu("workspaces.inspector.icon_label", icon_children),
        switcher,
        item(
            MenuCommand::ExportProfile(profile_id),
            "workspaces.menu.export",
        ),
        sep(),
        delete,
    ]);
    out
}

fn build_shortcut_row(shortcut_id: Uuid, ctx: &MenuContext) -> Vec<MenuEntry> {
    let sc = ctx.shortcut.as_ref();
    let mut run = item(
        MenuCommand::RunShortcut(shortcut_id),
        "workspaces.common.run",
    );
    if let Some(s) = sc {
        run.shortcut.clone_from(&s.hotkey);
    }
    let mut switcher = item(
        MenuCommand::ToggleShortcutShowInSwitcher(shortcut_id),
        "workspaces.inspector.show_in_switcher",
    );
    switcher.checked = Some(sc.is_none_or(|s| s.show_in_switcher));

    let mut delete = item(
        MenuCommand::DeleteShortcut(shortcut_id),
        "workspaces.common.delete",
    );
    delete.danger = true;

    vec![
        run,
        item(
            MenuCommand::TestRunShortcut(shortcut_id),
            "workspaces.menu.test_run",
        ),
        item(
            MenuCommand::EditShortcut(shortcut_id),
            "workspaces.menu.edit",
        ),
        sep(),
        item(
            MenuCommand::DuplicateShortcut(shortcut_id),
            "workspaces.common.duplicate",
        ),
        item(
            MenuCommand::RenameShortcut(shortcut_id),
            "workspaces.menu.rename",
        ),
        item(
            MenuCommand::SetShortcutHotkey(shortcut_id),
            "workspaces.menu.keyboard_shortcut",
        ),
        item(
            MenuCommand::AssignShortcutToMouse(shortcut_id),
            "workspaces.menu.assign_to_mouse",
        ),
        switcher,
        item(
            MenuCommand::ExportShortcut(shortcut_id),
            "workspaces.menu.export",
        ),
        sep(),
        delete,
    ]
}

#[expect(
    clippy::too_many_lines,
    reason = "one exhaustive match or pipeline over its cases; each step is short and splitting would only move them apart"
)]
fn build_live_window(pid: i32, window_id: u32, ctx: &MenuContext) -> Vec<MenuEntry> {
    let win = ctx.window.as_ref();
    let disp_uuid = win.map_or("", |w| w.display_uuid.as_str());
    let desktop_count = ctx
        .displays
        .iter()
        .find(|d| d.uuid.eq_ignore_ascii_case(disp_uuid))
        .map_or(1, |d| d.desktop_count.max(1));

    let sizes: Vec<MenuEntry> = ctx
        .size_presets
        .iter()
        .filter(|p| p.show_in_menus)
        .map(|p| {
            let mut e = dynamic_item(
                MenuCommand::LiveApplySize {
                    pid,
                    window_id,
                    preset_id: p.id,
                },
                "",
                p.title.clone(),
            );
            e.shortcut.clone_from(&p.hotkey);
            e
        })
        .collect();

    let mut out = vec![submenu("workspaces.menu.size", sizes)];
    if ctx.displays.len() > 1 {
        let displays = ctx
            .displays
            .iter()
            .map(|d| {
                dynamic_item(
                    MenuCommand::LiveMoveToDisplay {
                        pid,
                        window_id,
                        display_uuid: d.uuid.clone(),
                    },
                    "",
                    d.name.clone(),
                )
            })
            .collect();
        out.push(submenu("workspaces.menu.move_to_display", displays));
    }

    let desktops: Vec<MenuEntry> = (1..=desktop_count)
        .map(|n| {
            dynamic_item(
                MenuCommand::LiveMoveToDesktop {
                    pid,
                    window_id,
                    desktop: DesktopTarget::Number(n),
                },
                "workspaces.menu.desktop_number",
                n.to_string(),
            )
        })
        .collect();
    out.push(submenu("workspaces.menu.move_to_desktop", desktops));
    out.push(sep());
    out.push(item(
        MenuCommand::LiveToggleFullScreen { pid, window_id },
        "workspaces.menu.full_screen",
    ));
    out.push(item(
        MenuCommand::LiveMinimize { pid, window_id },
        "workspaces.menu.minimize",
    ));
    if ctx.stage_manager_on {
        out.push(item(
            MenuCommand::LiveBringToActiveStage { pid, window_id },
            "workspaces.menu.bring_to_active_stage",
        ));
    }
    let arrange: Vec<MenuEntry> = [
        AutoLayoutPreset::Columns,
        AutoLayoutPreset::Rows,
        AutoLayoutPreset::Grid,
        AutoLayoutPreset::MainAndStack,
        AutoLayoutPreset::CenterFocus,
    ]
    .into_iter()
    .map(|preset| {
        item(
            MenuCommand::LiveArrangeDisplay {
                display_uuid: disp_uuid.to_owned(),
                preset,
            },
            auto_layout_label_key(preset),
        )
    })
    .collect();
    out.push(submenu("workspaces.menu.arrange_this_display", arrange));

    if !ctx.workspaces.is_empty() {
        let ws_children = ctx
            .workspaces
            .iter()
            .map(|w| {
                dynamic_item(
                    MenuCommand::LiveAddToWorkspace {
                        pid,
                        window_id,
                        profile_id: w.id,
                    },
                    "",
                    w.name.clone(),
                )
            })
            .collect();
        out.push(submenu("workspaces.menu.add_to_workspace", ws_children));
    }

    out.push(item(
        MenuCommand::LiveSaveAsShortcut { pid, window_id },
        "workspaces.menu.save_as_shortcut",
    ));
    out.push(item(
        MenuCommand::LivePinToSwitcher { pid, window_id },
        "workspaces.menu.pin_to_switcher_tile",
    ));
    out.push(sep());
    let mut undo = item(MenuCommand::LiveUndo, "workspaces.menu.undo_last_change");
    undo.enabled = ctx.can_live_undo;
    out.push(undo);
    out
}

/// Open, Hide, Quit and Show in Finder for a switcher app tile.
fn switcher_app_commands(app_key: &str) -> Vec<MenuEntry> {
    // No "Open": a click on the tile already opens the app.
    [
        (SwitcherAppCommand::Hide, "workspaces.menu.app_hide"),
        (SwitcherAppCommand::Quit, "workspaces.menu.app_quit"),
        (SwitcherAppCommand::Reveal, "workspaces.menu.app_reveal"),
    ]
    .into_iter()
    .map(|(command, label)| {
        let mut e = item(
            MenuCommand::SwitcherApp {
                app_key: app_key.to_owned(),
                command,
            },
            label,
        );
        e.danger = command == SwitcherAppCommand::Quit;
        e
    })
    .collect()
}

/// The placement a `SwitcherAppTile` entry applies, or `None` for one that is
/// not a placement (app commands, pins, separators). This is what pinning that
/// entry stores.
#[must_use]
pub fn switcher_entry_placement(
    command: &MenuCommand,
    displays: &[MenuDisplayInfo],
) -> Option<WindowPlacement> {
    match command {
        MenuCommand::SwitcherApplySize { preset_id, .. } => Some(WindowPlacement {
            display: DisplayRole::Current,
            desktop: DesktopTarget::Current,
            size: SizeTarget::Preset(*preset_id),
        }),
        MenuCommand::SwitcherOpenOnDisplay {
            display_uuid,
            full_screen,
            ..
        } => Some(WindowPlacement {
            display: DisplayRole::Specific {
                uuid: display_uuid.clone(),
                name: displays
                    .iter()
                    .find(|d| d.uuid == *display_uuid)
                    .map_or_else(|| display_uuid.clone(), |d| d.name.clone()),
            },
            desktop: DesktopTarget::Current,
            size: if *full_screen {
                SizeTarget::Preset(PRESET_FULL_SCREEN_ID)
            } else {
                SizeTarget::KeepCurrent
            },
        }),
        MenuCommand::SwitcherMoveToDesktop { desktop, .. } => Some(WindowPlacement {
            display: DisplayRole::Current,
            desktop: *desktop,
            size: SizeTarget::KeepCurrent,
        }),
        _ => None,
    }
}

/// The pin that `command` toggles off in pin mode: the pin it names, or the
/// pin holding the same placement.
#[must_use]
pub fn switcher_entry_pin(command: &MenuCommand, ctx: &MenuContext) -> Option<Uuid> {
    if let MenuCommand::SwitcherApplyPin { pin_id, .. } = command {
        return Some(*pin_id);
    }
    let placement = switcher_entry_placement(command, &ctx.displays)?;
    ctx.pinned_setups
        .iter()
        .find(|p| same_placement(&p.placement, &placement))
        .map(|p| p.id)
}

/// In pin mode, mark a placement entry with whether it is pinned.
fn pin_state(mut entry: MenuEntry, ctx: &MenuContext) -> MenuEntry {
    if ctx.pin_mode {
        entry.checked = Some(switcher_entry_pin(&entry.command, ctx).is_some());
        if let Some(alt) = entry.alt.take() {
            entry.alt = Some(Box::new(pin_state(*alt, ctx)));
        }
    }
    entry
}

/// The right-click menu of an App Switcher app tile. Normal mode: pins (1–6),
/// sizes, displays (with full screen as each row's second action), Desktops when
/// there are several, then Hide / Quit / Show in Finder. Pin mode swaps the app
/// commands for "Pin current window setup" and "Manage in Workspaces", and marks
/// every placement with whether it is pinned.
fn build_switcher_app_tile(app_key: &str, ctx: &MenuContext) -> Vec<MenuEntry> {
    let key = app_key.to_owned();
    let mut out = Vec::new();
    for (idx, pin) in ctx.pinned_setups.iter().take(MAX_PINNED_SETUPS).enumerate() {
        let label = pin
            .title
            .clone()
            .unwrap_or_else(|| format!("{:?}", pin.placement.display));
        let mut e = dynamic_item(
            MenuCommand::SwitcherApplyPin {
                app_key: key.clone(),
                pin_id: pin.id,
            },
            "",
            label,
        );
        e.key_hint = Some((idx + 1).to_string());
        out.push(pin_state(e, ctx));
    }
    if ctx.pin_mode {
        let mut current = item(
            MenuCommand::SwitcherPinCurrent {
                app_key: key.clone(),
            },
            "workspaces.menu.pin_current_setup",
        );
        current.enabled = ctx.pinned_setups.len() < MAX_PINNED_SETUPS;
        out.push(current);
    }
    if !out.is_empty() {
        out.push(sep());
    }

    let sizes = ctx
        .size_presets
        .iter()
        .filter(|p| p.show_in_menus)
        .map(|p| {
            let e = dynamic_item(
                MenuCommand::SwitcherApplySize {
                    app_key: key.clone(),
                    preset_id: p.id,
                },
                "",
                p.title.clone(),
            );
            pin_state(e, ctx)
        })
        .collect();
    out.push(submenu("workspaces.menu.size", sizes));

    let displays: Vec<MenuEntry> = ctx
        .displays
        .iter()
        .map(|d| {
            let open = |full_screen| MenuCommand::SwitcherOpenOnDisplay {
                app_key: key.clone(),
                display_uuid: d.uuid.clone(),
                full_screen,
            };
            let mut e = dynamic_item(open(false), "", d.name.clone());
            e.alt = Some(Box::new(item(open(true), "workspaces.menu.full_screen")));
            pin_state(e, ctx)
        })
        .collect();
    if !displays.is_empty() {
        out.push(submenu("workspaces.menu.display", displays));
    }

    let desktop_count = ctx.displays.first().map_or(1, |d| d.desktop_count.max(1));
    if desktop_count > 1 {
        let desktops = (1..=desktop_count)
            .map(|n| {
                let e = dynamic_item(
                    MenuCommand::SwitcherMoveToDesktop {
                        app_key: key.clone(),
                        desktop: DesktopTarget::Number(n),
                    },
                    "workspaces.menu.desktop_number",
                    n.to_string(),
                );
                pin_state(e, ctx)
            })
            .collect();
        out.push(submenu("workspaces.menu.move_to_desktop", desktops));
    }
    out.push(sep());
    if ctx.pin_mode {
        out.push(item(
            MenuCommand::SwitcherEditPins { app_key: key },
            "workspaces.menu.manage_pins",
        ));
    } else {
        out.extend(switcher_app_commands(&key));
    }
    out
}

fn build_switcher_workspace_card(profile_id: Uuid, ctx: &MenuContext) -> Vec<MenuEntry> {
    let mut out = vec![item(
        MenuCommand::SwitcherRunWorkspace(profile_id),
        "workspaces.common.run",
    )];
    if ctx.displays.len() > 1 {
        let on_displays = ctx
            .displays
            .iter()
            .map(|d| {
                dynamic_item(
                    MenuCommand::SwitcherRunWorkspaceOnDisplay {
                        profile_id,
                        display_uuid: d.uuid.clone(),
                    },
                    "",
                    d.name.clone(),
                )
            })
            .collect();
        out.push(submenu("workspaces.menu.run_on_display", on_displays));
    }
    out.push(item(
        MenuCommand::SwitcherEditWorkspace(profile_id),
        "workspaces.menu.edit_in_studio",
    ));
    out.push(item(
        MenuCommand::SwitcherUpdateWorkspace(profile_id),
        "workspaces.menu.update_from_desktop",
    ));
    out
}

/// Case-insensitive subsequence + prefix fuzzy matcher for the ⌘K command palette.
/// Returns `None` if `query` characters do not appear in order in `haystack`.
#[must_use]
pub fn fuzzy_score(query: &str, haystack: &str) -> Option<u32> {
    let q_chars: Vec<char> = query.trim().chars().flat_map(char::to_lowercase).collect();
    if q_chars.is_empty() {
        return Some(1);
    }
    let h_chars: Vec<char> = haystack.chars().flat_map(char::to_lowercase).collect();
    let q_str: String = q_chars.iter().collect();
    let h_str: String = h_chars.iter().collect();

    let mut score: u32 = 10;
    if h_str == q_str {
        score += 400;
    } else if h_str.starts_with(&q_str) {
        score += 250;
    } else if h_str.contains(&q_str) {
        score += 120;
    }

    let mut qi = 0_usize;
    let mut consecutive = 0_u32;
    let mut prev_was_sep = true;
    for hc in &h_chars {
        if qi < q_chars.len() && *hc == q_chars[qi] {
            score += 15 + consecutive * 8 + if prev_was_sep { 20 } else { 0 };
            consecutive += 1;
            qi += 1;
        } else {
            consecutive = 0;
        }
        prev_was_sep = !hc.is_alphanumeric();
    }

    (qi == q_chars.len()).then_some(score)
}

/// Flatten hierarchical [`MenuEntry`] trees (skipping separators and disabled commands)
/// into searchable [`PaletteEntry`] items.
#[must_use]
pub fn flatten_entries_for_palette(
    entries: &[MenuEntry],
    category_key: &'static str,
) -> Vec<PaletteEntry> {
    let mut out = Vec::new();
    flatten_into(entries, category_key, &mut out);
    out
}

fn flatten_into(entries: &[MenuEntry], category_key: &'static str, out: &mut Vec<PaletteEntry>) {
    for entry in entries {
        if matches!(entry.command, MenuCommand::Separator) || !entry.enabled {
            continue;
        }
        if matches!(entry.command, MenuCommand::Submenu) {
            flatten_into(&entry.children, category_key, out);
        } else {
            out.push(PaletteEntry {
                command: entry.command.clone(),
                label_key: entry.label_key,
                dynamic_label: entry.dynamic_label.clone(),
                category_key,
                key_hint: entry.key_hint.clone(),
                shortcut: entry.shortcut.clone(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use openlogi_core::workspaces::{
        CanvasTools, DesktopTarget, DisplayRole, PRESET_MAXIMIZE_ID, SizeTarget, TilePinnedSetup,
        WindowPlacement, default_window_size_presets,
    };
    use uuid::Uuid;

    use super::{
        MenuCommand, MenuContext, MenuDisplayInfo, MenuEntry, MenuTarget, MenuWindowInfo,
        SwitcherAppCommand, build, fuzzy_score, switcher_entry_pin, switcher_entry_placement,
    };

    fn display(uuid: &str, name: &str, desktop_count: u32) -> MenuDisplayInfo {
        MenuDisplayInfo {
            uuid: uuid.to_owned(),
            name: name.to_owned(),
            desktop_count,
        }
    }

    fn base_window(id: Uuid) -> MenuWindowInfo {
        MenuWindowInfo {
            id,
            display_uuid: "DISP-1".to_owned(),
            desktop_number: Some(1),
            all_desktops: false,
            is_full_screen: false,
            is_minimized: false,
            restore: true,
            locked: false,
            title_match: crate::profile::TitleMatch::Any,
            has_document_path: false,
            is_active_stage: Some(true),
            zone_name: None,
            matched_preset_id: None,
            is_front: true,
            is_back: false,
        }
    }

    fn find_by_key<'a>(entries: &'a [MenuEntry], key: &str) -> Option<&'a MenuEntry> {
        entries.iter().find(|e| e.label_key == key)
    }

    #[test]
    fn one_display_hides_move_to_display_two_displays_shows_it() {
        let win_id = Uuid::from_u128(1);
        let ctx_one = MenuContext {
            displays: vec![display("DISP-1", "Main", 1)],
            size_presets: default_window_size_presets(),
            window: Some(base_window(win_id)),
            ..MenuContext::default()
        };
        let one_entries = build(MenuTarget::WindowTile { window_id: win_id }, &ctx_one);
        assert!(find_by_key(&one_entries, "workspaces.menu.move_to_display").is_none());

        let ctx_two = MenuContext {
            displays: vec![display("DISP-1", "Main", 1), display("DISP-2", "Studio", 2)],
            size_presets: default_window_size_presets(),
            window: Some(base_window(win_id)),
            ..MenuContext::default()
        };
        let two_entries = build(MenuTarget::WindowTile { window_id: win_id }, &ctx_two);
        let move_entry = find_by_key(&two_entries, "workspaces.menu.move_to_display")
            .expect("Move to display must appear with 2+ displays");
        assert_eq!(move_entry.children.len(), 2);
    }

    #[test]
    fn full_screen_tile_hides_size_submenu() {
        let win_id = Uuid::from_u128(2);
        let mut win = base_window(win_id);
        win.is_full_screen = true;
        let ctx = MenuContext {
            displays: vec![display("DISP-1", "Main", 1)],
            size_presets: default_window_size_presets(),
            window: Some(win),
            ..MenuContext::default()
        };
        let entries = build(MenuTarget::WindowTile { window_id: win_id }, &ctx);
        assert!(find_by_key(&entries, "workspaces.menu.size").is_none());
        let fs = find_by_key(&entries, "workspaces.menu.full_screen").expect("Full screen entry");
        assert_eq!(fs.checked, Some(true));
    }

    #[test]
    fn desktop_chip_move_and_delete_bounds() {
        let ctx_single = MenuContext {
            displays: vec![display("DISP-1", "Main", 1)],
            ..MenuContext::default()
        };
        let single = build(
            MenuTarget::DesktopChip {
                display_uuid: "DISP-1".to_owned(),
                number: 1,
            },
            &ctx_single,
        );
        assert!(
            !find_by_key(&single, "workspaces.menu.move_left")
                .unwrap()
                .enabled
        );
        assert!(
            !find_by_key(&single, "workspaces.menu.move_right")
                .unwrap()
                .enabled
        );
        assert!(
            !find_by_key(&single, "workspaces.menu.delete_desktop")
                .unwrap()
                .enabled
        );

        let ctx_multi = MenuContext {
            displays: vec![display("DISP-1", "Main", 3)],
            ..MenuContext::default()
        };
        let middle = build(
            MenuTarget::DesktopChip {
                display_uuid: "DISP-1".to_owned(),
                number: 2,
            },
            &ctx_multi,
        );
        assert!(
            find_by_key(&middle, "workspaces.menu.move_left")
                .unwrap()
                .enabled
        );
        assert!(
            find_by_key(&middle, "workspaces.menu.move_right")
                .unwrap()
                .enabled
        );
        assert!(
            find_by_key(&middle, "workspaces.menu.delete_desktop")
                .unwrap()
                .enabled
        );

        let last = build(
            MenuTarget::DesktopChip {
                display_uuid: "DISP-1".to_owned(),
                number: 3,
            },
            &ctx_multi,
        );
        assert!(
            find_by_key(&last, "workspaces.menu.move_left")
                .unwrap()
                .enabled
        );
        assert!(
            !find_by_key(&last, "workspaces.menu.move_right")
                .unwrap()
                .enabled
        );
    }

    #[test]
    fn checked_states_follow_tools_and_window_options() {
        let win_id = Uuid::from_u128(3);
        let mut win = base_window(win_id);
        win.locked = true;
        win.is_minimized = true;
        win.restore = false;

        let tools = CanvasTools {
            magnet_enabled: false,
            link_enabled: true,
            overlap_lock: true,
            snap_to_zones: false,
            ..CanvasTools::default()
        };
        let mut ctx = MenuContext {
            displays: vec![display("DISP-1", "Main", 1)],
            size_presets: default_window_size_presets(),
            window: Some(win),
            ..MenuContext::default()
        };
        ctx.monitor_tools.insert("DISP-1".to_owned(), tools);

        let mon_entries = build(
            MenuTarget::Monitor {
                display_uuid: "DISP-1".to_owned(),
            },
            &ctx,
        );
        assert_eq!(
            find_by_key(&mon_entries, "workspaces.menu.magnet")
                .unwrap()
                .checked,
            Some(false)
        );
        assert_eq!(
            find_by_key(&mon_entries, "workspaces.menu.link")
                .unwrap()
                .checked,
            Some(true)
        );
        assert_eq!(
            find_by_key(&mon_entries, "workspaces.menu.overlap_lock")
                .unwrap()
                .checked,
            Some(true)
        );
        assert_eq!(
            find_by_key(&mon_entries, "workspaces.menu.snap")
                .unwrap()
                .checked,
            Some(false)
        );

        let win_entries = build(MenuTarget::WindowTile { window_id: win_id }, &ctx);
        assert_eq!(
            find_by_key(&win_entries, "workspaces.menu.start_minimized")
                .unwrap()
                .checked,
            Some(true)
        );
        assert_eq!(
            find_by_key(&win_entries, "workspaces.menu.restore_window")
                .unwrap()
                .checked,
            Some(false)
        );
        assert_eq!(
            find_by_key(&win_entries, "workspaces.menu.lock_position")
                .unwrap()
                .checked,
            Some(true)
        );
    }

    #[test]
    fn stage_entries_only_appear_when_stage_manager_on() {
        let win_id = Uuid::from_u128(4);
        let mut ctx = MenuContext {
            displays: vec![display("DISP-1", "Main", 1)],
            stage_manager_on: false,
            window: Some(base_window(win_id)),
            ..MenuContext::default()
        };
        let tile_off = build(MenuTarget::WindowTile { window_id: win_id }, &ctx);
        assert!(find_by_key(&tile_off, "workspaces.menu.stage").is_none());
        let live_off = build(
            MenuTarget::LiveWindow {
                pid: 1,
                window_id: 2,
            },
            &ctx,
        );
        assert!(find_by_key(&live_off, "workspaces.menu.bring_to_active_stage").is_none());

        ctx.stage_manager_on = true;
        let tile_on = build(MenuTarget::WindowTile { window_id: win_id }, &ctx);
        assert!(find_by_key(&tile_on, "workspaces.menu.stage").is_some());
        let live_on = build(
            MenuTarget::LiveWindow {
                pid: 1,
                window_id: 2,
            },
            &ctx,
        );
        assert!(find_by_key(&live_on, "workspaces.menu.bring_to_active_stage").is_some());
    }

    #[test]
    fn switcher_app_tile_shows_pinned_setups_first() {
        let pin_id = Uuid::from_u128(55);
        let ctx = MenuContext {
            displays: vec![display("DISP-1", "Main", 2)],
            size_presets: default_window_size_presets(),
            pinned_setups: vec![TilePinnedSetup {
                id: pin_id,
                title: Some("Max on Main".to_owned()),
                placement: WindowPlacement {
                    display: DisplayRole::Main,
                    desktop: DesktopTarget::Current,
                    size: SizeTarget::Preset(PRESET_MAXIMIZE_ID),
                },
            }],
            ..MenuContext::default()
        };
        let entries = build(
            MenuTarget::SwitcherAppTile {
                app_key: "com.apple.Safari".to_owned(),
            },
            &ctx,
        );
        assert_eq!(
            entries[0].command,
            MenuCommand::SwitcherApplyPin {
                app_key: "com.apple.Safari".to_owned(),
                pin_id,
            }
        );
        assert_eq!(entries[0].dynamic_label.as_deref(), Some("Max on Main"));
    }

    #[test]
    fn fuzzy_score_ranks_prefix_above_subsequence_and_rejects_mismatch() {
        let prefix = fuzzy_score("run w", "Run Work").expect("prefix matches");
        let subseq = fuzzy_score("rw", "Run Work").expect("subseq matches");
        assert!(prefix > subseq);
        assert!(fuzzy_score("xyz", "Run Work").is_none());
    }

    fn safari_menu(ctx: &MenuContext) -> Vec<MenuEntry> {
        build(
            MenuTarget::SwitcherAppTile {
                app_key: "com.apple.safari".to_owned(),
            },
            ctx,
        )
    }

    fn two_displays_ctx() -> MenuContext {
        MenuContext {
            displays: vec![display("D-A", "Studio", 1), display("D-B", "Built-in", 1)],
            size_presets: default_window_size_presets(),
            ..MenuContext::default()
        }
    }

    /// Every action the menu can run, submenus and second actions included.
    fn all_commands(entries: &[MenuEntry]) -> Vec<MenuCommand> {
        let mut out = Vec::new();
        for e in entries {
            out.push(e.command.clone());
            out.extend(all_commands(&e.children));
            if let Some(alt) = &e.alt {
                out.push(alt.command.clone());
            }
        }
        out.retain(|c| !matches!(c, MenuCommand::Separator | MenuCommand::Submenu));
        out
    }

    #[test]
    fn switcher_app_tile_ends_with_hide_quit_and_reveal_but_no_open() {
        let pin = TilePinnedSetup {
            id: Uuid::from_u128(7),
            title: Some("Reading".to_owned()),
            placement: WindowPlacement {
                display: DisplayRole::Current,
                desktop: DesktopTarget::Current,
                size: SizeTarget::KeepCurrent,
            },
        };
        let ctx = MenuContext {
            pinned_setups: vec![pin],
            ..MenuContext::default()
        };
        let commands = all_commands(&safari_menu(&ctx));
        assert!(matches!(commands[0], MenuCommand::SwitcherApplyPin { .. }));
        let app_commands: Vec<SwitcherAppCommand> = commands
            .iter()
            .filter_map(|c| match c {
                MenuCommand::SwitcherApp { command, .. } => Some(*command),
                _ => None,
            })
            .collect();
        assert_eq!(
            app_commands,
            [
                SwitcherAppCommand::Hide,
                SwitcherAppCommand::Quit,
                SwitcherAppCommand::Reveal,
            ],
            "a click on the tile already opens the app"
        );
    }

    #[test]
    fn switcher_app_tile_offers_each_action_once() {
        let commands = all_commands(&safari_menu(&two_displays_ctx()));
        for (i, c) in commands.iter().enumerate() {
            assert!(!commands[i + 1..].contains(c), "{c:?} is offered twice");
        }
        let display_rows = safari_menu(&two_displays_ctx())
            .into_iter()
            .filter(|e| e.command == MenuCommand::Submenu)
            .filter(|e| {
                e.children
                    .iter()
                    .any(|c| matches!(c.command, MenuCommand::SwitcherOpenOnDisplay { .. }))
            })
            .count();
        assert_eq!(
            display_rows, 1,
            "one display list, full screen is its second action"
        );
    }

    #[test]
    fn switcher_app_tile_lists_desktops_only_when_there_are_several() {
        let one = all_commands(&safari_menu(&two_displays_ctx()));
        assert!(
            !one.iter()
                .any(|c| matches!(c, MenuCommand::SwitcherMoveToDesktop { .. }))
        );
        let mut ctx = two_displays_ctx();
        ctx.displays[0].desktop_count = 3;
        let moves = all_commands(&safari_menu(&ctx))
            .into_iter()
            .filter(|c| matches!(c, MenuCommand::SwitcherMoveToDesktop { .. }))
            .count();
        assert_eq!(moves, 3);
    }

    #[test]
    fn pin_mode_marks_pinned_placements_and_swaps_app_commands_for_pin_tools() {
        let mut ctx = two_displays_ctx();
        let full_on_b = switcher_entry_placement(
            &MenuCommand::SwitcherOpenOnDisplay {
                app_key: String::new(),
                display_uuid: "D-B".to_owned(),
                full_screen: true,
            },
            &ctx.displays,
        )
        .expect("a placement");
        ctx.pinned_setups = vec![TilePinnedSetup {
            id: Uuid::from_u128(9),
            title: None,
            placement: full_on_b,
        }];

        let normal = safari_menu(&ctx);
        assert!(normal.iter().all(|e| e.checked.is_none()));
        assert!(find_by_key(&normal, "workspaces.menu.pin_current_setup").is_none());

        ctx.pin_mode = true;
        let menu = safari_menu(&ctx);
        assert!(find_by_key(&menu, "workspaces.menu.pin_current_setup").is_some());
        assert!(find_by_key(&menu, "workspaces.menu.manage_pins").is_some());
        assert!(
            !all_commands(&menu)
                .iter()
                .any(|c| matches!(c, MenuCommand::SwitcherApp { .. }))
        );
        let displays = menu
            .iter()
            .find(|e| e.label_key == "workspaces.menu.display")
            .expect("display list");
        let b = &displays.children[1];
        assert_eq!(b.checked, Some(false), "a window on Built-in is not pinned");
        let alt = b.alt.as_ref().expect("full screen");
        assert_eq!(alt.checked, Some(true), "full screen on Built-in is pinned");
        assert_eq!(
            switcher_entry_pin(&alt.command, &ctx),
            Some(Uuid::from_u128(9))
        );
        assert_eq!(menu[0].checked, Some(true), "the pin itself unpins");
    }

    #[test]
    fn pin_current_is_disabled_once_every_number_key_is_taken() {
        let mut ctx = two_displays_ctx();
        ctx.pin_mode = true;
        ctx.pinned_setups = (1..=6)
            .map(|n| TilePinnedSetup {
                id: Uuid::from_u128(n),
                title: None,
                placement: WindowPlacement {
                    display: DisplayRole::Current,
                    desktop: DesktopTarget::Number(u32::try_from(n).expect("small")),
                    size: SizeTarget::KeepCurrent,
                },
            })
            .collect();
        let menu = safari_menu(&ctx);
        let current = find_by_key(&menu, "workspaces.menu.pin_current_setup").expect("present");
        assert!(!current.enabled);
    }
}
