//! Host Virtual Workspaces controller with atomic crash-recovery journaling.
//!
//! Before parking any window off-screen, [`VirtualWorkspaceController`] atomically
//! writes `hidden_windows.json`. On every agent startup,
//! [`VirtualWorkspaceController::recover_stranded_on_startup`] unconditionally
//! restores any stranded windows back to their original frames so a crash or
//! `kill -9` can never leave windows lost off-screen.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use atomic_write_file::AtomicWriteFile;
use openlogi_workspaces_core::model::{AppRef, Point};
use openlogi_workspaces_core::virtual_ws::{
    HideMethod, HiddenWindowRecord, plan_virtual_switch,
};

use crate::platform::WorkspacePlatform;

/// Manages virtual workspace switching, crash-recovery journaling, and
/// activation-follower suppression.
pub struct VirtualWorkspaceController {
    platform: Arc<dyn WorkspacePlatform>,
    journal_path: PathBuf,
    state: Mutex<VirtualState>,
}

struct VirtualState {
    active_workspace: u32,
    workspace_count: u32,
    method: HideMethod,
    assignments: BTreeMap<u32, u32>,
    hidden: Vec<HiddenWindowRecord>,
    suppress_until_ms: i64,
}

impl VirtualWorkspaceController {
    /// Create a controller persisting its crash-recovery journal under `root_dir`.
    #[must_use]
    pub fn new(platform: Arc<dyn WorkspacePlatform>, root_dir: &Path) -> Self {
        let journal_path = root_dir.join("hidden_windows.json");
        let hidden = load_journal(&journal_path);
        Self {
            platform,
            journal_path,
            state: Mutex::new(VirtualState {
                active_workspace: 1,
                workspace_count: 4,
                method: HideMethod::Mixed,
                assignments: BTreeMap::new(),
                hidden,
                suppress_until_ms: 0,
            }),
        }
    }

    /// Unconditionally restore any windows left parked by a previous crash and
    /// clear the journal. Returns how many windows were recovered.
    pub fn recover_stranded_on_startup(&self) -> usize {
        let stranded = {
            let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            std::mem::take(&mut st.hidden)
        };
        if stranded.is_empty() {
            return 0;
        }
        let count = stranded.len();
        for rec in &stranded {
            let _ = self
                .platform
                .place_window(rec.pid, rec.window_id, rec.original_frame, true);
        }
        let _ = save_journal(&self.journal_path, &[]);
        count
    }

    /// Current 1-based active virtual workspace index.
    #[must_use]
    pub fn active_workspace(&self) -> u32 {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active_workspace
    }

    /// Whether app-activation follower events should currently be suppressed
    /// because a switch just happened.
    #[must_use]
    pub fn is_follower_suppressed(&self, now_ms: i64) -> bool {
        now_ms
            < self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .suppress_until_ms
    }

    /// Switch to `target_ws` (`1..=workspace_count`), atomically flushing the
    /// crash-recovery journal BEFORE moving any window off-screen.
    pub fn switch_to(&self, target_ws: u32, now_ms: i64) -> u32 {
        let live_windows = self.platform.live_windows().unwrap_or_default();
        let (plan, target) = {
            let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let target = target_ws.clamp(1, st.workspace_count.max(1));
            let plan = plan_virtual_switch(
                st.active_workspace,
                target,
                st.method,
                &st.assignments,
                &live_windows,
                &st.hidden,
                Point::new(1439.0, 899.0),
            );
            // Persist journal BEFORE moving windows so kill -9 is always recoverable.
            for rec in &plan.park_windows {
                st.hidden.retain(|h| h.window_id != rec.window_id);
                st.hidden.push(rec.clone());
            }
            for rec in &plan.restore_windows {
                st.hidden.retain(|h| h.window_id != rec.window_id);
            }
            let _ = save_journal(&self.journal_path, &st.hidden);
            st.active_workspace = target;
            st.suppress_until_ms = now_ms.saturating_add(800);
            (plan, target)
        };

        for bid in &plan.hide_apps {
            let _ = self.platform.hide_app(&AppRef::new(Some(bid), bid));
        }
        for rec in &plan.park_windows {
            let parked = openlogi_workspaces_core::model::Rect::new(
                plan.park_point.x,
                plan.park_point.y,
                rec.original_frame.width,
                rec.original_frame.height,
            );
            let _ = self
                .platform
                .place_window(rec.pid, rec.window_id, parked, false);
        }
        for rec in &plan.restore_windows {
            let _ = self
                .platform
                .place_window(rec.pid, rec.window_id, rec.original_frame, true);
        }
        target
    }

    /// Step forward (`+1`) or backward (`-1`) with wrap-around.
    pub fn step(&self, delta: i32, now_ms: i64) -> u32 {
        let (cur, count) = {
            let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            (st.active_workspace, st.workspace_count.max(1))
        };
        let next = if delta >= 0 {
            if cur >= count { 1 } else { cur + 1 }
        } else if cur <= 1 {
            count
        } else {
            cur - 1
        };
        self.switch_to(next, now_ms)
    }
}

fn load_journal(path: &Path) -> Vec<HiddenWindowRecord> {
    fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_journal(path: &Path, records: &[HiddenWindowRecord]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let bytes = serde_json::to_vec_pretty(records).map_err(|e| e.to_string())?;
    let mut file = AtomicWriteFile::options()
        .open(path)
        .map_err(|e| e.to_string())?;
    file.write_all(&bytes).map_err(|e| e.to_string())?;
    file.commit().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use openlogi_workspaces_core::model::{CatalogWindow, DisplayIdentity, DisplaySpaces, Rect};
    use openlogi_workspaces_core::restore::LiveWindow;
    use openlogi_workspaces_core::wire::SkyLightHealth;

    use crate::platform::{PlatformError, StepActionOutcome};

    #[derive(Default)]
    struct RecordingPlatform {
        placed: Mutex<Vec<(u32, Rect)>>,
    }

    impl WorkspacePlatform for RecordingPlatform {
        fn accessibility_granted(&self) -> bool {
            true
        }
        fn skylight_health(&self) -> SkyLightHealth {
            SkyLightHealth::default()
        }
        fn live_stage_manager(&self) -> Option<bool> {
            None
        }
        fn live_displays(&self) -> Result<Vec<DisplayIdentity>, PlatformError> {
            Ok(Vec::new())
        }
        fn display_spaces(&self) -> Result<Vec<DisplaySpaces>, PlatformError> {
            Ok(Vec::new())
        }
        fn window_catalog(&self) -> Result<Vec<CatalogWindow>, PlatformError> {
            Ok(Vec::new())
        }
        fn live_windows(&self) -> Result<Vec<LiveWindow>, PlatformError> {
            Ok(Vec::new())
        }
        fn launch_app(&self, _: &AppRef, _: u32) -> StepActionOutcome {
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
        fn place_window(&self, _: i32, wid: u32, frame: Rect, _: bool) -> StepActionOutcome {
            self.placed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((wid, frame));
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
    fn startup_crash_recovery_restores_stranded_window_and_clears_journal() {
        let dir = tempfile::tempdir().expect("tempdir");
        let orig = Rect::new(120.0, 80.0, 900.0, 700.0);
        save_journal(
            &dir.path().join("hidden_windows.json"),
            &[HiddenWindowRecord {
                window_id: 77,
                pid: 42,
                bundle_id: Some("com.apple.Safari".into()),
                original_frame: orig,
                workspace_index: 2,
            }],
        )
        .expect("seed journal");

        let plat = Arc::new(RecordingPlatform::default());
        let ctrl = VirtualWorkspaceController::new(plat.clone(), dir.path());
        assert_eq!(ctrl.recover_stranded_on_startup(), 1);
        let placed = plat.placed.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(placed.as_slice(), &[(77, orig)]);
        assert!(load_journal(&dir.path().join("hidden_windows.json")).is_empty());
    }
}
