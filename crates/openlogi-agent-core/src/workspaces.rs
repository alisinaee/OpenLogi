//! Agent-hosted native Workspaces runtime: owns [`WorkspaceManager`] and
//! broadcasts [`WorkspaceObservation`] updates to long-polling IPC clients.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use openlogi_core::switcher_layout::{
    Freshness, Reading, ReadingRow, SwitcherDisplayItem, WorkspacePreviewDisplay,
    WorkspacePreviewWindow, WorkspaceRowData, WorkspaceRowItem,
};
use openlogi_core::workspaces::{
    AutoLayoutPreset, DesktopTarget, DisplayRole, SizeTarget, WindowGaps, WindowPlacement,
    WindowSizeKind, WindowSizePreset,
};
use openlogi_ipc::{Generation, OBSERVE_HOLD, WorkspaceObservation};
use openlogi_workspaces::engine::WorkspaceManager;
use openlogi_workspaces::host_platform;
use openlogi_workspaces::platform::{StepActionOutcome, WorkspacePlatform};
use openlogi_workspaces::snap::SnapRuntime;
use openlogi_workspaces::store::WorkspaceStore;
use openlogi_workspaces::virtual_ws::VirtualWorkspaceController;
use openlogi_workspaces_core::arrange::{ArrangeSuggestion, ArrangeWindow, layout_frames, suggest};
use openlogi_workspaces_core::legacy_import::parse_legacy_profile_json;
use openlogi_workspaces_core::model::{AppRef, DisplaySpaces, Rect, SpacePlacement};
use openlogi_workspaces_core::placement::{
    apply_resize_limits, resolve_display, resolve_preset_kind, resolve_size, size_target_for_frame,
    usable_frame,
};
use openlogi_workspaces_core::profile::{WorkspaceProfile, WorkspaceProfileSummary};
use openlogi_workspaces_core::restore::{
    LiveWindow, RestorePlan, RestoreReport, RestoreScope, RunProgress,
};
use openlogi_workspaces_core::wire::{
    ArrangeHudState, CaptureSelector, LivePlacement, WindowMenuState, WindowTarget,
    WorkspaceCompareReport, WorkspaceError, WorkspaceHotkeyError, WorkspaceSnapshot,
};
use tokio::sync::watch;
use uuid::Uuid;

mod services;

/// Maximum depth of the Live Mode / pointer-menu undo stack.
const LIVE_UNDO_CAP: usize = 20;

/// Agent-side runtime facade around [`WorkspaceManager`] with reactive
/// [`WorkspaceObservation`] broadcasting.
pub struct WorkspaceRuntime {
    manager: Arc<WorkspaceManager>,
    platform: Arc<dyn WorkspacePlatform>,
    snap: Arc<SnapRuntime>,
    virtual_ws: Arc<VirtualWorkspaceController>,
    tx: watch::Sender<WorkspaceObservation>,
    generation: AtomicU64,
    data_revision: AtomicU64,
    last_restored: Mutex<Option<Uuid>>,
    hotkey_errors: Mutex<Vec<WorkspaceHotkeyError>>,
    live_undo_stack: Mutex<VecDeque<Vec<LivePlacement>>>,
    arrange_hud_tx: watch::Sender<Option<ArrangeHudState>>,
    window_menu_tx: watch::Sender<Option<WindowMenuState>>,
    services: Mutex<Option<services::Services>>,
}

/// How long [`WorkspaceRuntime::wait_for_window`] gives a window to leave or
/// enter native full screen, and the pause between its reads. One live scan
/// takes about a second, so the pause only spaces the scans out.
const FULL_SCREEN_TRANSITION_WAIT: std::time::Duration = std::time::Duration::from_secs(8);
const FULL_SCREEN_TRANSITION_POLL: std::time::Duration = std::time::Duration::from_millis(100);
/// How long [`WorkspaceRuntime::launch_and_find_window`] waits for a launched
/// app's first window, and how often it looks.
const APP_WINDOW_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
const APP_WINDOW_POLL: std::time::Duration = std::time::Duration::from_millis(150);

/// Reads in a row that must agree before a full-screen transition counts as
/// over.
const FULL_SCREEN_SETTLED_POLLS: u32 = 2;

/// Whether a window read as `prev` and then `next` has finished a transition
/// to the state `done` names: it meets `done`, is on a Space again, and its
/// bounds did not move between the two reads.
fn window_settled(
    prev: &LiveWindow,
    next: &LiveWindow,
    done: impl Fn(&LiveWindow) -> bool,
) -> bool {
    done(next)
        && !next.space_ids.is_empty()
        && prev.frame == next.frame
        && prev.server_bounds == next.server_bounds
}

/// Whether `spaces` lists the Spaces of `display`.
fn spaces_of(
    spaces: &DisplaySpaces,
    display: &openlogi_workspaces_core::model::DisplayIdentity,
) -> bool {
    spaces
        .display_identifier
        .eq_ignore_ascii_case(&display.uuid)
        || (display.is_main && spaces.display_identifier.eq_ignore_ascii_case("Main"))
}

/// The Desktops (not full-screen Spaces) of `display`, in Mission Control order.
fn display_desktops<'a>(
    spaces: &'a [DisplaySpaces],
    display: &openlogi_workspaces_core::model::DisplayIdentity,
) -> impl Iterator<Item = &'a openlogi_workspaces_core::model::SpaceInfo> {
    spaces
        .iter()
        .filter(move |s| spaces_of(s, display))
        .flat_map(|s| s.spaces.iter())
        .filter(|sp| sp.kind == openlogi_workspaces_core::model::SpaceKind::Desktop)
}

/// The Desktop `display` shows now, or its first Desktop while it shows a
/// full-screen Space: where a window moved onto `display` belongs.
fn current_desktop(
    spaces: &[DisplaySpaces],
    display: &openlogi_workspaces_core::model::DisplayIdentity,
) -> Option<u64> {
    let current = spaces
        .iter()
        .find(|s| spaces_of(s, display))
        .map(|s| s.current_space_id);
    let mut desktops = display_desktops(spaces, display);
    let first = desktops.next().map(|d| d.id);
    current
        .filter(|id| first == Some(*id) || desktops.any(|d| d.id == *id))
        .or(first)
}

/// How many Desktops `display` has; at least 1, since every display has one.
fn desktop_count(
    spaces: &[DisplaySpaces],
    display: &openlogi_workspaces_core::model::DisplayIdentity,
) -> u32 {
    u32::try_from(display_desktops(spaces, display).count())
        .unwrap_or(u32::MAX)
        .max(1)
}

impl WorkspaceRuntime {
    /// Construct the runtime backed by the default host data directory and OS platform.
    #[must_use]
    pub fn new() -> Self {
        let store = WorkspaceStore::default_for_openlogi().unwrap_or_else(|_| {
            WorkspaceStore::new(std::env::temp_dir().join("openlogi-workspaces"))
        });
        Self::with_platform(store, host_platform())
    }

    /// Construct the runtime around an explicit [`WorkspaceStore`] and [`WorkspacePlatform`].
    #[must_use]
    pub fn with_platform(store: WorkspaceStore, platform: Arc<dyn WorkspacePlatform>) -> Self {
        let root_dir = store.root().to_path_buf();
        let snap = Arc::new(SnapRuntime::new(platform.clone()));
        let virtual_ws = Arc::new(VirtualWorkspaceController::new(platform.clone(), &root_dir));
        let recovered = virtual_ws.recover_stranded_on_startup();
        if recovered > 0 {
            tracing::warn!(
                recovered,
                "recovered stranded virtual-workspace windows on startup"
            );
        }
        let manager = Arc::new(WorkspaceManager::new(store, platform.clone()));
        let initial_snapshot = compose_snapshot(&manager, 1, None, None, &[]);
        let (tx, _) = watch::channel(WorkspaceObservation {
            generation: 1,
            snapshot: Box::new(initial_snapshot),
        });
        let (arrange_hud_tx, _) = watch::channel(None);
        let (window_menu_tx, _) = watch::channel(None);
        Self {
            manager,
            platform,
            snap,
            virtual_ws,
            tx,
            generation: AtomicU64::new(1),
            data_revision: AtomicU64::new(1),
            last_restored: Mutex::new(None),
            hotkey_errors: Mutex::new(Vec::new()),
            live_undo_stack: Mutex::new(VecDeque::new()),
            arrange_hud_tx,
            window_menu_tx,
            services: Mutex::new(None),
        }
    }

    /// Subscribe to on-screen Arrange HUD visibility updates.
    #[must_use]
    pub fn subscribe_arrange_hud(&self) -> watch::Receiver<Option<ArrangeHudState>> {
        self.arrange_hud_tx.subscribe()
    }

    /// Subscribe to pointer-anchored Window Menu updates.
    #[must_use]
    pub fn subscribe_window_menu(&self) -> watch::Receiver<Option<WindowMenuState>> {
        self.window_menu_tx.subscribe()
    }

    /// Close both the Arrange HUD and the pointer Window Menu if open.
    pub fn dismiss_live_overlays(&self) {
        let _ = self.arrange_hud_tx.send(None);
        let _ = self.window_menu_tx.send(None);
    }

    /// Start the background loop that applies persisted Space Guard, Auto Profile and
    /// Pin settings. Must run inside the tokio runtime. A second call replaces the first
    /// loop, which stops when its handle is dropped. The loop holds only a `Weak` to this
    /// runtime, so it cannot keep the runtime alive.
    pub fn start_services(self: &Arc<Self>) {
        let services = services::Services::spawn(self);
        *self.services.lock().unwrap_or_else(PoisonError::into_inner) = Some(services);
    }

    /// Snap-on-drag and frontmost window geometry controller.
    #[must_use]
    pub fn snap(&self) -> &Arc<SnapRuntime> {
        &self.snap
    }

    /// Virtual Workspaces controller (with crash-recovery journaling).
    #[must_use]
    pub fn virtual_ws(&self) -> &Arc<VirtualWorkspaceController> {
        &self.virtual_ws
    }

    /// Underlying [`WorkspaceManager`].
    #[must_use]
    pub fn manager(&self) -> &Arc<WorkspaceManager> {
        &self.manager
    }

    /// Current snapshot without blocking.
    #[must_use]
    pub fn snapshot(&self) -> WorkspaceSnapshot {
        let last = *self
            .last_restored
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let errors = self
            .hotkey_errors
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        compose_snapshot(
            &self.manager,
            self.data_revision.load(Ordering::Acquire),
            None,
            last,
            &errors,
        )
    }

    /// Replace the active workspace hotkey registration errors and notify
    /// observers when the list changed.
    pub fn set_hotkey_errors(&self, errors: Vec<WorkspaceHotkeyError>) {
        let changed = {
            let mut guard = self
                .hotkey_errors
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if *guard == errors {
                false
            } else {
                *guard = errors;
                true
            }
        };
        if changed {
            self.publish(None, false);
        }
    }

    /// Publish a fresh snapshot to all long-polling observers.
    pub fn publish(&self, active_run: Option<RunProgress>, bump_data_rev: bool) {
        let data_rev = if bump_data_rev {
            self.data_revision.fetch_add(1, Ordering::AcqRel) + 1
        } else {
            self.data_revision.load(Ordering::Acquire)
        };
        let last = *self
            .last_restored
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let errors = self
            .hotkey_errors
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let snap = compose_snapshot(&self.manager, data_rev, active_run, last, &errors);
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        let _ = self.tx.send(WorkspaceObservation {
            generation,
            snapshot: Box::new(snap),
        });
    }

    /// Long-poll until generation differs from `since`, or after [`OBSERVE_HOLD`].
    pub async fn observe(&self, since: Generation) -> WorkspaceObservation {
        let mut rx = self.tx.subscribe();
        let current = rx.borrow().clone();
        if since == 0 || current.generation != since {
            return current;
        }
        let _ = tokio::time::timeout(OBSERVE_HOLD, rx.changed()).await;
        rx.borrow().clone()
    }

    /// Live row data for App Switcher [`openlogi_core::switcher_layout::RowKind::Workspaces`].
    #[must_use]
    pub fn switcher_row_data(&self) -> WorkspaceRowData {
        let obs = self.tx.borrow().clone();
        let last = obs.snapshot.last_restored_profile;
        let profiles = obs
            .snapshot
            .profiles
            .into_iter()
            .map(|p| {
                let (displays, windows) = self
                    .manager
                    .store()
                    .load_profile(p.id)
                    .map(|full| build_profile_preview(&full))
                    .unwrap_or_default();
                WorkspaceRowItem {
                    id: p.id,
                    name: p.name,
                    window_count: p.window_count,
                    is_active: last == Some(p.id),
                    displays,
                    windows,
                }
            })
            .collect();
        let active_run_label = obs
            .snapshot
            .active_run
            .map(|r| format!("{} ({}/{})", r.profile_name, r.current_step, r.total_steps));
        // Read live, not from the published snapshot: nothing republishes it
        // when a display is plugged in or the screen unlocks, so an agent that
        // started on a locked screen offered no displays at all.
        let platform = self.manager.platform();
        let spaces = platform.display_spaces().unwrap_or_default();
        let mut displays: Vec<SwitcherDisplayItem> = platform
            .live_displays()
            .unwrap_or_default()
            .into_iter()
            .map(|d| SwitcherDisplayItem {
                desktops: desktop_count(&spaces, &d),
                uuid: d.uuid,
                name: d.name,
                is_main: d.is_main,
            })
            .collect();
        displays.sort_by_key(|d| !d.is_main);
        let shortcuts = obs
            .snapshot
            .shortcuts
            .into_iter()
            .filter(|s| s.show_in_switcher)
            .map(|s| openlogi_core::switcher_layout::SwitcherShortcutItem {
                id: s.id,
                name: s.name,
                icon: s.icon,
                hotkey_label: s.hotkey.map(|c| c.compact_macos_label()),
                item_count: u16::try_from(s.item_count).unwrap_or(u16::MAX),
            })
            .collect();
        // A snapshot cannot fail, but a broken config must not pass silently
        // for defaults: log it, and show the defaults until the file is fixed.
        let ws_cfg = match openlogi_core::config::ConfigFile::load_or_default() {
            Ok((config, _)) => config.app_settings.workspaces,
            Err(e) => {
                tracing::warn!(error = %e, "workspace row: config unreadable, showing defaults");
                openlogi_core::workspaces::WorkspaceSettings::default()
            }
        };
        WorkspaceRowData {
            profiles,
            active_run_label,
            displays,
            shortcuts,
            size_presets: ws_cfg.size_presets,
            auto_layouts: vec![
                AutoLayoutPreset::Columns,
                AutoLayoutPreset::Rows,
                AutoLayoutPreset::Grid,
                AutoLayoutPreset::MainAndStack,
                AutoLayoutPreset::CenterFocus,
            ],
            app_pinned_setups: ws_cfg.app_pinned_setups,
        }
    }

    /// Re-capture the live desktop into existing profile `id`, preserving its
    /// name, icon, restore options, and creation timestamp.
    pub fn update_profile_from_live(&self, id: Uuid) -> Result<WorkspaceProfile, WorkspaceError> {
        let existing = self.profile_get(id)?;
        let mut fresh = self
            .manager
            .capture_profile(existing.name.clone(), &[], unix_now_ms())?;
        // Overwrite the original ID and delete the temporary UUID copy.
        let temp_id = fresh.id;
        fresh.id = existing.id;
        fresh.icon = existing.icon;
        fresh.created_at_ms = existing.created_at_ms;
        fresh.options = existing.options;
        fresh.workflows = existing.workflows;
        let _ = self.manager.store().delete_profile_to_trash(temp_id);
        self.profile_save(&fresh)?;
        Ok(fresh)
    }

    /// Clone saved profile `id` into a new profile with a fresh UUID.
    pub fn duplicate_profile(&self, id: Uuid) -> Result<WorkspaceProfile, WorkspaceError> {
        let mut copy = self.profile_get(id)?;
        let now = unix_now_ms();
        copy.id = Uuid::new_v4();
        copy.name = format!("{} Copy", copy.name);
        copy.created_at_ms = now;
        copy.updated_at_ms = now;
        self.profile_save(&copy)?;
        Ok(copy)
    }

    /// Capture only the windows on `display_uuid` into a new saved profile.
    pub fn capture_display(&self, display_uuid: &str) -> Result<WorkspaceProfile, WorkspaceError> {
        let displays = self
            .manager
            .platform()
            .live_displays()
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
        let name = displays
            .iter()
            .find(|d| d.uuid.eq_ignore_ascii_case(display_uuid))
            .map_or_else(|| "Display".to_owned(), |d| format!("Display: {}", d.name));
        self.profile_capture(name, &[CaptureSelector::Monitor(display_uuid.to_owned())])
    }

    /// Maximize the frontmost external window to its display's visible frame.
    pub fn maximize_frontmost(&self) -> Result<(), WorkspaceError> {
        let platform = self.manager.platform();
        let displays = platform
            .live_displays()
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
        let win = self.frontmost_external_window()?;
        let pick = resolve_display(
            &DisplayRole::Current,
            &displays,
            None,
            win.display_uuid.as_deref(),
        )
        .ok_or_else(|| WorkspaceError::NotFound("no display found".into()))?;
        let usable = {
            let stages = platform.stage_geometry(&displays);
            let st = stages
                .iter()
                .find(|s| s.display_uuid.eq_ignore_ascii_case(&pick.display.uuid));
            usable_frame(&pick.display, st)
        };
        let rect = resolve_preset_kind(
            &WindowSizeKind::Maximize,
            usable,
            WindowGaps::default(),
            win.frame,
            None,
        );
        let _ = platform.place_window(win.pid, win.window_id, rect, true);
        let _ = platform.raise_window(win.pid, win.window_id);
        Ok(())
    }

    /// Apply a [`WindowPlacement`] to `target` using `presets` and global `gaps`.
    pub fn window_apply(
        &self,
        target: WindowTarget,
        placement: &WindowPlacement,
        presets: &[WindowSizePreset],
        gaps: WindowGaps,
    ) -> Result<Rect, WorkspaceError> {
        let platform = self.manager.platform();
        let displays = platform
            .live_displays()
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
        let pointer = platform.pointer_location();
        let (pid, window_id, mut current_frame, mut current_display) =
            self.find_placement_target(target, pointer)?;
        let pick = resolve_display(
            &placement.display,
            &displays,
            pointer,
            current_display.as_deref(),
        )
        .ok_or_else(|| WorkspaceError::NotFound("no display found".into()))?;
        let usable = {
            let stages = platform.stage_geometry(&displays);
            let st = stages
                .iter()
                .find(|s| s.display_uuid.eq_ignore_ascii_case(&pick.display.uuid));
            usable_frame(&pick.display, st)
        };

        // Resolve the target Desktop before touching the window, so a missing
        // Desktop fails without having taken the window out of full screen.
        let target_space = match placement.desktop {
            DesktopTarget::Number(num) if num >= 1 => match platform.display_spaces() {
                Ok(spaces) => Some(
                    display_desktops(&spaces, &pick.display)
                        .nth(usize::try_from(num).unwrap_or(1).saturating_sub(1))
                        .map(|space| space.id)
                        .ok_or_else(|| {
                            WorkspaceError::NotFound(format!(
                                "{} has no Desktop {num}",
                                pick.display.name
                            ))
                        })?,
                ),
                Err(_) => None,
            },
            _ => None,
        };
        if let Ok(win) = self.leave_full_screen(pid, window_id) {
            current_frame = win.frame;
            current_display = win.display_uuid;
        }
        if let Some(space_id) = target_space {
            let _ = platform.move_window_to_space(window_id, space_id);
        }
        let changes_display = placement.desktop == DesktopTarget::Current
            && current_display
                .as_deref()
                .is_some_and(|d| !d.eq_ignore_ascii_case(&pick.display.uuid));

        let is_native_full_screen = matches!(
            placement.size,
            SizeTarget::Preset(id)
                if presets
                    .iter()
                    .find(|p| p.id == id)
                    .is_some_and(|p| p.kind == WindowSizeKind::NativeFullScreen)
        );
        if is_native_full_screen {
            self.place_on_stage(pid, window_id, usable);
            let _ = platform.set_full_screen(pid, window_id, true);
            return Ok(usable);
        }

        let limits = platform.read_resize_limits(pid, window_id);
        let rect = resolve_size(
            &placement.size,
            presets,
            &[],
            usable,
            gaps,
            current_frame,
            limits.as_ref(),
        );
        self.push_live_undo(vec![LivePlacement {
            pid,
            window_id,
            frame: current_frame,
        }]);
        self.place_on_stage(pid, window_id, rect);
        if changes_display {
            self.join_current_desktop(window_id, &pick.display);
        }
        let _ = platform.raise_window(pid, window_id);
        self.dismiss_live_overlays();
        Ok(rect)
    }

    /// Resolve `preset_id` from `presets` and apply it to the frontmost window.
    pub fn apply_window_size_preset(
        &self,
        preset_id: Uuid,
        presets: &[WindowSizePreset],
        gaps: WindowGaps,
    ) -> Result<Rect, WorkspaceError> {
        let display = presets
            .iter()
            .find(|p| p.id == preset_id)
            .and_then(|p| p.target_display.as_ref())
            .map_or(DisplayRole::Current, |uuid| DisplayRole::Specific {
                uuid: uuid.clone(),
                name: String::new(),
            });
        self.window_apply(
            WindowTarget::Frontmost,
            &WindowPlacement {
                display,
                desktop: DesktopTarget::Current,
                size: SizeTarget::Preset(preset_id),
            },
            presets,
            gaps,
        )
    }

    /// Toggle native macOS full-screen mode on the frontmost external window.
    pub fn toggle_fullscreen_frontmost(&self) -> Result<(), WorkspaceError> {
        let platform = self.manager.platform();
        let win = self.frontmost_external_window()?;
        let _ = platform.set_full_screen(win.pid, win.window_id, !win.is_full_screen);
        Ok(())
    }

    /// Move the frontmost external window directly onto `display_uuid`, optionally full-screen.
    pub fn snap_frontmost_to_display(
        &self,
        display_uuid: &str,
        full_screen: bool,
    ) -> Result<(), WorkspaceError> {
        let platform = self.manager.platform();
        let displays = platform
            .live_displays()
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
        let target = displays
            .iter()
            .find(|d| d.uuid.eq_ignore_ascii_case(display_uuid))
            .or_else(|| displays.iter().find(|d| d.is_main))
            .or_else(|| displays.first())
            .ok_or_else(|| WorkspaceError::NotFound("no display found".into()))?;
        let win = self.frontmost_external_window()?;
        self.move_window_to_display(&win, target, full_screen)
    }

    /// Take `win` out of full screen, place it on `target`'s visible frame,
    /// join the Desktop there, raise it, and optionally re-enter full screen.
    fn move_window_to_display(
        &self,
        win: &LiveWindow,
        target: &openlogi_workspaces_core::model::DisplayIdentity,
        full_screen: bool,
    ) -> Result<(), WorkspaceError> {
        let platform = self.manager.platform();
        tracing::info!(
            window_id = win.window_id, pid = win.pid, frame = ?win.frame,
            from = ?win.display_uuid, to = %target.uuid, was_full_screen = win.is_full_screen,
            full_screen, "move window to display: start"
        );
        let on_target = |w: &LiveWindow| {
            w.display_uuid
                .as_deref()
                .is_some_and(|d| d.eq_ignore_ascii_case(&target.uuid))
        };
        if full_screen && win.is_full_screen && on_target(win) {
            // Already where it was asked to be: leaving and re-entering full
            // screen would only replay two animations.
            let _ = platform.raise_window(win.pid, win.window_id);
            return Ok(());
        }
        let (pid, window_id) = (win.pid, win.window_id);
        let win = self.leave_full_screen(pid, window_id)?;
        let mut placed = None;
        for _ in 0..2 {
            self.place_on_stage(pid, window_id, target.visible_frame);
            self.join_current_desktop(window_id, target);
            placed = self.live_window(pid, window_id);
            if placed.as_ref().is_some_and(on_target) {
                break;
            }
        }
        let raised = platform.raise_window(pid, window_id);
        tracing::info!(
            window_id, raised = ?raised,
            frame = ?placed.as_ref().map(|w| w.frame),
            display = ?placed.as_ref().and_then(|w| w.display_uuid.clone()),
            "move window to display: placed"
        );
        if !placed.as_ref().is_some_and(on_target) {
            return Err(WorkspaceError::Runtime(format!(
                "window {window_id} of {} did not move onto {}",
                win.app.name, target.name
            )));
        }
        if !full_screen {
            return Ok(());
        }
        let outcome = platform.set_full_screen(pid, window_id, true);
        tracing::info!(window_id, outcome = ?outcome, "move window to display: full screen");
        if let StepActionOutcome::Failed(reason) | StepActionOutcome::Skipped(reason) = outcome {
            return Err(WorkspaceError::Runtime(reason));
        }
        // `AXFullScreen` reads back true as soon as the transition starts; a
        // transition that macOS drops reads true and then false again. Only
        // a window that holds full screen on the target display has arrived.
        match self.wait_for_window(pid, window_id, |w| w.is_full_screen) {
            Some(w) if on_target(&w) => Ok(()),
            Some(w) => Err(WorkspaceError::Runtime(format!(
                "{} entered full screen on {:?}, not {}",
                win.app.name, w.display_uuid, target.name
            ))),
            None => Err(WorkspaceError::Runtime(format!(
                "{} did not enter full screen on {}",
                win.app.name, target.name
            ))),
        }
    }

    fn frontmost_external_window(&self) -> Result<LiveWindow, WorkspaceError> {
        let windows = self.windows_list()?;
        windows
            .into_iter()
            .find(|w| !w.app.is_openlogi())
            .ok_or_else(|| WorkspaceError::NotFound("no active application window found".into()))
    }

    /// Launch or focus `app_id`, move its frontmost window onto `display_uuid`,
    /// and optionally enter native full-screen mode (`AXFullScreen = true`).
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if the target display or window cannot be found.
    pub fn open_app_on_display(
        &self,
        app_id: &str,
        display_uuid: &str,
        full_screen: bool,
    ) -> Result<(), WorkspaceError> {
        let platform = self.manager.platform();
        let displays = platform
            .live_displays()
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
        let target = displays
            .iter()
            .find(|d| d.uuid.eq_ignore_ascii_case(display_uuid))
            .or_else(|| displays.iter().find(|d| d.is_main))
            .or_else(|| displays.first())
            .ok_or_else(|| WorkspaceError::NotFound("no connected display found".into()))?;

        let win = self.launch_and_find_window(app_id, None)?;
        self.move_window_to_display(&win, target, full_screen)
    }

    /// The window `target` names: its pid, id, frame and display. It is not
    /// taken out of full screen here; the caller does that once the placement
    /// is known to be valid.
    fn find_placement_target(
        &self,
        target: WindowTarget,
        pointer: Option<openlogi_workspaces_core::model::Point>,
    ) -> Result<(i32, u32, Rect, Option<String>), WorkspaceError> {
        let platform = self.manager.platform();
        let (pid, window_id, current_frame, current_display) = match target {
            WindowTarget::Frontmost => {
                let win = self.frontmost_external_window()?;
                (win.pid, win.window_id, win.frame, win.display_uuid)
            }
            WindowTarget::UnderPointer => {
                let hit = pointer.and_then(|pt| platform.window_at_position(pt.x, pt.y));
                let windows = self.windows_list().unwrap_or_default();
                if let Some((hp, hw)) = hit
                    && let Some(w) = windows
                        .iter()
                        .find(|w| w.pid == hp && w.window_id == hw && !is_own_openlogi_window(w))
                {
                    (w.pid, w.window_id, w.frame, w.display_uuid.clone())
                } else {
                    let win = self.frontmost_external_window()?;
                    (win.pid, win.window_id, win.frame, win.display_uuid)
                }
            }
            WindowTarget::Window { pid, window_id } => {
                let found = self
                    .windows_list()
                    .unwrap_or_default()
                    .into_iter()
                    .find(|w| w.pid == pid && w.window_id == window_id);
                if let Some(w) = found {
                    (w.pid, w.window_id, w.frame, w.display_uuid)
                } else {
                    (pid, window_id, Rect::default(), None)
                }
            }
        };
        Ok((pid, window_id, current_frame, current_display))
    }

    /// Place a window the user picked. Under Stage Manager a window off stage
    /// is only a thumbnail in the strip, which neither moves nor resizes, so
    /// its app is brought on stage first.
    fn place_on_stage(&self, pid: i32, window_id: u32, frame: Rect) {
        let platform = self.manager.platform();
        let _ = if platform.live_stage_manager() == Some(true) {
            platform.activate_and_place_window(pid, window_id, frame, true)
        } else {
            platform.place_window(pid, window_id, frame, true)
        };
    }

    /// Put window `window_id` on `display`'s current Desktop. Moving a window
    /// between displays by its frame can leave it on a Space of the display it
    /// came from (after leaving full screen, always), where it does not show.
    fn join_current_desktop(
        &self,
        window_id: u32,
        display: &openlogi_workspaces_core::model::DisplayIdentity,
    ) {
        let platform = self.manager.platform();
        let Some(desktop) = platform
            .display_spaces()
            .ok()
            .and_then(|spaces| current_desktop(&spaces, display))
        else {
            return;
        };
        let on_it = self
            .windows_list()
            .ok()
            .and_then(|ws| ws.into_iter().find(|w| w.window_id == window_id))
            .is_some_and(|w| w.space_ids.contains(&desktop));
        if !on_it {
            let _ = platform.move_window_to_space(window_id, desktop);
        }
    }

    /// The live window `window_id` of `pid`, if it is still there.
    fn live_window(&self, pid: i32, window_id: u32) -> Option<LiveWindow> {
        self.windows_list()
            .ok()?
            .into_iter()
            .find(|w| w.pid == pid && w.window_id == window_id)
    }

    /// Take window `window_id` of `pid` out of native full screen, where macOS
    /// will neither move nor resize it, and answer it once it has left. A
    /// window that is not full screen comes back as it is.
    ///
    /// # Errors
    /// [`WorkspaceError::NotFound`] when no such window is live, and
    /// [`WorkspaceError::Runtime`] when it does not leave full screen: moving
    /// it then would be lost in the animation.
    fn leave_full_screen(&self, pid: i32, window_id: u32) -> Result<LiveWindow, WorkspaceError> {
        let win = self
            .live_window(pid, window_id)
            .ok_or_else(|| WorkspaceError::NotFound(format!("window {window_id} is gone")))?;
        if !win.is_full_screen {
            return Ok(win);
        }
        let outcome = self
            .manager
            .platform()
            .set_full_screen(pid, window_id, false);
        tracing::info!(window_id, outcome = ?outcome, "leave full screen");
        self.wait_for_window(pid, window_id, |w| !w.is_full_screen)
            .ok_or_else(|| {
                WorkspaceError::Runtime(format!("{} did not leave full screen", win.app.name))
            })
    }

    /// Read window `window_id` of `pid` back until it meets `done` and holds
    /// still on a Space, within [`FULL_SCREEN_TRANSITION_WAIT`]; `None` if it
    /// never does.
    ///
    /// A window in a full-screen transition is on no Space for about a
    /// second, so the live scan leaves it out. That is the animation, not a
    /// closed window: the wait goes on. Taking the first miss as the end sent
    /// the move and the re-entry into the running animation, and macOS
    /// dropped both, leaving the window out of full screen on its old
    /// display. After the window reports the new state its bounds still move
    /// for a while, and a move sent then freezes the window server on an
    /// animation frame, so it must also read the same twice.
    fn wait_for_window(
        &self,
        pid: i32,
        window_id: u32,
        done: impl Fn(&LiveWindow) -> bool,
    ) -> Option<LiveWindow> {
        let deadline = std::time::Instant::now() + FULL_SCREEN_TRANSITION_WAIT;
        let mut prev: Option<LiveWindow> = None;
        let mut still = 0;
        while std::time::Instant::now() < deadline {
            std::thread::sleep(FULL_SCREEN_TRANSITION_POLL);
            let next = self.live_window(pid, window_id);
            still = match (&prev, &next) {
                (Some(p), Some(n)) if window_settled(p, n, &done) => still + 1,
                (None, Some(n)) if window_settled(n, n, &done) => 1,
                _ => 0,
            };
            if still >= FULL_SCREEN_SETTLED_POLLS {
                return next;
            }
            prev = next;
        }
        tracing::warn!(window_id, last = ?prev.map(|w| (w.is_full_screen, w.frame)), "window did not settle");
        None
    }

    /// Launch or focus `app_id` and answer its window once one shows up. An
    /// app that was not running, or ran with no window, takes seconds to open
    /// one (an Electron editor more than most); looking just once found
    /// nothing, so the action failed and the app opened wherever it liked.
    fn launch_and_find_window(
        &self,
        app_id: &str,
        window_id: Option<u32>,
    ) -> Result<LiveWindow, WorkspaceError> {
        let app_ref = AppRef {
            bundle_id: app_id.contains('.').then(|| app_id.to_owned()),
            name: app_id.to_owned(),
            path: None,
        };
        let _ = self.manager.platform().launch_app(&app_ref, 1);
        let deadline = std::time::Instant::now() + APP_WINDOW_WAIT;
        loop {
            if let Some(win) = self.live_app_window(app_id, window_id) {
                return Ok(win);
            }
            if std::time::Instant::now() >= deadline {
                return Err(WorkspaceError::NotFound(format!(
                    "no live window found for '{app_id}'"
                )));
            }
            std::thread::sleep(APP_WINDOW_POLL);
        }
    }

    /// The live window `window_id`, or else the first live window of `app_id`
    /// (matched by bundle id or name, case-insensitively).
    fn live_app_window(&self, app_id: &str, window_id: Option<u32>) -> Option<LiveWindow> {
        let wins = self.manager.platform().live_windows().ok()?;
        wins.into_iter().find(|w| {
            if let Some(wid) = window_id
                && w.window_id == wid
            {
                return true;
            }
            w.app
                .bundle_id
                .as_deref()
                .is_some_and(|b| b.eq_ignore_ascii_case(app_id))
                || w.app.name.eq_ignore_ascii_case(app_id)
        })
    }

    /// Where `app_id`'s window is now, as a placement that puts it back
    /// there: its display, and its frame as the matching size preset or a
    /// relative rectangle of that display's usable area.
    ///
    /// # Errors
    /// Returns [`WorkspaceError::NotFound`] if the app has no live window or
    /// its display is not connected.
    pub fn current_app_placement(
        &self,
        app_id: &str,
        presets: &[WindowSizePreset],
    ) -> Result<WindowPlacement, WorkspaceError> {
        let win = self.live_app_window(app_id, None).ok_or_else(|| {
            WorkspaceError::NotFound(format!("no live window found for '{app_id}'"))
        })?;
        let platform = self.manager.platform();
        let displays = platform
            .live_displays()
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
        let display = resolve_display(
            &DisplayRole::Current,
            &displays,
            None,
            win.display_uuid.as_deref(),
        )
        .ok_or_else(|| WorkspaceError::NotFound("no display found".into()))?
        .display;
        let stages = platform.stage_geometry(&displays);
        let stage = stages
            .iter()
            .find(|s| s.display_uuid.eq_ignore_ascii_case(&display.uuid));
        let usable = usable_frame(&display, stage);
        Ok(WindowPlacement {
            display: DisplayRole::Specific {
                uuid: display.uuid.clone(),
                name: display.name.clone(),
            },
            desktop: DesktopTarget::Current,
            size: size_target_for_frame(win.frame, usable, presets),
        })
    }

    /// Focus or launch `app_id`, acquire its matching live window (or `window_id`),
    /// and apply `placement` via the shared [`Self::window_apply`] engine.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if the app cannot be matched or placed.
    pub fn apply_app_placement(
        &self,
        app_id: &str,
        window_id: Option<u32>,
        placement: &WindowPlacement,
        presets: &[WindowSizePreset],
        gaps: WindowGaps,
    ) -> Result<Rect, WorkspaceError> {
        let find_win = || self.live_app_window(app_id, window_id);
        let win = if app_id.trim().is_empty() && window_id.is_none() {
            self.frontmost_external_window()?
        } else if let Some(existing) = find_win() {
            existing
        } else {
            self.launch_and_find_window(app_id, window_id)?
        };
        self.window_apply(
            WindowTarget::Window {
                pid: win.pid,
                window_id: win.window_id,
            },
            placement,
            presets,
            gaps,
        )
    }

    /// Capture only the currently frontmost (non-OpenLogi) application's windows
    /// into a new saved Workspace profile.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if no live app window is found or capture fails.
    pub fn capture_active_app(&self) -> Result<WorkspaceProfile, WorkspaceError> {
        let windows = self.windows_list()?;
        let front = windows
            .into_iter()
            .find(|w| !w.app.is_openlogi())
            .ok_or_else(|| WorkspaceError::NotFound("no active application window found".into()))?;
        let selector_key = front
            .app
            .bundle_id
            .clone()
            .unwrap_or_else(|| front.app.name.clone());
        let name = format!("App: {}", front.app.name);
        self.profile_capture(name, &[CaptureSelector::App(selector_key)])
    }

    /// Live tile reading for App Switcher [`openlogi_core::switcher_layout::Widget::Workspace`].
    #[must_use]
    pub fn widget_reading(&self) -> Reading {
        let obs = self.tx.borrow().clone();
        let count = obs.snapshot.profiles.len();
        let primary = obs.snapshot.active_run.as_ref().map_or_else(
            || format!("{count}"),
            |r| format!("{}/{}", r.current_step, r.total_steps),
        );
        let secondary = if count == 1 {
            "1 profile".to_owned()
        } else {
            format!("{count} profiles")
        };
        let rows = obs
            .snapshot
            .profiles
            .iter()
            .take(5)
            .map(|p| ReadingRow {
                label: p.name.clone(),
                value: format!("{} win", p.window_count),
                percent: (obs.snapshot.last_restored_profile == Some(p.id)).then_some(100),
            })
            .collect();
        Reading {
            primary,
            secondary,
            percent: None,
            freshness: Freshness::Fresh,
            rows,
            month: None,
        }
    }

    /// Enumerate live Spaces per display.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if the platform query fails.
    pub fn spaces(&self) -> Result<Vec<DisplaySpaces>, WorkspaceError> {
        self.manager
            .platform()
            .display_spaces()
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))
    }

    /// Enumerate live open windows.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if Accessibility is denied or scanning fails.
    pub fn windows_list(&self) -> Result<Vec<LiveWindow>, WorkspaceError> {
        self.manager
            .platform()
            .live_windows()
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))
    }

    /// List compact profile summaries.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if the store cannot be read.
    pub fn profiles_list(&self) -> Result<Vec<WorkspaceProfileSummary>, WorkspaceError> {
        self.manager
            .store()
            .list_profile_summaries()
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))
    }

    /// Load a single full profile.
    ///
    /// # Errors
    /// Returns [`WorkspaceError::NotFound`] if the profile does not exist.
    pub fn profile_get(&self, id: Uuid) -> Result<WorkspaceProfile, WorkspaceError> {
        self.manager
            .store()
            .load_profile(id)
            .map_err(|e| WorkspaceError::NotFound(e.to_string()))
    }

    /// Save or update a profile on disk and notify observers.
    ///
    /// # Errors
    /// Returns [`WorkspaceError::Runtime`] on write failure.
    pub fn profile_save(&self, profile: &WorkspaceProfile) -> Result<(), WorkspaceError> {
        self.manager
            .store()
            .save_profile(profile)
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
        self.publish(None, true);
        Ok(())
    }

    /// List compact summaries of all saved Launch Shortcuts.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if the store cannot be read.
    pub fn shortcuts_list(
        &self,
    ) -> Result<Vec<openlogi_workspaces_core::shortcut::LaunchShortcutSummary>, WorkspaceError>
    {
        self.manager.shortcuts_list()
    }

    /// Load a single Launch Shortcut by UUID.
    ///
    /// # Errors
    /// Returns [`WorkspaceError::NotFound`] if the shortcut does not exist.
    pub fn shortcut_get(
        &self,
        id: Uuid,
    ) -> Result<openlogi_workspaces_core::shortcut::LaunchShortcut, WorkspaceError> {
        self.manager.shortcut_get(id)
    }

    /// Save or update a Launch Shortcut on disk and notify observers.
    ///
    /// # Errors
    /// Returns [`WorkspaceError::Runtime`] on write failure.
    pub fn shortcut_save(
        &self,
        shortcut: &openlogi_workspaces_core::shortcut::LaunchShortcut,
    ) -> Result<(), WorkspaceError> {
        self.manager.shortcut_save(shortcut)?;
        self.publish(None, true);
        Ok(())
    }

    /// Move a Launch Shortcut to Trash and notify observers.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if the shortcut does not exist or cannot be moved.
    pub fn shortcut_delete(&self, id: Uuid) -> Result<(), WorkspaceError> {
        self.manager.shortcut_delete(id)?;
        self.publish(None, true);
        Ok(())
    }

    /// Execute a saved Launch Shortcut against the current displays/windows.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] on conflict, missing shortcut, or platform failure.
    pub async fn shortcut_run(
        &self,
        id: Uuid,
        gaps: WindowGaps,
        size_presets: Vec<WindowSizePreset>,
    ) -> Result<openlogi_workspaces_core::shortcut::ShortcutRunReport, WorkspaceError> {
        let layouts = vec![self.snap.layout()];
        let res = self
            .manager
            .run_shortcut(id, gaps, size_presets, layouts)
            .await;
        self.publish(None, false);
        res
    }

    /// Soft-delete a profile to trash and notify observers.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if the profile does not exist or cannot be moved.
    pub fn profile_delete(&self, id: Uuid) -> Result<(), WorkspaceError> {
        self.manager
            .store()
            .delete_profile_to_trash(id)
            .map_err(|e| WorkspaceError::NotFound(e.to_string()))?;
        self.publish(None, true);
        Ok(())
    }

    /// Restore a soft-deleted profile from trash and notify observers.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if no trashed profile exists for `id`.
    pub fn profile_restore_deleted(&self, id: Uuid) -> Result<WorkspaceProfile, WorkspaceError> {
        let profile = self
            .manager
            .store()
            .restore_deleted_profile(id)
            .map_err(|e| WorkspaceError::NotFound(e.to_string()))?;
        self.publish(None, true);
        Ok(profile)
    }

    /// Capture live desktop windows into a new profile and save it.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if capture or save fails.
    pub fn profile_capture(
        &self,
        name: String,
        selectors: &[CaptureSelector],
    ) -> Result<WorkspaceProfile, WorkspaceError> {
        let now_ms = unix_now_ms();
        let profile = self.manager.capture_profile(name, selectors, now_ms)?;
        self.publish(None, true);
        Ok(profile)
    }

    /// Build a dry-run restore plan.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if loading or scanning fails.
    pub fn profile_plan(
        &self,
        id: Uuid,
        scope: &RestoreScope,
    ) -> Result<RestorePlan, WorkspaceError> {
        self.manager.plan_restore(id, scope)
    }

    /// Execute (or dry-run) a restore, publishing live step progress.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] on conflict, missing profile, or platform error.
    pub async fn profile_run(
        &self,
        id: Uuid,
        scope: RestoreScope,
        dry_run: bool,
    ) -> Result<RestoreReport, WorkspaceError> {
        let res = self
            .manager
            .run_profile(id, scope, dry_run, |progress| {
                self.publish(Some(progress), false);
            })
            .await;
        if res.is_ok() && !dry_run {
            *self
                .last_restored
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(id);
        }
        self.publish(None, false);
        res
    }

    /// Cooperatively cancel any in-flight restore.
    #[must_use]
    pub fn cancel_run(&self) -> bool {
        self.manager.cancel_run()
    }

    /// Compare a saved profile against live windows.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if loading or scanning fails.
    pub fn profile_verify(&self, id: Uuid) -> Result<WorkspaceCompareReport, WorkspaceError> {
        self.manager.verify_profile(id)
    }

    fn push_live_undo(&self, snapshot: Vec<LivePlacement>) {
        if snapshot.is_empty() {
            return;
        }
        let mut stack = self
            .live_undo_stack
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        while stack.len() >= LIVE_UNDO_CAP {
            let _ = stack.pop_front();
        }
        stack.push_back(snapshot);
    }

    fn arrangeable_live_windows(
        &self,
        display_uuid: &str,
    ) -> Result<(Rect, Vec<LiveWindow>), WorkspaceError> {
        let platform = self.manager.platform();
        let displays = platform
            .live_displays()
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
        let display = displays
            .iter()
            .find(|d| d.uuid.eq_ignore_ascii_case(display_uuid))
            .cloned()
            .ok_or_else(|| {
                WorkspaceError::NotFound(format!("display '{display_uuid}' not found"))
            })?;
        let stages = platform.stage_geometry(&displays);
        let st = stages
            .iter()
            .find(|s| s.display_uuid.eq_ignore_ascii_case(&display.uuid));
        let usable = usable_frame(&display, st);

        let spaces = self.spaces().unwrap_or_default();
        let current_space_id = spaces
            .iter()
            .find(|ds| {
                ds.display_identifier.eq_ignore_ascii_case(&display.uuid)
                    || (display.is_main && ds.display_identifier.eq_ignore_ascii_case("Main"))
            })
            .map(|ds| ds.current_space_id);

        let windows = self.windows_list()?;
        let filtered = windows
            .into_iter()
            .filter(|w| {
                !is_own_openlogi_window(w)
                    && !w.is_minimized
                    && !w.is_full_screen
                    && !w.is_app_hidden
                    && !w.is_in_stage_strip
                    && !w.is_strip_thumbnail
                    && w.display_uuid
                        .as_deref()
                        .is_some_and(|du| du.eq_ignore_ascii_case(&display.uuid))
                    && current_space_id
                        .is_none_or(|cid| w.space_ids.is_empty() || w.space_ids.contains(&cid))
            })
            .collect();
        Ok((usable, filtered))
    }

    /// Move/resize live windows onto explicit `placements`, recording an undo
    /// snapshot beforehand and enforcing any app-reported resize bounds.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if no live display/window operation can run.
    pub fn live_apply(&self, placements: Vec<LivePlacement>) -> Result<usize, WorkspaceError> {
        if placements.is_empty() {
            return Ok(0);
        }
        let platform = self.manager.platform();
        let displays = platform.live_displays().unwrap_or_default();
        let stages = platform.stage_geometry(&displays);
        let current_wins = self.windows_list().unwrap_or_default();

        let mut undo_batch = Vec::with_capacity(placements.len());
        let mut applied = 0_usize;

        for p in &placements {
            let orig = current_wins
                .iter()
                .find(|w| w.pid == p.pid && w.window_id == p.window_id)
                .map(|w| w.frame)
                .or_else(|| platform.read_window_frame(p.pid, p.window_id));
            if let Some(frame) = orig {
                undo_batch.push(LivePlacement {
                    pid: p.pid,
                    window_id: p.window_id,
                    frame,
                });
            }
        }
        self.push_live_undo(undo_batch);

        for p in placements {
            let usable = displays
                .iter()
                .find(|d| {
                    d.frame
                        .contains_point(openlogi_workspaces_core::model::Point::new(
                            p.frame.mid_x(),
                            p.frame.mid_y(),
                        ))
                })
                .or_else(|| displays.iter().find(|d| d.is_main))
                .or_else(|| displays.first())
                .map_or(p.frame, |d| {
                    let st = stages
                        .iter()
                        .find(|s| s.display_uuid.eq_ignore_ascii_case(&d.uuid));
                    usable_frame(d, st)
                });
            let limits = platform.read_resize_limits(p.pid, p.window_id);
            let target = apply_resize_limits(p.frame, usable, limits.as_ref());
            if matches!(
                platform.place_window(p.pid, p.window_id, target, false),
                StepActionOutcome::Ok { .. }
            ) {
                applied += 1;
            }
        }
        self.dismiss_live_overlays();
        Ok(applied)
    }

    /// Compute auto-layout suggestions for arrangeable live windows on `display_uuid`.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if `display_uuid` is missing or window lookup fails.
    pub fn live_suggestions(
        &self,
        display_uuid: &str,
        gaps: WindowGaps,
    ) -> Result<Vec<ArrangeSuggestion>, WorkspaceError> {
        let (usable, wins) = self.arrangeable_live_windows(display_uuid)?;
        let arrange_wins: Vec<ArrangeWindow> = wins
            .iter()
            .enumerate()
            .map(|(i, w)| ArrangeWindow {
                id: w.window_id,
                pid: w.pid,
                frame: w.frame,
                min_size: self
                    .manager
                    .platform()
                    .read_resize_limits(w.pid, w.window_id)
                    .and_then(|l| l.min_size),
                is_focused: i == 0,
            })
            .collect();
        Ok(suggest(&arrange_wins, usable, gaps))
    }

    /// Auto-layout all arrangeable windows on `display_uuid` using `preset`.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if `display_uuid` is missing or placement fails.
    pub fn live_auto_layout(
        &self,
        display_uuid: &str,
        preset: AutoLayoutPreset,
        gaps: WindowGaps,
    ) -> Result<usize, WorkspaceError> {
        let (usable, wins) = self.arrangeable_live_windows(display_uuid)?;
        if wins.is_empty() {
            return Ok(0);
        }
        let arrange_wins: Vec<ArrangeWindow> = wins
            .iter()
            .enumerate()
            .map(|(i, w)| ArrangeWindow {
                id: w.window_id,
                pid: w.pid,
                frame: w.frame,
                min_size: None,
                is_focused: i == 0,
            })
            .collect();
        let frames = layout_frames(preset, &arrange_wins, usable, gaps);
        let placements = frames
            .into_iter()
            .map(|(key, frame)| LivePlacement {
                pid: key.pid,
                window_id: key.window_id,
                frame,
            })
            .collect();
        self.live_apply(placements)
    }

    /// Restore the most recent batch of live window frames from the 20-entry undo stack.
    ///
    /// # Errors
    /// Returns [`WorkspaceError::NotFound`] if the undo stack is empty.
    pub fn live_undo(&self) -> Result<usize, WorkspaceError> {
        let batch = self
            .live_undo_stack
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_back()
            .ok_or_else(|| WorkspaceError::NotFound("nothing to undo".into()))?;
        let platform = self.manager.platform();
        let mut restored = 0_usize;
        for p in batch {
            if matches!(
                platform.place_window(p.pid, p.window_id, p.frame, false),
                StepActionOutcome::Ok { .. }
            ) {
                restored += 1;
            }
        }
        self.dismiss_live_overlays();
        Ok(restored)
    }

    /// Show (or toggle off) the on-screen Arrange HUD on `display_uuid` (or pointer display).
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if display lookup fails.
    pub fn show_arrange_hud(
        &self,
        display_uuid: Option<&str>,
        gaps: WindowGaps,
    ) -> Result<(), WorkspaceError> {
        if self.arrange_hud_tx.borrow().is_some() && display_uuid.is_none() {
            let _ = self.arrange_hud_tx.send(None);
            return Ok(());
        }
        let platform = self.manager.platform();
        let displays = platform
            .live_displays()
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
        let pointer = platform.pointer_location();
        let target = if let Some(du) = display_uuid {
            displays
                .iter()
                .find(|d| d.uuid.eq_ignore_ascii_case(du))
                .cloned()
        } else {
            resolve_display(&DisplayRole::UnderPointer, &displays, pointer, None).map(|p| p.display)
        }
        .ok_or_else(|| WorkspaceError::NotFound("no target display".into()))?;
        let suggestions = self.live_suggestions(&target.uuid, gaps)?;
        let _ = self.window_menu_tx.send(None);
        let _ = self.arrange_hud_tx.send(Some(ArrangeHudState {
            display_uuid: target.uuid,
            display_frame: target.frame,
            suggestions,
        }));
        Ok(())
    }

    /// Show (or dismiss) the pointer-anchored Quick Window Menu for the window under the pointer.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if display/window inspection fails.
    pub fn show_window_menu_at_pointer(
        &self,
        presets: &[WindowSizePreset],
    ) -> Result<(), WorkspaceError> {
        if self.window_menu_tx.borrow().is_some() {
            let _ = self.window_menu_tx.send(None);
            return Ok(());
        }
        let platform = self.manager.platform();
        let displays = platform
            .live_displays()
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
        let pointer = platform
            .pointer_location()
            .unwrap_or_else(|| openlogi_workspaces_core::model::Point::new(400.0, 300.0));
        let hit = platform.window_at_position(pointer.x, pointer.y);
        let windows = self.windows_list().unwrap_or_default();
        let win = hit
            .and_then(|(hp, hw)| {
                windows
                    .iter()
                    .find(|w| w.pid == hp && w.window_id == hw && !is_own_openlogi_window(w))
                    .cloned()
            })
            .or_else(|| self.frontmost_external_window().ok())
            .ok_or_else(|| WorkspaceError::NotFound("no window under pointer".into()))?;
        let host = resolve_display(
            &DisplayRole::UnderPointer,
            &displays,
            Some(pointer),
            win.display_uuid.as_deref(),
        )
        .map(|p| p.display)
        .ok_or_else(|| WorkspaceError::NotFound("no host display".into()))?;
        let _ = self.arrange_hud_tx.send(None);
        let _ = self.window_menu_tx.send(Some(WindowMenuState {
            target: WindowTarget::Window {
                pid: win.pid,
                window_id: win.window_id,
            },
            pointer,
            display_uuid: host.uuid,
            display_frame: host.frame,
            app_name: win.app.name,
            window_title: win.title,
            is_full_screen: win.is_full_screen,
            is_minimized: win.is_minimized,
            displays: displays.into_iter().map(|d| (d.uuid, d.name)).collect(),
            size_presets: presets
                .iter()
                .filter(|p| p.show_in_menus)
                .cloned()
                .collect(),
        }));
        Ok(())
    }

    /// Create one new macOS Desktop Space on `display_uuid` via Mission Control.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if Mission Control fails to add the Desktop.
    pub async fn add_desktop(&self, display_uuid: String) -> Result<bool, WorkspaceError> {
        let added = self.manager.add_desktop(display_uuid).await?;
        if added {
            self.publish(None, false);
        }
        Ok(added)
    }

    /// Export a profile as pretty JSON.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if missing or serialization fails.
    pub fn profile_export(&self, id: Uuid) -> Result<String, WorkspaceError> {
        let profile = self.profile_get(id)?;
        serde_json::to_string_pretty(&profile).map_err(|e| WorkspaceError::Runtime(e.to_string()))
    }

    /// Import a profile from native or legacy Windows Manager JSON.
    ///
    /// # Errors
    /// Returns [`WorkspaceError::InvalidInput`] if neither schema parses.
    pub fn profile_import(&self, json: &str) -> Result<WorkspaceProfile, WorkspaceError> {
        let profile: WorkspaceProfile = serde_json::from_str::<WorkspaceProfile>(json)
            .or_else(|_| {
                parse_legacy_profile_json(json.as_bytes())
                    .map_err(|e| serde_json::Error::io(std::io::Error::other(e.to_string())))
            })
            .map_err(|e| WorkspaceError::InvalidInput(format!("invalid profile JSON: {e}")))?;
        self.profile_save(&profile)?;
        Ok(profile)
    }

    /// Import profiles from a legacy Windows Manager Application Support directory.
    ///
    /// # Errors
    /// Returns [`WorkspaceError`] if directory access fails.
    pub fn import_legacy(&self, dir: Option<PathBuf>) -> Result<u32, WorkspaceError> {
        let source = dir.or_else(default_legacy_dir).ok_or_else(|| {
            WorkspaceError::NotFound("legacy WindowsManager directory not found".into())
        })?;
        let report = self
            .manager
            .store()
            .import_legacy_dir(&source, &std::collections::HashSet::new())
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
        self.publish(None, true);
        Ok(report.profiles_imported)
    }
}

impl Default for WorkspaceRuntime {
    fn default() -> Self {
        Self::new()
    }
}

fn compose_snapshot(
    manager: &WorkspaceManager,
    data_revision: u64,
    active_run: Option<RunProgress>,
    last_restored_profile: Option<Uuid>,
    hotkey_errors: &[WorkspaceHotkeyError],
) -> WorkspaceSnapshot {
    let platform = manager.platform();
    let profiles = manager.store().list_profile_summaries().unwrap_or_default();
    let shortcuts = manager
        .store()
        .list_shortcut_summaries()
        .unwrap_or_default();
    let live_displays = platform.live_displays().unwrap_or_default();
    let stage = platform.stage_geometry(&live_displays);
    WorkspaceSnapshot {
        accessibility_granted: platform.accessibility_granted(),
        skylight: platform.skylight_health(),
        data_revision,
        profiles,
        active_run,
        last_restored_profile,
        active_virtual_workspace: None,
        live_displays,
        hotkey_errors: hotkey_errors.to_vec(),
        stage,
        shortcuts,
    }
}

fn is_own_openlogi_window(w: &LiveWindow) -> bool {
    w.app.is_openlogi()
}

fn unix_now_ms() -> i64 {
    let dur = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(dur.as_millis()).unwrap_or(i64::MAX)
}

fn default_legacy_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Application Support/WindowsManager"))
}

#[expect(
    clippy::too_many_lines,
    reason = "computes physical desk bounding boxes and normalized preview frames for every display and window"
)]
fn build_profile_preview(
    profile: &WorkspaceProfile,
) -> (Vec<WorkspacePreviewDisplay>, Vec<WorkspacePreviewWindow>) {
    let mut sorted_displays = profile.displays.clone();
    sorted_displays.sort_by_key(|d| !d.is_main);

    // Compute physical desk union bounding box so monitors keep their exact
    // real arrangement (horizontal + vertical/portrait monitors!).
    let (min_x, min_y, max_x, max_y) = sorted_displays.iter().fold(
        (
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ),
        |(lx, ty, rx, by), d| {
            (
                lx.min(d.frame.x),
                ty.min(d.frame.y),
                rx.max(d.frame.x + d.frame.width),
                by.max(d.frame.y + d.frame.height),
            )
        },
    );
    let union_w = (max_x - min_x).max(1.0);
    let union_h = (max_y - min_y).max(1.0);
    let to_milli = |v: f64| -> u16 {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "normalized 0..=1 fraction scaled to 0..=1000 fits in u16"
        )]
        let m = (v.clamp(0.0, 1.0) * 1000.0).round() as u16;
        m
    };

    let preview_displays: Vec<WorkspacePreviewDisplay> = sorted_displays
        .iter()
        .map(|d| {
            let ratio = if d.frame.width > 1.0 && d.frame.height > 1.0 {
                ((d.frame.height / d.frame.width) * 1000.0).clamp(400.0, 2200.0)
            } else {
                625.0
            };
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "clamped positive ratio fits in u16"
            )]
            let aspect_milli = ratio.round() as u16;
            WorkspacePreviewDisplay {
                uuid: d.uuid.clone(),
                name: d.name.clone(),
                is_main: d.is_main,
                aspect_milli,
                desk_x_milli: to_milli((d.frame.x - min_x) / union_w),
                desk_y_milli: to_milli((d.frame.y - min_y) / union_h),
                desk_w_milli: to_milli(d.frame.width / union_w),
                desk_h_milli: to_milli(d.frame.height / union_h),
            }
        })
        .collect();

    let mut preview_windows = Vec::with_capacity(profile.windows.len());
    for w in &profile.windows {
        let disp_idx = sorted_displays
            .iter()
            .position(|d| d.uuid.eq_ignore_ascii_case(&w.display_uuid))
            .unwrap_or(0);
        let disp_frame = sorted_displays
            .get(disp_idx)
            .map(|d| d.frame)
            .filter(|r| r.width > 1.0 && r.height > 1.0);
        let (rx, ry, rw, rh) = if let Some(df) = disp_frame {
            (
                ((w.frame.x - df.x) / df.width).clamp(0.0, 0.95),
                ((w.frame.y - df.y) / df.height).clamp(0.0, 0.95),
                (w.frame.width / df.width).clamp(0.08, 1.0),
                (w.frame.height / df.height).clamp(0.08, 1.0),
            )
        } else {
            (
                w.relative_frame.x.clamp(0.0, 0.95),
                w.relative_frame.y.clamp(0.0, 0.95),
                w.relative_frame.width.clamp(0.08, 1.0),
                w.relative_frame.height.clamp(0.08, 1.0),
            )
        };
        let to_milli = |v: f64| -> u16 {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "normalized 0..=1 fraction scaled to 0..=1000 fits in u16"
            )]
            let m = (v.clamp(0.0, 1.0) * 1000.0).round() as u16;
            m
        };
        let (desktop, space_position) = match w.placement {
            SpacePlacement::Desktop { number } => {
                let pos = profile
                    .spaces
                    .iter()
                    .find(|s| {
                        s.display_uuid.eq_ignore_ascii_case(&w.display_uuid)
                            && s.desktop_number == Some(number)
                    })
                    .map_or(number, |s| s.position);
                (
                    u8::try_from(number).unwrap_or(1),
                    u8::try_from(pos).unwrap_or(u8::MAX),
                )
            }
            SpacePlacement::FullScreen { position } => {
                (0, u8::try_from(position).unwrap_or(u8::MAX))
            }
            SpacePlacement::AllDesktops | SpacePlacement::Unknown => (1, 0),
        };
        preview_windows.push(WorkspacePreviewWindow {
            app_name: w.app.name.clone(),
            bundle_id: w.app.bundle_id.clone(),
            display_index: u8::try_from(disp_idx).unwrap_or(0),
            desktop,
            x_milli: to_milli(rx),
            y_milli: to_milli(ry),
            w_milli: to_milli(rw),
            h_milli: to_milli(rh),
            space_position,
            stage_group: w.stage.filter(|s| !s.is_active).map(|s| s.group.max(1)),
        });
    }
    (preview_displays, preview_windows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use openlogi_core::workspaces::AutoLayoutPreset;
    use openlogi_workspaces::platform::{PlatformError, StepActionOutcome};
    use openlogi_workspaces_core::model::{CatalogWindow, DisplayIdentity, SpaceKind};
    use openlogi_workspaces_core::profile::{SavedStage, WindowResizeLimits};
    use openlogi_workspaces_core::stage_manager::StageGeometry;
    use std::sync::Mutex as StdMutex;

    struct FakeLivePlatform {
        displays: Vec<DisplayIdentity>,
        spaces: Vec<DisplaySpaces>,
        windows: StdMutex<Vec<LiveWindow>>,
        limits: StdMutex<std::collections::BTreeMap<(i32, u32), WindowResizeLimits>>,
        placed: StdMutex<Vec<(i32, u32, Rect)>>,
        placed_in_full_screen: StdMutex<u32>,
        moved_to_space: StdMutex<Vec<(u32, u64)>>,
        /// Stage Manager is on: `place_window` cannot move a window until
        /// `activate_and_place_window` has brought its app on stage.
        stage_manager: bool,
        activated: StdMutex<Vec<i32>>,
        /// Windows the app opens only once launched, a few reads later, as a
        /// cold-started app does.
        launched_windows: StdMutex<Vec<LiveWindow>>,
        reads_until_window: StdMutex<Option<u32>>,
        pointer: Option<openlogi_workspaces_core::model::Point>,
        hit: Option<(i32, u32)>,
        /// Reads a window spends off every Space after a full-screen change,
        /// as a real one does during the animation.
        transition_reads: u32,
        in_transition: StdMutex<Option<(u32, u32)>>,
    }

    impl FakeLivePlatform {
        fn new(windows: Vec<LiveWindow>) -> Self {
            Self {
                displays: vec![DisplayIdentity {
                    uuid: "MAIN".to_owned(),
                    name: "Main".to_owned(),
                    frame: Rect::new(0.0, 0.0, 1600.0, 900.0),
                    visible_frame: Rect::new(0.0, 25.0, 1600.0, 875.0),
                    vendor_id: 0,
                    model_id: 0,
                    serial: 0,
                    is_main: true,
                    is_built_in: true,
                    scale: 2.0,
                }],
                spaces: vec![DisplaySpaces {
                    display_identifier: "MAIN".to_owned(),
                    display_name: Some("Main".to_owned()),
                    current_space_id: 1,
                    spaces: vec![openlogi_workspaces_core::model::SpaceInfo {
                        id: 1,
                        uuid: "S1".to_owned(),
                        index: 0,
                        kind: SpaceKind::Desktop,
                        is_current: true,
                        full_screen_owner_pid: None,
                        full_screen_window_ids: Vec::new(),
                        owner_app_names: Vec::new(),
                    }],
                }],
                windows: StdMutex::new(windows),
                limits: StdMutex::new(std::collections::BTreeMap::new()),
                placed: StdMutex::new(Vec::new()),
                placed_in_full_screen: StdMutex::new(0),
                moved_to_space: StdMutex::new(Vec::new()),
                stage_manager: false,
                activated: StdMutex::new(Vec::new()),
                launched_windows: StdMutex::new(Vec::new()),
                reads_until_window: StdMutex::new(None),
                pointer: None,
                hit: None,
                transition_reads: 0,
                in_transition: StdMutex::new(None),
            }
        }

        /// A second display, `SIDE`, right of `MAIN`, showing Desktop 7.
        fn add_side_display(&mut self) {
            let mut second = self.displays[0].clone();
            second.uuid = "SIDE".to_owned();
            second.name = "Side".to_owned();
            second.is_main = false;
            second.frame = Rect::new(1600.0, 0.0, 1200.0, 800.0);
            second.visible_frame = Rect::new(1600.0, 0.0, 1200.0, 800.0);
            self.displays.push(second);
            let mut side_spaces = self.spaces[0].clone();
            side_spaces.display_identifier = "SIDE".to_owned();
            side_spaces.current_space_id = 7;
            side_spaces.spaces[0].id = 7;
            self.spaces.push(side_spaces);
        }
    }

    impl WorkspacePlatform for FakeLivePlatform {
        fn accessibility_granted(&self) -> bool {
            true
        }
        fn skylight_health(&self) -> openlogi_workspaces_core::wire::SkyLightHealth {
            openlogi_workspaces_core::wire::SkyLightHealth::default()
        }
        fn live_stage_manager(&self) -> Option<bool> {
            Some(self.stage_manager)
        }
        fn activate_and_place_window(
            &self,
            pid: i32,
            window_id: u32,
            target_frame: Rect,
            unminimize: bool,
        ) -> StepActionOutcome {
            self.activated.lock().unwrap().push(pid);
            self.place_window(pid, window_id, target_frame, unminimize)
        }
        fn live_displays(&self) -> Result<Vec<DisplayIdentity>, PlatformError> {
            Ok(self.displays.clone())
        }
        fn display_spaces(&self) -> Result<Vec<DisplaySpaces>, PlatformError> {
            Ok(self.spaces.clone())
        }
        fn window_catalog(&self) -> Result<Vec<CatalogWindow>, PlatformError> {
            Ok(Vec::new())
        }
        fn live_windows(&self) -> Result<Vec<LiveWindow>, PlatformError> {
            let mut countdown = self.reads_until_window.lock().unwrap();
            if let Some(n) = countdown.as_mut() {
                if *n == 0 {
                    let opened = self
                        .launched_windows
                        .lock()
                        .unwrap()
                        .drain(..)
                        .collect::<Vec<_>>();
                    self.windows.lock().unwrap().extend(opened);
                    *countdown = None;
                } else {
                    *n -= 1;
                }
            }
            let mut wins = self.windows.lock().unwrap().clone();
            let mut transition = self.in_transition.lock().unwrap();
            if let Some((wid, left)) = transition.as_mut() {
                let wid = *wid;
                *left -= 1;
                if *left == 0 {
                    *transition = None;
                }
                wins.retain(|w| w.window_id != wid);
            }
            Ok(wins)
        }
        fn launch_app(&self, _: &AppRef, _: u32) -> StepActionOutcome {
            *self.reads_until_window.lock().unwrap() = Some(3);
            StepActionOutcome::ok()
        }
        fn hide_app(&self, _: &AppRef) -> StepActionOutcome {
            StepActionOutcome::ok()
        }
        fn quit_app(&self, _: &AppRef) -> StepActionOutcome {
            StepActionOutcome::ok()
        }
        fn move_window_to_space(&self, window_id: u32, space: u64) -> StepActionOutcome {
            self.moved_to_space.lock().unwrap().push((window_id, space));
            StepActionOutcome::ok()
        }
        fn place_window(
            &self,
            pid: i32,
            window_id: u32,
            target_frame: Rect,
            _unminimize: bool,
        ) -> StepActionOutcome {
            self.placed
                .lock()
                .unwrap()
                .push((pid, window_id, target_frame));
            let mut wins = self.windows.lock().unwrap();
            if let Some(w) = wins
                .iter_mut()
                .find(|w| w.pid == pid && w.window_id == window_id)
            {
                let animating = self
                    .in_transition
                    .lock()
                    .unwrap()
                    .is_some_and(|(wid, _)| wid == window_id);
                if w.is_full_screen || animating {
                    // macOS ignores a move of a full-screen window, and one
                    // sent while the window animates in or out of it.
                    *self.placed_in_full_screen.lock().unwrap() += 1;
                    return StepActionOutcome::ok_frame(w.frame);
                }
                if self.stage_manager && !self.activated.lock().unwrap().contains(&pid) {
                    // An off-stage window is a strip thumbnail AX cannot move.
                    return StepActionOutcome::ok_frame(w.frame);
                }
                w.frame = target_frame;
                let (cx, cy) = (
                    target_frame.x + target_frame.width / 2.0,
                    target_frame.y + target_frame.height / 2.0,
                );
                if let Some(d) = self.displays.iter().find(|d| {
                    cx >= d.frame.x
                        && cx < d.frame.x + d.frame.width
                        && cy >= d.frame.y
                        && cy < d.frame.y + d.frame.height
                }) {
                    w.display_uuid = Some(d.uuid.clone());
                }
            }
            StepActionOutcome::ok_frame(target_frame)
        }
        fn set_full_screen(
            &self,
            pid: i32,
            window_id: u32,
            full_screen: bool,
        ) -> StepActionOutcome {
            if let Some(w) = self
                .windows
                .lock()
                .unwrap()
                .iter_mut()
                .find(|w| w.pid == pid && w.window_id == window_id)
            {
                w.is_full_screen = full_screen;
                if self.transition_reads > 0 {
                    *self.in_transition.lock().unwrap() = Some((window_id, self.transition_reads));
                }
            }
            StepActionOutcome::ok()
        }
        fn raise_window(&self, _: i32, _: u32) -> StepActionOutcome {
            StepActionOutcome::ok()
        }
        fn read_window_frame(&self, pid: i32, window_id: u32) -> Option<Rect> {
            self.windows
                .lock()
                .unwrap()
                .iter()
                .find(|w| w.pid == pid && w.window_id == window_id)
                .map(|w| w.frame)
        }
        fn stage_geometry(&self, _: &[DisplayIdentity]) -> Vec<StageGeometry> {
            Vec::new()
        }
        fn pointer_location(&self) -> Option<openlogi_workspaces_core::model::Point> {
            self.pointer
        }
        fn window_at_position(&self, _: f64, _: f64) -> Option<(i32, u32)> {
            self.hit
        }
        fn read_resize_limits(&self, pid: i32, window_id: u32) -> Option<WindowResizeLimits> {
            self.limits.lock().unwrap().get(&(pid, window_id)).copied()
        }
    }

    fn live_win(id: u32, x: f64, width: f64) -> LiveWindow {
        LiveWindow {
            window_id: id,
            pid: 100 + i32::try_from(id).unwrap_or(0),
            app: AppRef::new(Some("com.apple.TextEdit"), "TextEdit"),
            title: Some(format!("Doc {id}")),
            document_path: None,
            index_in_app: id,
            frame: Rect::new(x, 60.0, width, 400.0),
            space_ids: vec![1],
            display_uuid: Some("MAIN".to_owned()),
            is_minimized: false,
            is_full_screen: false,
            is_on_screen: true,
            is_app_hidden: false,
            is_strip_thumbnail: false,
            is_in_stage_strip: false,
            stage: None,
            server_bounds: None,
        }
    }

    fn runtime_with(platform: Arc<FakeLivePlatform>) -> WorkspaceRuntime {
        let dir = std::env::temp_dir().join(format!("openlogi-live-test-{}", Uuid::new_v4()));
        WorkspaceRuntime::with_platform(WorkspaceStore::new(dir), platform)
    }

    #[test]
    fn open_on_another_display_puts_the_window_on_that_displays_desktop() {
        let mut plat = FakeLivePlatform::new(vec![live_win(1, 40.0, 500.0)]);
        plat.add_side_display();
        let plat = Arc::new(plat);
        let rt = runtime_with(Arc::clone(&plat));
        rt.open_app_on_display("com.apple.TextEdit", "SIDE", false)
            .expect("open on display");
        assert_eq!(*plat.moved_to_space.lock().unwrap(), [(1, 7)]);
    }

    #[test]
    fn moving_to_a_desktop_that_does_not_exist_fails_and_leaves_the_window() {
        let plat = Arc::new(FakeLivePlatform::new(vec![live_win(1, 40.0, 500.0)]));
        let before = plat.windows.lock().unwrap()[0].frame;
        let rt = runtime_with(Arc::clone(&plat));
        let result = rt.window_apply(
            WindowTarget::Window {
                pid: 101,
                window_id: 1,
            },
            &WindowPlacement {
                display: DisplayRole::Current,
                desktop: DesktopTarget::Number(2),
                size: SizeTarget::KeepCurrent,
            },
            &openlogi_core::workspaces::default_window_size_presets(),
            WindowGaps::default(),
        );
        assert!(
            matches!(result, Err(WorkspaceError::NotFound(_))),
            "Desktop 2 of a one-Desktop display is an error, got {result:?}"
        );
        assert_eq!(plat.windows.lock().unwrap()[0].frame, before);
    }

    #[test]
    fn the_switcher_lists_displays_connected_after_the_last_snapshot() {
        let plat = Arc::new(FakeLivePlatform::new(Vec::new()));
        let rt = runtime_with(Arc::clone(&plat));
        // A snapshot published while no display was readable (a locked screen).
        let mut stale = rt.snapshot();
        stale.live_displays.clear();
        let _ = rt.tx.send(WorkspaceObservation {
            generation: 7,
            snapshot: Box::new(stale),
        });
        let names: Vec<String> = rt
            .switcher_row_data()
            .displays
            .into_iter()
            .map(|d| d.name)
            .collect();
        assert_eq!(names, ["Main"]);
    }

    #[test]
    fn the_switcher_reports_each_displays_real_desktop_count() {
        let plat = Arc::new(FakeLivePlatform::new(vec![live_win(1, 40.0, 500.0)]));
        let count = super::desktop_count(&plat.spaces, &plat.displays[0]);
        assert_eq!(count, 1);
    }

    #[test]
    fn open_on_display_takes_a_full_screen_window_out_before_moving_it() {
        let mut win = live_win(1, 40.0, 500.0);
        win.is_full_screen = true;
        let plat = Arc::new(FakeLivePlatform::new(vec![win]));
        let rt = runtime_with(Arc::clone(&plat));
        rt.open_app_on_display("com.apple.TextEdit", "MAIN", false)
            .expect("open on display");
        let moved = plat.windows.lock().unwrap()[0].clone();
        assert!(!moved.is_full_screen, "the window left full screen");
        assert_eq!(*plat.placed_in_full_screen.lock().unwrap(), 0);
        assert_eq!(moved.frame, plat.displays[0].visible_frame);
    }

    /// A window in a full-screen transition drops out of the live scan for a
    /// while. Taking that for the end of the exit moved the window while it
    /// still animated, so macOS ignored the move and the re-entry: VS Code
    /// came out of full screen on its old display.
    #[test]
    fn open_full_screen_on_another_display_waits_out_the_exit_animation() {
        let mut win = live_win(1, 40.0, 500.0);
        win.is_full_screen = true;
        let mut plat = FakeLivePlatform::new(vec![win]);
        plat.add_side_display();
        plat.transition_reads = 2;
        let plat = Arc::new(plat);
        let rt = runtime_with(Arc::clone(&plat));
        rt.open_app_on_display("com.apple.TextEdit", "SIDE", true)
            .expect("open full screen on the side display");
        let moved = plat.windows.lock().unwrap()[0].clone();
        assert_eq!(*plat.placed_in_full_screen.lock().unwrap(), 0);
        assert_eq!(moved.display_uuid.as_deref(), Some("SIDE"));
        assert_eq!(moved.frame, plat.displays[1].visible_frame);
        assert!(moved.is_full_screen);
    }

    #[test]
    fn open_full_screen_where_the_window_already_is_full_screen_leaves_it() {
        let mut win = live_win(1, 40.0, 500.0);
        win.is_full_screen = true;
        let plat = Arc::new(FakeLivePlatform::new(vec![win]));
        let rt = runtime_with(Arc::clone(&plat));
        rt.open_app_on_display("com.apple.TextEdit", "MAIN", true)
            .expect("already there");
        assert!(
            plat.placed.lock().unwrap().is_empty(),
            "no exit and re-entry"
        );
        assert!(plat.windows.lock().unwrap()[0].is_full_screen);
    }

    #[test]
    fn open_on_display_waits_for_a_launched_apps_first_window() {
        let plat = Arc::new(FakeLivePlatform::new(Vec::new()));
        plat.launched_windows
            .lock()
            .unwrap()
            .push(live_win(1, 40.0, 500.0));
        let rt = runtime_with(Arc::clone(&plat));
        rt.open_app_on_display("com.apple.TextEdit", "MAIN", true)
            .expect("the window shows up a few reads after launch");
        let win = plat.windows.lock().unwrap()[0].clone();
        assert_eq!(win.frame, plat.displays[0].visible_frame);
        assert!(win.is_full_screen);
    }

    #[test]
    fn under_stage_manager_a_picked_window_is_brought_on_stage_before_it_moves() {
        let mut fake = FakeLivePlatform::new(vec![live_win(1, 40.0, 500.0)]);
        fake.stage_manager = true;
        let plat = Arc::new(fake);
        let rt = runtime_with(Arc::clone(&plat));
        rt.open_app_on_display("com.apple.TextEdit", "MAIN", false)
            .expect("open on display");
        assert_eq!(*plat.activated.lock().unwrap(), [101]);
        assert_eq!(
            plat.windows.lock().unwrap()[0].frame,
            plat.displays[0].visible_frame
        );
        rt.window_apply(
            WindowTarget::Window {
                pid: 101,
                window_id: 1,
            },
            &WindowPlacement {
                display: DisplayRole::Current,
                desktop: DesktopTarget::Current,
                size: SizeTarget::Preset(openlogi_core::workspaces::PRESET_MAXIMIZE_ID),
            },
            &openlogi_core::workspaces::default_window_size_presets(),
            WindowGaps::default(),
        )
        .expect("size it");
        assert_eq!(
            plat.activated.lock().unwrap().len(),
            2,
            "a size brings it on stage too"
        );
    }

    #[test]
    fn a_size_on_a_full_screen_window_leaves_full_screen_first() {
        let mut win = live_win(1, 40.0, 500.0);
        win.is_full_screen = true;
        let plat = Arc::new(FakeLivePlatform::new(vec![win]));
        let rt = runtime_with(Arc::clone(&plat));
        rt.window_apply(
            WindowTarget::Window {
                pid: 101,
                window_id: 1,
            },
            &WindowPlacement {
                display: DisplayRole::Current,
                desktop: DesktopTarget::Current,
                size: SizeTarget::Preset(openlogi_core::workspaces::PRESET_MAXIMIZE_ID),
            },
            &openlogi_core::workspaces::default_window_size_presets(),
            WindowGaps::default(),
        )
        .expect("apply");
        assert!(!plat.windows.lock().unwrap()[0].is_full_screen);
        assert_eq!(*plat.placed_in_full_screen.lock().unwrap(), 0);
    }

    #[test]
    fn live_apply_records_undo_and_restores_old_frames() {
        let orig = Rect::new(40.0, 60.0, 500.0, 400.0);
        let plat = Arc::new(FakeLivePlatform::new(vec![live_win(1, orig.x, orig.width)]));
        let rt = runtime_with(plat.clone());

        let moved = Rect::new(200.0, 100.0, 700.0, 600.0);
        let n = rt
            .live_apply(vec![LivePlacement {
                pid: 101,
                window_id: 1,
                frame: moved,
            }])
            .expect("apply");
        assert_eq!(n, 1);
        assert_eq!(plat.windows.lock().unwrap()[0].frame, moved);

        let restored = rt.live_undo().expect("undo");
        assert_eq!(restored, 1);
        assert_eq!(plat.windows.lock().unwrap()[0].frame, orig);
    }

    #[test]
    fn live_undo_stack_is_bounded_at_20_entries() {
        let plat = Arc::new(FakeLivePlatform::new(vec![live_win(1, 0.0, 500.0)]));
        let rt = runtime_with(plat.clone());
        for i in 1..=25_u32 {
            let x = f64::from(i) * 10.0;
            let _ = rt
                .live_apply(vec![LivePlacement {
                    pid: 101,
                    window_id: 1,
                    frame: Rect::new(x, 60.0, 500.0, 400.0),
                }])
                .unwrap();
        }
        let mut undone = 0;
        while rt.live_undo().is_ok() {
            undone += 1;
        }
        assert_eq!(undone, 20);
        assert!((plat.windows.lock().unwrap()[0].frame.x - 50.0).abs() < 0.01);
    }

    #[test]
    fn live_suggestions_filter_minimized_fullscreen_hidden_strip_and_other_desktops() {
        let mut w_ok = live_win(1, 20.0, 400.0);
        w_ok.title = Some("Keep".into());
        let mut w_min = live_win(2, 100.0, 400.0);
        w_min.is_minimized = true;
        let mut w_fs = live_win(3, 200.0, 400.0);
        w_fs.is_full_screen = true;
        let mut w_hidden = live_win(4, 300.0, 400.0);
        w_hidden.is_app_hidden = true;
        let mut w_strip = live_win(5, 400.0, 400.0);
        w_strip.is_in_stage_strip = true;
        w_strip.stage = Some(SavedStage {
            group: 2,
            is_active: false,
            is_heuristic: false,
        });
        let mut w_other_space = live_win(6, 500.0, 400.0);
        w_other_space.space_ids = vec![99];

        let plat = Arc::new(FakeLivePlatform::new(vec![
            w_ok,
            w_min,
            w_fs,
            w_hidden,
            w_strip,
            w_other_space,
        ]));
        let rt = runtime_with(plat);
        let offers = rt
            .live_suggestions("MAIN", WindowGaps::default())
            .expect("suggestions");
        assert!(!offers.is_empty());
        assert_eq!(offers[0].frames.len(), 1);
        assert_eq!(offers[0].frames[0].0.window_id, 1);

        let applied = rt
            .live_auto_layout("MAIN", AutoLayoutPreset::Columns, WindowGaps::default())
            .expect("auto layout");
        assert_eq!(applied, 1);
    }

    #[test]
    fn live_apply_clamps_to_resize_min_size() {
        let plat = Arc::new(FakeLivePlatform::new(vec![live_win(1, 40.0, 700.0)]));
        plat.limits.lock().unwrap().insert(
            (101, 1),
            WindowResizeLimits {
                min_size: Some(openlogi_workspaces_core::model::Size::new(620.0, 480.0)),
                max_size: None,
                fixed_size: false,
                probed: true,
            },
        );
        let rt = runtime_with(plat.clone());
        let _ = rt
            .live_apply(vec![LivePlacement {
                pid: 101,
                window_id: 1,
                frame: Rect::new(40.0, 60.0, 200.0, 200.0),
            }])
            .expect("apply");
        let after = plat.windows.lock().unwrap()[0].frame;
        assert!(after.width >= 620.0);
        assert!(after.height >= 480.0);
    }
}
