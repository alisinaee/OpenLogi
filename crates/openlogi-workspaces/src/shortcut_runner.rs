//! Execution engine for multi-item [`LaunchShortcut`] runs: opens/launches each
//! item, acquires distinct unclaimed OS windows (never colliding across multiple
//! windows of the same app), promotes Stage Manager strip windows when needed,
//! moves to target Desktop, places, enters native full-screen if requested, and
//! settles Electron/browser windows.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use openlogi_core::workspaces::DesktopTarget;
use openlogi_workspaces_core::model::{AppRef, DisplaySpaces, Rect, SpaceKind};
use openlogi_workspaces_core::restore::LiveWindow;
use openlogi_workspaces_core::shortcut::{
    AcquisitionRule, LaunchShortcut, LaunchTarget, ShortcutItemOutcome, ShortcutLiveContext,
    ShortcutPlan, ShortcutPlannedItem, ShortcutRunReport, WindowPolicy, plan_shortcut,
};

use crate::platform::{StepActionOutcome, WorkspacePlatform};

/// Maximum wait after launching/opening an item for its window to appear.
const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(5);
/// Poll interval while waiting for a newly opened window to register in Accessibility.
const ACQUIRE_POLL: Duration = Duration::from_millis(80);
/// Default short Electron/browser settle delay before re-checking placed frames.
const SHORTCUT_SETTLE_DELAY: Duration = Duration::from_millis(250);
/// Drift threshold above which the settle pass re-applies `target_frame`.
const SETTLE_DRIFT_PT: f64 = 2.0;

/// Execute `def` synchronously against `platform` (typically inside `spawn_blocking`).
#[must_use]
pub fn execute_shortcut(
    def: &LaunchShortcut,
    live_ctx: &ShortcutLiveContext,
    platform: &dyn WorkspacePlatform,
    cancel: &AtomicBool,
) -> ShortcutRunReport {
    execute_shortcut_with_settle(def, live_ctx, platform, cancel, SHORTCUT_SETTLE_DELAY)
}

/// Configurable variant of [`execute_shortcut`] allowing zero-delay tests.
#[must_use]
pub fn execute_shortcut_with_settle(
    def: &LaunchShortcut,
    live_ctx: &ShortcutLiveContext,
    platform: &dyn WorkspacePlatform,
    cancel: &AtomicBool,
    settle_delay: Duration,
) -> ShortcutRunReport {
    let plan: ShortcutPlan = plan_shortcut(def, live_ctx);
    let mut outcomes = Vec::with_capacity(plan.items.len());
    let mut claimed: HashSet<u32> = HashSet::new();
    let mut placed_targets: Vec<(i32, u32, Rect, bool)> = Vec::new();
    let mut cancelled = false;

    for item in &plan.items {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        let outcome = execute_one_item(
            item,
            platform,
            &mut claimed,
            &mut placed_targets,
            cancel,
            settle_delay,
        );
        outcomes.push(outcome);
    }

    // Electron/Chromium settle pass for placed non-fullscreen windows.
    if !cancelled && !settle_delay.is_zero() && !placed_targets.is_empty() {
        std::thread::sleep(settle_delay);
        for &(pid, wid, target_frame, is_fs) in &placed_targets {
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                break;
            }
            if is_fs {
                continue;
            }
            if let Some(actual) = platform.read_window_frame(pid, wid)
                && ((actual.x - target_frame.x).hypot(actual.y - target_frame.y) > SETTLE_DRIFT_PT
                    || (actual.width - target_frame.width).abs() > SETTLE_DRIFT_PT
                    || (actual.height - target_frame.height).abs() > SETTLE_DRIFT_PT)
            {
                let _ = platform.place_window(pid, wid, target_frame, false);
            }
        }
    }

    ShortcutRunReport {
        shortcut_id: def.id,
        outcomes,
        fallbacks: plan.fallbacks,
        cancelled,
    }
}

fn execute_one_item(
    item: &ShortcutPlannedItem,
    platform: &dyn WorkspacePlatform,
    claimed: &mut HashSet<u32>,
    placed_targets: &mut Vec<(i32, u32, Rect, bool)>,
    cancel: &AtomicBool,
    poll_budget_delay: Duration,
) -> ShortcutItemOutcome {
    let before = platform.live_windows().unwrap_or_default();
    let before_ids: HashSet<u32> = before.iter().map(|w| w.window_id).collect();
    let needle = match &item.target {
        LaunchTarget::Open { location, .. } => location.last_path_component(),
        LaunchTarget::App { .. } => None,
    };
    let expected_app = item.target.effective_app();

    // Fast path for ReuseExisting: reuse an unclaimed live window already matching app + needle.
    if item.window_policy == WindowPolicy::ReuseExisting
        && let Some(reused) = find_reusable_window(&before, expected_app.as_ref(), needle, claimed)
    {
        claimed.insert(reused.window_id);
        let placed = place_acquired_window(&reused, item, platform, placed_targets);
        return ShortcutItemOutcome {
            item_id: item.item_id,
            window_id: Some(reused.window_id),
            rule: AcquisitionRule::ReusedExisting,
            placed,
            detail: None,
        };
    }

    let launch_outcome = match &item.target {
        LaunchTarget::App { app } => platform.launch_app(app, 1),
        LaunchTarget::Open { app, location } => platform.open_location(app.as_ref(), location),
    };
    if let StepActionOutcome::Failed(err) = launch_outcome {
        return ShortcutItemOutcome {
            item_id: item.item_id,
            window_id: None,
            rule: AcquisitionRule::NotFound,
            placed: false,
            detail: Some(err),
        };
    }

    let timeout = if poll_budget_delay.is_zero() {
        Duration::from_millis(50)
    } else {
        ACQUIRE_TIMEOUT
    };
    let deadline = Instant::now() + timeout;
    let mut best_fallback: Option<(LiveWindow, AcquisitionRule)> = None;

    loop {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let now_windows = platform.live_windows().unwrap_or_default();
        if let Some((win, rule)) =
            acquire_candidate(&now_windows, &before_ids, expected_app.as_ref(), needle, claimed)
        {
            if matches!(
                rule,
                AcquisitionRule::NewWindowId | AcquisitionRule::DocumentOrTitleMatch
            ) {
                claimed.insert(win.window_id);
                let placed = place_acquired_window(&win, item, platform, placed_targets);
                return ShortcutItemOutcome {
                    item_id: item.item_id,
                    window_id: Some(win.window_id),
                    rule,
                    placed,
                    detail: None,
                };
            }
            best_fallback = Some((win, rule));
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(ACQUIRE_POLL);
    }

    if let Some((win, rule)) = best_fallback {
        claimed.insert(win.window_id);
        let placed = place_acquired_window(&win, item, platform, placed_targets);
        return ShortcutItemOutcome {
            item_id: item.item_id,
            window_id: Some(win.window_id),
            rule,
            placed,
            detail: None,
        };
    }

    ShortcutItemOutcome {
        item_id: item.item_id,
        window_id: None,
        rule: AcquisitionRule::NotFound,
        placed: false,
        detail: Some("No matching window appeared for shortcut item.".to_owned()),
    }
}

fn app_matches(win: &LiveWindow, expected: Option<&AppRef>) -> bool {
    let Some(app) = expected else {
        return !is_own_app(win);
    };
    if let (Some(wb), Some(eb)) = (win.app.bundle_id.as_deref(), app.bundle_id.as_deref()) {
        return wb.eq_ignore_ascii_case(eb);
    }
    win.app.name.eq_ignore_ascii_case(&app.name)
}

fn is_own_app(w: &LiveWindow) -> bool {
    w.app
        .bundle_id
        .as_deref()
        .is_some_and(|b| b.starts_with("org.openlogi."))
        || w.app.name.eq_ignore_ascii_case("OpenLogi")
}

fn matches_location_needle(w: &LiveWindow, needle: &str) -> bool {
    let n = needle.to_ascii_lowercase();
    w.document_path
        .as_deref()
        .is_some_and(|d| d.to_ascii_lowercase().contains(&n))
        || w.title
            .as_deref()
            .is_some_and(|t| t.to_ascii_lowercase().contains(&n))
}

fn find_reusable_window(
    windows: &[LiveWindow],
    app: Option<&AppRef>,
    needle: Option<&str>,
    claimed: &HashSet<u32>,
) -> Option<LiveWindow> {
    if let Some(n) = needle
        && let Some(w) = windows
            .iter()
            .find(|w| !claimed.contains(&w.window_id) && app_matches(w, app) && matches_location_needle(w, n))
    {
        return Some(w.clone());
    }
    windows
        .iter()
        .find(|w| !claimed.contains(&w.window_id) && app_matches(w, app))
        .cloned()
}

/// Ordered acquisition rule per spec:
/// 1. Unclaimed newly-appeared window ID (`NewWindowId`)
/// 2. Unclaimed window whose `AXDocument` or `AXTitle` contains `needle` (`DocumentOrTitleMatch`)
/// 3. Unclaimed front window of `expected_app` (`FrontWindow`)
#[must_use]
pub fn acquire_candidate(
    windows: &[LiveWindow],
    before_ids: &HashSet<u32>,
    expected_app: Option<&AppRef>,
    needle: Option<&str>,
    claimed: &HashSet<u32>,
) -> Option<(LiveWindow, AcquisitionRule)> {
    // Pass 1: newly appeared window belonging to the app (or matching location needle).
    if let Some(n) = needle
        && let Some(w) = windows.iter().find(|w| {
            !claimed.contains(&w.window_id)
                && !before_ids.contains(&w.window_id)
                && app_matches(w, expected_app)
                && matches_location_needle(w, n)
        })
    {
        return Some((w.clone(), AcquisitionRule::NewWindowId));
    }
    if let Some(w) = windows.iter().find(|w| {
        !claimed.contains(&w.window_id)
            && !before_ids.contains(&w.window_id)
            && app_matches(w, expected_app)
    }) {
        return Some((w.clone(), AcquisitionRule::NewWindowId));
    }
    // Pass 2: unclaimed existing window matching document/title path component.
    if let Some(n) = needle
        && let Some(w) = windows.iter().find(|w| {
            !claimed.contains(&w.window_id)
                && app_matches(w, expected_app)
                && matches_location_needle(w, n)
        })
    {
        return Some((w.clone(), AcquisitionRule::DocumentOrTitleMatch));
    }
    // Pass 3: app's frontmost unclaimed window.
    windows
        .iter()
        .find(|w| !claimed.contains(&w.window_id) && app_matches(w, expected_app))
        .cloned()
        .map(|w| (w, AcquisitionRule::FrontWindow))
}

fn target_space_id_for_desktop(
    spaces: &[DisplaySpaces],
    display_uuid: &str,
    desktop: DesktopTarget,
) -> Option<u64> {
    let DesktopTarget::Number(num) = desktop else {
        return None;
    };
    let ds = spaces.iter().find(|s| {
        s.display_identifier.eq_ignore_ascii_case(display_uuid)
            || s.display_identifier.eq_ignore_ascii_case("Main")
    })?;
    ds.spaces
        .iter()
        .filter(|sp| sp.kind == SpaceKind::Desktop)
        .nth(usize::try_from(num).unwrap_or(1).saturating_sub(1))
        .map(|sp| sp.id)
}

fn place_acquired_window(
    win: &LiveWindow,
    item: &ShortcutPlannedItem,
    platform: &dyn WorkspacePlatform,
    placed_targets: &mut Vec<(i32, u32, Rect, bool)>,
) -> bool {
    if let Ok(spaces) = platform.display_spaces()
        && let Some(space_id) =
            target_space_id_for_desktop(&spaces, &item.display_uuid, item.desktop)
    {
        let _ = platform.move_window_to_space(win.window_id, space_id);
    }

    let place_res = if win.is_in_stage_strip {
        platform.activate_and_place_window(win.pid, win.window_id, item.target_frame, true)
    } else {
        platform.place_window(win.pid, win.window_id, item.target_frame, true)
    };
    if item.native_full_screen {
        let _ = platform.set_full_screen(win.pid, win.window_id, true);
    }
    let _ = platform.raise_window(win.pid, win.window_id);
    placed_targets.push((win.pid, win.window_id, item.target_frame, item.native_full_screen));
    matches!(place_res, StepActionOutcome::Ok { .. })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use openlogi_core::binding::ActionRingIcon;
    use openlogi_core::workspaces::{AutoLayoutPreset, DisplayRole, WindowGaps};
    use openlogi_workspaces_core::model::{CatalogWindow, DisplayIdentity};
    use openlogi_workspaces_core::shortcut::{
        Location, ShortcutItem, ShortcutLayoutMode, template_three_finder_folders,
    };
    use uuid::Uuid;

    use super::*;
    use crate::platform::PlatformError;

    struct FakeShortcutPlatform {
        windows: Mutex<Vec<LiveWindow>>,
        placed: Mutex<Vec<(i32, u32, Rect)>>,
        next_wid: Mutex<u32>,
    }

    impl FakeShortcutPlatform {
        fn new(initial: Vec<LiveWindow>) -> Self {
            Self {
                windows: Mutex::new(initial),
                placed: Mutex::new(Vec::new()),
                next_wid: Mutex::new(100),
            }
        }
    }

    impl WorkspacePlatform for FakeShortcutPlatform {
        fn accessibility_granted(&self) -> bool {
            true
        }
        fn skylight_health(&self) -> openlogi_workspaces_core::wire::SkyLightHealth {
            Default::default()
        }
        fn live_stage_manager(&self) -> Option<bool> {
            Some(false)
        }
        fn live_displays(&self) -> Result<Vec<DisplayIdentity>, PlatformError> {
            Ok(vec![DisplayIdentity {
                uuid: "MAIN".to_owned(),
                name: "Main".to_owned(),
                frame: Rect::new(0.0, 0.0, 1500.0, 900.0),
                visible_frame: Rect::new(0.0, 25.0, 1500.0, 875.0),
                vendor_id: 0,
                model_id: 0,
                serial: 0,
                is_main: true,
                is_built_in: true,
                scale: 2.0,
            }])
        }
        fn display_spaces(&self) -> Result<Vec<DisplaySpaces>, PlatformError> {
            Ok(Vec::new())
        }
        fn window_catalog(&self) -> Result<Vec<CatalogWindow>, PlatformError> {
            Ok(Vec::new())
        }
        fn live_windows(&self) -> Result<Vec<LiveWindow>, PlatformError> {
            Ok(self.windows.lock().unwrap().clone())
        }
        fn launch_app(&self, app: &AppRef, _: u32) -> StepActionOutcome {
            let mut wid = self.next_wid.lock().unwrap();
            *wid += 1;
            let id = *wid;
            self.windows.lock().unwrap().push(LiveWindow {
                window_id: id,
                pid: 200,
                app: app.clone(),
                title: Some(app.name.clone()),
                document_path: None,
                index_in_app: id,
                frame: Rect::new(0.0, 25.0, 600.0, 400.0),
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
            });
            StepActionOutcome::ok()
        }
        fn open_location(&self, app: Option<&AppRef>, loc: &Location) -> StepActionOutcome {
            let mut wid = self.next_wid.lock().unwrap();
            *wid += 1;
            let id = *wid;
            let resolved_app = app
                .cloned()
                .unwrap_or_else(|| AppRef::new(Some("com.apple.finder"), "Finder"));
            let comp = loc.last_path_component().unwrap_or("Window").to_owned();
            self.windows.lock().unwrap().push(LiveWindow {
                window_id: id,
                pid: 300,
                app: resolved_app,
                title: Some(comp.clone()),
                document_path: Some(format!("file:///Users/test/{comp}")),
                index_in_app: id,
                frame: Rect::new(20.0, 40.0, 500.0, 400.0),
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
            });
            StepActionOutcome::ok()
        }
        fn hide_app(&self, _: &AppRef) -> StepActionOutcome {
            StepActionOutcome::ok()
        }
        fn quit_app(&self, _: &AppRef) -> StepActionOutcome {
            StepActionOutcome::ok()
        }
        fn move_window_to_space(&self, _: u32, _: u64) -> StepActionOutcome {
            StepActionOutcome::ok()
        }
        fn place_window(&self, pid: i32, wid: u32, frame: Rect, _: bool) -> StepActionOutcome {
            self.placed.lock().unwrap().push((pid, wid, frame));
            StepActionOutcome::ok_frame(frame)
        }
        fn set_full_screen(&self, _: i32, _: u32, _: bool) -> StepActionOutcome {
            StepActionOutcome::ok()
        }
        fn raise_window(&self, _: i32, _: u32) -> StepActionOutcome {
            StepActionOutcome::ok()
        }
        fn read_window_frame(&self, _: i32, _: u32) -> Option<Rect> {
            None
        }
    }

    #[test]
    fn three_finder_windows_never_share_claimed_window_id() {
        let existing_finder = LiveWindow {
            window_id: 50,
            pid: 300,
            app: AppRef::new(Some("com.apple.finder"), "Finder"),
            title: Some("Home".to_owned()),
            document_path: None,
            index_in_app: 0,
            frame: Rect::new(10.0, 30.0, 400.0, 300.0),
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
        };
        let plat = FakeShortcutPlatform::new(vec![existing_finder]);
        let def = template_three_finder_folders(Uuid::from_u128(10), 1);
        let ctx = ShortcutLiveContext {
            displays: plat.live_displays().unwrap(),
            gaps: WindowGaps::default(),
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let report = execute_shortcut_with_settle(&def, &ctx, &plat, &cancel, Duration::ZERO);

        assert!(!report.cancelled);
        assert_eq!(report.outcomes.len(), 3);
        let ids: HashSet<u32> = report
            .outcomes
            .iter()
            .filter_map(|o| o.window_id)
            .collect();
        assert_eq!(ids.len(), 3, "every Finder window must get a distinct ID");
        assert!(
            report
                .outcomes
                .iter()
                .all(|o| o.placed && o.rule == AcquisitionRule::NewWindowId)
        );
    }

    #[test]
    fn reuse_existing_and_document_match_order() {
        let safari_win = LiveWindow {
            window_id: 77,
            pid: 400,
            app: AppRef::new(Some("com.apple.Safari"), "Safari"),
            title: Some("Docs".to_owned()),
            document_path: Some("https://docs.rs".to_owned()),
            index_in_app: 0,
            frame: Rect::new(0.0, 25.0, 500.0, 500.0),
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
        };
        let plat = FakeShortcutPlatform::new(vec![safari_win]);
        let def = LaunchShortcut {
            id: Uuid::from_u128(11),
            name: "Reuse Safari".to_owned(),
            icon: ActionRingIcon::Grid,
            hotkey: None,
            show_in_switcher: true,
            display: DisplayRole::Main,
            desktop: DesktopTarget::Current,
            layout: ShortcutLayoutMode::Auto(AutoLayoutPreset::Columns),
            items: vec![ShortcutItem {
                id: Uuid::from_u128(12),
                target: LaunchTarget::App {
                    app: AppRef::new(Some("com.apple.Safari"), "Safari"),
                },
                placement: None,
                window_policy: WindowPolicy::ReuseExisting,
            }],
            created_at_ms: 1,
            updated_at_ms: 1,
        };
        let ctx = ShortcutLiveContext {
            displays: plat.live_displays().unwrap(),
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let report = execute_shortcut_with_settle(&def, &ctx, &plat, &cancel, Duration::ZERO);
        assert_eq!(report.outcomes[0].window_id, Some(77));
        assert_eq!(report.outcomes[0].rule, AcquisitionRule::ReusedExisting);
    }
}
