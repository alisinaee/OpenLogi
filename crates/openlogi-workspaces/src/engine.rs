//! Runtime orchestrator for OpenLogi native Workspaces: single-flight
//! `RestoreEngine`, selective `capture_profile`, and read-only `verify_profile`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use openlogi_core::workspaces::{WindowGaps, WindowSizePreset};
use openlogi_workspaces_core::display_map::{match_displays, monitor_set_key, remap_frame};
use openlogi_workspaces_core::layout::ZoneLayout;
use openlogi_workspaces_core::model::{
    DisplayIdentity, DisplaySpaces, Rect, SpaceKind, SpacePlacement,
};
use openlogi_workspaces_core::profile::{
    OtherAppsPolicy, SavedSpaceKind, SpaceSnapshot, TitleMatch, WindowOrigin, WindowSnapshot,
    WorkspaceProfile,
};
use openlogi_workspaces_core::restore::{
    LiveWindow, RestorePlan, RestoreReport, RestoreScope, RestoreStep, RunProgress,
    StepOutcomeKind, StepResult, build_restore_plan, match_windows,
};
use openlogi_workspaces_core::shortcut::{
    LaunchShortcut, LaunchShortcutSummary, ShortcutLiveContext, ShortcutRunReport,
};
use openlogi_workspaces_core::wire::{
    CaptureSelector, WindowCompareEntry, WindowCompareStatus, WorkspaceCompareReport,
    WorkspaceError,
};
use uuid::Uuid;

use crate::platform::{
    MAX_ADDED_DESKTOPS_PER_RUN, PlatformError, StepActionOutcome, WorkspacePlatform,
};
use crate::store::{StoreError, WorkspaceStore};

/// Default settle delay after placing windows to catch Electron/Chrome self-resizing.
const DEFAULT_SETTLE_DELAY: Duration = Duration::from_secs(1);

/// Frame drift tolerance (in points) for settle pass and live verification.
const FRAME_TOLERANCE_PT: f64 = 2.0;

/// Owns workspace storage, platform access, and single-flight restore execution.
pub struct WorkspaceManager {
    store: WorkspaceStore,
    platform: Arc<dyn WorkspacePlatform>,
    run_lock: Arc<tokio::sync::Mutex<()>>,
    active_cancel: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    settle_delay: Duration,
    add_missing_desktops: AtomicBool,
}

impl WorkspaceManager {
    /// Construct a manager with the given store and OS platform backend.
    #[must_use]
    pub fn new(store: WorkspaceStore, platform: Arc<dyn WorkspacePlatform>) -> Self {
        Self {
            store,
            platform,
            run_lock: Arc::new(tokio::sync::Mutex::new(())),
            active_cancel: Arc::new(Mutex::new(None)),
            settle_delay: DEFAULT_SETTLE_DELAY,
            add_missing_desktops: AtomicBool::new(false),
        }
    }

    /// Enable or disable the opt-in "add missing Desktops" restore phase. Off by default;
    /// the agent mirrors `WorkspaceSettings::add_missing_desktops` through this setter.
    pub fn set_add_missing_desktops(&self, enabled: bool) {
        self.add_missing_desktops.store(enabled, Ordering::Release);
    }

    /// Override the post-move settle delay (tests use `Duration::ZERO`).
    #[must_use]
    pub const fn with_settle_delay(mut self, delay: Duration) -> Self {
        self.settle_delay = delay;
        self
    }

    /// Access the underlying atomic store.
    #[must_use]
    pub const fn store(&self) -> &WorkspaceStore {
        &self.store
    }

    /// Access the underlying OS platform backend.
    #[must_use]
    pub fn platform(&self) -> &dyn WorkspacePlatform {
        self.platform.as_ref()
    }

    /// Request cooperative cancellation of an in-flight restore run.
    /// Returns `true` if a run was active.
    #[must_use]
    pub fn cancel_run(&self) -> bool {
        let guard = self
            .active_cancel
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(flag) = guard.as_ref() {
            flag.store(true, Ordering::Release);
            true
        } else {
            false
        }
    }

    /// Capture live windows (optionally filtered by the union of `selectors`)
    /// into a new saved [`WorkspaceProfile`].
    #[expect(
        clippy::too_many_lines,
        reason = "captures displays, spaces, deduplicated full-screen windows, and writes the profile atomically"
    )]
    pub fn capture_profile(
        &self,
        name: String,
        selectors: &[CaptureSelector],
        now_ms: i64,
    ) -> Result<WorkspaceProfile, WorkspaceError> {
        if !self.platform.accessibility_granted() {
            return Err(WorkspaceError::PermissionDenied);
        }
        let displays = self.platform.live_displays().map_err(map_platform_err)?;
        let spaces = self.platform.display_spaces().map_err(map_platform_err)?;
        let live_windows = self.platform.live_windows().map_err(map_platform_err)?;
        let stage_manager = self.platform.live_stage_manager();

        let key = monitor_set_key(&displays);
        let mut profile = WorkspaceProfile::new(Uuid::new_v4(), name, key, now_ms);
        profile.displays.clone_from(&displays);
        profile.stage_manager_on = stage_manager;

        for ds in &spaces {
            let mut desktop_idx = 0_u32;
            for sp in &ds.spaces {
                let desktop_number = if sp.kind == SpaceKind::Desktop {
                    desktop_idx += 1;
                    Some(desktop_idx)
                } else {
                    None
                };
                let resolved_disp_uuid = if ds.display_identifier.eq_ignore_ascii_case("Main") {
                    displays
                        .iter()
                        .find(|d| d.is_main)
                        .map_or_else(|| ds.display_identifier.clone(), |d| d.uuid.clone())
                } else {
                    ds.display_identifier.clone()
                };
                profile.spaces.push(SpaceSnapshot {
                    display_uuid: resolved_disp_uuid,
                    position: sp.index,
                    kind: SavedSpaceKind::from(sp.kind),
                    desktop_number,
                    full_screen_window_ids: Vec::new(),
                });
            }
        }

        let mut z_index = 0_u32;
        // Pre-pass: resolve each window's authoritative (SpacePlacement, display_uuid)
        // from SkyLight spaces first (falling back to frame-center display), and drop
        // Chrome/Electron thin full-screen toolbar helpers on the same FullScreen space.
        let mut resolved: Vec<(&LiveWindow, SpacePlacement, String)> = Vec::new();
        for win in &live_windows {
            let (placement, space_disp) =
                openlogi_workspaces_core::model::resolve_space_and_display(
                    &win.space_ids,
                    &spaces,
                    &displays,
                );
            if !selectors.is_empty() && !matches_any_selector(win, placement, selectors, &displays)
            {
                continue;
            }
            let disp_uuid = space_disp
                .or_else(|| win.display_uuid.clone())
                .or_else(|| displays.first().map(|d| d.uuid.clone()))
                .unwrap_or_default();
            // Drop Finder Stage Manager tiny desktop thumbnails with no title.
            if stage_manager == Some(true)
                && win.title.is_none()
                && win
                    .app
                    .bundle_id
                    .as_deref()
                    .is_some_and(|b| b.eq_ignore_ascii_case("com.apple.finder"))
                && win.frame.width.min(win.frame.height) < 140.0
            {
                continue;
            }
            resolved.push((win, placement, disp_uuid));
        }

        // Compute max area per (display_uuid, FullScreen position, app key) so thin
        // full-screen toolbar/tab-strip helper windows (e.g. Chrome 1920×124) are dropped.
        let mut fs_max_area: std::collections::HashMap<(String, u32, String), f64> =
            std::collections::HashMap::new();
        for (win, placement, disp_uuid) in &resolved {
            if let SpacePlacement::FullScreen { position } = placement {
                let app_key = win
                    .app
                    .bundle_id
                    .as_deref()
                    .unwrap_or(&win.app.name)
                    .to_ascii_lowercase();
                let area = win.frame.width.max(0.0) * win.frame.height.max(0.0);
                let entry = fs_max_area
                    .entry((disp_uuid.to_ascii_lowercase(), *position, app_key))
                    .or_insert(0.0);
                if area > *entry {
                    *entry = area;
                }
            }
        }

        for (win, placement, disp_uuid) in resolved {
            if let SpacePlacement::FullScreen { position } = placement {
                let app_key = win
                    .app
                    .bundle_id
                    .as_deref()
                    .unwrap_or(&win.app.name)
                    .to_ascii_lowercase();
                let area = win.frame.width.max(0.0) * win.frame.height.max(0.0);
                if let Some(&max_area) =
                    fs_max_area.get(&(disp_uuid.to_ascii_lowercase(), position, app_key))
                    && max_area > 0.0
                    && area < max_area * 0.45
                {
                    continue;
                }
            }

            let disp = displays
                .iter()
                .find(|d| d.uuid.eq_ignore_ascii_case(&disp_uuid))
                .or_else(|| displays.first());
            let vis = disp.map_or(win.frame, |d| d.visible_frame);
            let is_fs =
                win.is_full_screen || matches!(placement, SpacePlacement::FullScreen { .. });
            let relative_frame = Rect::new(
                if vis.width > 0.0 {
                    ((win.frame.x - vis.x) / vis.width).clamp(0.0, 1.0)
                } else {
                    0.0
                },
                if vis.height > 0.0 {
                    ((win.frame.y - vis.y) / vis.height).clamp(0.0, 1.0)
                } else {
                    0.0
                },
                if vis.width > 0.0 {
                    (win.frame.width / vis.width).clamp(0.05, 1.0)
                } else {
                    1.0
                },
                if vis.height > 0.0 {
                    (win.frame.height / vis.height).clamp(0.05, 1.0)
                } else {
                    1.0
                },
            );
            let snap_id = Uuid::new_v4();
            if let SpacePlacement::FullScreen { position } = placement
                && let Some(sp) = profile.spaces.iter_mut().find(|s| {
                    s.display_uuid.eq_ignore_ascii_case(&disp_uuid) && s.position == position
                })
            {
                sp.full_screen_window_ids.push(snap_id);
            }
            profile.windows.push(WindowSnapshot {
                id: snap_id,
                app: win.app.clone(),
                title: win.title.clone(),
                title_match: TitleMatch::Any,
                document_path: win.document_path.clone(),
                index_in_app: win.index_in_app,
                display_uuid: disp_uuid,
                frame: win.frame,
                relative_frame,
                placement,
                is_full_screen: is_fs,
                is_minimized: win.is_minimized,
                z_index,
                restore: true,
                origin: WindowOrigin::Captured,
                zone_name: None,
                stage: win.stage,
                resize_limits: None,
                locked: false,
            });
            z_index += 1;
        }

        self.store.save_profile(&profile).map_err(map_store_err)?;
        Ok(profile)
    }

    /// Build a read-only dry-run [`RestorePlan`] for `id` under `scope`.
    pub fn plan_restore(
        &self,
        id: Uuid,
        scope: &RestoreScope,
    ) -> Result<RestorePlan, WorkspaceError> {
        let profile = self.store.load_profile(id).map_err(map_store_err)?;
        let displays = self.platform.live_displays().map_err(map_platform_err)?;
        let spaces = self.platform.display_spaces().map_err(map_platform_err)?;
        let live_windows = self.platform.live_windows().map_err(map_platform_err)?;
        let stage_manager = self.platform.live_stage_manager();
        Ok(build_restore_plan(
            &profile,
            &displays,
            &spaces,
            &live_windows,
            scope,
            stage_manager,
        ))
    }

    /// Execute a saved profile restore under single-flight locking, with
    /// cooperative cancellation, launch-and-rescan, and an Electron settle pass.
    pub async fn run_profile(
        &self,
        id: Uuid,
        scope: RestoreScope,
        dry_run: bool,
        on_progress: impl Fn(RunProgress) + Send + Sync,
    ) -> Result<RestoreReport, WorkspaceError> {
        let Ok(_run_guard) = self.run_lock.try_lock() else {
            return Err(WorkspaceError::RunAlreadyInProgress);
        };
        if !dry_run && !self.platform.accessibility_granted() {
            return Err(WorkspaceError::PermissionDenied);
        }

        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut slot = self
                .active_cancel
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            *slot = Some(Arc::clone(&cancel));
        }

        let result = self
            .run_profile_locked(id, scope, dry_run, &cancel, &on_progress)
            .await;

        {
            let mut slot = self
                .active_cancel
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            *slot = None;
        }
        result
    }

    /// Run one platform call on the blocking pool so AX, SkyLight, and `open` waits
    /// never stall the async executor. A panicked or cancelled task surfaces as
    /// [`PlatformError::Failed`].
    async fn blocking<T: Send + 'static>(
        &self,
        call: impl FnOnce(&dyn WorkspacePlatform) -> T + Send + 'static,
    ) -> Result<T, PlatformError> {
        let platform = Arc::clone(&self.platform);
        tokio::task::spawn_blocking(move || call(platform.as_ref()))
            .await
            .map_err(|err| PlatformError::Failed(format!("platform task did not complete: {err}")))
    }

    /// [`Self::blocking`] for a platform call that can itself fail.
    async fn platform_call<T: Send + 'static>(
        &self,
        call: impl FnOnce(&dyn WorkspacePlatform) -> Result<T, PlatformError> + Send + 'static,
    ) -> Result<T, PlatformError> {
        self.blocking(call).await.and_then(std::convert::identity)
    }

    /// [`Self::blocking`] for a step mutation; a join failure becomes a failed step.
    async fn run_step(
        &self,
        call: impl FnOnce(&dyn WorkspacePlatform) -> StepActionOutcome + Send + 'static,
    ) -> StepActionOutcome {
        self.blocking(call)
            .await
            .unwrap_or_else(|err| StepActionOutcome::Failed(err.to_string()))
    }

    /// Re-read the Space list after app launches. A failed read keeps
    /// `previous` and records a warning, so the restore neither aborts midway
    /// nor plans against an empty Space list.
    async fn refreshed_spaces(
        &self,
        previous: Vec<DisplaySpaces>,
        report: &mut RestoreReport,
    ) -> Vec<DisplaySpaces> {
        match self.platform_call(|p| p.display_spaces()).await {
            Ok(spaces) => spaces,
            Err(err) => {
                report.warnings.push(format!(
                    "could not refresh Space list after launching apps; using the previous snapshot: {err}"
                ));
                previous
            }
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one restore run: load, launch phase, rescan, ordered execution, and settle pass"
    )]
    async fn run_profile_locked(
        &self,
        id: Uuid,
        scope: RestoreScope,
        dry_run: bool,
        cancel: &AtomicBool,
        on_progress: &(impl Fn(RunProgress) + Send + Sync),
    ) -> Result<RestoreReport, WorkspaceError> {
        let profile = self.store.load_profile(id).map_err(map_store_err)?;
        let displays = self
            .platform_call(|p| p.live_displays())
            .await
            .map_err(map_platform_err)?;
        let mut spaces = self
            .platform_call(|p| p.display_spaces())
            .await
            .map_err(map_platform_err)?;
        let live_windows = self
            .platform_call(|p| p.live_windows())
            .await
            .map_err(map_platform_err)?;
        let stage_manager = self
            .blocking(|p| p.live_stage_manager())
            .await
            .unwrap_or(None);

        let mut plan = build_restore_plan(
            &profile,
            &displays,
            &spaces,
            &live_windows,
            &scope,
            stage_manager,
        );

        let mut report = RestoreReport {
            profile_id: profile.id,
            profile_name: profile.name.clone(),
            scope: scope.clone(),
            dry_run,
            cancelled: false,
            steps: Vec::new(),
            warnings: plan.warnings.clone(),
            unmatched_snapshots: plan.unmatched_snapshots.clone(),
            settled_windows: 0,
        };

        if dry_run {
            for step in &plan.steps {
                report.steps.push(StepResult {
                    label: describe_step(step),
                    outcome: StepOutcomeKind::Skipped,
                    detail: Some("dry run".into()),
                });
            }
            return Ok(report);
        }

        // Phase 0: opt-in Desktop creation, so Space moves are planned after it.
        let add_steps: Vec<RestoreStep> = plan
            .steps
            .iter()
            .filter(|s| matches!(s, RestoreStep::AddDesktops { .. }))
            .cloned()
            .collect();
        let added_any = self
            .add_missing_desktops_phase(&add_steps, &mut spaces, &mut report)
            .await;

        // Phase 1: launch missing apps, then re-scan if anything launched.
        let mut launched_any = false;
        let launch_steps: Vec<RestoreStep> = plan
            .steps
            .iter()
            .filter(|s| matches!(s, RestoreStep::LaunchApp { .. }))
            .cloned()
            .collect();
        for step in &launch_steps {
            if cancel.load(Ordering::Acquire) {
                report.cancelled = true;
                return Ok(report);
            }
            if let RestoreStep::LaunchApp { app, min_windows } = step {
                let (app, min_windows) = (app.clone(), *min_windows);
                let outcome = self
                    .run_step(move |p| p.launch_app(&app, min_windows))
                    .await;
                if matches!(outcome, StepActionOutcome::Ok { .. }) {
                    launched_any = true;
                }
                report
                    .steps
                    .push(to_step_result(describe_step(step), outcome));
            }
        }

        if launched_any || added_any {
            if launched_any {
                spaces = self.refreshed_spaces(spaces, &mut report).await;
            }
            let refreshed_windows = self
                .platform_call(|p| p.live_windows())
                .await
                .map_err(map_platform_err)?;
            plan = build_restore_plan(
                &profile,
                &displays,
                &spaces,
                &refreshed_windows,
                &scope,
                stage_manager,
            );
            report
                .unmatched_snapshots
                .clone_from(&plan.unmatched_snapshots);
        }

        let still_missing: u32 = plan
            .steps
            .iter()
            .filter_map(|s| match s {
                RestoreStep::AddDesktops { count, .. } => Some(*count),
                _ => None,
            })
            .sum();
        if still_missing > 0 {
            report.warnings.push(format!(
                "{still_missing} Desktop(s) are still missing on the target display after the add-Desktops phase"
            ));
        }

        let exec_steps: Vec<RestoreStep> = plan
            .steps
            .into_iter()
            .filter(|s| {
                !matches!(
                    s,
                    RestoreStep::LaunchApp { .. } | RestoreStep::AddDesktops { .. }
                )
            })
            .collect();
        let total = u32::try_from(exec_steps.len()).unwrap_or(u32::MAX);
        let mut moved_frames: Vec<(i32, u32, Rect)> = Vec::new();

        for (idx, step) in exec_steps.iter().enumerate() {
            if cancel.load(Ordering::Acquire) {
                report.cancelled = true;
                return Ok(report);
            }
            let label = describe_step(step);
            on_progress(RunProgress {
                profile_id: profile.id,
                profile_name: profile.name.clone(),
                current_step: u32::try_from(idx + 1).unwrap_or(u32::MAX),
                total_steps: total,
                label: label.clone(),
            });

            let outcome = self.execute_non_launch_step(step, &mut moved_frames).await;
            report.steps.push(to_step_result(label, outcome));
        }

        self.run_settle_pass(moved_frames, cancel, &mut report)
            .await;

        Ok(report)
    }

    async fn execute_non_launch_step(
        &self,
        step: &RestoreStep,
        moved_frames: &mut Vec<(i32, u32, Rect)>,
    ) -> StepActionOutcome {
        match step.clone() {
            RestoreStep::HandleOtherApp { app, policy } => match policy {
                OtherAppsPolicy::Hide => self.run_step(move |p| p.hide_app(&app)).await,
                OtherAppsPolicy::Quit => self.run_step(move |p| p.quit_app(&app)).await,
                OtherAppsPolicy::Leave => StepActionOutcome::ok(),
            },
            RestoreStep::MoveWindowToSpace {
                window_id,
                target_space_id,
                ..
            } => {
                self.run_step(move |p| p.move_window_to_space(window_id, target_space_id))
                    .await
            }
            RestoreStep::PlaceWindow {
                pid,
                window_id,
                target_frame,
                unminimize,
                ..
            } => {
                let res = self
                    .run_step(move |p| p.place_window(pid, window_id, target_frame, unminimize))
                    .await;
                if matches!(res, StepActionOutcome::Ok { .. }) {
                    moved_frames.push((pid, window_id, target_frame));
                }
                res
            }
            RestoreStep::SetFullScreen {
                pid,
                window_id,
                full_screen,
                ..
            } => {
                self.run_step(move |p| p.set_full_screen(pid, window_id, full_screen))
                    .await
            }
            RestoreStep::RaiseWindow { pid, window_id } => {
                self.run_step(move |p| p.raise_window(pid, window_id)).await
            }
            RestoreStep::ActivateStageWindow {
                pid,
                window_id,
                target_frame,
                unminimize,
                ..
            } => {
                let res = self
                    .run_step(move |p| {
                        p.activate_and_place_window(pid, window_id, target_frame, unminimize)
                    })
                    .await;
                if matches!(res, StepActionOutcome::Ok { .. }) {
                    moved_frames.push((pid, window_id, target_frame));
                }
                res
            }
            RestoreStep::AddDesktops { .. } | RestoreStep::LaunchApp { .. } => {
                StepActionOutcome::Skipped("handled in dedicated phase".into())
            }
        }
    }

    /// Run the opt-in "add missing Desktops" steps before any Space is planned against.
    ///
    /// Skips every step with a report entry while the setting is off. Otherwise caps each
    /// step at [`MAX_ADDED_DESKTOPS_PER_RUN`] and re-reads the Space list when anything was
    /// added. Returns whether any Desktop was created.
    async fn add_missing_desktops_phase(
        &self,
        steps: &[RestoreStep],
        spaces: &mut Vec<DisplaySpaces>,
        report: &mut RestoreReport,
    ) -> bool {
        let enabled = self.add_missing_desktops.load(Ordering::Acquire);
        let mut added_any = false;
        for step in steps {
            let RestoreStep::AddDesktops {
                display_uuid,
                count,
            } = step
            else {
                continue;
            };
            let label = describe_step(step);
            if !enabled {
                report.steps.push(StepResult {
                    label,
                    outcome: StepOutcomeKind::Skipped,
                    detail: Some(
                        "adding missing Desktops is turned off in workspace settings".into(),
                    ),
                });
                continue;
            }
            let capped = u8::try_from(*count)
                .unwrap_or(u8::MAX)
                .min(MAX_ADDED_DESKTOPS_PER_RUN);
            if *count > u32::from(MAX_ADDED_DESKTOPS_PER_RUN) {
                report.warnings.push(format!(
                    "only {MAX_ADDED_DESKTOPS_PER_RUN} Desktops are added per run; {count} were missing on {display_uuid}"
                ));
            }
            let uuid = display_uuid.clone();
            let outcome = self.run_step(move |p| p.add_desktops(&uuid, capped)).await;
            if matches!(outcome, StepActionOutcome::Ok { .. }) {
                added_any = true;
            }
            report.steps.push(to_step_result(label, outcome));
        }
        if added_any {
            *spaces = self.refreshed_spaces(std::mem::take(spaces), report).await;
        }
        added_any
    }

    async fn run_settle_pass(
        &self,
        moved_frames: Vec<(i32, u32, Rect)>,
        cancel: &AtomicBool,
        report: &mut RestoreReport,
    ) {
        if moved_frames.is_empty() || cancel.load(Ordering::Acquire) {
            return;
        }
        if !self.settle_delay.is_zero() {
            tokio::time::sleep(self.settle_delay).await;
        }
        for (pid, window_id, target) in moved_frames {
            if cancel.load(Ordering::Acquire) {
                report.cancelled = true;
                break;
            }
            let actual = self
                .blocking(move |p| p.read_window_frame(pid, window_id))
                .await
                .ok()
                .flatten();
            if let Some(actual) = actual
                && frame_drifted(actual, target, FRAME_TOLERANCE_PT)
                && matches!(
                    self.run_step(move |p| p.place_window(pid, window_id, target, false))
                        .await,
                    StepActionOutcome::Ok { .. }
                )
            {
                report.settled_windows += 1;
            }
        }
    }

    /// Read-only live verification comparing a saved profile against current windows.
    pub fn verify_profile(&self, id: Uuid) -> Result<WorkspaceCompareReport, WorkspaceError> {
        let profile = self.store.load_profile(id).map_err(map_store_err)?;
        let displays = self.platform.live_displays().map_err(map_platform_err)?;
        let live_windows = self.platform.live_windows().map_err(map_platform_err)?;
        let display_map = match_displays(&profile.displays, &displays);
        let active_snaps: Vec<WindowSnapshot> = profile
            .windows
            .iter()
            .filter(|w| w.restore)
            .cloned()
            .collect();
        let matched = match_windows(&active_snaps, &live_windows);

        let mut entries = Vec::with_capacity(active_snaps.len());
        let mut all_matched = true;
        for snap in &active_snaps {
            let Some(live_w) = matched
                .matched
                .iter()
                .find(|p| p.snapshot_id == snap.id)
                .and_then(|pair| {
                    live_windows
                        .iter()
                        .find(|w| w.window_id == pair.live_window_id)
                })
            else {
                all_matched = false;
                entries.push(WindowCompareEntry {
                    snapshot_id: snap.id,
                    live_window_id: None,
                    status: WindowCompareStatus::Missing,
                    live_frame: None,
                    detail: Some("No matching open window".into()),
                });
                continue;
            };
            // A saved display with no live counterpart leaves its windows unmatched.
            // Remapping them onto another display would verify a placement the profile
            // never asked for.
            // `match_displays` always fills `saved_to_live`, falling back to the primary
            // display and recording the saved UUID in `fallback_displays`.
            let Some(target_disp) = display_map
                .saved_to_live
                .get(&snap.display_uuid)
                .filter(|_| !display_map.fallback_displays.contains(&snap.display_uuid))
                .and_then(|u| displays.iter().find(|d| d.uuid == *u))
            else {
                all_matched = false;
                entries.push(WindowCompareEntry {
                    snapshot_id: snap.id,
                    live_window_id: None,
                    status: WindowCompareStatus::Missing,
                    live_frame: None,
                    detail: Some("Saved display is not connected".into()),
                });
                continue;
            };
            let saved_disp = profile
                .displays
                .iter()
                .find(|d| d.uuid == snap.display_uuid);
            let expected = remap_frame(snap, saved_disp, target_disp);
            let mut drift = Vec::new();
            if frame_drifted(live_w.frame, expected, FRAME_TOLERANCE_PT) {
                drift.push("Window frame differs from profile");
            }
            if live_w.is_full_screen != snap.is_full_screen {
                drift.push("Full-screen state differs from profile");
            }
            if live_w.is_minimized != snap.is_minimized {
                drift.push("Minimized state differs from profile");
            }
            let drifted = !drift.is_empty();
            if drifted {
                all_matched = false;
            }
            entries.push(WindowCompareEntry {
                snapshot_id: snap.id,
                live_window_id: Some(live_w.window_id),
                status: if drifted {
                    WindowCompareStatus::Moved
                } else {
                    WindowCompareStatus::Matched
                },
                live_frame: Some(live_w.frame),
                detail: drifted.then(|| drift.join("; ")),
            });
        }

        Ok(WorkspaceCompareReport {
            profile_id: id,
            windows: entries,
            all_matched,
        })
    }

    /// Request creation of one new macOS Desktop on `display_uuid` via Mission Control.
    /// Returns `Ok(true)` if added, `Ok(false)` if intentionally skipped (e.g. Stage Manager).
    pub async fn add_desktop(&self, display_uuid: String) -> Result<bool, WorkspaceError> {
        match self
            .run_step(move |p| p.add_desktops(&display_uuid, 1))
            .await
        {
            StepActionOutcome::Ok { .. } => Ok(true),
            StepActionOutcome::Skipped(_) => Ok(false),
            StepActionOutcome::Failed(err) => Err(WorkspaceError::Runtime(err)),
        }
    }

    /// List compact summaries of all saved Launch Shortcuts.
    pub fn shortcuts_list(&self) -> Result<Vec<LaunchShortcutSummary>, WorkspaceError> {
        self.store.list_shortcut_summaries().map_err(map_store_err)
    }

    /// Load a single full Launch Shortcut by UUID.
    pub fn shortcut_get(&self, id: Uuid) -> Result<LaunchShortcut, WorkspaceError> {
        self.store.load_shortcut(id).map_err(map_store_err)
    }

    /// Save or update a Launch Shortcut atomically on disk.
    pub fn shortcut_save(&self, shortcut: &LaunchShortcut) -> Result<(), WorkspaceError> {
        self.store.save_shortcut(shortcut).map_err(map_store_err)
    }

    /// Move a Launch Shortcut file to the Trash.
    pub fn shortcut_delete(&self, id: Uuid) -> Result<(), WorkspaceError> {
        self.store
            .delete_shortcut_to_trash(id)
            .map_err(map_store_err)
    }

    /// Execute a saved Launch Shortcut under single-flight locking and
    /// cooperative cancellation (shared with [`Self::cancel_run`]).
    pub async fn run_shortcut(
        &self,
        id: Uuid,
        gaps: WindowGaps,
        size_presets: Vec<WindowSizePreset>,
        layouts: Vec<ZoneLayout>,
    ) -> Result<ShortcutRunReport, WorkspaceError> {
        let Ok(_run_guard) = self.run_lock.try_lock() else {
            return Err(WorkspaceError::RunAlreadyInProgress);
        };
        if !self.platform.accessibility_granted() {
            return Err(WorkspaceError::PermissionDenied);
        }
        let shortcut = self.store.load_shortcut(id).map_err(map_store_err)?;
        let displays = self
            .platform_call(|p| p.live_displays())
            .await
            .map_err(map_platform_err)?;
        let pointer = self.blocking(|p| p.pointer_location()).await.ok().flatten();
        let current_display_uuid = self
            .blocking(|p| {
                // The front window that is the user's: run from the App
                // Switcher, the switcher's own window is in front of it.
                p.live_windows()
                    .ok()
                    .and_then(|wins| {
                        wins.into_iter()
                            .find(|w| w.is_on_screen && !w.app.is_openlogi())
                    })
                    .and_then(|w| w.display_uuid)
            })
            .await
            .ok()
            .flatten();
        let stage = self
            .blocking({
                let displays_clone = displays.clone();
                move |p| p.stage_geometry(&displays_clone)
            })
            .await
            .unwrap_or_default();
        let live_ctx = ShortcutLiveContext {
            displays,
            pointer,
            current_display_uuid,
            stage,
            gaps,
            size_presets,
            layouts,
        };

        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut slot = self
                .active_cancel
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            *slot = Some(Arc::clone(&cancel));
        }

        let platform = Arc::clone(&self.platform);
        let cancel_bg = Arc::clone(&cancel);
        let res = tokio::task::spawn_blocking(move || {
            crate::shortcut_runner::execute_shortcut(
                &shortcut,
                &live_ctx,
                platform.as_ref(),
                &cancel_bg,
            )
        })
        .await
        .map_err(|e| WorkspaceError::Runtime(format!("shortcut task failed: {e}")));

        {
            let mut slot = self
                .active_cancel
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            *slot = None;
        }
        res
    }
}

fn frame_drifted(a: Rect, b: Rect, tol: f64) -> bool {
    (a.x - b.x).abs() > tol
        || (a.y - b.y).abs() > tol
        || (a.width - b.width).abs() > tol
        || (a.height - b.height).abs() > tol
}

fn matches_any_selector(
    win: &LiveWindow,
    placement: SpacePlacement,
    selectors: &[CaptureSelector],
    displays: &[DisplayIdentity],
) -> bool {
    selectors.iter().any(|sel| match sel {
        CaptureSelector::App(query) => {
            win.app
                .bundle_id
                .as_deref()
                .is_some_and(|b| b.eq_ignore_ascii_case(query))
                || win.app.name.eq_ignore_ascii_case(query)
        }
        CaptureSelector::Desktop(n) => placement == SpacePlacement::Desktop { number: *n },
        CaptureSelector::Monitor(query) => win.display_uuid.as_deref().is_some_and(|u| {
            u.eq_ignore_ascii_case(query)
                || displays
                    .iter()
                    .find(|d| d.uuid.eq_ignore_ascii_case(u))
                    .is_some_and(|d| d.name.eq_ignore_ascii_case(query))
        }),
        CaptureSelector::FullScreen => win.is_full_screen,
        CaptureSelector::Minimized => win.is_minimized,
    })
}

fn describe_step(step: &RestoreStep) -> String {
    match step {
        RestoreStep::AddDesktops { count, .. } => format!("Add {count} Desktop(s)"),
        RestoreStep::LaunchApp { app, .. } => format!("Launch {}", app.name),
        RestoreStep::HandleOtherApp { app, policy } => format!("{policy:?} {}", app.name),
        RestoreStep::MoveWindowToSpace { window_id, .. } => {
            format!("Move window {window_id} to Desktop")
        }
        RestoreStep::PlaceWindow { window_id, .. } => format!("Place window {window_id}"),
        RestoreStep::SetFullScreen { window_id, .. } => {
            format!("Set full-screen on window {window_id}")
        }
        RestoreStep::RaiseWindow { window_id, .. } => format!("Raise window {window_id}"),
        RestoreStep::ActivateStageWindow {
            window_id,
            stage_group,
            ..
        } => format!("Activate stage {stage_group} window {window_id}"),
    }
}

fn to_step_result(label: String, outcome: StepActionOutcome) -> StepResult {
    match outcome {
        StepActionOutcome::Ok { detail, .. } => StepResult {
            label,
            outcome: StepOutcomeKind::Succeeded,
            detail,
        },
        StepActionOutcome::Skipped(reason) => StepResult {
            label,
            outcome: StepOutcomeKind::Skipped,
            detail: Some(reason),
        },
        StepActionOutcome::Failed(err) => StepResult {
            label,
            outcome: StepOutcomeKind::Failed,
            detail: Some(err),
        },
    }
}

fn map_platform_err(err: PlatformError) -> WorkspaceError {
    match err {
        PlatformError::UnsupportedPlatform => WorkspaceError::UnsupportedPlatform,
        PlatformError::PermissionDenied => WorkspaceError::PermissionDenied,
        PlatformError::Failed(msg) => WorkspaceError::Runtime(msg),
    }
}

fn map_store_err(err: StoreError) -> WorkspaceError {
    match err {
        StoreError::NotFound(id) => WorkspaceError::NotFound(id.to_string()),
        other => WorkspaceError::Runtime(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::Duration;

    use openlogi_workspaces_core::model::{
        AppRef, CatalogWindow, DisplayIdentity, DisplaySpaces, Rect, SpaceInfo, SpaceKind,
        SpacePlacement,
    };
    use openlogi_workspaces_core::profile::{
        TitleMatch, WindowOrigin, WindowSnapshot, WorkspaceProfile,
    };
    use openlogi_workspaces_core::restore::{
        LiveWindow, RestoreReport, RestoreScope, RestoreStep, StepOutcomeKind,
    };
    use openlogi_workspaces_core::wire::{
        CaptureSelector, SkyLightHealth, WindowCompareStatus, WorkspaceError,
    };
    use tempfile::TempDir;
    use uuid::Uuid;

    use super::WorkspaceManager;
    use crate::platform::{PlatformError, StepActionOutcome, WorkspacePlatform};
    use crate::store::WorkspaceStore;

    struct FakePlatform {
        windows: Mutex<Vec<LiveWindow>>,
        drifted_frame: Option<Rect>,
        skip_place: bool,
        spaces_fail: bool,
        place_calls: Mutex<u32>,
        add_calls: Mutex<Vec<(String, u8)>>,
        added_desktops: Mutex<u32>,
        display_spaces_calls: Mutex<u32>,
    }

    impl FakePlatform {
        fn new(windows: Vec<LiveWindow>) -> Self {
            Self {
                windows: Mutex::new(windows),
                drifted_frame: None,
                skip_place: false,
                spaces_fail: false,
                place_calls: Mutex::new(0),
                add_calls: Mutex::new(Vec::new()),
                added_desktops: Mutex::new(0),
                display_spaces_calls: Mutex::new(0),
            }
        }
    }

    impl WorkspacePlatform for FakePlatform {
        fn accessibility_granted(&self) -> bool {
            true
        }

        fn skylight_health(&self) -> SkyLightHealth {
            SkyLightHealth::default()
        }

        fn live_stage_manager(&self) -> Option<bool> {
            Some(false)
        }

        fn live_displays(&self) -> Result<Vec<DisplayIdentity>, PlatformError> {
            Ok(vec![DisplayIdentity {
                uuid: "D1".into(),
                name: "Main".into(),
                vendor_id: 1,
                model_id: 1,
                serial: 0,
                frame: Rect::new(0.0, 0.0, 1440.0, 900.0),
                visible_frame: Rect::new(0.0, 25.0, 1440.0, 875.0),
                is_main: true,
                is_built_in: true,
                scale: 2.0,
            }])
        }

        fn display_spaces(&self) -> Result<Vec<DisplaySpaces>, PlatformError> {
            *self
                .display_spaces_calls
                .lock()
                .unwrap_or_else(PoisonError::into_inner) += 1;
            if self.spaces_fail {
                return Err(PlatformError::Failed("SkyLight unavailable".into()));
            }
            let mut spaces = vec![
                SpaceInfo {
                    id: 100,
                    uuid: "S1".into(),
                    kind: SpaceKind::Desktop,
                    index: 0,
                    is_current: true,
                    full_screen_owner_pid: None,
                    full_screen_window_ids: Vec::new(),
                    owner_app_names: Vec::new(),
                },
                SpaceInfo {
                    id: 200,
                    uuid: "S2".into(),
                    kind: SpaceKind::Desktop,
                    index: 1,
                    is_current: false,
                    full_screen_owner_pid: None,
                    full_screen_window_ids: Vec::new(),
                    owner_app_names: Vec::new(),
                },
            ];
            let added = *self
                .added_desktops
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            for n in 0..added {
                spaces.push(SpaceInfo {
                    id: 300 + u64::from(n),
                    uuid: format!("A{n}"),
                    kind: SpaceKind::Desktop,
                    index: 2 + n,
                    is_current: false,
                    full_screen_owner_pid: None,
                    full_screen_window_ids: Vec::new(),
                    owner_app_names: Vec::new(),
                });
            }
            Ok(vec![DisplaySpaces {
                display_identifier: "D1".into(),
                display_name: Some("Main".into()),
                current_space_id: 100,
                spaces,
            }])
        }

        fn add_desktops(&self, display_identifier: &str, count: u8) -> StepActionOutcome {
            self.add_calls
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((display_identifier.to_owned(), count));
            *self
                .added_desktops
                .lock()
                .unwrap_or_else(PoisonError::into_inner) += u32::from(count);
            StepActionOutcome::ok()
        }

        fn window_catalog(&self) -> Result<Vec<CatalogWindow>, PlatformError> {
            Ok(Vec::new())
        }

        fn live_windows(&self) -> Result<Vec<LiveWindow>, PlatformError> {
            Ok(self
                .windows
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone())
        }

        fn launch_app(&self, app: &AppRef, _min_windows: u32) -> StepActionOutcome {
            let mut guard = self.windows.lock().unwrap_or_else(PoisonError::into_inner);
            guard.push(LiveWindow {
                window_id: 777,
                pid: 42,
                app: app.clone(),
                title: Some("Launched".into()),
                document_path: None,
                index_in_app: 0,
                frame: Rect::new(10.0, 30.0, 500.0, 400.0),
                space_ids: vec![100],
                display_uuid: Some("D1".into()),
                is_minimized: false,
                is_full_screen: false,
                is_on_screen: true,
                is_app_hidden: false,
                is_strip_thumbnail: false,
                is_in_stage_strip: false,
                stage: None,
                server_bounds: None,
            });
            StepActionOutcome::ok()
        }

        fn hide_app(&self, _app: &AppRef) -> StepActionOutcome {
            StepActionOutcome::ok()
        }

        fn quit_app(&self, _app: &AppRef) -> StepActionOutcome {
            StepActionOutcome::ok()
        }

        fn move_window_to_space(
            &self,
            _window_id: u32,
            _target_space_id: u64,
        ) -> StepActionOutcome {
            StepActionOutcome::ok()
        }

        fn place_window(
            &self,
            _pid: i32,
            _window_id: u32,
            target_frame: Rect,
            _unminimize: bool,
        ) -> StepActionOutcome {
            *self
                .place_calls
                .lock()
                .unwrap_or_else(PoisonError::into_inner) += 1;
            if self.skip_place {
                return StepActionOutcome::Skipped("in another Stage Manager stage".into());
            }
            StepActionOutcome::ok_frame(target_frame)
        }

        fn set_full_screen(
            &self,
            _pid: i32,
            _window_id: u32,
            _full_screen: bool,
        ) -> StepActionOutcome {
            StepActionOutcome::ok()
        }

        fn raise_window(&self, _pid: i32, _window_id: u32) -> StepActionOutcome {
            StepActionOutcome::ok()
        }

        fn read_window_frame(&self, _pid: i32, _window_id: u32) -> Option<Rect> {
            self.drifted_frame
        }
    }

    fn add_desktops_step(count: u32) -> RestoreStep {
        RestoreStep::AddDesktops {
            display_uuid: "D1".into(),
            count,
        }
    }

    fn empty_report() -> RestoreReport {
        RestoreReport {
            profile_id: Uuid::from_u128(9),
            profile_name: "Test".into(),
            scope: RestoreScope::whole(),
            dry_run: false,
            cancelled: false,
            steps: Vec::new(),
            warnings: Vec::new(),
            unmatched_snapshots: Vec::new(),
            settled_windows: 0,
        }
    }

    #[tokio::test]
    async fn add_desktops_is_skipped_while_setting_is_disabled() {
        let dir = TempDir::new().expect("tempdir");
        let store = WorkspaceStore::new(dir.path().to_path_buf());
        let fake = Arc::new(FakePlatform::new(Vec::new()));
        let mgr = WorkspaceManager::new(store, fake.clone());
        let mut spaces = mgr.platform().display_spaces().expect("spaces");
        let reads_before = *fake
            .display_spaces_calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut report = empty_report();

        let added = mgr
            .add_missing_desktops_phase(&[add_desktops_step(3)], &mut spaces, &mut report)
            .await;

        assert!(!added);
        assert!(
            fake.add_calls
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty()
        );
        assert_eq!(report.steps.len(), 1);
        assert_eq!(report.steps[0].outcome, StepOutcomeKind::Skipped);
        assert_eq!(
            *fake
                .display_spaces_calls
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            reads_before,
            "a skipped phase must not re-read Spaces"
        );
    }

    #[tokio::test]
    async fn add_desktops_when_enabled_caps_at_eight_and_refreshes_spaces() {
        let dir = TempDir::new().expect("tempdir");
        let store = WorkspaceStore::new(dir.path().to_path_buf());
        let fake = Arc::new(FakePlatform::new(Vec::new()));
        let mgr = WorkspaceManager::new(store, fake.clone());
        mgr.set_add_missing_desktops(true);
        let mut spaces = mgr.platform().display_spaces().expect("spaces");
        let reads_before = *fake
            .display_spaces_calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut report = empty_report();

        let added = mgr
            .add_missing_desktops_phase(&[add_desktops_step(12)], &mut spaces, &mut report)
            .await;

        assert!(added);
        assert_eq!(
            *fake
                .add_calls
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            vec![("D1".to_owned(), 8)]
        );
        assert_eq!(
            *fake
                .display_spaces_calls
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            reads_before + 1,
            "Spaces are re-read once after a Desktop is added"
        );
        assert_eq!(
            spaces[0].spaces.len(),
            2 + 8,
            "refreshed list includes new Desktops"
        );
        assert_eq!(report.steps[0].outcome, StepOutcomeKind::Succeeded);
        assert!(report.warnings.iter().any(|w| w.contains("8 Desktops")));
    }

    #[test]
    fn plan_restore_fails_when_display_spaces_unavailable() {
        let dir = TempDir::new().expect("tempdir");
        let store = WorkspaceStore::new(dir.path().to_path_buf());
        let profile = WorkspaceProfile::new(Uuid::from_u128(1), "Dev", "D1", 0);
        store.save_profile(&profile).expect("save");

        let mut fake = FakePlatform::new(Vec::new());
        fake.spaces_fail = true;
        let mgr = WorkspaceManager::new(store, Arc::new(fake));

        let result = mgr.plan_restore(profile.id, &RestoreScope::whole());
        assert!(matches!(result, Err(WorkspaceError::Runtime(_))));
    }

    #[tokio::test]
    async fn restore_launches_missing_app_and_runs_electron_settle_pass() {
        let dir = TempDir::new().expect("tempdir");
        let store = WorkspaceStore::new(dir.path().to_path_buf());
        let mut profile = WorkspaceProfile::new(Uuid::from_u128(1), "Dev", "D1", 0);
        profile.windows.push(WindowSnapshot {
            id: Uuid::from_u128(2),
            app: AppRef::new(Some("com.microsoft.VSCode"), "Code"),
            title: None,
            title_match: TitleMatch::Any,
            document_path: None,
            index_in_app: 0,
            display_uuid: "D1".into(),
            frame: Rect::new(0.0, 25.0, 1000.0, 800.0),
            relative_frame: Rect::new(0.0, 0.0, 0.7, 0.9),
            placement: SpacePlacement::Desktop { number: 1 },
            is_full_screen: false,
            is_minimized: false,
            z_index: 0,
            restore: true,
            origin: WindowOrigin::Captured,
            zone_name: None,
            stage: None,
            resize_limits: None,
            locked: false,
        });
        store.save_profile(&profile).expect("save");

        let mut fake = FakePlatform::new(Vec::new());
        fake.drifted_frame = Some(Rect::new(0.0, 25.0, 1040.0, 800.0));
        let fake = Arc::new(fake);
        let mgr = WorkspaceManager::new(store, fake.clone()).with_settle_delay(Duration::ZERO);

        let report = mgr
            .run_profile(profile.id, RestoreScope::whole(), false, |_| {})
            .await
            .expect("run");
        assert!(!report.cancelled);
        assert_eq!(report.settled_windows, 1);
        assert_eq!(
            *fake
                .place_calls
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            2
        );
    }

    #[tokio::test]
    async fn stage_manager_strip_window_reports_skipped_and_selective_capture_unions() {
        let dir = TempDir::new().expect("tempdir");
        let store = WorkspaceStore::new(dir.path().to_path_buf());
        let live = vec![
            LiveWindow {
                window_id: 1,
                pid: 10,
                app: AppRef::new(Some("com.apple.Safari"), "Safari"),
                title: Some("A".into()),
                document_path: None,
                index_in_app: 0,
                frame: Rect::new(0.0, 25.0, 700.0, 600.0),
                space_ids: vec![100],
                display_uuid: Some("D1".into()),
                is_minimized: false,
                is_full_screen: false,
                is_on_screen: true,
                is_app_hidden: false,
                is_strip_thumbnail: false,
                is_in_stage_strip: false,
                stage: None,
                server_bounds: None,
            },
            LiveWindow {
                window_id: 2,
                pid: 20,
                app: AppRef::new(Some("com.apple.Notes"), "Notes"),
                title: Some("B".into()),
                document_path: None,
                index_in_app: 0,
                frame: Rect::new(100.0, 25.0, 500.0, 400.0),
                space_ids: vec![200],
                display_uuid: Some("D1".into()),
                is_minimized: false,
                is_full_screen: false,
                is_on_screen: true,
                is_app_hidden: false,
                is_strip_thumbnail: false,
                is_in_stage_strip: false,
                stage: None,
                server_bounds: None,
            },
        ];
        let mut fake = FakePlatform::new(live);
        fake.skip_place = true;
        let mgr = WorkspaceManager::new(store, Arc::new(fake)).with_settle_delay(Duration::ZERO);

        let captured = mgr
            .capture_profile(
                "Selective".into(),
                &[CaptureSelector::App("com.apple.Safari".into())],
                1000,
            )
            .expect("capture");
        assert_eq!(captured.windows.len(), 1);
        assert_eq!(captured.windows[0].app.name, "Safari");

        let report = mgr
            .run_profile(captured.id, RestoreScope::whole(), false, |_| {})
            .await
            .expect("run");
        assert!(
            report
                .steps
                .iter()
                .any(|s| s.outcome == StepOutcomeKind::Skipped)
        );
    }

    #[tokio::test]
    async fn concurrent_run_returns_run_already_in_progress() {
        let dir = TempDir::new().expect("tempdir");
        let store = WorkspaceStore::new(dir.path().to_path_buf());
        let profile = WorkspaceProfile::new(Uuid::from_u128(5), "Busy", "D1", 0);
        store.save_profile(&profile).expect("save");
        let mgr = Arc::new(
            WorkspaceManager::new(store, Arc::new(FakePlatform::new(Vec::new())))
                .with_settle_delay(Duration::ZERO),
        );
        let _held = mgr.run_lock.lock().await;
        let err = mgr
            .run_profile(profile.id, RestoreScope::whole(), false, |_| {})
            .await
            .expect_err("must reject concurrent run");
        assert_eq!(err, WorkspaceError::RunAlreadyInProgress);
    }

    fn saved_safari_window(
        display_uuid: &str,
        relative_frame: Rect,
        is_minimized: bool,
    ) -> WindowSnapshot {
        WindowSnapshot {
            id: Uuid::from_u128(21),
            app: AppRef::new(Some("com.apple.Safari"), "Safari"),
            title: Some("A".into()),
            title_match: TitleMatch::Any,
            document_path: None,
            index_in_app: 0,
            display_uuid: display_uuid.into(),
            frame: Rect::new(0.0, 25.0, 700.0, 600.0),
            relative_frame,
            placement: SpacePlacement::Desktop { number: 1 },
            is_full_screen: false,
            is_minimized,
            z_index: 0,
            restore: true,
            origin: WindowOrigin::Captured,
            zone_name: None,
            stage: None,
            resize_limits: None,
            locked: false,
        }
    }

    fn live_safari_window(is_minimized: bool) -> LiveWindow {
        LiveWindow {
            window_id: 1,
            pid: 10,
            app: AppRef::new(Some("com.apple.Safari"), "Safari"),
            title: Some("A".into()),
            document_path: None,
            index_in_app: 0,
            frame: Rect::new(0.0, 25.0, 700.0, 600.0),
            space_ids: vec![100],
            display_uuid: Some("D1".into()),
            is_minimized,
            is_full_screen: false,
            is_on_screen: true,
            is_app_hidden: false,
            is_strip_thumbnail: false,
            is_in_stage_strip: false,
            stage: None,
            server_bounds: None,
        }
    }

    #[test]
    fn verify_marks_window_unmatched_when_its_saved_display_is_gone() {
        let dir = TempDir::new().expect("tempdir");
        let store = WorkspaceStore::new(dir.path().to_path_buf());
        let mut profile = WorkspaceProfile::new(Uuid::from_u128(11), "Gone", "D9", 0);
        // The saved display shares no identity with the live D1 display, so it cannot match.
        profile.displays = vec![DisplayIdentity {
            uuid: "D9".into(),
            name: "Old".into(),
            vendor_id: 9,
            model_id: 9,
            serial: 9,
            frame: Rect::new(0.0, 0.0, 1920.0, 1080.0),
            visible_frame: Rect::new(0.0, 0.0, 1920.0, 1080.0),
            is_main: false,
            is_built_in: false,
            scale: 1.0,
        }];
        profile.windows.push(saved_safari_window(
            "D9",
            Rect::new(0.0, 0.0, 700.0 / 1920.0, 600.0 / 1080.0),
            false,
        ));
        store.save_profile(&profile).expect("save");

        let mgr = WorkspaceManager::new(
            store,
            Arc::new(FakePlatform::new(vec![live_safari_window(false)])),
        );
        let report = mgr.verify_profile(profile.id).expect("verify");

        assert!(!report.all_matched);
        let entry = &report.windows[0];
        assert_eq!(entry.status, WindowCompareStatus::Missing);
        assert_eq!(entry.live_window_id, None);
        assert_eq!(
            entry.detail.as_deref(),
            Some("Saved display is not connected")
        );
    }

    #[test]
    fn verify_reports_minimized_state_drift_for_matched_window() {
        let dir = TempDir::new().expect("tempdir");
        let store = WorkspaceStore::new(dir.path().to_path_buf());
        let mut profile = WorkspaceProfile::new(Uuid::from_u128(12), "Min", "D1", 0);
        profile.displays = FakePlatform::new(Vec::new())
            .live_displays()
            .expect("displays");
        // Relative frame maps onto the live frame exactly, so only minimized state differs.
        profile.windows.push(saved_safari_window(
            "D1",
            Rect::new(0.0, 0.0, 700.0 / 1440.0, 600.0 / 875.0),
            false,
        ));
        store.save_profile(&profile).expect("save");

        let mgr = WorkspaceManager::new(
            store,
            Arc::new(FakePlatform::new(vec![live_safari_window(true)])),
        );
        let report = mgr.verify_profile(profile.id).expect("verify");

        assert!(!report.all_matched);
        let entry = &report.windows[0];
        assert_eq!(entry.status, WindowCompareStatus::Moved);
        assert_eq!(
            entry.detail.as_deref(),
            Some("Minimized state differs from profile")
        );
    }

    #[test]
    fn capture_preserves_window_stage_from_live_window() {
        let dir = TempDir::new().expect("tempdir");
        let store = WorkspaceStore::new(dir.path().to_path_buf());
        let mut strip_win = live_safari_window(false);
        strip_win.stage = Some(openlogi_workspaces_core::profile::SavedStage {
            group: 2,
            is_active: false,
            is_heuristic: true,
        });
        let mgr = WorkspaceManager::new(store, Arc::new(FakePlatform::new(vec![strip_win])));
        let captured = mgr
            .capture_profile("Stage Cap".into(), &[], 1234)
            .expect("capture");
        assert_eq!(
            captured.windows[0].stage,
            Some(openlogi_workspaces_core::profile::SavedStage {
                group: 2,
                is_active: false,
                is_heuristic: true,
            })
        );
    }
}
