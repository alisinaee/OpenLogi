//! Agent-hosted native Workspaces runtime: owns [`WorkspaceManager`] and
//! broadcasts [`WorkspaceObservation`] updates to long-polling IPC clients.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use openlogi_core::switcher_layout::{
    Freshness, Reading, ReadingRow, SwitcherDisplayItem, WorkspacePreviewDisplay,
    WorkspacePreviewWindow, WorkspaceRowData, WorkspaceRowItem,
};
use openlogi_core::workspaces::{
    DesktopTarget, DisplayRole, SizeTarget, WindowGaps, WindowPlacement, WindowSizeKind,
    WindowSizePreset,
};
use openlogi_ipc::{Generation, OBSERVE_HOLD, WorkspaceObservation};
use openlogi_workspaces::engine::WorkspaceManager;
use openlogi_workspaces::host_platform;
use openlogi_workspaces::platform::WorkspacePlatform;
use openlogi_workspaces::snap::SnapRuntime;
use openlogi_workspaces::store::WorkspaceStore;
use openlogi_workspaces::virtual_ws::VirtualWorkspaceController;
use openlogi_workspaces_core::legacy_import::parse_legacy_profile_json;
use openlogi_workspaces_core::model::{AppRef, DisplaySpaces, Rect, SpacePlacement};
use openlogi_workspaces_core::placement::{resolve_display, resolve_preset_kind, resolve_size, usable_frame};
use openlogi_workspaces_core::profile::{WorkspaceProfile, WorkspaceProfileSummary};
use openlogi_workspaces_core::restore::{
    LiveWindow, RestorePlan, RestoreReport, RestoreScope, RunProgress,
};
use openlogi_workspaces_core::wire::{
    CaptureSelector, WindowTarget, WorkspaceCompareReport, WorkspaceError, WorkspaceHotkeyError,
    WorkspaceSnapshot,
};
use tokio::sync::watch;
use uuid::Uuid;

mod services;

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
    services: Mutex<Option<services::Services>>,
}

impl WorkspaceRuntime {
    /// Construct the runtime backed by the default host data directory and OS platform.
    #[must_use]
    pub fn new() -> Self {
        let store = WorkspaceStore::default_for_openlogi().unwrap_or_else(|_| {
            WorkspaceStore::new(std::env::temp_dir().join("openlogi-workspaces"))
        });
        let root_dir = store.root().to_path_buf();
        let platform = host_platform();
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
            services: Mutex::new(None),
        }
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
        let mut displays: Vec<SwitcherDisplayItem> = obs
            .snapshot
            .live_displays
            .into_iter()
            .map(|d| SwitcherDisplayItem {
                uuid: d.uuid,
                name: d.name,
                is_main: d.is_main,
            })
            .collect();
        displays.sort_by_key(|d| !d.is_main);
        WorkspaceRowData {
            profiles,
            active_run_label,
            displays,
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
        placement: WindowPlacement,
        presets: &[WindowSizePreset],
        gaps: WindowGaps,
    ) -> Result<Rect, WorkspaceError> {
        let platform = self.manager.platform();
        let displays = platform
            .live_displays()
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
        let (pid, window_id, current_frame, current_display) = match target {
            WindowTarget::Frontmost | WindowTarget::UnderPointer => {
                let win = self.frontmost_external_window()?;
                (win.pid, win.window_id, win.frame, win.display_uuid)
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
        let pick = resolve_display(
            &placement.display,
            &displays,
            None,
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

        if let DesktopTarget::Number(num) = placement.desktop
            && num >= 1
            && let Ok(spaces) = platform.display_spaces()
            && let Some(ds) = spaces.iter().find(|s| {
                s.display_identifier.eq_ignore_ascii_case(&pick.display.uuid)
                    || (pick.display.is_main && s.display_identifier.eq_ignore_ascii_case("Main"))
            })
            && let Some(space) = ds
                .spaces
                .iter()
                .filter(|sp| sp.kind == openlogi_workspaces_core::model::SpaceKind::Desktop)
                .nth(usize::try_from(num).unwrap_or(1).saturating_sub(1))
        {
            let _ = platform.move_window_to_space(window_id, space.id);
        }

        let is_native_full_screen = matches!(
            placement.size,
            SizeTarget::Preset(id)
                if presets
                    .iter()
                    .find(|p| p.id == id)
                    .is_some_and(|p| p.kind == WindowSizeKind::NativeFullScreen)
        );
        if is_native_full_screen {
            let _ = platform.place_window(pid, window_id, usable, true);
            let _ = platform.set_full_screen(pid, window_id, true);
            return Ok(usable);
        }

        let rect = resolve_size(
            &placement.size,
            presets,
            &[],
            usable,
            gaps,
            current_frame,
            None,
        );
        let _ = platform.place_window(pid, window_id, rect, true);
        let _ = platform.raise_window(pid, window_id);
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
            WindowPlacement {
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
        let _ = platform.place_window(win.pid, win.window_id, target.visible_frame, true);
        let _ = platform.raise_window(win.pid, win.window_id);
        if full_screen {
            let _ = platform.set_full_screen(win.pid, win.window_id, true);
        }
        Ok(())
    }

    fn frontmost_external_window(&self) -> Result<LiveWindow, WorkspaceError> {
        let windows = self.windows_list()?;
        windows
            .into_iter()
            .find(|w| {
                !w.app
                    .bundle_id
                    .as_deref()
                    .is_some_and(|b| b.starts_with("org.openlogi."))
                    && !w.app.name.eq_ignore_ascii_case("OpenLogi")
            })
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

        let app_ref = AppRef {
            bundle_id: app_id.contains('.').then(|| app_id.to_owned()),
            name: app_id.to_owned(),
            path: None,
        };
        let _ = platform.launch_app(&app_ref, 1);

        let windows = platform
            .live_windows()
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
        let matched = windows.into_iter().find(|w| {
            w.app
                .bundle_id
                .as_deref()
                .is_some_and(|b| b.eq_ignore_ascii_case(app_id))
                || w.app.name.eq_ignore_ascii_case(app_id)
        });
        let Some(win) = matched else {
            return Err(WorkspaceError::NotFound(format!(
                "no live window found for '{app_id}'"
            )));
        };

        let _ = platform.place_window(win.pid, win.window_id, target.visible_frame, true);
        let _ = platform.raise_window(win.pid, win.window_id);
        if full_screen {
            let _ = platform.set_full_screen(win.pid, win.window_id, true);
        }
        Ok(())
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
            .find(|w| {
                !w.app
                    .bundle_id
                    .as_deref()
                    .is_some_and(|b| b.starts_with("org.openlogi."))
                    && !w.app.name.eq_ignore_ascii_case("OpenLogi")
            })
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
    }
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
