//! macOS native backend for [`crate::platform::WorkspacePlatform`].
//!
//! All private SkyLight and ApplicationServices symbols are resolved through
//! [`openlogi_inject::macos_platform`] so the workspace shares a single `dlopen`
//! handle and `_AXUIElementGetWindow` resolver. Window titles are read
//! exclusively through `AXUIElement` — `kCGWindowName` is never accessed.

pub mod app_launcher;
pub mod ax;
pub mod displays;
pub mod mission_control;
pub mod skylight;
pub mod stage_manager;

use std::collections::{BTreeMap, HashMap, HashSet};

use openlogi_workspaces_core::model::{
    AppRef, CatalogWindow, DisplayIdentity, DisplaySpaces, Point, Rect, SpaceKind,
};
use openlogi_workspaces_core::profile::WindowResizeLimits;
use openlogi_workspaces_core::restore::LiveWindow;
use openlogi_workspaces_core::shortcut::Location;
use openlogi_workspaces_core::stage_manager::{
    StageGeometry, StripEdge, annotate_live_windows, is_strip_thumbnail_shape,
};
use openlogi_workspaces_core::wire::SkyLightHealth;

use crate::platform::{PlatformError, StepActionOutcome, WorkspacePlatform};

/// Production macOS implementation of [`WorkspacePlatform`].
#[derive(Clone, Copy, Debug, Default)]
pub struct MacOsWorkspacePlatform;

impl WorkspacePlatform for MacOsWorkspacePlatform {
    fn accessibility_granted(&self) -> bool {
        ax::accessibility_granted()
    }

    fn skylight_health(&self) -> SkyLightHealth {
        skylight::probe_health()
    }

    fn live_stage_manager(&self) -> Option<bool> {
        stage_manager::is_enabled()
    }

    fn stage_geometry(&self, displays: &[DisplayIdentity]) -> Vec<StageGeometry> {
        stage_manager::stage_geometry_for_displays(displays)
    }

    fn live_displays(&self) -> Result<Vec<DisplayIdentity>, PlatformError> {
        displays::live_displays()
    }

    fn display_spaces(&self) -> Result<Vec<DisplaySpaces>, PlatformError> {
        skylight::read_display_spaces()
    }

    fn window_catalog(&self) -> Result<Vec<CatalogWindow>, PlatformError> {
        skylight::window_catalog()
    }

    fn live_windows(&self) -> Result<Vec<LiveWindow>, PlatformError> {
        if !ax::accessibility_granted() {
            return Err(PlatformError::PermissionDenied);
        }
        let catalog = skylight::window_catalog()?;
        let window_ids: Vec<u32> = catalog.iter().map(|w| w.window_id).collect();
        let spaces_by_wid = skylight::spaces_for_windows(&window_ids);
        if spaces_by_wid.is_none() {
            tracing::warn!(
                "SkyLight Space lookup unavailable; keeping off-Space windows in the live scan"
            );
        }
        let displays = displays::live_displays().unwrap_or_default();
        let stage_geoms = stage_manager::stage_geometry_for_displays(&displays);
        let sm_on = stage_geoms.iter().any(|s| s.enabled);
        let strip_edge = stage_geoms
            .first()
            .map_or(StripEdge::Left, |s| s.strip_edge);
        // AX cannot read `AXFullScreen` for a window parked on a full-screen Space
        // that is not showing, so the Space's own kind is the second witness.
        let full_screen_spaces = skylight::read_display_spaces()
            .map(|spaces| full_screen_space_ids(&spaces))
            .unwrap_or_default();

        // Group catalog windows by PID so each app is scanned once via AX.
        let mut by_pid: BTreeMap<i32, Vec<&CatalogWindow>> = BTreeMap::new();
        for w in &catalog {
            by_pid.entry(w.pid).or_default().push(w);
        }

        let mut out = Vec::new();
        for (pid, cat_wins) in by_pid {
            // Only capture regular user-facing apps (matches Windows Manager's WorkspaceScanner).
            if !app_launcher::is_regular_app(pid) {
                continue;
            }
            let Some(app_ref) = app_launcher::app_ref_for_pid(pid) else {
                continue;
            };
            if is_excluded_system_app(&app_ref) {
                continue;
            }
            let is_app_hidden = app_launcher::is_app_hidden(pid);
            let ax_wins = ax::scan_app_windows(pid);
            let ax_by_wid: HashMap<u32, ax::AxWindowInfo> = ax_wins
                .into_iter()
                .filter_map(|info| info.window_id.map(|wid| (wid, info)))
                .collect();

            let mut idx_in_app = 0u32;
            for cw in cat_wins {
                let ax_info = ax_by_wid.get(&cw.window_id);
                let is_minimized = ax_info.is_some_and(|i| i.is_minimized);
                // Under Stage Manager, Q4 showed offscreen strip thumbnails keep the real window ID
                // with shrunk catalog bounds (59..83 x 72..100 pt) while AX recovers the real frame.
                let is_strip_thumb = sm_on
                    && !cw.on_screen
                    && displays
                        .iter()
                        .any(|d| is_strip_thumbnail_shape(cw.frame, d, strip_edge));
                let frame = ax_info.and_then(|i| i.frame).unwrap_or(cw.frame);
                let space_ids = spaces_by_wid
                    .as_ref()
                    .and_then(|map| map.get(&cw.window_id))
                    .cloned()
                    .unwrap_or_default();

                // Drop tiny helper/overlay windows (< 100pt on either axis) unless recognized as
                // a Stage Manager strip thumbnail, and drop off-Space phantoms that aren't minimized.
                if frame.width.min(frame.height) < 100.0 && !is_strip_thumb {
                    continue;
                }
                // Only filter phantoms when the Space lookup actually answered.
                if spaces_by_wid.is_some() && space_ids.is_empty() && !is_minimized {
                    continue;
                }
                // Drop non-standard AX subroles (sheets, popovers, tooltips) when AX reports them.
                if let Some(info) = ax_info
                    && let Some(subrole) = info.subrole.as_deref()
                    && subrole != "AXStandardWindow"
                {
                    continue;
                }

                let display_uuid = Some(displays::display_uuid_for_frame(&displays, frame));
                let is_full_screen = ax_info.is_some_and(|i| i.is_full_screen)
                    || on_full_screen_space(&space_ids, &full_screen_spaces);
                let title = ax_info.map(|i| i.title.clone()).filter(|t| !t.is_empty());
                out.push(LiveWindow {
                    window_id: cw.window_id,
                    pid,
                    app: app_ref.clone(),
                    title,
                    document_path: ax_info.and_then(|i| i.document_path.clone()),
                    index_in_app: idx_in_app,
                    frame,
                    space_ids,
                    display_uuid,
                    is_minimized,
                    is_full_screen,
                    is_on_screen: cw.on_screen,
                    is_app_hidden,
                    is_strip_thumbnail: is_strip_thumb,
                    is_in_stage_strip: false,
                    stage: None,
                    server_bounds: Some(cw.frame),
                });
                idx_in_app += 1;
            }
        }
        annotate_live_windows(&mut out, &displays, &stage_geoms);
        Ok(out)
    }

    fn launch_app(&self, app: &AppRef, min_windows: u32) -> StepActionOutcome {
        app_launcher::launch_app(app, min_windows)
    }

    fn hide_app(&self, app: &AppRef) -> StepActionOutcome {
        app_launcher::hide_app(app)
    }

    fn quit_app(&self, app: &AppRef) -> StepActionOutcome {
        app_launcher::quit_app(app)
    }

    fn move_window_to_space(&self, window_id: u32, target_space_id: u64) -> StepActionOutcome {
        skylight::move_window_to_space(window_id, target_space_id)
    }

    fn place_window(
        &self,
        pid: i32,
        window_id: u32,
        target_frame: Rect,
        unminimize: bool,
    ) -> StepActionOutcome {
        ax::place_window(pid, window_id, target_frame, unminimize)
    }

    fn set_full_screen(&self, pid: i32, window_id: u32, full_screen: bool) -> StepActionOutcome {
        ax::set_full_screen(pid, window_id, full_screen)
    }

    fn raise_window(&self, pid: i32, window_id: u32) -> StepActionOutcome {
        ax::raise_window(pid, window_id)
    }

    fn read_window_frame(&self, pid: i32, window_id: u32) -> Option<Rect> {
        ax::read_window_frame(pid, window_id)
    }

    fn add_desktops(&self, display_identifier: &str, count: u8) -> StepActionOutcome {
        mission_control::add_desktops(display_identifier, count)
    }

    fn activate_and_place_window(
        &self,
        pid: i32,
        window_id: u32,
        target_frame: Rect,
        unminimize: bool,
    ) -> StepActionOutcome {
        ax::activate_and_place_window(pid, window_id, target_frame, unminimize)
    }

    fn pointer_location(&self) -> Option<Point> {
        ax::pointer_location()
    }

    fn window_at_position(&self, x: f64, y: f64) -> Option<(i32, u32)> {
        ax::window_at_position(x, y)
    }

    fn read_resize_limits(&self, pid: i32, window_id: u32) -> Option<WindowResizeLimits> {
        ax::read_resize_limits(pid, window_id)
    }

    fn open_location(&self, app: Option<&AppRef>, location: &Location) -> StepActionOutcome {
        app_launcher::open_location(app, location)
    }
}

fn is_excluded_system_app(app: &AppRef) -> bool {
    let lower_name = app.name.to_ascii_lowercase();
    if matches!(
        lower_name.as_str(),
        "dock"
            | "window server"
            | "control center"
            | "systemuiserver"
            | "notification center"
            | "windowmanager"
            | "openlogi"
            | "openlogi dev"
            | "openlogi-desktop"
    ) {
        return true;
    }
    app.bundle_id.as_deref().is_some_and(|bid| {
        let lower = bid.to_ascii_lowercase();
        lower.starts_with("org.openlogi.")
            || matches!(
                lower.as_str(),
                "com.apple.dock"
                    | "com.apple.controlcenter"
                    | "com.apple.systemuiserver"
                    | "com.apple.notificationcenterui"
                    | "com.apple.windowmanager"
                    | "dev.windowsmanager.windowsmanager"
            )
    })
}

/// IDs of every full-screen (or Split View) Space across all displays.
fn full_screen_space_ids(spaces: &[DisplaySpaces]) -> HashSet<u64> {
    spaces
        .iter()
        .flat_map(|display| display.spaces.iter())
        .filter(|space| space.kind == SpaceKind::Fullscreen)
        .map(|space| space.id)
        .collect()
}

/// Whether a window lives on one of the full-screen Spaces.
fn on_full_screen_space(window_spaces: &[u64], full_screen_spaces: &HashSet<u64>) -> bool {
    window_spaces
        .iter()
        .any(|id| full_screen_spaces.contains(id))
}

#[cfg(test)]
mod full_screen_tests {
    use openlogi_workspaces_core::model::{DisplaySpaces, SpaceInfo, SpaceKind};

    use super::{full_screen_space_ids, on_full_screen_space};

    fn space(id: u64, kind: SpaceKind) -> SpaceInfo {
        SpaceInfo {
            id,
            uuid: String::new(),
            kind,
            index: 0,
            is_current: false,
            full_screen_owner_pid: None,
            full_screen_window_ids: Vec::new(),
            owner_app_names: Vec::new(),
        }
    }

    #[test]
    fn a_window_on_a_full_screen_space_counts_as_full_screen() {
        let spaces = [DisplaySpaces {
            display_identifier: "D1".into(),
            display_name: None,
            current_space_id: 9,
            spaces: vec![
                space(9, SpaceKind::Desktop),
                space(46, SpaceKind::Fullscreen),
            ],
        }];
        let full = full_screen_space_ids(&spaces);
        assert!(on_full_screen_space(&[46], &full));
        assert!(!on_full_screen_space(&[9], &full));
        assert!(!on_full_screen_space(&[], &full));
    }
}
