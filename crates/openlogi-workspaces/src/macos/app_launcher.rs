//! macOS application inspection, launching, hiding, and quitting via `NSRunningApplication`.

use std::collections::HashSet;
use std::process::{Child, Command, ExitStatus};
use std::time::{Duration, Instant};

use objc2_app_kit::{
    NSApplicationActivationOptions, NSApplicationActivationPolicy, NSRunningApplication,
};
use objc2_foundation::NSString;
use openlogi_workspaces_core::model::AppRef;

use super::skylight;
use crate::platform::StepActionOutcome;

/// Budget for the app to start running and show its requested windows after `open` returns.
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(5);
/// Budget for the `open` process itself; LaunchServices normally returns in well under a second.
const OPEN_TIMEOUT: Duration = Duration::from_secs(10);
/// Poll interval while waiting on `open` or on the app to appear.
const POLL_STEP: Duration = Duration::from_millis(100);

/// Returns `true` when `pid` is a regular user-facing application (not a
/// background helper, menu-bar agent, AutoFill service, or system daemon).
#[must_use]
pub fn is_regular_app(pid: i32) -> bool {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
        .is_some_and(|app| app.activationPolicy() == NSApplicationActivationPolicy::Regular)
}

/// Returns `true` when the owning application (`pid`) is currently hidden (`Cmd+H`).
#[must_use]
pub fn is_app_hidden(pid: i32) -> bool {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
        .is_some_and(|app| app.isHidden())
}

/// Bring the running application owning `pid` to the foreground (promotes Stage Manager stages).
#[must_use]
pub fn activate_pid(pid: i32) -> bool {
    let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) else {
        return false;
    };
    #[expect(
        deprecated,
        reason = "NSApplicationActivationOptions::ActivateIgnoringOtherApps matches openlogi-inject activation"
    )]
    app.activateWithOptions(NSApplicationActivationOptions::ActivateIgnoringOtherApps)
}

/// Resolve an [`AppRef`] for a running process `pid`.
#[must_use]
pub fn app_ref_for_pid(pid: i32) -> Option<AppRef> {
    let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
    let bundle_id = app.bundleIdentifier().map(|s| s.to_string());
    let name = app
        .localizedName()
        .map(|s| s.to_string())
        .or_else(|| bundle_id.clone())
        .unwrap_or_else(|| format!("PID {pid}"));
    let path = app
        .bundleURL()
        .and_then(|u| u.path())
        .map(|p| p.to_string());
    Some(AppRef {
        bundle_id,
        name,
        path,
    })
}

/// Launch `app` (via `open -b` / `open -a`), then wait up to 5 s for it to run and
/// show `min_windows` on-screen windows. Missing windows after the deadline are
/// reported as a detail, not a failure, because the app did launch.
#[must_use]
pub fn launch_app(app: &AppRef, min_windows: u32) -> StepActionOutcome {
    let mut cmd = Command::new("/usr/bin/open");
    if let Some(bundle_id) = &app.bundle_id {
        cmd.arg("-b").arg(bundle_id);
    } else if let Some(path) = &app.path {
        cmd.arg(path);
    } else {
        cmd.arg("-a").arg(&app.name);
    }

    let child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => return StepActionOutcome::Failed(format!("failed to launch {}: {e}", app.name)),
    };
    match wait_with_timeout(child, OPEN_TIMEOUT) {
        Ok(Some(status)) if status.success() => {}
        Ok(Some(status)) => {
            return StepActionOutcome::Failed(format!(
                "open exited with status {status} for {}",
                app.name
            ));
        }
        Ok(None) => {
            return StepActionOutcome::Failed(format!(
                "open did not return within {} s for {}",
                OPEN_TIMEOUT.as_secs(),
                app.name
            ));
        }
        Err(e) => return StepActionOutcome::Failed(format!("failed to launch {}: {e}", app.name)),
    }

    let Some(bundle_id) = &app.bundle_id else {
        return StepActionOutcome::ok();
    };
    let deadline = Instant::now() + LAUNCH_TIMEOUT;
    let ns_id = NSString::from_str(bundle_id);
    let pids: HashSet<i32> = loop {
        let running = NSRunningApplication::runningApplicationsWithBundleIdentifier(&ns_id);
        if !running.is_empty() {
            break running
                .iter()
                .map(|inst| inst.processIdentifier())
                .collect();
        }
        if Instant::now() >= deadline {
            return StepActionOutcome::ok();
        }
        std::thread::sleep(POLL_STEP);
    };

    let wanted = usize::try_from(min_windows).unwrap_or(usize::MAX);
    loop {
        let count = visible_window_count(&pids);
        if count >= wanted {
            return StepActionOutcome::ok();
        }
        if Instant::now() >= deadline {
            return StepActionOutcome::Ok {
                detail: Some(format!(
                    "{count} of {min_windows} requested window(s) appeared within {} s",
                    LAUNCH_TIMEOUT.as_secs()
                )),
                frame: None,
            };
        }
        std::thread::sleep(POLL_STEP);
    }
}

/// Count normal-layer on-screen windows owned by any of `pids`, via the window catalog.
fn visible_window_count(pids: &HashSet<i32>) -> usize {
    skylight::window_catalog().map_or(0, |catalog| {
        catalog
            .iter()
            .filter(|w| w.layer == 0 && pids.contains(&w.pid))
            .count()
    })
}

/// Wait for `child` to exit, killing it once `timeout` elapses. `Ok(None)` means it was killed.
fn wait_with_timeout(mut child: Child, timeout: Duration) -> std::io::Result<Option<ExitStatus>> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        std::thread::sleep(POLL_STEP);
    }
}

/// Hide all running instances of `app`.
#[must_use]
pub fn hide_app(app: &AppRef) -> StepActionOutcome {
    let Some(bundle_id) = &app.bundle_id else {
        return StepActionOutcome::Skipped(format!("no bundle id to hide {}", app.name));
    };
    let ns_id = NSString::from_str(bundle_id);
    let running = NSRunningApplication::runningApplicationsWithBundleIdentifier(&ns_id);
    if running.is_empty() {
        return StepActionOutcome::ok();
    }
    for inst in running {
        let _ = inst.hide();
    }
    StepActionOutcome::ok()
}

/// Gracefully terminate all running instances of `app`.
#[must_use]
pub fn quit_app(app: &AppRef) -> StepActionOutcome {
    let Some(bundle_id) = &app.bundle_id else {
        return StepActionOutcome::Skipped(format!("no bundle id to quit {}", app.name));
    };
    let ns_id = NSString::from_str(bundle_id);
    let running = NSRunningApplication::runningApplicationsWithBundleIdentifier(&ns_id);
    if running.is_empty() {
        return StepActionOutcome::ok();
    }
    for inst in running {
        let _ = inst.terminate();
    }
    StepActionOutcome::ok()
}
