//! macOS application inspection, launching, hiding, and quitting via `NSRunningApplication`.

use std::process::Command;
use std::time::{Duration, Instant};

use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication};
use objc2_foundation::NSString;
use openlogi_workspaces_core::model::AppRef;

use crate::platform::StepActionOutcome;

/// Returns `true` when `pid` is a regular user-facing application (not a
/// background helper, menu-bar agent, AutoFill service, or system daemon).
#[must_use]
pub fn is_regular_app(pid: i32) -> bool {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
        .is_some_and(|app| app.activationPolicy() == NSApplicationActivationPolicy::Regular)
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

/// Launch `app` (via `open -b` / `open -a`) and wait up to 5 s for it to appear.
#[must_use]
pub fn launch_app(app: &AppRef, _min_windows: u32) -> StepActionOutcome {
    let mut cmd = Command::new("/usr/bin/open");
    if let Some(bundle_id) = &app.bundle_id {
        cmd.arg("-b").arg(bundle_id);
    } else if let Some(path) = &app.path {
        cmd.arg(path);
    } else {
        cmd.arg("-a").arg(&app.name);
    }

    match cmd.status() {
        Ok(status) if status.success() => {
            if let Some(bundle_id) = &app.bundle_id {
                let deadline = Instant::now() + Duration::from_secs(5);
                let ns_id = NSString::from_str(bundle_id);
                while Instant::now() < deadline {
                    let running =
                        NSRunningApplication::runningApplicationsWithBundleIdentifier(&ns_id);
                    if !running.is_empty() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(120));
                }
            }
            StepActionOutcome::ok()
        }
        Ok(status) => {
            StepActionOutcome::Failed(format!("open exited with status {status} for {}", app.name))
        }
        Err(e) => StepActionOutcome::Failed(format!("failed to launch {}: {e}", app.name)),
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
