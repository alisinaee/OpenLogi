//! Pure window matching, scoped restore planning, content restoration planning,
//! and resize-limit learning.

use std::collections::{BTreeMap, BTreeSet};

use regex::Regex;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::display_map::{DisplayMapping, match_displays, remap_frame};
use crate::model::{AppRef, DisplayIdentity, DisplaySpaces, Rect, Size, SpaceKind, SpacePlacement};
use crate::profile::{
    OtherAppsPolicy, SavedStage, StageManagerMode, TitleMatch, WindowResizeLimits, WindowSnapshot,
    WorkspaceProfile,
};

/// A currently open window observed on the desktop.
#[expect(
    clippy::struct_excessive_bools,
    reason = "wire type mirroring independent OS window facts (minimized, full screen, on screen, app hidden, Stage Manager strip)"
)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiveWindow {
    /// Window server `CGWindowID`.
    pub window_id: u32,
    /// Owning process ID.
    pub pid: i32,
    /// Owning application descriptor.
    pub app: AppRef,
    /// Window title from Accessibility (`AXTitle`), if readable.
    pub title: Option<String>,
    /// Document path from Accessibility (`AXDocument`), if readable.
    pub document_path: Option<String>,
    /// 0-based order among this app's live windows.
    pub index_in_app: u32,
    /// Current global top-left window frame (or recovered real frame under Stage Manager).
    pub frame: Rect,
    /// Space IDs this window belongs to.
    pub space_ids: Vec<u64>,
    /// Display UUID hosting this window, if resolved.
    pub display_uuid: Option<String>,
    /// Whether the window is minimized.
    pub is_minimized: bool,
    /// Whether the window is in native full-screen mode.
    pub is_full_screen: bool,
    /// Whether the window server reports the window on-screen (`kCGWindowIsOnscreen`).
    #[serde(default)]
    pub is_on_screen: bool,
    /// Whether the owning app is hidden (`NSRunningApplication::isHidden`).
    #[serde(default)]
    pub is_app_hidden: bool,
    /// Whether raw window-server bounds match a Stage Manager strip thumbnail.
    #[serde(default)]
    pub is_strip_thumbnail: bool,
    /// Whether Stage Manager classification places this window in the strip.
    #[serde(default)]
    pub is_in_stage_strip: bool,
    /// Classified Stage Manager stage membership, when Stage Manager is enabled.
    #[serde(default)]
    pub stage: Option<SavedStage>,
    /// Raw `kCGWindowBounds` before AX pre-strip recovery.
    #[serde(default)]
    pub server_bounds: Option<Rect>,
}

/// Subset of a profile targeted by a dry-run plan or live restore.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreScope {
    /// Optional monitor UUID / name filters (empty = all monitors).
    pub monitors: Vec<String>,
    /// Optional 1-based Desktop number filters (empty = all Desktops).
    pub desktops: Vec<u32>,
    /// Optional app bundle ID / name filters (empty = all apps).
    pub apps: Vec<String>,
}

impl RestoreScope {
    /// Whole profile (no scope filters).
    #[must_use]
    pub const fn whole() -> Self {
        Self {
            monitors: Vec::new(),
            desktops: Vec::new(),
            apps: Vec::new(),
        }
    }

    /// Whether this scope targets the entire profile.
    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.monitors.is_empty() && self.desktops.is_empty() && self.apps.is_empty()
    }

    /// Whether `window` is included in this restore scope.
    #[must_use]
    pub fn includes_window(&self, window: &WindowSnapshot) -> bool {
        if !self.monitors.is_empty()
            && !self
                .monitors
                .iter()
                .any(|m| m.eq_ignore_ascii_case(&window.display_uuid))
        {
            return false;
        }
        if !self.desktops.is_empty() {
            match window.placement {
                SpacePlacement::Desktop { number } if self.desktops.contains(&number) => {}
                _ => return false,
            }
        }
        if !self.apps.is_empty() {
            let matches_app = self.apps.iter().any(|filter| {
                window
                    .app
                    .bundle_id
                    .as_deref()
                    .is_some_and(|b| b.eq_ignore_ascii_case(filter))
                    || window.app.name.eq_ignore_ascii_case(filter)
            });
            if !matches_app {
                return false;
            }
        }
        true
    }
}

/// Pair linking one saved [`WindowSnapshot`] to one [`LiveWindow`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchedWindowPair {
    /// Saved snapshot ID.
    pub snapshot_id: Uuid,
    /// Matched live window ID.
    pub live_window_id: u32,
    /// Match confidence score (higher is better).
    pub score: i32,
}

/// Output of [`match_windows`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowMatchResult {
    /// Matched pairs.
    pub matched: Vec<MatchedWindowPair>,
    /// Saved window snapshot IDs with no matching live window.
    pub unmatched_snapshots: Vec<Uuid>,
    /// Live window IDs not claimed by any saved snapshot.
    pub unmatched_live: Vec<u32>,
}

/// Match saved `snapshots` onto `live` windows using greedy highest-score pairing:
/// app identity (required) + document path (+100) + title match (+60) + index (+20)
/// + frame proximity (+10).
#[must_use]
pub fn match_windows(snapshots: &[WindowSnapshot], live: &[LiveWindow]) -> WindowMatchResult {
    let mut candidates: Vec<(i32, usize, usize)> = Vec::new();
    for (si, snap) in snapshots.iter().enumerate() {
        for (li, win) in live.iter().enumerate() {
            if let Some(score) = score_window_match(snap, win) {
                candidates.push((score, si, li));
            }
        }
    }
    candidates.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });

    let mut used_snaps = BTreeSet::new();
    let mut used_live = BTreeSet::new();
    let mut matched = Vec::new();
    for (score, si, li) in candidates {
        if used_snaps.insert(si) && used_live.insert(li) {
            matched.push(MatchedWindowPair {
                snapshot_id: snapshots[si].id,
                live_window_id: live[li].window_id,
                score,
            });
        }
    }

    let unmatched_snapshots = snapshots
        .iter()
        .enumerate()
        .filter(|(i, _)| !used_snaps.contains(i))
        .map(|(_, s)| s.id)
        .collect();
    let unmatched_live = live
        .iter()
        .enumerate()
        .filter(|(i, _)| !used_live.contains(i))
        .map(|(_, w)| w.window_id)
        .collect();

    WindowMatchResult {
        matched,
        unmatched_snapshots,
        unmatched_live,
    }
}

fn score_window_match(snap: &WindowSnapshot, live: &LiveWindow) -> Option<i32> {
    if snap.app.identity_key() != live.app.identity_key() {
        return None;
    }
    let mut score = 10_i32;

    if let (Some(sd), Some(ld)) = (snap.document_path.as_deref(), live.document_path.as_deref())
        && sd == ld
    {
        score += 100;
    }

    match &snap.title_match {
        TitleMatch::Any => {
            if let (Some(st), Some(lt)) = (snap.title.as_deref(), live.title.as_deref())
                && st == lt
            {
                score += 25;
            }
        }
        TitleMatch::Exact(expected) => {
            if live.title.as_deref() == Some(expected.as_str()) {
                score += 60;
            } else {
                return None;
            }
        }
        TitleMatch::Contains(needle) => {
            let needle_lc = needle.to_ascii_lowercase();
            let matched = live
                .title
                .as_deref()
                .is_some_and(|t| t.to_ascii_lowercase().contains(&needle_lc));
            if matched {
                score += 60;
            } else {
                return None;
            }
        }
        TitleMatch::Regex(pattern) => {
            let re = Regex::new(pattern).ok()?;
            let matched = live.title.as_deref().is_some_and(|t| re.is_match(t));
            if matched {
                score += 60;
            } else {
                return None;
            }
        }
    }

    if snap.index_in_app == live.index_in_app {
        score += 20;
    }

    let dist = (snap.frame.x - live.frame.x).hypot(snap.frame.y - live.frame.y);
    if dist <= 16.0 {
        score += 10;
    }
    Some(score)
}

/// Ordered execution phase inside a [`RestorePlan`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum RestorePhase {
    /// Add missing Desktops via Mission Control (opt-in, max 8/run).
    AddDesktops,
    /// Launch apps that are not currently running.
    LaunchApps,
    /// Hide or quit apps outside the profile (only for whole-profile runs).
    OtherApps,
    /// Move matched windows to their target Space.
    MoveSpaces,
    /// Unminimize, resize, and position matched windows.
    PlaceFrames,
    /// Re-enter saved full-screen state.
    FullScreen,
    /// Restore front-to-back window stacking order.
    RaiseOrder,
}

/// One discrete step in a [`RestorePlan`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum RestoreStep {
    /// Create `count` missing Desktops on `display_uuid`.
    AddDesktops {
        /// Target display UUID.
        display_uuid: String,
        /// Number of Desktops to add.
        count: u32,
    },
    /// Launch a missing application and wait for `min_windows`.
    LaunchApp {
        /// Application to launch.
        app: AppRef,
        /// Minimum expected windows before continuing.
        min_windows: u32,
    },
    /// Hide or quit an unrelated running application.
    HandleOtherApp {
        /// Target application.
        app: AppRef,
        /// Action (`Hide` or `Quit`).
        policy: OtherAppsPolicy,
    },
    /// Move a live window onto `target_space_id`.
    MoveWindowToSpace {
        /// Saved snapshot ID.
        snapshot_id: Uuid,
        /// Live window ID.
        window_id: u32,
        /// Owning PID.
        pid: i32,
        /// Target SkyLight Space ID.
        target_space_id: u64,
    },
    /// Move and resize a live window to `target_frame`.
    PlaceWindow {
        /// Saved snapshot ID.
        snapshot_id: Uuid,
        /// Live window ID.
        window_id: u32,
        /// Owning PID.
        pid: i32,
        /// Target global top-left frame.
        target_frame: Rect,
        /// Whether to unminimize first.
        unminimize: bool,
    },
    /// Toggle native full-screen mode on a matched window.
    SetFullScreen {
        /// Saved snapshot ID.
        snapshot_id: Uuid,
        /// Live window ID.
        window_id: u32,
        /// Owning PID.
        pid: i32,
        /// Desired full-screen state.
        full_screen: bool,
    },
    /// Raise a window in z-order.
    RaiseWindow {
        /// Live window ID.
        window_id: u32,
        /// Owning PID.
        pid: i32,
    },
    /// Activate a Stage Manager strip window's app and place it on its captured stage.
    ActivateStageWindow {
        /// Saved snapshot ID.
        snapshot_id: Uuid,
        /// Live window ID.
        window_id: u32,
        /// Owning PID.
        pid: i32,
        /// Owning application.
        app: AppRef,
        /// Target global top-left frame.
        target_frame: Rect,
        /// Whether to unminimize first.
        unminimize: bool,
        /// Strip group number (`1..`).
        stage_group: u32,
    },
}

/// Complete dry-run plan produced by [`build_restore_plan`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RestorePlan {
    /// Profile being restored.
    pub profile_id: Uuid,
    /// Profile display name.
    pub profile_name: String,
    /// Scope applied to this plan.
    pub scope: RestoreScope,
    /// Ordered steps to execute.
    pub steps: Vec<RestoreStep>,
    /// Non-fatal preflight warnings (Stage Manager mismatch, fallback displays, etc.).
    pub warnings: Vec<String>,
    /// Saved snapshots that had no currently running window match.
    pub unmatched_snapshots: Vec<Uuid>,
}

/// Build a deterministic [`RestorePlan`] from a saved profile and live state.
#[must_use]
pub fn build_restore_plan(
    profile: &WorkspaceProfile,
    live_displays: &[DisplayIdentity],
    live_spaces: &[DisplaySpaces],
    live_windows: &[LiveWindow],
    scope: &RestoreScope,
    live_stage_manager: Option<bool>,
) -> RestorePlan {
    let mut plan = RestorePlan {
        profile_id: profile.id,
        profile_name: profile.name.clone(),
        scope: scope.clone(),
        steps: Vec::new(),
        warnings: Vec::new(),
        unmatched_snapshots: Vec::new(),
    };

    if let (Some(saved_sm), Some(live_sm)) = (profile.stage_manager_on, live_stage_manager)
        && saved_sm != live_sm
    {
        plan.warnings.push(format!(
            "Stage Manager was {} when captured but is {} now; strip windows may be skipped.",
            if saved_sm { "on" } else { "off" },
            if live_sm { "on" } else { "off" },
        ));
    }

    let display_map = match_displays(&profile.displays, live_displays);
    for fb in &display_map.fallback_displays {
        plan.warnings.push(format!(
            "Saved display {fb} is not connected; remapping its windows to the primary display."
        ));
    }

    let scoped_snapshots: Vec<&WindowSnapshot> = profile
        .windows
        .iter()
        .filter(|w| w.restore && scope.includes_window(w))
        .collect();

    let owned_scoped: Vec<WindowSnapshot> = scoped_snapshots.iter().copied().cloned().collect();
    let match_result = match_windows(&owned_scoped, live_windows);
    plan.unmatched_snapshots
        .clone_from(&match_result.unmatched_snapshots);

    if profile.options.restore_spaces {
        plan_missing_desktops(&mut plan, &scoped_snapshots, &display_map, live_spaces);
    }
    plan_app_lifecycle(&mut plan, profile, &scoped_snapshots, live_windows, scope);
    plan_window_placements(
        &mut plan,
        profile,
        &scoped_snapshots,
        &match_result.matched,
        &display_map,
        live_displays,
        live_spaces,
        live_windows,
        live_stage_manager,
    );

    plan
}

fn plan_app_lifecycle(
    plan: &mut RestorePlan,
    profile: &WorkspaceProfile,
    scoped_snapshots: &[&WindowSnapshot],
    live_windows: &[LiveWindow],
    scope: &RestoreScope,
) {
    if profile.options.launch_missing_apps {
        let running_keys: BTreeSet<String> =
            live_windows.iter().map(|w| w.app.identity_key()).collect();
        let mut missing_counts: BTreeMap<String, (AppRef, u32)> = BTreeMap::new();
        for snap in scoped_snapshots {
            let key = snap.app.identity_key();
            if !running_keys.contains(&key) {
                missing_counts
                    .entry(key)
                    .and_modify(|(_, count)| *count += 1)
                    .or_insert_with(|| (snap.app.clone(), 1));
            }
        }
        for (_, (app, min_windows)) in missing_counts {
            plan.steps.push(RestoreStep::LaunchApp { app, min_windows });
        }
    }

    if scope.is_whole() && profile.options.other_apps != OtherAppsPolicy::Leave {
        let profile_keys: BTreeSet<String> = profile
            .windows
            .iter()
            .map(|w| w.app.identity_key())
            .collect();
        let mut seen_other = BTreeSet::new();
        for win in live_windows {
            let key = win.app.identity_key();
            if !profile_keys.contains(&key) && seen_other.insert(key) {
                plan.steps.push(RestoreStep::HandleOtherApp {
                    app: win.app.clone(),
                    policy: profile.options.other_apps,
                });
            }
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "planner helper binds profile, match output, live slices, and Stage Manager mode"
)]
#[expect(
    clippy::too_many_lines,
    reason = "orders Desktop moves, Stage Manager strip groups before active stage, and active z-order raises"
)]
fn plan_window_placements(
    plan: &mut RestorePlan,
    profile: &WorkspaceProfile,
    scoped_snapshots: &[&WindowSnapshot],
    matched: &[MatchedWindowPair],
    display_map: &DisplayMapping,
    live_displays: &[DisplayIdentity],
    live_spaces: &[DisplaySpaces],
    live_windows: &[LiveWindow],
    live_stage_manager: Option<bool>,
) {
    let snap_by_id: BTreeMap<Uuid, &WindowSnapshot> =
        scoped_snapshots.iter().map(|w| (w.id, *w)).collect();
    let live_by_id: BTreeMap<u32, &LiveWindow> =
        live_windows.iter().map(|w| (w.window_id, w)).collect();
    let saved_disp_by_id: BTreeMap<&str, &DisplayIdentity> = profile
        .displays
        .iter()
        .map(|d| (d.uuid.as_str(), d))
        .collect();
    let live_disp_by_id: BTreeMap<&str, &DisplayIdentity> =
        live_displays.iter().map(|d| (d.uuid.as_str(), d)).collect();

    let sm_on = live_stage_manager == Some(true);
    let mut strip_pairs: Vec<(&MatchedWindowPair, &WindowSnapshot, &LiveWindow)> = Vec::new();
    let mut active_pairs: Vec<(&MatchedWindowPair, &WindowSnapshot, &LiveWindow)> = Vec::new();
    for pair in matched {
        let (Some(snap), Some(live_w)) = (
            snap_by_id.get(&pair.snapshot_id),
            live_by_id.get(&pair.live_window_id),
        ) else {
            continue;
        };
        if sm_on && snap.stage.is_some_and(|s| !s.is_active) {
            strip_pairs.push((pair, snap, live_w));
        } else {
            active_pairs.push((pair, snap, live_w));
        }
    }

    if sm_on
        && profile.options.stage_manager == StageManagerMode::ActiveStageOnly
        && !strip_pairs.is_empty()
    {
        plan.warnings.push(format!(
            "Stage Manager mode is ActiveStageOnly: skipped {} strip-stage window(s).",
            strip_pairs.len()
        ));
    }

    let emit_space_move = |plan: &mut RestorePlan, snap: &WindowSnapshot, live_w: &LiveWindow| {
        if profile.options.restore_spaces
            && let SpacePlacement::Desktop { number } = snap.placement
            && let Some(live_disp_uuid) = display_map.saved_to_live.get(&snap.display_uuid)
            && let Some(target_space_id) =
                find_desktop_space_id(live_spaces, live_disp_uuid, number)
            && live_w.space_ids != vec![target_space_id]
        {
            plan.steps.push(RestoreStep::MoveWindowToSpace {
                snapshot_id: snap.id,
                window_id: live_w.window_id,
                pid: live_w.pid,
                target_space_id,
            });
        }
    };

    let compute_target_frame = |snap: &WindowSnapshot| -> Option<Rect> {
        let target_disp = display_map
            .saved_to_live
            .get(&snap.display_uuid)
            .and_then(|u| live_disp_by_id.get(u.as_str()).copied())
            .or_else(|| live_displays.first())?;
        let saved_disp = saved_disp_by_id.get(snap.display_uuid.as_str()).copied();
        Some(remap_frame(snap, saved_disp, target_disp))
    };

    // When Stage Manager is active with AllStages, activate and place strip groups first
    // so the active stage restored afterward stays in the foreground.
    if sm_on && profile.options.stage_manager == StageManagerMode::AllStages {
        strip_pairs
            .sort_by_key(|(_, snap, _)| (snap.stage.map_or(u32::MAX, |s| s.group), snap.z_index));
        for (_, snap, live_w) in &strip_pairs {
            emit_space_move(plan, snap, live_w);
            if let Some(target_frame) = compute_target_frame(snap) {
                plan.steps.push(RestoreStep::ActivateStageWindow {
                    snapshot_id: snap.id,
                    window_id: live_w.window_id,
                    pid: live_w.pid,
                    app: snap.app.clone(),
                    target_frame,
                    unminimize: live_w.is_minimized && !snap.is_minimized,
                    stage_group: snap.stage.map_or(1, |s| s.group.max(1)),
                });
            }
        }
    }

    for (_, snap, live_w) in &active_pairs {
        emit_space_move(plan, snap, live_w);
    }

    for (_, snap, live_w) in &active_pairs {
        if let Some(target_frame) = compute_target_frame(snap) {
            plan.steps.push(RestoreStep::PlaceWindow {
                snapshot_id: snap.id,
                window_id: live_w.window_id,
                pid: live_w.pid,
                target_frame,
                unminimize: live_w.is_minimized && !snap.is_minimized,
            });
        }
        if profile.options.restore_full_screen && snap.is_full_screen != live_w.is_full_screen {
            plan.steps.push(RestoreStep::SetFullScreen {
                snapshot_id: snap.id,
                window_id: live_w.window_id,
                pid: live_w.pid,
                full_screen: snap.is_full_screen,
            });
        }
    }

    // Raise active-stage windows back-to-front so z_index 0 ends up on top (never raise strip windows).
    let mut raise_order: Vec<(u32, u32, i32)> = active_pairs
        .iter()
        .map(|(_, snap, live_w)| (snap.z_index, live_w.window_id, live_w.pid))
        .collect();
    raise_order.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (_, window_id, pid) in raise_order {
        plan.steps.push(RestoreStep::RaiseWindow { window_id, pid });
    }
}

/// Most Desktops one plan may ask Mission Control to add on a display.
const MAX_ADD_DESKTOPS_PER_DISPLAY: u32 = 8;

/// Emit [`RestoreStep::AddDesktops`] for every live display where a scoped
/// window targets a Desktop number beyond the Desktops that exist now. The
/// engine runs these only when adding Desktops is enabled.
fn plan_missing_desktops(
    plan: &mut RestorePlan,
    scoped_snapshots: &[&WindowSnapshot],
    display_map: &DisplayMapping,
    live_spaces: &[DisplaySpaces],
) {
    let mut needed: BTreeMap<&str, u32> = BTreeMap::new();
    for snap in scoped_snapshots {
        if let SpacePlacement::Desktop { number } = snap.placement
            && let Some(live_disp_uuid) = display_map.saved_to_live.get(&snap.display_uuid)
        {
            let entry = needed.entry(live_disp_uuid.as_str()).or_default();
            *entry = (*entry).max(number);
        }
    }
    for (display_uuid, highest) in needed {
        // Unknown Space layout for this display: never guess that Desktops are missing.
        let Some(existing) = desktop_count(live_spaces, display_uuid) else {
            continue;
        };
        if highest > existing {
            let missing = highest - existing;
            let count = missing.min(MAX_ADD_DESKTOPS_PER_DISPLAY);
            if count < missing {
                plan.warnings.push(format!(
                    "Display {display_uuid} needs {missing} more Desktops; only {count} are added per run."
                ));
            }
            plan.steps.push(RestoreStep::AddDesktops {
                display_uuid: display_uuid.to_owned(),
                count,
            });
        }
    }
}

/// The live Spaces of `display_uuid`, matched the way Desktop lookups match them.
fn display_spaces<'a>(
    live_spaces: &'a [DisplaySpaces],
    display_uuid: &str,
) -> Option<&'a DisplaySpaces> {
    live_spaces.iter().find(|d| {
        d.display_identifier.eq_ignore_ascii_case(display_uuid) || d.display_identifier == "Main"
    })
}

/// Number of regular (non-full-screen) Desktops on `display_uuid`, or `None`
/// when no Space list covers that display.
fn desktop_count(live_spaces: &[DisplaySpaces], display_uuid: &str) -> Option<u32> {
    display_spaces(live_spaces, display_uuid).map(|ds| {
        let n = ds
            .spaces
            .iter()
            .filter(|s| s.kind == SpaceKind::Desktop)
            .count();
        u32::try_from(n).unwrap_or(u32::MAX)
    })
}

fn find_desktop_space_id(
    live_spaces: &[DisplaySpaces],
    display_uuid: &str,
    desktop_number: u32,
) -> Option<u64> {
    let ds = display_spaces(live_spaces, display_uuid)?;
    let mut idx = 0_u32;
    for space in &ds.spaces {
        if space.kind == SpaceKind::Desktop {
            idx += 1;
            if idx == desktop_number {
                return Some(space.id);
            }
        }
    }
    None
}

/// Live progress event emitted during a profile restore run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunProgress {
    /// Profile being restored.
    pub profile_id: Uuid,
    /// Profile display name.
    pub profile_name: String,
    /// 1-based step currently executing.
    pub current_step: u32,
    /// Total planned steps.
    pub total_steps: u32,
    /// Human-readable step description.
    pub label: String,
}

/// Outcome of one executed restore step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StepOutcomeKind {
    /// Step succeeded.
    Succeeded,
    /// Step was intentionally skipped (e.g. Stage Manager strip window).
    Skipped,
    /// Step failed or timed out.
    Failed,
}

/// Recorded result of one executed step.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StepResult {
    /// Human-readable description of the step.
    pub label: String,
    /// Succeeded, skipped, or failed.
    pub outcome: StepOutcomeKind,
    /// Optional detail or failure message.
    pub detail: Option<String>,
}

/// Final summary returned by a profile restore run.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RestoreReport {
    /// Profile ID.
    pub profile_id: Uuid,
    /// Profile name.
    pub profile_name: String,
    /// Scope applied.
    pub scope: RestoreScope,
    /// Whether this was a dry run.
    pub dry_run: bool,
    /// Whether the run was cancelled before completion.
    pub cancelled: bool,
    /// Step-by-step outcomes.
    pub steps: Vec<StepResult>,
    /// Non-fatal warnings.
    pub warnings: Vec<String>,
    /// Unmatched window snapshots.
    pub unmatched_snapshots: Vec<Uuid>,
    /// Number of windows re-applied during the Electron settle pass.
    pub settled_windows: u32,
}

/// Observation returned when a window clamps a requested size.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SizeClampNote {
    /// Actual size the window accepted.
    pub actual: Size,
}

/// Update `existing` [`WindowResizeLimits`] when a window refuses to shrink or
/// grow to `requested`, observing `actual` instead (tolerance 2pt).
#[must_use]
pub fn learn_size_limits(
    requested: Size,
    observed: Size,
    existing: WindowResizeLimits,
) -> (WindowResizeLimits, Option<SizeClampNote>) {
    let mut updated = existing;
    let mut clamped = false;
    if observed.width > requested.width + 2.0 {
        let min_w = updated
            .min_size
            .map_or(observed.width, |s| s.width.max(observed.width));
        let min_h = updated.min_size.map_or(0.0, |s| s.height);
        updated.min_size = Some(Size::new(min_w, min_h));
        clamped = true;
    }
    if observed.height > requested.height + 2.0 {
        let min_w = updated.min_size.map_or(0.0, |s| s.width);
        let min_h = updated
            .min_size
            .map_or(observed.height, |s| s.height.max(observed.height));
        updated.min_size = Some(Size::new(min_w, min_h));
        clamped = true;
    }
    let note = clamped.then_some(SizeClampNote { actual: observed });
    (updated, note)
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::{
        LiveWindow, RestoreScope, RestoreStep, build_restore_plan, learn_size_limits, match_windows,
    };
    use crate::model::{AppRef, DisplayIdentity, Rect, Size, SpacePlacement};
    use crate::profile::{
        OtherAppsPolicy, TitleMatch, WindowOrigin, WindowResizeLimits, WindowSnapshot,
        WorkspaceProfile,
    };

    fn snap(id: u128, app: &str, title: &str, desktop: u32) -> WindowSnapshot {
        WindowSnapshot {
            id: Uuid::from_u128(id),
            app: AppRef::new(Some(app), app),
            title: Some(title.into()),
            title_match: TitleMatch::Contains(title.into()),
            document_path: None,
            index_in_app: 0,
            display_uuid: "D1".into(),
            frame: Rect::new(0.0, 25.0, 800.0, 600.0),
            relative_frame: Rect::new(0.0, 0.0, 0.5, 0.5),
            placement: SpacePlacement::Desktop { number: desktop },
            is_full_screen: false,
            is_minimized: false,
            z_index: 0,
            restore: true,
            origin: WindowOrigin::Captured,
            zone_name: None,
            stage: None,
            resize_limits: None,
            locked: false,
        }
    }

    fn one_desktop(display: &str) -> crate::model::DisplaySpaces {
        crate::model::DisplaySpaces {
            display_identifier: display.into(),
            display_name: None,
            current_space_id: 1,
            spaces: vec![crate::model::SpaceInfo {
                id: 1,
                uuid: String::new(),
                kind: crate::model::SpaceKind::Desktop,
                index: 0,
                is_current: true,
                full_screen_owner_pid: None,
                full_screen_window_ids: Vec::new(),
                owner_app_names: Vec::new(),
            }],
        }
    }

    fn main_display() -> DisplayIdentity {
        DisplayIdentity {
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
        }
    }

    #[test]
    fn plan_adds_desktops_a_window_targets_beyond_the_live_count() {
        let mut profile = WorkspaceProfile::new(Uuid::from_u128(1), "Work", "D1", 0);
        profile.displays.push(main_display());
        profile.windows.push(snap(1, "com.apple.Safari", "Docs", 1));
        profile.windows.push(snap(2, "com.apple.Notes", "Todo", 3));
        let spaces = [one_desktop("D1")];
        let plan = build_restore_plan(
            &profile,
            &profile.displays,
            &spaces,
            &[],
            &RestoreScope::whole(),
            None,
        );
        assert!(plan.steps.contains(&RestoreStep::AddDesktops {
            display_uuid: "D1".into(),
            count: 2,
        }));
    }

    #[test]
    fn plan_never_adds_desktops_without_a_space_list_for_the_display() {
        let mut profile = WorkspaceProfile::new(Uuid::from_u128(1), "Work", "D1", 0);
        profile.displays.push(main_display());
        profile.windows.push(snap(1, "com.apple.Notes", "Todo", 3));
        let plan = build_restore_plan(
            &profile,
            &profile.displays,
            &[],
            &[],
            &RestoreScope::whole(),
            None,
        );
        assert!(
            !plan
                .steps
                .iter()
                .any(|s| matches!(s, RestoreStep::AddDesktops { .. }))
        );
    }

    #[test]
    fn match_windows_disambiguates_by_title_match() {
        let s1 = snap(1, "com.apple.Safari", "GitHub", 1);
        let s2 = snap(2, "com.apple.Safari", "Docs", 1);
        let live = vec![
            LiveWindow {
                window_id: 10,
                pid: 50,
                app: AppRef::new(Some("com.apple.Safari"), "Safari"),
                title: Some("Rust Docs".into()),
                document_path: None,
                index_in_app: 0,
                frame: Rect::new(0.0, 25.0, 800.0, 600.0),
                space_ids: vec![1],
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
                window_id: 20,
                pid: 50,
                app: AppRef::new(Some("com.apple.Safari"), "Safari"),
                title: Some("GitHub PR".into()),
                document_path: None,
                index_in_app: 1,
                frame: Rect::new(0.0, 25.0, 800.0, 600.0),
                space_ids: vec![1],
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
        let res = match_windows(&[s1.clone(), s2.clone()], &live);
        assert_eq!(res.matched.len(), 2);
        assert!(
            res.matched
                .iter()
                .any(|m| m.snapshot_id == s1.id && m.live_window_id == 20)
        );
        assert!(
            res.matched
                .iter()
                .any(|m| m.snapshot_id == s2.id && m.live_window_id == 10)
        );
    }

    #[test]
    fn scoped_desktop_plan_skips_other_apps_quit_and_emits_stage_manager_warning() {
        let mut profile = WorkspaceProfile::new(Uuid::from_u128(1), "Work", "D1", 0);
        profile.stage_manager_on = Some(true);
        profile.options.other_apps = OtherAppsPolicy::Quit;
        profile.displays.push(DisplayIdentity {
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
        });
        profile.windows.push(snap(1, "com.apple.Safari", "Docs", 1));
        profile.windows.push(snap(2, "com.apple.Notes", "Todo", 2));

        let scope = RestoreScope {
            monitors: Vec::new(),
            desktops: vec![2],
            apps: Vec::new(),
        };
        let plan = build_restore_plan(&profile, &profile.displays, &[], &[], &scope, Some(false));
        assert!(plan.warnings.iter().any(|w| w.contains("Stage Manager")));
        assert!(
            !plan
                .steps
                .iter()
                .any(|s| matches!(s, RestoreStep::HandleOtherApp { .. }))
        );
        assert_eq!(plan.unmatched_snapshots, vec![Uuid::from_u128(2)]);
    }

    #[test]
    fn learn_size_limits_records_minimum_size_when_clamped() {
        let (limits, note) = learn_size_limits(
            Size::new(300.0, 200.0),
            Size::new(500.0, 200.0),
            WindowResizeLimits::default(),
        );
        assert!(note.is_some());
        assert_eq!(limits.min_size, Some(Size::new(500.0, 0.0)));
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one exhaustive match or pipeline over its cases; each step is short and splitting would only move them apart"
    )]
    fn stage_manager_plan_orders_strip_groups_first_and_never_raises_strip_windows() {
        use crate::profile::{SavedStage, StageManagerMode};
        let mut profile = WorkspaceProfile::new(Uuid::from_u128(10), "Stage", "D1", 0);
        profile.stage_manager_on = Some(true);
        profile.displays.push(DisplayIdentity {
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
        });
        let mut active_snap = snap(1, "com.apple.Safari", "Active", 1);
        active_snap.stage = Some(SavedStage {
            group: 0,
            is_active: true,
            is_heuristic: false,
        });
        let mut strip_snap = snap(2, "com.apple.Notes", "Strip", 1);
        strip_snap.stage = Some(SavedStage {
            group: 1,
            is_active: false,
            is_heuristic: true,
        });
        profile.windows.push(active_snap);
        profile.windows.push(strip_snap);

        let live = vec![
            LiveWindow {
                window_id: 10,
                pid: 10,
                app: AppRef::new(Some("com.apple.Safari"), "Safari"),
                title: Some("Active".into()),
                document_path: None,
                index_in_app: 0,
                frame: Rect::new(150.0, 50.0, 800.0, 600.0),
                space_ids: vec![1],
                display_uuid: Some("D1".into()),
                is_minimized: false,
                is_full_screen: false,
                is_on_screen: true,
                is_app_hidden: false,
                is_strip_thumbnail: false,
                is_in_stage_strip: false,
                stage: Some(SavedStage {
                    group: 0,
                    is_active: true,
                    is_heuristic: false,
                }),
                server_bounds: None,
            },
            LiveWindow {
                window_id: 20,
                pid: 20,
                app: AppRef::new(Some("com.apple.Notes"), "Notes"),
                title: Some("Strip".into()),
                document_path: None,
                index_in_app: 0,
                frame: Rect::new(150.0, 50.0, 600.0, 500.0),
                space_ids: vec![1],
                display_uuid: Some("D1".into()),
                is_minimized: false,
                is_full_screen: false,
                is_on_screen: false,
                is_app_hidden: false,
                is_strip_thumbnail: true,
                is_in_stage_strip: true,
                stage: Some(SavedStage {
                    group: 1,
                    is_active: false,
                    is_heuristic: true,
                }),
                server_bounds: Some(Rect::new(16.0, 300.0, 75.0, 90.0)),
            },
        ];

        // AllStages puts ActivateStageWindow before PlaceWindow and only raises active window 10.
        let plan_all = build_restore_plan(
            &profile,
            &profile.displays,
            &[],
            &live,
            &RestoreScope::whole(),
            Some(true),
        );
        let act_pos = plan_all
            .steps
            .iter()
            .position(|s| matches!(s, RestoreStep::ActivateStageWindow { window_id: 20, .. }))
            .expect("ActivateStageWindow missing");
        let place_pos = plan_all
            .steps
            .iter()
            .position(|s| matches!(s, RestoreStep::PlaceWindow { window_id: 10, .. }))
            .expect("PlaceWindow missing");
        assert!(act_pos < place_pos);
        assert!(
            !plan_all
                .steps
                .iter()
                .any(|s| matches!(s, RestoreStep::RaiseWindow { window_id: 20, .. }))
        );

        // ActiveStageOnly skips strip window 20 and warns.
        profile.options.stage_manager = StageManagerMode::ActiveStageOnly;
        let plan_active = build_restore_plan(
            &profile,
            &profile.displays,
            &[],
            &live,
            &RestoreScope::whole(),
            Some(true),
        );
        assert!(
            !plan_active
                .steps
                .iter()
                .any(|s| matches!(s, RestoreStep::ActivateStageWindow { .. }))
        );
        assert!(
            plan_active
                .warnings
                .iter()
                .any(|w| w.contains("ActiveStageOnly"))
        );
    }
}
