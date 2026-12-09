//! Native **Workspace Studio** & **Zone Layout Editor** mounted inline inside
//! the Main Window's `Workspaces` tab (`MainSection::Workspaces`).
//!
//! Pure IPC client of `openlogi-agent`: never imports `openlogi-workspaces` or
//! touches Accessibility/SkyLight directly.

mod app_picker;
mod apps_panel;
mod canvas;
mod capture_modal;
pub(crate) mod context_menu;
mod desktop_strip;
mod grid_popover;
mod inspector;
mod installed_apps;
mod launch_order;
mod layout_editor;
mod layout_zones;
mod live_mode;
mod onboarding;
mod palette;
mod preview_modal;
mod shortcut_editor;
mod sidebar;
pub(crate) mod stage_strip;
mod toolbar;
mod tools;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use gpui::{
    AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Window, actions, div, prelude::FluentBuilder as _,
};
use gpui_kit::component::{
    WindowExt as _,
    button::ButtonVariant,
    dialog::DialogButtonProps,
    h_flex,
    input::{InputEvent, InputState},
    v_flex,
};
use openlogi_core::binding::KeyCombo;
use openlogi_ipc::WorkspaceObservation;
use openlogi_ipc::client::Observer;
use openlogi_workspaces_core::display_map::monitor_set_key;
use openlogi_workspaces_core::layout::{LayoutPreset, ZoneLayout};
use openlogi_workspaces_core::model::{
    AppRef, DisplayIdentity, DisplaySpaces, Rect, SpaceKind, SpacePlacement,
};
use openlogi_workspaces_core::profile::{
    SavedSpaceKind, SpaceSnapshot, TitleMatch, WindowOrigin, WindowSnapshot, WorkspaceProfile,
    WorkspaceProfileSummary,
};
use openlogi_workspaces_core::restore::{LiveWindow, RestorePlan, RestoreScope};
use openlogi_workspaces_core::rules::{check_shortcut_conflict, suggest_free_shortcut};
use openlogi_workspaces_core::shortcut::{LaunchShortcut, LaunchShortcutSummary};
use openlogi_workspaces_core::studio_map::{DraftSession, compute_column_widths};
use openlogi_workspaces_core::wire::{
    CaptureSelector, SkyLightHealth, WorkspaceCompareReport, WorkspaceHotkeyError,
};
use tools::{ActiveTileDrag, TileDragKind};
use uuid::Uuid;

use crate::features::binding_editor::{Recording, RecordsShortcut, ShortcutRecorder};
use crate::state::AppState;
use crate::ui::theme::{self, Typography as _};

/// Key context of the Workspace Studio root. The Studio's key bindings in
/// `app/menu.rs` are scoped to it, so they only fire while focus is inside the view.
pub(crate) const WORKSPACES_KEY_CONTEXT: &str = "Workspaces";

/// Events emitted by [`WorkspacesView`] for outer shell navigation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspacesViewEvent {
    /// Switch to the Devices view so the user can bind this profile to a mouse button.
    AssignToMouseButton(Uuid),
}

/// A status-banner message. It is kept as data and turned into text at render time, so a live
/// language change re-localizes a banner that is still on screen.
#[derive(Clone)]
pub(super) enum StatusBanner {
    DiscardedDraft,
    PlacedDesktop1,
    CreatedDraft,
    AppliedLayout(LayoutPreset),
    AppliedAutoLayout,
    Syncing,
    Synced,
    Scanning,
    SelectOneWindow,
    SavingSelective(usize),
    SavedSelective(usize),
    NoExternalWindow,
    Capturing(String),
    Captured,
    CaptureFailed(String),
    PreviewFailed,
    Resolving,
    RunFailed(String),
    Restoring,
    Restored {
        name: String,
        steps: usize,
        settled: u32,
    },
    RestoreFailed(String),
    Matches,
    Drifted,
    Saved,
    SaveFailed(String),
    Duplicated,
    RestoredDeleted,
    Importing,
    ImportNone,
    Imported(u32),
    ImportFailed(String),
    NotAppBundle(String),
    SavedMonitorDefault,
    ExportedClipboard,
    MaxDesktopsReached(u32),
    LiveApplied(usize),
    LiveUndone(usize),
    LiveUndoEmpty,
    LiveFailed(String),
    DesktopAdded,
    DesktopAddSkipped,
    ShortcutSaved,
    ShortcutDeleted,
    ShortcutRunFinished {
        succeeded: usize,
        total: usize,
    },
    ShortcutFailed(String),
}

impl StatusBanner {
    fn text(&self) -> SharedString {
        match self {
            Self::DiscardedDraft => tr!("workspaces.status.discarded_draft"),
            Self::PlacedDesktop1 => tr!("workspaces.status.placed_desktop_1"),
            Self::CreatedDraft => tr!("workspaces.status.created_draft"),
            Self::AppliedLayout(preset) => tr!(
                "workspaces.status.applied_layout",
                layout => layout_editor::preset_label(*preset).to_string()
            ),
            Self::AppliedAutoLayout => tr!("workspaces.status.applied_auto_layout"),
            Self::Syncing => tr!("workspaces.status.syncing"),
            Self::Synced => tr!("workspaces.status.synced"),
            Self::Scanning => tr!("workspaces.status.scanning"),
            Self::SelectOneWindow => tr!("workspaces.status.select_one_window"),
            Self::SavingSelective(count) => {
                tr!("workspaces.status.saving_selective", count => count.to_string())
            }
            Self::SavedSelective(count) => {
                tr!("workspaces.status.saved_selective", count => count.to_string())
            }
            Self::NoExternalWindow => tr!("workspaces.status.no_external_window"),
            Self::Capturing(name) => tr!("workspaces.status.capturing", name => name.clone()),
            Self::Captured => tr!("workspaces.status.captured"),
            Self::CaptureFailed(message) => {
                tr!("workspaces.status.capture_failed", message => message.clone())
            }
            Self::PreviewFailed => tr!("workspaces.status.preview_failed"),
            Self::Resolving => tr!("workspaces.status.resolving"),
            Self::RunFailed(message) => {
                tr!("workspaces.status.run_failed", message => message.clone())
            }
            Self::Restoring => tr!("workspaces.status.restoring"),
            Self::Restored {
                name,
                steps,
                settled,
            } => tr!(
                "workspaces.status.restored",
                name => name.clone(),
                steps => steps.to_string(),
                settled => settled.to_string()
            ),
            Self::RestoreFailed(message) => {
                tr!("workspaces.status.restore_failed", message => message.clone())
            }
            Self::Matches => tr!("workspaces.status.matches"),
            Self::Drifted => tr!("workspaces.status.drifted"),
            Self::Saved => tr!("workspaces.status.saved"),
            Self::SaveFailed(message) => {
                tr!("workspaces.status.save_failed", message => message.clone())
            }
            Self::Duplicated => tr!("workspaces.status.duplicated"),
            Self::RestoredDeleted => tr!("workspaces.status.restored_deleted"),
            Self::Importing => tr!("workspaces.status.importing"),
            Self::ImportNone => tr!("workspaces.status.import_none"),
            Self::Imported(count) => tr!("workspaces.status.imported", count => count.to_string()),
            Self::ImportFailed(message) => {
                tr!("workspaces.status.import_failed", message => message.clone())
            }
            Self::NotAppBundle(path) => {
                tr!("workspaces.installed.not_app_bundle", path => path.clone())
            }
            Self::SavedMonitorDefault => tr!("workspaces.tools.saved_monitor_default"),
            Self::ExportedClipboard => tr!("workspaces.menu.exported_clipboard"),
            Self::MaxDesktopsReached(max) => {
                tr!("workspaces.desktop.max_reached", max => max.to_string())
            }
            Self::LiveApplied(n) => tr!("workspaces.live.status_applied", count => n.to_string()),
            Self::LiveUndone(n) => tr!("workspaces.live.status_undone", count => n.to_string()),
            Self::LiveUndoEmpty => tr!("workspaces.live.status_undo_empty"),
            Self::LiveFailed(msg) => tr!("workspaces.live.status_failed", message => msg.clone()),
            Self::DesktopAdded => tr!("workspaces.live.status_desktop_added"),
            Self::DesktopAddSkipped => tr!("workspaces.canvas.stage_add_desktop_unavailable"),
            Self::ShortcutSaved => tr!("workspaces.shortcuts.status_saved"),
            Self::ShortcutDeleted => tr!("workspaces.shortcuts.status_deleted"),
            Self::ShortcutRunFinished { succeeded, total } => tr!(
                "workspaces.shortcuts.status_ran",
                succeeded => succeeded.to_string(),
                total => total.to_string()
            ),
            Self::ShortcutFailed(msg) => {
                tr!("workspaces.shortcuts.status_failed", message => msg.clone())
            }
        }
    }
}

actions!(
    workspaces,
    [
        /// Save the open Studio draft.
        SaveDraft,
        /// Run the selected profile.
        RunSelected,
        /// Enter Edit mode from View mode.
        EnterEdit,
        /// Undo the last draft edit (Edit mode only).
        UndoEdit,
        /// Redo the last undone draft edit (Edit mode only).
        RedoEdit,
        /// Close the open capture dialog and any popover.
        DismissOverlay,
        /// Remove the selected window tile from the draft (Edit mode only).
        RemoveSelectedWindow,
        /// Toggle grid snap on the active monitor (Edit mode only).
        ToggleGrid,
        /// Toggle magnetic neighbour/center snap on the active monitor (Edit mode only).
        ToggleMagnet,
        /// Toggle multi-neighbour linked resize on the active monitor (Edit mode only).
        ToggleLink,
        /// Toggle overlap lock on the active monitor (Edit mode only).
        ToggleOverlapLock,
        /// Open the ⌘K command palette.
        OpenCommandPalette,
        /// Open the Add App popover (Edit mode).
        OpenAddApp,
        /// Open the dry-run Restore Preview modal.
        PreviewSelected,
        /// Confirm active item in the ⌘K command palette.
        PaletteConfirm,
        /// Assign selected window tile to Zone 1 (Edit mode).
        AssignZone1,
        /// Assign selected window tile to Zone 2 (Edit mode).
        AssignZone2,
        /// Assign selected window tile to Zone 3 (Edit mode).
        AssignZone3,
        /// Assign selected window tile to Zone 4 (Edit mode).
        AssignZone4,
        /// Assign selected window tile to Zone 5 (Edit mode).
        AssignZone5,
        /// Assign selected window tile to Zone 6 (Edit mode).
        AssignZone6,
        /// Assign selected window tile to Zone 7 (Edit mode).
        AssignZone7,
        /// Assign selected window tile to Zone 8 (Edit mode).
        AssignZone8,
        /// Assign selected window tile to Zone 9 (Edit mode).
        AssignZone9,
        /// Nudge selected window tile up 1 pt (or move palette selection up).
        NudgeUp,
        /// Nudge selected window tile down 1 pt (or move palette selection down).
        NudgeDown,
        /// Nudge selected window tile left 1 pt.
        NudgeLeft,
        /// Nudge selected window tile right 1 pt.
        NudgeRight,
        /// Nudge selected window tile up 10 pt.
        NudgeUpFast,
        /// Nudge selected window tile down 10 pt.
        NudgeDownFast,
        /// Nudge selected window tile left 10 pt.
        NudgeLeftFast,
        /// Nudge selected window tile right 10 pt.
        NudgeRightFast,
    ]
);

/// Active top-level mode in the inline Workspace Studio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StudioMode {
    View,
    Edit,
    Live,
    Layouts,
    Shortcut,
}

/// Active tab inside the right Details Inspector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InspectorTab {
    Selection,
    Workspace,
    Apps,
    Live,
}

/// Selected Space inside a single monitor card's Space Strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SpaceSelection {
    /// macOS numbered Desktop (`D1`, `D2`, …).
    Desktop(u32),
    /// Individual Full-Screen Space identified by its Mission Control `position`.
    FullScreen(u32),
}

/// Inline Workspace Studio & Zone Layout Editor mounted inside [`crate::app::AppView`].
#[expect(
    clippy::struct_excessive_bools,
    reason = "holds independent Studio UI toggles (panes, edit canvas tools, popovers)"
)]
pub struct WorkspacesView {
    pub(super) mode: StudioMode,
    pub(super) inspector_tab: InspectorTab,
    pub(super) sidebar_shown: bool,
    pub(super) inspector_shown: bool,
    pub(super) inspector_width_px: u16,
    pub(super) show_app_library: bool,
    pub(in crate::features::workspaces) picker_tab: app_picker::AppPickerTab,
    pub(super) picker_size_preset_id: Option<Uuid>,
    pub(in crate::features::workspaces) apps_group_mode: apps_panel::AppsGroupMode,
    pub(super) apps_search: Entity<InputState>,
    #[expect(
        dead_code,
        reason = "held to keep the inspector apps search InputState subscription alive"
    )]
    apps_search_sub: Subscription,
    pub(super) apps_selected_ids: BTreeSet<Uuid>,
    pub(super) zoom: f64,
    pub(super) profiles: Vec<WorkspaceProfileSummary>,
    pub(super) selected_profile_id: Option<Uuid>,
    pub(super) loaded_profile: Option<WorkspaceProfile>,
    pub(super) draft: Option<DraftSession>,
    pub(super) shortcuts: Vec<LaunchShortcutSummary>,
    pub(super) selected_shortcut_id: Option<Uuid>,
    pub(super) editing_shortcut: Option<LaunchShortcut>,
    pub(super) shortcut_dirty: bool,
    pub(super) shortcut_recording_hotkey: bool,
    pub(super) shortcut_name_input: Entity<InputState>,
    #[expect(
        dead_code,
        reason = "held to keep the shortcut-name InputState subscription alive"
    )]
    shortcut_name_sub: Subscription,
    pub(super) pending_shortcut_name_sync: Option<String>,
    pub(super) shortcut_url_input: Entity<InputState>,
    pub(super) selected_window_id: Option<Uuid>,
    pub(super) active_space_by_display: BTreeMap<String, SpaceSelection>,
    pub(super) active_monitor_uuid: Option<String>,
    pub(super) grid_popover_display: Option<String>,
    pub(super) show_monitor_menu: bool,
    pub(super) show_add_app_menu: bool,
    pub(super) show_new_profile_menu: bool,
    pub(super) show_problems_popover: bool,
    pub(super) palette_open: bool,
    pub(super) palette_input: Entity<InputState>,
    #[expect(
        dead_code,
        reason = "held to keep the command-palette InputState subscription alive"
    )]
    palette_sub: Subscription,
    pub(super) palette_selected_idx: usize,
    pub(super) copied_window: Option<WindowSnapshot>,
    pub(super) show_legend: bool,
    pub(super) name_input: Entity<InputState>,
    #[expect(
        dead_code,
        reason = "held to keep the profile-name InputState subscription alive"
    )]
    name_sub: Subscription,
    pub(super) pending_name_sync: Option<String>,
    pub(super) notes_input: Entity<InputState>,
    #[expect(
        dead_code,
        reason = "held to keep the profile-notes InputState subscription alive"
    )]
    notes_sub: Subscription,
    pub(super) pending_notes_sync: Option<String>,
    pub(super) capture_name_input: Entity<InputState>,
    #[expect(
        dead_code,
        reason = "held to keep the capture-name InputState subscription alive"
    )]
    capture_name_sub: Subscription,
    pub(super) pending_capture_name_sync: Option<String>,
    capture_modal: Option<capture_modal::CaptureModalState>,
    pub(super) countdown_secs: Option<u8>,
    pub(super) countdown_token: u64,
    /// Pre-resolved `.color.png` / `.png` app icon files keyed by lowercase bundle_id or app name.
    pub(super) app_icons: BTreeMap<String, PathBuf>,
    pub(super) live_displays: Vec<DisplayIdentity>,
    pub(super) live_spaces: Vec<DisplaySpaces>,
    pub(super) live_windows: Vec<LiveWindow>,
    pub(super) live_stage: Vec<openlogi_workspaces_core::stage_manager::StageGeometry>,
    pub(super) live_suggestions: Vec<openlogi_workspaces_core::arrange::ArrangeSuggestion>,
    pub(super) hovered_live_suggestion: Option<openlogi_core::workspaces::AutoLayoutPreset>,
    pub(super) selected_live_window: Option<(i32, u32)>,
    live_drag: Option<live_mode::ActiveLiveDrag>,
    pub(super) accessibility_granted: bool,
    pub(super) skylight: SkyLightHealth,
    pub(super) compare: Option<WorkspaceCompareReport>,
    pub(super) preview_plan: Option<RestorePlan>,
    pub(super) last_deleted_id: Option<Uuid>,
    pub(super) status_banner: Option<StatusBanner>,
    pub(super) active_layout: ZoneLayout,
    /// The last zone clicked in the Layout Editor (the target of split and assign).
    pub(super) selected_zone_id: Option<Uuid>,
    /// Every zone selected in the Layout Editor, in click order (shift-click adds).
    pub(super) zone_selection: Vec<Uuid>,
    /// Set by the Studio onboarding card's dismiss button, for this session only.
    pub(super) onboarding_dismissed: bool,
    active_drag: Option<ActiveTileDrag>,
    /// `None` until the first Add App popover open starts the background scan.
    installed_apps: Option<Vec<installed_apps::InstalledApp>>,
    pub(super) add_app_search: Entity<InputState>,
    _add_app_search_sub: Subscription,
    pub(super) hotkey_focus: FocusHandle,
    pub(super) hotkey_recorder: Option<ShortcutRecorder>,
    pub(super) hotkey_conflict: Option<String>,
    pub(super) hotkey_errors: Vec<WorkspaceHotkeyError>,
    focus_handle: FocusHandle,
}

impl EventEmitter<WorkspacesViewEvent> for WorkspacesView {}

impl WorkspacesView {
    /// Construct the inline Workspace Studio view and trigger an initial agent refresh.
    #[must_use]
    #[expect(
        clippy::too_many_lines,
        reason = "wires every studio entity, input subscription and the initial refresh in one constructor"
    )]
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let active_layout =
            ZoneLayout::from_preset(Uuid::nil(), LayoutPreset::Halves, "Halves", None, 8.0);
        let selected_zone_id = active_layout.zones.first().map(|z| z.id);
        let name_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("workspaces.profile.name_placeholder"))
        });
        let name_sub = cx.subscribe(&name_input, |this, input, event: &InputEvent, cx| {
            if matches!(
                event,
                InputEvent::Change | InputEvent::Blur | InputEvent::PressEnter { .. }
            ) && this.mode == StudioMode::Edit
            {
                let next_name = input.read(cx).value().to_string();
                if let Some(draft) = this.draft.as_mut()
                    && draft.working().name != next_name
                {
                    if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                        draft.apply(|p| p.name = next_name);
                    } else {
                        draft.working_mut().name = next_name;
                    }
                    cx.notify();
                }
            }
        });

        let capture_name_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("workspaces.profile.name_placeholder"))
        });
        let capture_name_sub =
            cx.subscribe(&capture_name_input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    match &this.capture_modal {
                        Some(capture_modal::CaptureModalState::NamedCapture) => {
                            this.commit_named_capture(cx);
                        }
                        Some(capture_modal::CaptureModalState::SelectiveCapture { .. }) => {
                            this.commit_selective_capture(cx);
                        }
                        None => {}
                    }
                }
            });

        let add_app_search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("workspaces.common.search_apps"))
        });
        let add_app_search_sub = cx.subscribe(&add_app_search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });

        let notes_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("workspaces.inspector.notes_placeholder"))
        });
        let notes_sub = cx.subscribe(&notes_input, |this, input, event: &InputEvent, cx| {
            if matches!(
                event,
                InputEvent::Change | InputEvent::Blur | InputEvent::PressEnter { .. }
            ) && this.mode == StudioMode::Edit
            {
                let raw = input.read(cx).value().to_string();
                let next_notes = (!raw.trim().is_empty()).then_some(raw);
                if let Some(draft) = this.draft.as_mut()
                    && draft.working().notes != next_notes
                {
                    if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                        draft.apply(|p| p.notes = next_notes);
                    } else {
                        draft.working_mut().notes = next_notes;
                    }
                    cx.notify();
                }
            }
        });

        let palette_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("workspaces.palette.placeholder"))
        });
        let palette_sub = cx.subscribe_in(
            &palette_input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.palette_selected_idx = 0;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } if this.palette_open => {
                    this.activate_palette_selection(window, cx);
                }
                _ => {}
            },
        );

        let apps_search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("workspaces.apps.search_placeholder"))
        });
        let apps_search_sub = cx.subscribe(&apps_search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });

        let shortcut_name_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("workspaces.shortcuts.name_placeholder"))
        });
        let shortcut_name_sub = cx.subscribe(
            &shortcut_name_input,
            |this, input, event: &InputEvent, cx| {
                if matches!(
                    event,
                    InputEvent::Change | InputEvent::Blur | InputEvent::PressEnter { .. }
                ) && this.mode == StudioMode::Shortcut
                {
                    let next_name = input.read(cx).value().to_string();
                    if let Some(sc) = this.editing_shortcut.as_mut()
                        && sc.name != next_name
                    {
                        sc.name = next_name;
                        this.shortcut_dirty = true;
                        cx.notify();
                    }
                }
            },
        );
        let shortcut_url_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("workspaces.shortcuts.url_placeholder"))
        });

        let studio = AppState::try_global(cx).map(|s| s.read(cx).workspace_settings().studio);
        let sidebar_shown = studio.as_ref().is_none_or(|st| st.sidebar_visible);
        let inspector_shown = studio.as_ref().is_some_and(|st| !st.inspector_collapsed);
        let inspector_width_px = studio.as_ref().map_or(275, |st| st.inspector_width_px);

        let focus_handle = cx.focus_handle();
        let hotkey_focus = cx.focus_handle();
        let view = Self {
            mode: StudioMode::View,
            inspector_tab: InspectorTab::Selection,
            sidebar_shown,
            inspector_shown,
            inspector_width_px,
            show_app_library: false,
            picker_tab: app_picker::AppPickerTab::default(),
            picker_size_preset_id: None,
            apps_group_mode: apps_panel::AppsGroupMode::default(),
            apps_search,
            apps_search_sub,
            apps_selected_ids: BTreeSet::new(),
            zoom: 1.0,
            profiles: Vec::new(),
            selected_profile_id: None,
            loaded_profile: None,
            draft: None,
            shortcuts: Vec::new(),
            selected_shortcut_id: None,
            editing_shortcut: None,
            shortcut_dirty: false,
            shortcut_recording_hotkey: false,
            shortcut_name_input,
            shortcut_name_sub,
            pending_shortcut_name_sync: None,
            shortcut_url_input,
            selected_window_id: None,
            active_space_by_display: BTreeMap::new(),
            active_monitor_uuid: None,
            grid_popover_display: None,
            show_monitor_menu: false,
            show_add_app_menu: false,
            show_new_profile_menu: false,
            show_problems_popover: false,
            palette_open: false,
            palette_input,
            palette_sub,
            palette_selected_idx: 0,
            copied_window: None,
            show_legend: false,
            name_input,
            name_sub,
            pending_name_sync: None,
            notes_input,
            notes_sub,
            pending_notes_sync: None,
            capture_name_input,
            capture_name_sub,
            pending_capture_name_sync: None,
            capture_modal: None,
            countdown_secs: None,
            countdown_token: 0,
            app_icons: BTreeMap::new(),
            live_displays: Vec::new(),
            live_spaces: Vec::new(),
            live_windows: Vec::new(),
            live_stage: Vec::new(),
            live_suggestions: Vec::new(),
            hovered_live_suggestion: None,
            selected_live_window: None,
            live_drag: None,
            accessibility_granted: false,
            skylight: SkyLightHealth::default(),
            compare: None,
            preview_plan: None,
            last_deleted_id: None,
            status_banner: None,
            active_layout,
            selected_zone_id,
            zone_selection: selected_zone_id.into_iter().collect(),
            onboarding_dismissed: false,
            active_drag: None,
            installed_apps: None,
            add_app_search,
            _add_app_search_sub: add_app_search_sub,
            hotkey_focus,
            hotkey_recorder: None,
            hotkey_conflict: None,
            hotkey_errors: Vec::new(),
            focus_handle,
        };
        view.refresh_from_agent(cx);
        Self::spawn_live_observer(cx);
        view
    }

    /// Long-poll the agent's `observe_workspaces` stream so profiles captured or
    /// updated from the CLI, overlay, or Studio show up automatically.
    fn spawn_live_observer(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            // One observer per connection: it carries what that connection has
            // seen, and goes with it when the agent does.
            let mut observer: Option<Observer<WorkspaceObservation>> = None;
            loop {
                let (kept, fresh) = cx
                    .background_spawn(async move {
                        let Ok(rt) = openlogi_core::worker::runtime() else {
                            return (None, None);
                        };
                        rt.block_on(async move {
                            let mut observer = match observer {
                                Some(observer) => observer,
                                None => match openlogi_ipc::client::connect_as(
                                    openlogi_ipc::ClientKind::Gui,
                                )
                                .await
                                {
                                    Ok(client) => Observer::workspaces(client),
                                    Err(_) => return (None, None),
                                },
                            };
                            match observer.next().await {
                                Ok(fresh) => {
                                    let fresh = fresh.is_some();
                                    (Some(observer), Some(fresh))
                                }
                                Err(_) => (None, None),
                            }
                        })
                    })
                    .await;
                observer = kept;
                match fresh {
                    Some(true) => {
                        if this
                            .update(cx, |view, cx| view.refresh_from_agent(cx))
                            .is_err()
                        {
                            break;
                        }
                    }
                    // The hold elapsed with nothing new: ask again at once.
                    Some(false) => {}
                    None => {
                        cx.background_executor()
                            .timer(std::time::Duration::from_secs(2))
                            .await;
                    }
                }
            }
        })
        .detach();
    }

    pub(super) fn active_profile(&self) -> Option<&WorkspaceProfile> {
        self.draft
            .as_ref()
            .map(DraftSession::working)
            .or(self.loaded_profile.as_ref())
    }

    pub(super) fn close_popovers(&mut self) {
        self.grid_popover_display = None;
        self.show_monitor_menu = false;
        self.show_add_app_menu = false;
        self.show_new_profile_menu = false;
        self.show_problems_popover = false;
    }

    /// Move keyboard focus into the Studio so its shortcuts fire without a click first.
    pub(crate) fn focus(&self, window: &mut Window, cx: &mut gpui::App) {
        self.focus_handle.focus(window, cx);
    }

    fn is_any_text_input_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.name_input.read(cx).focus_handle(cx).is_focused(window)
            || self
                .notes_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .capture_name_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .add_app_search
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .apps_search
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .shortcut_name_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .shortcut_url_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .palette_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
    }

    pub(super) fn persist_studio_layout(&self, cx: &mut Context<Self>) {
        if let Some(state) = AppState::try_global(cx) {
            let sidebar_visible = self.sidebar_shown;
            let inspector_collapsed = !self.inspector_shown;
            let inspector_width_px = self.inspector_width_px;
            state.update(cx, |s, cx| {
                s.commit_workspace_settings(|ws| {
                    ws.studio.sidebar_visible = sidebar_visible;
                    ws.studio.inspector_collapsed = inspector_collapsed;
                    ws.studio.inspector_width_px = inspector_width_px;
                })
                .emit(cx);
            });
        }
    }

    /// Escape: close the capture dialog (named or selective), the preview,
    /// the command palette, and any popover; with none of them open, clear the selected window instead.
    fn dismiss_overlay(&mut self, cx: &mut Context<Self>) {
        let overlay_open = self.capture_modal.is_some()
            || self.preview_plan.is_some()
            || self.palette_open
            || self.grid_popover_display.is_some()
            || self.show_monitor_menu
            || self.show_add_app_menu
            || self.show_new_profile_menu
            || self.show_problems_popover;
        if overlay_open {
            self.capture_modal = None;
            self.preview_plan = None;
            self.palette_open = false;
            self.close_popovers();
        } else {
            self.selected_window_id = None;
        }
        cx.notify();
    }

    pub(super) fn icon_for_app(&self, bundle_id: Option<&str>, app_name: &str) -> Option<&PathBuf> {
        if let Some(bid) = bundle_id
            && let Some(p) = self.app_icons.get(&bid.to_ascii_lowercase())
        {
            return Some(p);
        }
        self.app_icons.get(&app_name.to_ascii_lowercase())
    }

    pub(super) fn enter_edit_mode(&mut self, cx: &mut Context<Self>) {
        self.close_popovers();
        if self.draft.is_none()
            && let Some(p) = self.loaded_profile.clone()
        {
            self.pending_name_sync = Some(p.name.clone());
            self.pending_notes_sync = Some(p.notes.clone().unwrap_or_default());
            self.draft = Some(DraftSession::new(p));
        } else if let Some(d) = self.draft.as_ref() {
            self.pending_name_sync = Some(d.working().name.clone());
            self.pending_notes_sync = Some(d.working().notes.clone().unwrap_or_default());
        }
        if self.active_monitor_uuid.is_none()
            && let Some(first) = self
                .active_profile()
                .and_then(|p| p.displays.first())
                .or_else(|| self.live_displays.first())
        {
            self.active_monitor_uuid = Some(first.uuid.clone());
        }
        self.mode = StudioMode::Edit;
        self.preview_plan = None;
        cx.notify();
    }

    pub(super) fn discard_draft(&mut self, cx: &mut Context<Self>) {
        self.close_popovers();
        self.hotkey_recorder = None;
        self.hotkey_conflict = None;
        self.draft = None;
        self.mode = StudioMode::View;
        self.active_drag = None;
        if let Some(p) = self.loaded_profile.as_ref() {
            self.pending_name_sync = Some(p.name.clone());
            self.pending_notes_sync = Some(p.notes.clone().unwrap_or_default());
        }
        self.status_banner = Some(StatusBanner::DiscardedDraft);
        cx.notify();
    }

    pub(super) fn mutate_draft(
        &mut self,
        edit: impl FnOnce(&mut WorkspaceProfile),
        cx: &mut Context<Self>,
    ) {
        if self.draft.is_none()
            && let Some(p) = self.loaded_profile.clone()
        {
            self.pending_name_sync = Some(p.name.clone());
            self.pending_notes_sync = Some(p.notes.clone().unwrap_or_default());
            self.draft = Some(DraftSession::new(p));
        }
        if let Some(draft) = self.draft.as_mut() {
            draft.apply(edit);
            cx.notify();
        }
    }

    pub(super) fn undo_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(draft) = self.draft.as_mut()
            && draft.undo()
        {
            self.pending_name_sync = Some(draft.working().name.clone());
            self.pending_notes_sync = Some(draft.working().notes.clone().unwrap_or_default());
            cx.notify();
        }
    }

    pub(super) fn redo_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(draft) = self.draft.as_mut()
            && draft.redo()
        {
            self.pending_name_sync = Some(draft.working().name.clone());
            self.pending_notes_sync = Some(draft.working().notes.clone().unwrap_or_default());
            cx.notify();
        }
    }

    pub(super) fn snap_selected_window_kind(
        &mut self,
        kind: openlogi_core::workspaces::WindowSizeKind,
        cx: &mut Context<Self>,
    ) {
        if let Some(norm) = openlogi_workspaces_core::placement::preset_to_normalized_rect(&kind) {
            self.snap_selected_window_fraction((norm.x, norm.y, norm.width, norm.height), cx);
        }
    }

    pub(super) fn snap_selected_window_fraction(
        &mut self,
        (fx, fy, fw, fh): (f64, f64, f64, f64),
        cx: &mut Context<Self>,
    ) {
        let Some(win_id) = self.selected_window_id else {
            return;
        };
        let fallback_displays = self.live_displays.clone();
        self.mutate_draft(
            move |p| {
                let Some(win) = p.windows.iter_mut().find(|w| w.id == win_id) else {
                    return;
                };
                let disp = p
                    .displays
                    .iter()
                    .find(|d| d.uuid.eq_ignore_ascii_case(&win.display_uuid))
                    .or_else(|| fallback_displays.first());
                let vis =
                    disp.map_or_else(|| Rect::new(0.0, 25.0, 1440.0, 875.0), |d| d.visible_frame);
                win.frame = Rect::new(
                    vis.x + fx * vis.width,
                    vis.y + fy * vis.height,
                    fw * vis.width,
                    fh * vis.height,
                );
                win.relative_frame = Rect::new(fx, fy, fw, fh);
            },
            cx,
        );
    }

    pub(super) fn shift_selected_desktop(&mut self, delta: i32, cx: &mut Context<Self>) {
        let Some(win_id) = self.selected_window_id else {
            return;
        };
        self.mutate_draft(
            move |p| {
                if let Some(win) = p.windows.iter_mut().find(|w| w.id == win_id) {
                    let cur = match win.placement {
                        SpacePlacement::Desktop { number } => number,
                        _ => 1,
                    };
                    let next = if delta < 0 {
                        cur.saturating_sub(1).max(1)
                    } else {
                        cur.saturating_add(1).min(16)
                    };
                    win.placement = SpacePlacement::Desktop { number: next };
                    win.is_full_screen = false;
                }
            },
            cx,
        );
    }

    pub(super) fn assign_window_to_desktop_1(&mut self, win_id: Uuid, cx: &mut Context<Self>) {
        self.selected_window_id = Some(win_id);
        if self.mode == StudioMode::Edit {
            self.mutate_draft(
                move |p| {
                    if let Some(win) = p.windows.iter_mut().find(|w| w.id == win_id) {
                        win.placement = SpacePlacement::Desktop { number: 1 };
                        win.is_full_screen = false;
                    }
                },
                cx,
            );
            self.status_banner = Some(StatusBanner::PlacedDesktop1);
        } else {
            self.inspector_shown = true;
        }
        cx.notify();
    }

    pub(super) fn toggle_selected_restore(&mut self, cx: &mut Context<Self>) {
        let Some(win_id) = self.selected_window_id else {
            return;
        };
        self.mutate_draft(
            move |p| {
                if let Some(win) = p.windows.iter_mut().find(|w| w.id == win_id) {
                    win.restore = !win.restore;
                }
            },
            cx,
        );
    }

    pub(super) fn toggle_selected_fullscreen(&mut self, cx: &mut Context<Self>) {
        let Some(win_id) = self.selected_window_id else {
            return;
        };
        self.mutate_draft(
            move |p| {
                let next_pos = p
                    .windows
                    .iter()
                    .filter_map(|w| match w.placement {
                        SpacePlacement::FullScreen { position } => Some(position),
                        _ => None,
                    })
                    .max()
                    .map_or(1, |m| m + 1);
                if let Some(win) = p.windows.iter_mut().find(|w| w.id == win_id) {
                    win.is_full_screen = !win.is_full_screen;
                    win.placement = if win.is_full_screen {
                        SpacePlacement::FullScreen { position: next_pos }
                    } else {
                        SpacePlacement::Desktop { number: 1 }
                    };
                }
            },
            cx,
        );
    }

    pub(super) fn cycle_selected_title_match(&mut self, cx: &mut Context<Self>) {
        let Some(win_id) = self.selected_window_id else {
            return;
        };
        self.mutate_draft(
            move |p| {
                if let Some(win) = p.windows.iter_mut().find(|w| w.id == win_id) {
                    let fallback = win.title.clone().unwrap_or_default();
                    win.title_match = match &win.title_match {
                        TitleMatch::Any => TitleMatch::Exact(fallback),
                        TitleMatch::Exact(s) => TitleMatch::Contains(s.clone()),
                        TitleMatch::Contains(_) | TitleMatch::Regex(_) => TitleMatch::Any,
                    };
                }
            },
            cx,
        );
    }

    pub(super) fn remove_selected_window(&mut self, cx: &mut Context<Self>) {
        let Some(win_id) = self.selected_window_id.take() else {
            return;
        };
        self.mutate_draft(
            move |p| {
                p.windows.retain(|w| w.id != win_id);
            },
            cx,
        );
    }

    pub(super) fn move_selected_to_display(&mut self, target_uuid: String, cx: &mut Context<Self>) {
        let Some(win_id) = self.selected_window_id else {
            return;
        };
        self.mutate_draft(
            move |p| {
                let Some(disp) = p
                    .displays
                    .iter()
                    .find(|d| d.uuid.eq_ignore_ascii_case(&target_uuid))
                    .cloned()
                else {
                    return;
                };
                if let Some(win) = p.windows.iter_mut().find(|w| w.id == win_id) {
                    win.display_uuid.clone_from(&disp.uuid);
                    let rel = win.relative_frame;
                    let rw = if rel.width > 0.05 { rel.width } else { 0.5 };
                    let rh = if rel.height > 0.05 { rel.height } else { 0.8 };
                    let rx = rel.x.clamp(0.0, (1.0 - rw).max(0.0));
                    let ry = rel.y.clamp(0.0, (1.0 - rh).max(0.0));
                    win.frame = Rect::new(
                        disp.visible_frame.x + rx * disp.visible_frame.width,
                        disp.visible_frame.y + ry * disp.visible_frame.height,
                        rw * disp.visible_frame.width,
                        rh * disp.visible_frame.height,
                    );
                }
            },
            cx,
        );
    }

    pub(super) fn nudge_selected_window(
        &mut self,
        (dx, dy, dw, dh): (f64, f64, f64, f64),
        cx: &mut Context<Self>,
    ) {
        let Some(win_id) = self.selected_window_id else {
            return;
        };
        let fallback_displays = self.live_displays.clone();
        self.mutate_draft(
            move |p| {
                let Some(win) = p.windows.iter_mut().find(|w| w.id == win_id) else {
                    return;
                };
                let vis = p
                    .displays
                    .iter()
                    .find(|d| d.uuid.eq_ignore_ascii_case(&win.display_uuid))
                    .or_else(|| fallback_displays.first())
                    .map_or_else(|| Rect::new(0.0, 25.0, 1440.0, 875.0), |d| d.visible_frame);
                let rw = ((win.frame.width / vis.width.max(1.0)) + dw).clamp(0.15, 1.0);
                let rh = ((win.frame.height / vis.height.max(1.0)) + dh).clamp(0.15, 1.0);
                let rx = ((win.frame.x - vis.x) / vis.width.max(1.0) + dx)
                    .clamp(0.0, (1.0 - rw).max(0.0));
                let ry = ((win.frame.y - vis.y) / vis.height.max(1.0) + dy)
                    .clamp(0.0, (1.0 - rh).max(0.0));
                win.relative_frame = Rect::new(rx, ry, rw, rh);
                win.frame = Rect::new(
                    vis.x + rx * vis.width,
                    vis.y + ry * vis.height,
                    rw * vis.width,
                    rh * vis.height,
                );
            },
            cx,
        );
    }

    /// Add a window for `app_name` to the draft on the active monitor and Space.
    /// `path` is the `.app` bundle fallback used when launching without a bundle ID.
    pub(super) fn add_planned_window(
        &mut self,
        app_name: String,
        bundle_id: Option<String>,
        path: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.close_popovers();
        let new_id = Uuid::new_v4();
        let fallback_displays = self.live_displays.clone();
        let preferred_disp = self.active_monitor_uuid.clone();
        let target_desk = preferred_disp
            .as_deref()
            .and_then(|u| self.active_space_by_display.get(u))
            .copied()
            .and_then(|sel| match sel {
                SpaceSelection::Desktop(n) => Some(n),
                SpaceSelection::FullScreen(_) => None,
            })
            .unwrap_or(1);

        let bundle_for_icons = bundle_id.clone();
        self.mutate_draft(
            move |p| {
                let disp = preferred_disp
                    .as_deref()
                    .and_then(|u| p.displays.iter().find(|d| d.uuid.eq_ignore_ascii_case(u)))
                    .or_else(|| p.displays.first())
                    .or_else(|| fallback_displays.first());
                let (disp_uuid, vis) = disp.map_or_else(
                    || ("primary".to_owned(), Rect::new(0.0, 25.0, 1440.0, 875.0)),
                    |d| (d.uuid.clone(), d.visible_frame),
                );
                let frame = Rect::new(
                    vis.x + 0.1 * vis.width,
                    vis.y + 0.1 * vis.height,
                    0.5 * vis.width,
                    0.75 * vis.height,
                );
                let index_in_app =
                    u32::try_from(p.windows.iter().filter(|w| w.app.name == app_name).count())
                        .unwrap_or(u32::MAX);
                let z_index = u32::try_from(p.windows.len()).unwrap_or(u32::MAX);
                p.windows.push(WindowSnapshot {
                    id: new_id,
                    app: AppRef {
                        bundle_id,
                        name: app_name,
                        path,
                    },
                    title: None,
                    title_match: TitleMatch::Any,
                    document_path: None,
                    index_in_app,
                    display_uuid: disp_uuid,
                    frame,
                    relative_frame: Rect::new(0.1, 0.1, 0.5, 0.75),
                    placement: SpacePlacement::Desktop {
                        number: target_desk,
                    },
                    is_full_screen: false,
                    is_minimized: false,
                    z_index,
                    restore: true,
                    origin: WindowOrigin::Planned,
                    zone_name: None,
                    stage: None,
                    resize_limits: None,
                    locked: false,
                });
            },
            cx,
        );
        self.selected_window_id = Some(new_id);
        if let Some(bid) = bundle_for_icons {
            self.fetch_app_icons(vec![bid], cx);
        }
        cx.notify();
    }

    pub(super) fn create_blank_profile(&mut self, cx: &mut Context<Self>) {
        self.close_popovers();
        let name =
            tr!("workspaces.profile.default_name", number => (self.profiles.len() + 1).to_string())
                .to_string();
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        let msk = monitor_set_key(&self.live_displays);
        let mut profile = WorkspaceProfile::new(Uuid::new_v4(), name.clone(), msk, now_ms);
        profile.displays.clone_from(&self.live_displays);
        self.selected_profile_id = Some(profile.id);
        self.active_monitor_uuid = profile.displays.first().map(|d| d.uuid.clone());
        self.loaded_profile = Some(profile.clone());
        self.draft = Some(DraftSession::new(profile));
        self.pending_name_sync = Some(name);
        self.selected_window_id = None;
        self.mode = StudioMode::Edit;
        self.inspector_tab = InspectorTab::Apps;
        self.inspector_shown = true;
        self.status_banner = Some(StatusBanner::CreatedDraft);
        cx.notify();
    }

    pub(super) fn apply_layout_preset_to_active_monitor(
        &mut self,
        preset: LayoutPreset,
        cx: &mut Context<Self>,
    ) {
        self.close_popovers();
        let target_disp = self.active_monitor_uuid.clone();
        let filters = self.active_space_by_display.clone();
        self.mutate_draft(
            move |p| {
                let disp = target_disp
                    .as_deref()
                    .and_then(|u| p.displays.iter().find(|d| d.uuid.eq_ignore_ascii_case(u)))
                    .or_else(|| p.displays.first())
                    .cloned();
                let Some(disp) = disp else {
                    return;
                };
                let layout = ZoneLayout::from_preset(
                    Uuid::nil(),
                    preset,
                    layout_editor::preset_label(preset).to_string(),
                    None,
                    10.0,
                );
                if layout.zones.is_empty() {
                    return;
                }
                let active_sel = filters.get(&disp.uuid).copied();
                let idxs: Vec<usize> = p
                    .windows
                    .iter()
                    .enumerate()
                    .filter(|(_, w)| {
                        w.display_uuid.eq_ignore_ascii_case(&disp.uuid)
                            && !matches!(w.placement, SpacePlacement::FullScreen { .. })
                            && match active_sel {
                                Some(SpaceSelection::Desktop(n)) => matches!(
                                    w.placement,
                                    SpacePlacement::Desktop { number } if number == n
                                ),
                                None => matches!(w.placement, SpacePlacement::Desktop { .. }),
                                Some(SpaceSelection::FullScreen(_)) => false,
                            }
                    })
                    .map(|(i, _)| i)
                    .collect();
                for (slot, win_idx) in idxs.into_iter().enumerate() {
                    let zone = &layout.zones[slot % layout.zones.len()];
                    let rect = zone.rect.to_rect(disp.visible_frame, layout.gap);
                    apply_frame_with_relative(&mut p.windows[win_idx], rect, disp.visible_frame);
                }
            },
            cx,
        );
        self.status_banner = Some(StatusBanner::AppliedLayout(preset));
        cx.notify();
    }

    /// Re-sync the active Edit draft from the live Mac desktop (as an undoable edit).
    #[expect(
        clippy::too_many_lines,
        reason = "fetches live displays, spaces, and windows over IPC and applies an atomic undoable draft update"
    )]
    pub(super) fn sync_draft_from_live(&mut self, cx: &mut Context<Self>) {
        self.close_popovers();
        self.status_banner = Some(StatusBanner::Syncing);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let fetched = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().ok()?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .ok()?;
                        let snap = client
                            .workspace_status(tarpc::context::current())
                            .await
                            .ok()?;
                        let spaces = client
                            .workspace_spaces(tarpc::context::current())
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .unwrap_or_default();
                        let live_windows = client
                            .workspace_windows_list(tarpc::context::current())
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .unwrap_or_default();
                        Some((snap.live_displays, spaces, live_windows))
                    })
                })
                .await;
            let Some((displays, spaces, live_windows)) = fetched else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                view.live_displays.clone_from(&displays);
                view.live_spaces.clone_from(&spaces);
                view.live_windows.clone_from(&live_windows);
                let mut bundle_ids = Vec::new();
                for lw in &live_windows {
                    if let Some(b) = lw.app.bundle_id.clone() {
                        bundle_ids.push(b);
                    }
                }
                view.mutate_draft(
                    move |p| {
                        p.displays.clone_from(&displays);
                        p.monitor_set_key = monitor_set_key(&displays);
                        p.spaces.clear();
                        for ds in &spaces {
                            let mut desk_idx = 0_u32;
                            let resolved_disp =
                                if ds.display_identifier.eq_ignore_ascii_case("Main") {
                                    displays.iter().find(|d| d.is_main).map_or_else(
                                        || ds.display_identifier.clone(),
                                        |d| d.uuid.clone(),
                                    )
                                } else {
                                    ds.display_identifier.clone()
                                };
                            for sp in &ds.spaces {
                                let desk_num = if sp.kind == SpaceKind::Desktop {
                                    desk_idx += 1;
                                    Some(desk_idx)
                                } else {
                                    None
                                };
                                p.spaces.push(SpaceSnapshot {
                                    display_uuid: resolved_disp.clone(),
                                    position: sp.index,
                                    kind: SavedSpaceKind::from(sp.kind),
                                    desktop_number: desk_num,
                                    full_screen_window_ids: Vec::new(),
                                });
                            }
                        }
                        p.windows.clear();
                        for (zi, lw) in live_windows.iter().enumerate() {
                            let (placement, space_disp) =
                                openlogi_workspaces_core::model::resolve_space_and_display(
                                    &lw.space_ids,
                                    &spaces,
                                    &displays,
                                );
                            let disp_uuid = space_disp
                                .or_else(|| lw.display_uuid.clone())
                                .or_else(|| displays.first().map(|d| d.uuid.clone()))
                                .unwrap_or_default();
                            let vis = displays
                                .iter()
                                .find(|d| d.uuid.eq_ignore_ascii_case(&disp_uuid))
                                .or_else(|| displays.first())
                                .map_or(lw.frame, |d| d.visible_frame);
                            let is_fs = lw.is_full_screen
                                || matches!(placement, SpacePlacement::FullScreen { .. });
                            let mut snap = WindowSnapshot {
                                id: Uuid::new_v4(),
                                app: lw.app.clone(),
                                title: lw.title.clone(),
                                title_match: TitleMatch::Any,
                                document_path: lw.document_path.clone(),
                                index_in_app: lw.index_in_app,
                                display_uuid: disp_uuid,
                                frame: lw.frame,
                                relative_frame: Rect::new(0.0, 0.0, 1.0, 1.0),
                                placement,
                                is_full_screen: is_fs,
                                is_minimized: lw.is_minimized,
                                z_index: u32::try_from(zi).unwrap_or(u32::MAX),
                                restore: true,
                                origin: WindowOrigin::Captured,
                                zone_name: None,
                                stage: None,
                                resize_limits: None,
                                locked: false,
                            };
                            apply_frame_with_relative(&mut snap, lw.frame, vis);
                            p.windows.push(snap);
                        }
                    },
                    cx,
                );
                view.fetch_app_icons(bundle_ids, cx);
                view.status_banner = Some(StatusBanner::Synced);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn fetch_app_icons(&self, bundle_ids: Vec<String>, cx: &mut Context<Self>) {
        let mut unique: BTreeSet<String> = BTreeSet::new();
        for id in bundle_ids {
            if !id.is_empty() && !self.app_icons.contains_key(&id.to_ascii_lowercase()) {
                unique.insert(id);
            }
        }
        if unique.is_empty() {
            return;
        }
        let requested: Vec<String> = unique.into_iter().collect();
        cx.spawn(async move |this, cx| {
            let resolved = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().ok()?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .ok()?;
                        let sources = client
                            .switcher_sources(tarpc::context::current(), requested)
                            .await
                            .ok()?;
                        let mut out: Vec<(String, PathBuf)> = Vec::new();
                        for (id, raw_path) in sources.icons {
                            let chosen = prefer_color_icon(&raw_path);
                            if chosen.is_file() {
                                out.push((id.to_ascii_lowercase(), chosen));
                            }
                        }
                        Some(out)
                    })
                })
                .await;
            if let Some(pairs) = resolved
                && !pairs.is_empty()
            {
                let _ = this.update(cx, |view, cx| {
                    for (k, p) in pairs {
                        view.app_icons.insert(k, p);
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn refresh_from_agent(&self, cx: &mut Context<Self>) {
        let current_selected = self.selected_profile_id;
        cx.spawn(async move |this, cx| {
            let fetched = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().ok()?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .ok()?;
                        let snap = client
                            .workspace_status(tarpc::context::current())
                            .await
                            .ok()?;
                        let spaces = client
                            .workspace_spaces(tarpc::context::current())
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .unwrap_or_default();
                        let live_windows = client
                            .workspace_windows_list(tarpc::context::current())
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .unwrap_or_default();
                        let target_id = current_selected
                            .filter(|id| snap.profiles.iter().any(|p| p.id == *id))
                            .or_else(|| snap.profiles.first().map(|p| p.id));
                        let loaded = if let Some(id) = target_id {
                            client
                                .workspace_profile_get(tarpc::context::current(), id)
                                .await
                                .ok()
                                .and_then(Result::ok)
                                .map(|b| *b)
                        } else {
                            None
                        };
                        Some((*snap, spaces, live_windows, target_id, loaded))
                    })
                })
                .await;
            let Some((snap, spaces, live_windows, target_id, loaded)) = fetched else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                let mut icon_ids: Vec<String> = live_windows
                    .iter()
                    .filter_map(|w| w.app.bundle_id.clone())
                    .collect();
                if let Some(ref prof) = loaded {
                    icon_ids.extend(prof.windows.iter().filter_map(|w| w.app.bundle_id.clone()));
                }
                view.profiles = snap.profiles;
                view.shortcuts = snap.shortcuts;
                view.live_displays = snap.live_displays;
                view.live_spaces = spaces;
                view.live_windows = live_windows;
                view.live_stage = snap.stage;
                view.accessibility_granted = snap.accessibility_granted;
                view.skylight = snap.skylight;
                view.hotkey_errors = snap.hotkey_errors;
                if view.draft.is_none() {
                    view.selected_profile_id = target_id;
                    if let Some(ref prof) = loaded {
                        view.pending_name_sync = Some(prof.name.clone());
                        if view.active_monitor_uuid.is_none() {
                            view.active_monitor_uuid =
                                prof.displays.first().map(|d| d.uuid.clone());
                        }
                    }
                    view.loaded_profile = loaded;
                }
                view.fetch_app_icons(icon_ids, cx);
                if view.mode == StudioMode::Live {
                    view.fetch_live_suggestions(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn select_profile(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.close_popovers();
        self.hotkey_recorder = None;
        self.hotkey_conflict = None;
        self.selected_profile_id = Some(id);
        self.selected_window_id = None;
        self.compare = None;
        self.preview_plan = None;
        self.draft = None;
        self.loaded_profile = None;
        self.mode = StudioMode::View;
        self.active_space_by_display.clear();
        self.active_monitor_uuid = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().ok()?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .ok()?;
                        client
                            .workspace_profile_get(tarpc::context::current(), id)
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .map(|b| *b)
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                // A newer selection superseded this load; leave its state alone.
                if view.selected_profile_id != Some(id) {
                    return;
                }
                if let Some(prof) = loaded {
                    let ids: Vec<String> = prof
                        .windows
                        .iter()
                        .filter_map(|w| w.app.bundle_id.clone())
                        .collect();
                    view.pending_name_sync = Some(prof.name.clone());
                    view.pending_notes_sync = Some(prof.notes.clone().unwrap_or_default());
                    view.active_monitor_uuid = prof.displays.first().map(|d| d.uuid.clone());
                    view.loaded_profile = Some(prof);
                    view.fetch_app_icons(ids, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn capture_current(&mut self, cx: &mut Context<Self>) {
        self.close_popovers();
        let count = self.profiles.len() + 1;
        self.capture_with_selectors(
            tr!("workspaces.profile.default_name", number => count.to_string()).to_string(),
            Vec::new(),
            cx,
        );
    }

    /// Open the tr!("workspaces.sidebar.menu_capture_all") profile name prompt modal.
    pub(crate) fn open_named_capture(&mut self, cx: &mut Context<Self>) {
        self.close_popovers();
        let default_name =
            tr!("workspaces.profile.default_name", number => (self.profiles.len() + 1).to_string())
                .to_string();
        self.pending_capture_name_sync = Some(default_name);
        self.capture_modal = Some(capture_modal::CaptureModalState::NamedCapture);
        cx.notify();
    }

    pub(super) fn commit_named_capture(&mut self, cx: &mut Context<Self>) {
        let typed = self.capture_name_input.read(cx).value().trim().to_owned();
        let name = if typed.is_empty() {
            tr!("workspaces.profile.default_name", number => (self.profiles.len() + 1).to_string())
                .to_string()
        } else {
            typed
        };
        self.capture_modal = None;
        self.capture_with_selectors(name, Vec::new(), cx);
    }

    /// Open the interactive tr!("workspaces.common.choose_what_to_save") selective capture checklist,
    /// fetching fresh live monitors, Spaces, and windows from the agent.
    pub(crate) fn open_selective_capture(&mut self, cx: &mut Context<Self>) {
        self.close_popovers();
        let default_name =
            tr!("workspaces.profile.default_name", number => (self.profiles.len() + 1).to_string())
                .to_string();
        self.pending_capture_name_sync = Some(default_name);
        self.status_banner = Some(StatusBanner::Scanning);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let fetched = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().ok()?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .ok()?;
                        let snap = client
                            .workspace_status(tarpc::context::current())
                            .await
                            .ok()?;
                        let spaces = client
                            .workspace_spaces(tarpc::context::current())
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .unwrap_or_default();
                        let live_windows = client
                            .workspace_windows_list(tarpc::context::current())
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .unwrap_or_default();
                        Some((snap.live_displays, spaces, live_windows))
                    })
                })
                .await;
            let Some((displays, spaces, live_windows)) = fetched else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                let mut rows = Vec::with_capacity(live_windows.len());
                let mut selected = BTreeSet::new();
                let mut icon_ids = Vec::new();
                for lw in live_windows {
                    if let Some(b) = lw.app.bundle_id.clone() {
                        icon_ids.push(b);
                    }
                    let (placement, space_disp) =
                        openlogi_workspaces_core::model::resolve_space_and_display(
                            &lw.space_ids,
                            &spaces,
                            &displays,
                        );
                    let disp_uuid = space_disp
                        .or_else(|| lw.display_uuid.clone())
                        .or_else(|| displays.first().map(|d| d.uuid.clone()))
                        .unwrap_or_default();
                    selected.insert(lw.window_id);
                    rows.push((lw, placement, disp_uuid));
                }
                view.fetch_app_icons(icon_ids, cx);
                view.status_banner = None;
                view.capture_modal = Some(capture_modal::CaptureModalState::SelectiveCapture {
                    displays,
                    spaces,
                    windows: rows,
                    selected_wids: selected,
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn toggle_selective_window(&mut self, wid: u32, cx: &mut Context<Self>) {
        if let Some(capture_modal::CaptureModalState::SelectiveCapture { selected_wids, .. }) =
            self.capture_modal.as_mut()
        {
            if !selected_wids.remove(&wid) {
                selected_wids.insert(wid);
            }
            cx.notify();
        }
    }

    pub(super) fn toggle_selective_group(&mut self, wids: &[u32], cx: &mut Context<Self>) {
        if let Some(capture_modal::CaptureModalState::SelectiveCapture { selected_wids, .. }) =
            self.capture_modal.as_mut()
        {
            let all_on = wids.iter().all(|id| selected_wids.contains(id));
            if all_on {
                for id in wids {
                    selected_wids.remove(id);
                }
            } else {
                for id in wids {
                    selected_wids.insert(*id);
                }
            }
            cx.notify();
        }
    }

    pub(super) fn set_all_selective(&mut self, select: bool, cx: &mut Context<Self>) {
        if let Some(capture_modal::CaptureModalState::SelectiveCapture {
            windows,
            selected_wids,
            ..
        }) = self.capture_modal.as_mut()
        {
            selected_wids.clear();
            if select {
                for (w, _, _) in windows.iter() {
                    selected_wids.insert(w.window_id);
                }
            }
            cx.notify();
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "builds and persists the filtered selective-capture WorkspaceProfile with Space links"
    )]
    pub(super) fn commit_selective_capture(&mut self, cx: &mut Context<Self>) {
        let Some(capture_modal::CaptureModalState::SelectiveCapture {
            displays,
            spaces,
            windows,
            selected_wids,
        }) = self.capture_modal.take()
        else {
            return;
        };
        if selected_wids.is_empty() {
            self.status_banner = Some(StatusBanner::SelectOneWindow);
            cx.notify();
            return;
        }
        let typed = self.capture_name_input.read(cx).value().trim().to_owned();
        let name = if typed.is_empty() {
            tr!("workspaces.profile.default_name", number => (self.profiles.len() + 1).to_string())
                .to_string()
        } else {
            typed
        };
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        let mut profile =
            WorkspaceProfile::new(Uuid::new_v4(), name, monitor_set_key(&displays), now_ms);
        profile.displays.clone_from(&displays);

        for ds in &spaces {
            let mut desk_idx = 0_u32;
            let resolved_disp = if ds.display_identifier.eq_ignore_ascii_case("Main") {
                displays
                    .iter()
                    .find(|d| d.is_main)
                    .map_or_else(|| ds.display_identifier.clone(), |d| d.uuid.clone())
            } else {
                ds.display_identifier.clone()
            };
            for sp in &ds.spaces {
                let desk_num = if sp.kind == SpaceKind::Desktop {
                    desk_idx += 1;
                    Some(desk_idx)
                } else {
                    None
                };
                profile.spaces.push(SpaceSnapshot {
                    display_uuid: resolved_disp.clone(),
                    position: sp.index,
                    kind: SavedSpaceKind::from(sp.kind),
                    desktop_number: desk_num,
                    full_screen_window_ids: Vec::new(),
                });
            }
        }

        let mut z_index = 0_u32;
        for (lw, placement, disp_uuid) in windows {
            if !selected_wids.contains(&lw.window_id) {
                continue;
            }
            let vis = displays
                .iter()
                .find(|d| d.uuid.eq_ignore_ascii_case(&disp_uuid))
                .or_else(|| displays.first())
                .map_or(lw.frame, |d| d.visible_frame);
            let is_fs = lw.is_full_screen || matches!(placement, SpacePlacement::FullScreen { .. });
            let snap_id = Uuid::new_v4();
            if let SpacePlacement::FullScreen { position } = placement
                && let Some(sp) = profile.spaces.iter_mut().find(|s| {
                    s.display_uuid.eq_ignore_ascii_case(&disp_uuid) && s.position == position
                })
            {
                sp.full_screen_window_ids.push(snap_id);
            }
            let mut snap = WindowSnapshot {
                id: snap_id,
                app: lw.app,
                title: lw.title,
                title_match: TitleMatch::Any,
                document_path: lw.document_path,
                index_in_app: lw.index_in_app,
                display_uuid: disp_uuid,
                frame: lw.frame,
                relative_frame: Rect::new(0.0, 0.0, 1.0, 1.0),
                placement,
                is_full_screen: is_fs,
                is_minimized: lw.is_minimized,
                z_index,
                restore: true,
                origin: WindowOrigin::Captured,
                zone_name: None,
                stage: None,
                resize_limits: None,
                locked: false,
            };
            apply_frame_with_relative(&mut snap, lw.frame, vis);
            profile.windows.push(snap);
            z_index += 1;
        }

        let new_id = profile.id;
        let saved_count = profile.windows.len();
        self.status_banner = Some(StatusBanner::SavingSelective(saved_count));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let ok = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().ok()?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .ok()?;
                        client
                            .workspace_profile_save(tarpc::context::current(), Box::new(profile))
                            .await
                            .ok()?
                            .ok()
                    })
                })
                .await;
            if ok.is_some() {
                let _ = this.update(cx, |view, cx| {
                    view.status_banner = Some(StatusBanner::SavedSelective(saved_count));
                    view.refresh_from_agent(cx);
                    view.select_profile(new_id, cx);
                });
            }
        })
        .detach();
    }

    /// Start a 3-second countdown before capturing the live desktop so the user
    /// can switch Spaces or arrange apps cleanly.
    pub(crate) fn start_capture_in_3s(&mut self, cx: &mut Context<Self>) {
        self.close_popovers();
        self.countdown_token = self.countdown_token.wrapping_add(1);
        let token = self.countdown_token;
        self.countdown_secs = Some(3);
        cx.notify();
        cx.spawn(async move |this, cx| {
            for remaining in [2_u8, 1, 0] {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                let keep_going = this
                    .update(cx, |view, cx| {
                        if view.countdown_token != token {
                            return false;
                        }
                        if remaining == 0 {
                            view.countdown_secs = None;
                            view.capture_current(cx);
                        } else {
                            view.countdown_secs = Some(remaining);
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn cancel_countdown(&mut self, cx: &mut Context<Self>) {
        self.countdown_token = self.countdown_token.wrapping_add(1);
        self.countdown_secs = None;
        cx.notify();
    }

    pub(super) fn capture_active_app(&mut self, cx: &mut Context<Self>) {
        self.close_popovers();
        let Some(front) = self.live_windows.iter().find(|w| !w.app.is_openlogi()) else {
            self.status_banner = Some(StatusBanner::NoExternalWindow);
            cx.notify();
            return;
        };
        let key = front
            .app
            .bundle_id
            .clone()
            .unwrap_or_else(|| front.app.name.clone());
        let name = tr!("workspaces.profile.app_name", name => front.app.name.clone()).to_string();
        self.capture_with_selectors(name, vec![CaptureSelector::App(key)], cx);
    }

    pub(crate) fn capture_with_selectors(
        &mut self,
        name: String,
        selectors: Vec<CaptureSelector>,
        cx: &mut Context<Self>,
    ) {
        self.close_popovers();
        self.status_banner = Some(StatusBanner::Capturing(name.clone()));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().map_err(|e| e.to_string())?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .map_err(|e| e.to_string())?;
                        client
                            .workspace_profile_capture(tarpc::context::current(), name, selectors)
                            .await
                            .map_err(|e| e.to_string())?
                            .map(|b| *b)
                            .map_err(|e| format!("{e:?}"))
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                match result {
                    Ok(prof) => {
                        let ids: Vec<String> = prof
                            .windows
                            .iter()
                            .filter_map(|w| w.app.bundle_id.clone())
                            .collect();
                        view.selected_profile_id = Some(prof.id);
                        view.pending_name_sync = Some(prof.name.clone());
                        view.active_monitor_uuid = prof.displays.first().map(|d| d.uuid.clone());
                        view.loaded_profile = Some(prof);
                        view.draft = None;
                        view.active_space_by_display.clear();
                        view.status_banner = Some(StatusBanner::Captured);
                        view.fetch_app_icons(ids, cx);
                        view.refresh_from_agent(cx);
                    }
                    Err(msg) => {
                        view.status_banner = Some(StatusBanner::CaptureFailed(msg));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn preview_selected(&mut self, cx: &mut Context<Self>) {
        self.close_popovers();
        let Some(id) = self.selected_profile_id else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let plan = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().ok()?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .ok()?;
                        client
                            .workspace_profile_plan(
                                tarpc::context::current(),
                                id,
                                RestoreScope::whole(),
                            )
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .map(|b| *b)
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Some(plan) = plan {
                    view.preview_plan = Some(plan);
                } else {
                    view.status_banner = Some(StatusBanner::PreviewFailed);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn run_selected(&mut self, cx: &mut Context<Self>) {
        self.close_popovers();
        let Some(id) = self.selected_profile_id else {
            return;
        };
        self.run_profile_scoped(id, RestoreScope::whole(), cx);
    }

    pub(super) fn run_profile_by_id(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.close_popovers();
        self.run_profile_scoped(id, RestoreScope::whole(), cx);
    }

    pub(super) fn assign_profile_to_mouse(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.close_popovers();
        cx.emit(WorkspacesViewEvent::AssignToMouseButton(id));
    }

    pub(super) fn start_hotkey_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode != StudioMode::Edit {
            self.enter_edit_mode(cx);
        }
        self.hotkey_conflict = None;
        self.shortcut_recording_hotkey = false;
        self.hotkey_recorder = Some(ShortcutRecorder::start(&self.hotkey_focus, window, cx));
        cx.notify();
    }

    pub(super) fn clear_profile_hotkey(&mut self, cx: &mut Context<Self>) {
        if self.mode != StudioMode::Edit {
            self.enter_edit_mode(cx);
        }
        self.hotkey_recorder = None;
        self.hotkey_conflict = None;
        self.mutate_draft(|p| p.options.hotkey = None, cx);
    }

    pub(super) fn suggest_profile_hotkey(&mut self, cx: &mut Context<Self>) {
        if self.mode != StudioMode::Edit {
            self.enter_edit_mode(cx);
        }
        let (taken, clip) = self.collect_taken_hotkeys(cx);
        let combos: Vec<KeyCombo> = taken.into_iter().map(|(_, c)| c).collect();
        if let Some(free) = suggest_free_shortcut(&combos, clip.as_ref()) {
            self.hotkey_conflict = None;
            self.mutate_draft(|p| p.options.hotkey = Some(free), cx);
        }
    }

    fn collect_taken_hotkeys(&self, cx: &gpui::App) -> (Vec<(String, KeyCombo)>, Option<KeyCombo>) {
        let mut out = Vec::new();
        let clip = AppState::try_read(cx).and_then(|s| s.clipboard_settings().hotkey.clone());
        if let Some(state) = AppState::try_read(cx) {
            for (slot, combo) in &state.workspace_settings().hotkeys {
                out.push((format!("{slot:?}"), combo.clone()));
            }
        }
        for prof in &self.profiles {
            if Some(prof.id) == self.selected_profile_id && !self.shortcut_recording_hotkey {
                continue;
            }
            if let Some(combo) = &prof.hotkey {
                out.push((prof.name.clone(), combo.clone()));
            }
        }
        for sc in &self.shortcuts {
            if self.shortcut_recording_hotkey && Some(sc.id) == self.selected_shortcut_id {
                continue;
            }
            if let Some(combo) = &sc.hotkey {
                out.push((sc.name.clone(), combo.clone()));
            }
        }
        (out, clip)
    }

    /// Run a deeplink `RunWorkspace` request. The profile may be a UUID or a
    /// case-insensitive name; names are resolved against the agent's profile
    /// list inside the background task, so this works before the view has
    /// loaded its own list.
    pub(crate) fn run_from_link(
        &mut self,
        profile: String,
        monitor: Option<String>,
        desktop: Option<u32>,
        app: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.close_popovers();
        let scope = RestoreScope {
            monitors: monitor.into_iter().collect(),
            desktops: desktop.into_iter().collect(),
            apps: app.into_iter().collect(),
        };
        self.status_banner = Some(StatusBanner::Resolving);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let resolved = cx
                .background_spawn(async move {
                    if let Ok(id) = Uuid::parse_str(&profile) {
                        return Ok(id);
                    }
                    let rt = openlogi_core::worker::runtime().map_err(|e| e.to_string())?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .map_err(|e| e.to_string())?;
                        let summaries = client
                            .workspace_profiles_list(tarpc::context::current())
                            .await
                            .map_err(|e| e.to_string())?
                            .map_err(|e| format!("{e:?}"))?;
                        summaries
                            .into_iter()
                            .find(|s| s.name.eq_ignore_ascii_case(&profile))
                            .map(|s| s.id)
                            .ok_or_else(|| tr!("workspaces.profile.no_workspace_named", name => profile.clone()).to_string())
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| match resolved {
                Ok(id) => view.run_profile_scoped(id, scope, cx),
                Err(msg) => {
                    view.status_banner = Some(StatusBanner::RunFailed(msg));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Restore `id` limited to `scope` and report the outcome in the status banner.
    fn run_profile_scoped(&mut self, id: Uuid, scope: RestoreScope, cx: &mut Context<Self>) {
        self.status_banner = Some(StatusBanner::Restoring);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().map_err(|e| e.to_string())?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .map_err(|e| e.to_string())?;
                        client
                            .workspace_profile_run(tarpc::context::current(), id, scope, false)
                            .await
                            .map_err(|e| e.to_string())?
                            .map(|b| *b)
                            .map_err(|e| format!("{e:?}"))
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.status_banner = Some(match result {
                    Ok(report) => StatusBanner::Restored {
                        name: report.profile_name.clone(),
                        steps: report.steps.len(),
                        settled: report.settled_windows,
                    },
                    Err(msg) => StatusBanner::RestoreFailed(msg),
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn verify_selected(&mut self, cx: &mut Context<Self>) {
        self.close_popovers();
        let Some(id) = self.selected_profile_id else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().ok()?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .ok()?;
                        client
                            .workspace_profile_verify(tarpc::context::current(), id)
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .map(|b| *b)
                    })
                })
                .await;
            if let Some(report) = result {
                let _ = this.update(cx, |view, cx| {
                    let matched = report.all_matched;
                    view.compare = Some(report);
                    view.status_banner = Some(if matched {
                        StatusBanner::Matches
                    } else {
                        StatusBanner::Drifted
                    });
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn save_draft(&mut self, cx: &mut Context<Self>) {
        self.close_popovers();
        let typed_name = self.name_input.read(cx).value().trim().to_owned();
        let typed_notes = self.notes_input.read(cx).value().to_string();
        let Some(mut draft) = self.draft.take() else {
            return;
        };
        // Kept so a failed IPC save can put the user's edits back.
        let backup = draft.clone();
        if !typed_name.is_empty() {
            draft.working_mut().name = typed_name;
        }
        draft.working_mut().notes = (!typed_notes.trim().is_empty()).then_some(typed_notes);
        let mut profile = draft.working().clone();
        profile.updated_at_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(profile.updated_at_ms, |d| {
                i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
            });
        let saved_id = profile.id;
        let previous_loaded = self.loaded_profile.replace(profile.clone());
        self.mode = StudioMode::View;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let saved: Result<(), String> = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().map_err(|e| e.to_string())?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .map_err(|e| e.to_string())?;
                        client
                            .workspace_profile_save(tarpc::context::current(), Box::new(profile))
                            .await
                            .map_err(|e| e.to_string())?
                            .map_err(|e| format!("{e:?}"))
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                match saved {
                    Ok(()) => {
                        view.status_banner = Some(StatusBanner::Saved);
                        view.refresh_from_agent(cx);
                    }
                    Err(msg) if view.selected_profile_id == Some(saved_id) => {
                        view.draft = Some(backup);
                        view.loaded_profile = previous_loaded;
                        view.mode = StudioMode::Edit;
                        view.status_banner = Some(StatusBanner::SaveFailed(msg));
                    }
                    // The user moved to another profile; don't graft these edits onto it.
                    Err(msg) => {
                        view.status_banner = Some(StatusBanner::SaveFailed(msg));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn duplicate_selected(&mut self, cx: &mut Context<Self>) {
        self.close_popovers();
        let Some(mut copy) = self.active_profile().cloned() else {
            return;
        };
        let new_id = Uuid::new_v4();
        copy.id = new_id;
        copy.name = tr!("workspaces.profile.copy_name", name => copy.name.clone()).to_string();
        cx.spawn(async move |this, cx| {
            let ok = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().ok()?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .ok()?;
                        client
                            .workspace_profile_save(tarpc::context::current(), Box::new(copy))
                            .await
                            .ok()?
                            .ok()
                    })
                })
                .await;
            if ok.is_some() {
                let _ = this.update(cx, |view, cx| {
                    view.status_banner = Some(StatusBanner::Duplicated);
                    view.refresh_from_agent(cx);
                    view.select_profile(new_id, cx);
                });
            }
        })
        .detach();
    }

    /// Ask before deleting: the profile is only removed (to Trash, with undo)
    /// when the user confirms.
    pub(super) fn delete_profile(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popovers();
        let name = self.profiles.iter().find(|p| p.id == id).map_or_else(
            || tr!("workspaces.profile.this_profile").to_string(),
            |p| p.name.clone(),
        );
        let title = tr!("workspaces.profile.delete_title", name => name.clone());
        let body = tr!("workspaces.profile.delete_body", name => name.clone());
        let view = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            alert
                .title(title.clone())
                .description(body.clone())
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(tr!("workspaces.profile.move_to_trash"))
                        .ok_variant(ButtonVariant::Danger)
                        .cancel_text(tr!("workspaces.common.cancel"))
                        .show_cancel(true),
                )
                .on_ok({
                    let view = view.clone();
                    move |_, _, cx| {
                        view.update(cx, |_, cx| Self::perform_delete(cx, id));
                        true
                    }
                })
        });
    }

    fn perform_delete(cx: &mut Context<Self>, id: Uuid) {
        cx.spawn(async move |this, cx| {
            let ok = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().ok()?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .ok()?;
                        client
                            .workspace_profile_delete(tarpc::context::current(), id)
                            .await
                            .ok()?
                            .ok()
                    })
                })
                .await;
            if ok.is_some() {
                let _ = this.update(cx, |view, cx| {
                    view.last_deleted_id = Some(id);
                    // Per-profile canvas selection and any in-flight gesture or capture
                    // dialog must not outlive the profile they were made against.
                    view.selected_window_id = None;
                    view.active_monitor_uuid = None;
                    view.active_space_by_display.clear();
                    view.active_drag = None;
                    view.capture_modal = None;
                    if view.selected_profile_id == Some(id) {
                        view.selected_profile_id = None;
                        view.loaded_profile = None;
                        view.draft = None;
                        view.mode = StudioMode::View;
                    }
                    view.refresh_from_agent(cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn undo_delete(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.close_popovers();
        cx.spawn(async move |this, cx| {
            let restored = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().ok()?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .ok()?;
                        client
                            .workspace_profile_restore_deleted(tarpc::context::current(), id)
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .map(|b| *b)
                    })
                })
                .await;
            if let Some(prof) = restored {
                let _ = this.update(cx, |view, cx| {
                    view.last_deleted_id = None;
                    view.selected_profile_id = Some(prof.id);
                    view.pending_name_sync = Some(prof.name.clone());
                    view.loaded_profile = Some(prof);
                    view.status_banner = Some(StatusBanner::RestoredDeleted);
                    view.refresh_from_agent(cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn import_legacy(&mut self, cx: &mut Context<Self>) {
        self.close_popovers();
        self.status_banner = Some(StatusBanner::Importing);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_spawn(async move {
                    let rt = openlogi_core::worker::runtime().map_err(|e| e.to_string())?;
                    rt.block_on(async {
                        let client =
                            openlogi_ipc::client::connect_as(openlogi_ipc::ClientKind::Gui)
                                .await
                                .map_err(|e| e.to_string())?;
                        client
                            .workspace_import_legacy(tarpc::context::current(), None)
                            .await
                            .map_err(|e| e.to_string())?
                            .map_err(|e| format!("{e:?}"))
                    })
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.status_banner = Some(match res {
                    Ok(0) => StatusBanner::ImportNone,
                    Ok(n) => StatusBanner::Imported(n),
                    Err(msg) => StatusBanner::ImportFailed(msg),
                });
                view.refresh_from_agent(cx);
                cx.notify();
            });
        })
        .detach();
    }
}

fn prefer_color_icon(raw_path: &str) -> PathBuf {
    let color_path = Path::new(raw_path).with_extension("color.png");
    if color_path.is_file() {
        color_path
    } else {
        PathBuf::from(raw_path)
    }
}

fn apply_frame_with_relative(win: &mut WindowSnapshot, frame: Rect, vis: Rect) {
    win.frame = frame;
    if vis.width > 0.0 && vis.height > 0.0 {
        win.relative_frame = Rect::new(
            ((frame.x - vis.x) / vis.width).clamp(0.0, 1.0),
            ((frame.y - vis.y) / vis.height).clamp(0.0, 1.0),
            (frame.width / vis.width).clamp(0.05, 1.0),
            (frame.height / vis.height).clamp(0.05, 1.0),
        );
    }
}

impl RecordsShortcut for WorkspacesView {
    fn shortcut_recorded(
        &mut self,
        recording: Recording,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let for_shortcut = self.shortcut_recording_hotkey || self.mode == StudioMode::Shortcut;
        self.hotkey_recorder = None;
        self.shortcut_recording_hotkey = false;
        if let Recording::Chord(combo) = recording {
            let (existing, clip) = self.collect_taken_hotkeys(cx);
            self.hotkey_conflict =
                check_shortcut_conflict(&combo, &existing, clip.as_ref()).map(|c| c.conflict_with);
            if for_shortcut {
                self.mutate_editing_shortcut(|sc| sc.hotkey = Some(combo), cx);
            } else {
                self.mutate_draft(|p| p.options.hotkey = Some(combo), cx);
            }
        }
        cx.notify();
    }
}

impl Render for WorkspacesView {
    #[expect(
        clippy::too_many_lines,
        reason = "composes toolbar, 3s countdown banner, sidebar, canvas, inspector, and capture modal"
    )]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Placeholders are cached on the inputs; re-stamp them so a live language change reaches them.
        crate::ui::components::localize_placeholder(
            &self.name_input,
            tr!("workspaces.profile.name_placeholder"),
            window,
            cx,
        );
        crate::ui::components::localize_placeholder(
            &self.notes_input,
            tr!("workspaces.inspector.notes_placeholder"),
            window,
            cx,
        );
        crate::ui::components::localize_placeholder(
            &self.capture_name_input,
            tr!("workspaces.profile.name_placeholder"),
            window,
            cx,
        );
        crate::ui::components::localize_placeholder(
            &self.add_app_search,
            tr!("workspaces.common.search_apps"),
            window,
            cx,
        );
        crate::ui::components::localize_placeholder(
            &self.apps_search,
            tr!("workspaces.apps.search_placeholder"),
            window,
            cx,
        );
        crate::ui::components::localize_placeholder(
            &self.palette_input,
            tr!("workspaces.palette.placeholder"),
            window,
            cx,
        );
        crate::ui::components::localize_placeholder(
            &self.shortcut_name_input,
            tr!("workspaces.shortcuts.name_placeholder"),
            window,
            cx,
        );
        crate::ui::components::localize_placeholder(
            &self.shortcut_url_input,
            tr!("workspaces.shortcuts.url_placeholder"),
            window,
            cx,
        );
        if let Some(next_sc_name) = self.pending_shortcut_name_sync.take() {
            let current = self.shortcut_name_input.read(cx).value().to_string();
            if current != next_sc_name {
                self.shortcut_name_input
                    .update(cx, |input, cx| input.set_value(next_sc_name, window, cx));
            }
        }
        if let Some(next_name) = self.pending_name_sync.take() {
            let current = self.name_input.read(cx).value().to_string();
            if current != next_name {
                self.name_input
                    .update(cx, |input, cx| input.set_value(next_name, window, cx));
            }
        }
        if let Some(next_notes) = self.pending_notes_sync.take() {
            let current = self.notes_input.read(cx).value().to_string();
            if current != next_notes {
                self.notes_input
                    .update(cx, |input, cx| input.set_value(next_notes, window, cx));
            }
        }
        if let Some(next_cap) = self.pending_capture_name_sync.take() {
            self.capture_name_input
                .update(cx, |input, cx| input.set_value(next_cap, window, cx));
        }

        let pal = theme::palette(cx);
        let vp_size = window.viewport_size();
        let total_w = f64::from(f32::from(vp_size.width)).max(960.0);
        let total_h = f64::from(f32::from(vp_size.height)).max(640.0);
        let cols = compute_column_widths(
            total_w,
            self.sidebar_shown,
            215.0,
            self.inspector_shown,
            f64::from(self.inspector_width_px),
        );
        // Subtract app top nav (~44px), studio toolbar (~46px), and optional edit subheader (~40px).
        let canvas_h = (total_h
            - if self.mode == StudioMode::Edit {
                140.0
            } else {
                100.0
            })
        .max(320.0);

        let center = if self.mode == StudioMode::Layouts {
            layout_editor::render_layout_editor(self, &pal, cols.canvas_w, canvas_h, cx)
                .into_any_element()
        } else if self.mode == StudioMode::Live {
            live_mode::render_live_canvas(self, &pal, cols.canvas_w, canvas_h, cx)
                .into_any_element()
        } else if self.mode == StudioMode::Shortcut {
            shortcut_editor::render_shortcut_editor(self, &pal, cols.canvas_w, canvas_h, cx)
                .into_any_element()
        } else {
            canvas::render_canvas(self, &pal, cols.canvas_w, canvas_h, cx).into_any_element()
        };

        #[expect(
            clippy::cast_possible_truncation,
            reason = "clamped sidebar and inspector widths fit cleanly in f32 pixels"
        )]
        let (sidebar_w, inspector_w) = (cols.sidebar_w as f32, cols.inspector_w as f32);
        let library_displays = self.active_profile().map_or_else(
            || self.live_displays.clone(),
            |p| canvas::effective_displays(p, &self.live_displays),
        );

        v_flex()
            .relative()
            .flex_1()
            .size_full()
            .track_focus(&self.focus_handle)
            .key_context(WORKSPACES_KEY_CONTEXT)
            .on_action(cx.listener(|v, _: &SaveDraft, _, cx| {
                if v.draft.is_some() {
                    v.save_draft(cx);
                }
            }))
            .on_action(cx.listener(|v, _: &RunSelected, _, cx| {
                if v.mode == StudioMode::View {
                    v.run_selected(cx);
                }
            }))
            .on_action(cx.listener(|v, _: &EnterEdit, _, cx| {
                if v.mode == StudioMode::View {
                    v.enter_edit_mode(cx);
                }
            }))
            .on_action(cx.listener(|v, _: &UndoEdit, _, cx| {
                if v.mode == StudioMode::Edit {
                    v.undo_edit(cx);
                }
            }))
            .on_action(cx.listener(|v, _: &RedoEdit, _, cx| {
                if v.mode == StudioMode::Edit {
                    v.redo_edit(cx);
                }
            }))
            .on_action(cx.listener(|v, _: &DismissOverlay, _, cx| v.dismiss_overlay(cx)))
            .on_action(cx.listener(|v, _: &RemoveSelectedWindow, _, cx| {
                if v.mode == StudioMode::Edit && v.selected_window_id.is_some() {
                    v.remove_selected_window(cx);
                }
            }))
            .on_action(cx.listener(|v, _: &ToggleGrid, window, cx| {
                if v.mode == StudioMode::Edit
                    && v.hotkey_recorder.is_none()
                    && v.capture_modal.is_none()
                    && !v.is_any_text_input_focused(window, cx)
                {
                    v.toggle_active_monitor_grid(cx);
                }
            }))
            .on_action(cx.listener(|v, _: &ToggleMagnet, window, cx| {
                if v.mode == StudioMode::Edit
                    && v.hotkey_recorder.is_none()
                    && v.capture_modal.is_none()
                    && !v.is_any_text_input_focused(window, cx)
                {
                    v.toggle_active_monitor_magnet(cx);
                }
            }))
            .on_action(cx.listener(|v, _: &ToggleLink, window, cx| {
                if v.mode == StudioMode::Edit
                    && v.hotkey_recorder.is_none()
                    && v.capture_modal.is_none()
                    && !v.is_any_text_input_focused(window, cx)
                {
                    v.toggle_active_monitor_link(cx);
                }
            }))
            .on_action(cx.listener(|v, _: &ToggleOverlapLock, window, cx| {
                if v.mode == StudioMode::Edit
                    && v.hotkey_recorder.is_none()
                    && v.capture_modal.is_none()
                    && !v.palette_open
                    && !v.is_any_text_input_focused(window, cx)
                {
                    v.toggle_active_monitor_overlap(cx);
                }
            }))
            .on_action(cx.listener(|v, _: &OpenCommandPalette, window, cx| {
                if v.palette_open {
                    v.palette_open = false;
                    cx.notify();
                } else {
                    v.open_command_palette(window, cx);
                }
            }))
            .on_action(cx.listener(|v, _: &OpenAddApp, _, cx| {
                if v.mode != StudioMode::Edit {
                    v.enter_edit_mode(cx);
                }
                v.toggle_add_app_menu(cx);
            }))
            .on_action(cx.listener(|v, _: &PreviewSelected, _, cx| {
                v.preview_selected(cx);
            }))
            .on_action(cx.listener(|v, _: &PaletteConfirm, window, cx| {
                if v.palette_open {
                    v.activate_palette_selection(window, cx);
                }
            }))
            .on_action(cx.listener(|v, _: &AssignZone1, window, cx| {
                if v.mode == StudioMode::Edit
                    && !v.palette_open
                    && !v.is_any_text_input_focused(window, cx)
                {
                    v.assign_zone_by_number(1, cx);
                }
            }))
            .on_action(cx.listener(|v, _: &AssignZone2, window, cx| {
                if v.mode == StudioMode::Edit
                    && !v.palette_open
                    && !v.is_any_text_input_focused(window, cx)
                {
                    v.assign_zone_by_number(2, cx);
                }
            }))
            .on_action(cx.listener(|v, _: &AssignZone3, window, cx| {
                if v.mode == StudioMode::Edit
                    && !v.palette_open
                    && !v.is_any_text_input_focused(window, cx)
                {
                    v.assign_zone_by_number(3, cx);
                }
            }))
            .on_action(cx.listener(|v, _: &AssignZone4, window, cx| {
                if v.mode == StudioMode::Edit
                    && !v.palette_open
                    && !v.is_any_text_input_focused(window, cx)
                {
                    v.assign_zone_by_number(4, cx);
                }
            }))
            .on_action(cx.listener(|v, _: &AssignZone5, window, cx| {
                if v.mode == StudioMode::Edit
                    && !v.palette_open
                    && !v.is_any_text_input_focused(window, cx)
                {
                    v.assign_zone_by_number(5, cx);
                }
            }))
            .on_action(cx.listener(|v, _: &AssignZone6, window, cx| {
                if v.mode == StudioMode::Edit
                    && !v.palette_open
                    && !v.is_any_text_input_focused(window, cx)
                {
                    v.assign_zone_by_number(6, cx);
                }
            }))
            .on_action(cx.listener(|v, _: &AssignZone7, window, cx| {
                if v.mode == StudioMode::Edit
                    && !v.palette_open
                    && !v.is_any_text_input_focused(window, cx)
                {
                    v.assign_zone_by_number(7, cx);
                }
            }))
            .on_action(cx.listener(|v, _: &AssignZone8, window, cx| {
                if v.mode == StudioMode::Edit
                    && !v.palette_open
                    && !v.is_any_text_input_focused(window, cx)
                {
                    v.assign_zone_by_number(8, cx);
                }
            }))
            .on_action(cx.listener(|v, _: &AssignZone9, window, cx| {
                if v.mode == StudioMode::Edit
                    && !v.palette_open
                    && !v.is_any_text_input_focused(window, cx)
                {
                    v.assign_zone_by_number(9, cx);
                }
            }))
            .on_action(cx.listener(|v, _: &NudgeUp, window, cx| {
                if v.palette_open {
                    v.step_palette_selection(-1, cx);
                } else if v.mode == StudioMode::Edit && !v.is_any_text_input_focused(window, cx) {
                    v.nudge_selected_points(0.0, -1.0, cx);
                }
            }))
            .on_action(cx.listener(|v, _: &NudgeDown, window, cx| {
                if v.palette_open {
                    v.step_palette_selection(1, cx);
                } else if v.mode == StudioMode::Edit && !v.is_any_text_input_focused(window, cx) {
                    v.nudge_selected_points(0.0, 1.0, cx);
                }
            }))
            .on_action(cx.listener(|v, _: &NudgeLeft, window, cx| {
                if v.mode == StudioMode::Edit
                    && !v.palette_open
                    && !v.is_any_text_input_focused(window, cx)
                {
                    v.nudge_selected_points(-1.0, 0.0, cx);
                }
            }))
            .on_action(cx.listener(|v, _: &NudgeRight, window, cx| {
                if v.mode == StudioMode::Edit
                    && !v.palette_open
                    && !v.is_any_text_input_focused(window, cx)
                {
                    v.nudge_selected_points(1.0, 0.0, cx);
                }
            }))
            .on_action(cx.listener(|v, _: &NudgeUpFast, window, cx| {
                if v.mode == StudioMode::Edit
                    && !v.palette_open
                    && !v.is_any_text_input_focused(window, cx)
                {
                    v.nudge_selected_points(0.0, -10.0, cx);
                }
            }))
            .on_action(cx.listener(|v, _: &NudgeDownFast, window, cx| {
                if v.mode == StudioMode::Edit
                    && !v.palette_open
                    && !v.is_any_text_input_focused(window, cx)
                {
                    v.nudge_selected_points(0.0, 10.0, cx);
                }
            }))
            .on_action(cx.listener(|v, _: &NudgeLeftFast, window, cx| {
                if v.mode == StudioMode::Edit
                    && !v.palette_open
                    && !v.is_any_text_input_focused(window, cx)
                {
                    v.nudge_selected_points(-10.0, 0.0, cx);
                }
            }))
            .on_action(cx.listener(|v, _: &NudgeRightFast, window, cx| {
                if v.mode == StudioMode::Edit
                    && !v.palette_open
                    && !v.is_any_text_input_focused(window, cx)
                {
                    v.nudge_selected_points(10.0, 0.0, cx);
                }
            }))
            .child(toolbar::render_toolbar(self, &pal, cx))
            .when_some(
                AppState::try_global(cx)
                    .map(|state| onboarding::checks(state.read(cx).agent_link()))
                    .filter(|checks| onboarding::should_show(*checks, self.onboarding_dismissed)),
                |el, checks| el.child(onboarding::render_card(&pal, checks, cx)),
            )
            .when_some(self.countdown_secs, |el, secs| {
                use gpui_kit::component::Sizable as _;
                el.child(
                    h_flex()
                        .w_full()
                        .px_4()
                        .py_1p5()
                        .justify_between()
                        .items_center()
                        .bg(gpui::rgba(0x5c6b_f033))
                        .border_b_1()
                        .border_color(gpui::rgba(0x6b7b_f5ff))
                        .child(div().text_caption().text_color(pal.text_primary).child(tr!(
                            "workspaces.profile.countdown",
                            seconds => secs.to_string()
                        )))
                        .child(
                            gpui_kit::component::button::Button::new("ws-countdown-cancel")
                                .outline()
                                .xsmall()
                                .label(tr!("workspaces.common.cancel"))
                                .on_click(cx.listener(|v, _, _, cx| v.cancel_countdown(cx))),
                        ),
                )
            })
            .when_some(
                self.status_banner.clone().map(|banner| banner.text()),
                |el, msg| {
                    el.child(
                        div()
                            .w_full()
                            .px_4()
                            .py_1()
                            .border_b_1()
                            .border_color(pal.border)
                            .bg(pal.control)
                            .text_caption()
                            .text_color(pal.text_muted)
                            .child(msg),
                    )
                },
            )
            .child(
                h_flex()
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .when(self.sidebar_shown, |row| {
                        row.child(sidebar::render_sidebar(self, &pal, sidebar_w, cx))
                    })
                    .when(
                        self.mode == StudioMode::Edit && self.show_app_library,
                        |row| {
                            row.child(app_picker::render_app_picker(
                                self,
                                &library_displays,
                                &pal,
                                false,
                                cx,
                            ))
                        },
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .min_h_0()
                            .when(
                                self.mode == StudioMode::Edit && self.active_profile().is_some(),
                                |col| col.child(toolbar::render_edit_subheader(self, &pal, cx)),
                            )
                            .child(center),
                    )
                    .when(self.inspector_shown, |row| {
                        row.child(inspector::render_inspector(self, &pal, inspector_w, cx))
                    }),
            )
            .when_some(self.capture_modal.as_ref(), |root, modal| {
                root.child(capture_modal::render_capture_modal(self, modal, &pal, cx))
            })
            .when_some(self.preview_plan.as_ref(), |root, plan| {
                root.child(preview_modal::render_preview_modal(self, plan, &pal, cx))
            })
            .when_some(
                palette::render_command_palette(self, &pal, cx),
                gpui::ParentElement::child,
            )
    }
}
