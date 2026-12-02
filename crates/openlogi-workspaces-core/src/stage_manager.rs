//! Stage Manager detection, strip-thumbnail classification, vertical clustering,
//! and strip-lane grouping (pure, `wasm32`-portable).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::model::{DisplayIdentity, Rect};
use crate::profile::{SavedStage, WindowSnapshot};
use crate::restore::LiveWindow;

/// Display edge where the Stage Manager thumbnail strip appears when enabled and visible.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StripEdge {
    /// Strip renders along the left edge (default when Dock is on bottom or right).
    #[default]
    Left,
    /// Strip renders along the right edge (e.g. when Dock is pinned to the left edge).
    Right,
}

/// Per-display Stage Manager state and reserved strip geometry.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StageGeometry {
    /// Persistent display UUID.
    pub display_uuid: String,
    /// Whether Stage Manager is globally enabled on this macOS session.
    pub enabled: bool,
    /// Edge occupied by the Stage Manager strip on this display.
    pub strip_edge: StripEdge,
    /// Whether the strip is currently visible rather than auto-hidden.
    pub strip_visible: bool,
    /// Width in points reserved for the strip when visible.
    pub inset_pt: f64,
}

/// One window inside a collapsed Stage Manager strip group.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageStripItem {
    /// Live window server ID (or synthetic index for saved snapshots).
    pub window_id: u32,
    /// Owning application name.
    pub app_name: String,
    /// Optional bundle identifier.
    pub bundle_id: Option<String>,
    /// Optional window title.
    pub title: Option<String>,
}

/// One clustered group of thumbnails along a display's Stage Manager strip.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageStripGroup {
    /// 1-based strip group number (or captured `SavedStage::group`).
    pub group: u32,
    /// Display UUID hosting this strip group.
    pub display_uuid: String,
    /// Member windows belonging to this stage group.
    pub items: Vec<StageStripItem>,
}

/// Maximum thumbnail edge length (pt) observed in Stage Manager strips.
const MAX_THUMBNAIL_DIM_PT: f64 = 200.0;
/// Maximum fraction of monitor area occupied by a strip thumbnail (`< 3%`).
const MAX_THUMBNAIL_AREA_FRAC: f64 = 0.03;
/// Horizontal proximity tolerance around a display strip edge (accounts for multi-monitor gaps).
const STRIP_EDGE_OUTSIDE_PT: f64 = 150.0;
const STRIP_EDGE_INSIDE_PT: f64 = 120.0;
/// Vertical gap (pt) under which stacked strip thumbnails cluster into one stage group.
const CLUSTER_VERTICAL_GAP_PT: f64 = 10.0;

/// Returns `true` when window-server `bounds` match a Stage Manager thumbnail on `display`'s `edge`.
#[must_use]
pub fn is_strip_thumbnail_shape(bounds: Rect, display: &DisplayIdentity, edge: StripEdge) -> bool {
    if bounds.width <= 0.0
        || bounds.height <= 0.0
        || bounds.width > MAX_THUMBNAIL_DIM_PT
        || bounds.height > MAX_THUMBNAIL_DIM_PT
    {
        return false;
    }
    let disp_area = (display.frame.width * display.frame.height).max(1.0);
    if (bounds.width * bounds.height) >= MAX_THUMBNAIL_AREA_FRAC * disp_area {
        return false;
    }
    // Vertically aligned with this display.
    let v_overlap = bounds.max_y().min(display.frame.max_y()) - bounds.y.max(display.frame.y);
    if v_overlap <= 0.0 {
        return false;
    }
    match edge {
        StripEdge::Left => {
            bounds.x >= display.frame.x - STRIP_EDGE_OUTSIDE_PT
                && bounds.max_x() <= display.frame.x + STRIP_EDGE_INSIDE_PT
        }
        StripEdge::Right => {
            bounds.max_x() <= display.frame.max_x() + STRIP_EDGE_OUTSIDE_PT
                && bounds.x >= display.frame.max_x() - STRIP_EDGE_INSIDE_PT
        }
    }
}

/// Returns `true` when `bounds` overlaps less than 10% with `display.frame` (parked offscreen).
#[must_use]
pub fn is_parked_offscreen(bounds: Rect, display: &DisplayIdentity) -> bool {
    let area = bounds.width.max(0.0) * bounds.height.max(0.0);
    if area <= 0.0 {
        return false;
    }
    let overlap_w =
        (bounds.max_x().min(display.frame.max_x()) - bounds.x.max(display.frame.x)).max(0.0);
    let overlap_h =
        (bounds.max_y().min(display.frame.max_y()) - bounds.y.max(display.frame.y)).max(0.0);
    (overlap_w * overlap_h) < 0.10 * area
}

/// Group vertical thumbnail rects (within a `CLUSTER_VERTICAL_GAP_PT` gap) into clusters of `window_id`s.
#[must_use]
pub fn cluster_thumbnails(items: &[(u32, Rect)]) -> Vec<Vec<u32>> {
    if items.is_empty() {
        return Vec::new();
    }
    let mut sorted: Vec<(u32, Rect)> = items.to_vec();
    sorted.sort_by(|a, b| a.1.y.total_cmp(&b.1.y).then_with(|| a.0.cmp(&b.0)));

    let mut groups: Vec<Vec<u32>> = Vec::new();
    let mut cur_group = vec![sorted[0].0];
    let mut cur_max_y = sorted[0].1.max_y();

    for &(wid, rect) in &sorted[1..] {
        if rect.y <= cur_max_y + CLUSTER_VERTICAL_GAP_PT {
            cur_group.push(wid);
            cur_max_y = cur_max_y.max(rect.max_y());
        } else {
            groups.push(cur_group);
            cur_group = vec![wid];
            cur_max_y = rect.max_y();
        }
    }
    groups.push(cur_group);
    groups
}

/// Annotate [`LiveWindow`] entries with Stage Manager strip vs active stage metadata.
pub fn annotate_live_windows(
    windows: &mut [LiveWindow],
    displays: &[DisplayIdentity],
    stages: &[StageGeometry],
) {
    let any_enabled = stages.iter().any(|s| s.enabled);
    if !any_enabled {
        for w in windows {
            w.is_strip_thumbnail = false;
            w.is_in_stage_strip = false;
            w.stage = None;
        }
        return;
    }

    let mut strip_thumbs_by_disp: BTreeMap<String, Vec<(u32, Rect)>> = BTreeMap::new();
    let mut parked_ids_by_disp: BTreeMap<String, Vec<u32>> = BTreeMap::new();

    for w in windows.iter_mut() {
        if w.is_app_hidden || w.is_minimized || w.is_full_screen {
            w.is_strip_thumbnail = false;
            w.is_in_stage_strip = false;
            w.stage = None;
            continue;
        }
        let srv = w.server_bounds.unwrap_or(w.frame);
        let stage_for = w.display_uuid.as_deref().and_then(|du| {
            stages
                .iter()
                .find(|s| s.display_uuid.eq_ignore_ascii_case(du))
        });
        let edge = stage_for.map_or(StripEdge::Left, |s| s.strip_edge);
        let disp = w
            .display_uuid
            .as_deref()
            .and_then(|du| displays.iter().find(|d| d.uuid.eq_ignore_ascii_case(du)))
            .or_else(|| displays.first());

        let thumb_hit = disp.is_some_and(|d| is_strip_thumbnail_shape(srv, d, edge));
        let parked_hit = !w.is_on_screen && disp.is_some_and(|d| is_parked_offscreen(srv, d));

        if !w.is_on_screen && (w.is_strip_thumbnail || thumb_hit || parked_hit) {
            w.is_strip_thumbnail = w.is_strip_thumbnail || thumb_hit;
            w.is_in_stage_strip = true;
            let disp_key = w.display_uuid.clone().unwrap_or_default();
            if thumb_hit || w.is_strip_thumbnail {
                strip_thumbs_by_disp
                    .entry(disp_key)
                    .or_default()
                    .push((w.window_id, srv));
            } else {
                parked_ids_by_disp
                    .entry(disp_key)
                    .or_default()
                    .push(w.window_id);
            }
        } else {
            w.is_strip_thumbnail = false;
            w.is_in_stage_strip = false;
            w.stage = Some(SavedStage {
                group: 0,
                is_active: true,
                is_heuristic: false,
            });
        }
    }

    // Assign cluster group IDs `1..` per display.
    let mut group_for_wid: BTreeMap<u32, u32> = BTreeMap::new();
    for (disp_key, items) in strip_thumbs_by_disp {
        let clusters = cluster_thumbnails(&items);
        let mut next_group = 1_u32;
        for cluster in clusters {
            for wid in cluster {
                group_for_wid.insert(wid, next_group);
            }
            next_group += 1;
        }
        if let Some(parked) = parked_ids_by_disp.remove(&disp_key) {
            for (group, wid) in (next_group..).zip(parked) {
                group_for_wid.insert(wid, group);
            }
        }
    }
    for (_, parked) in parked_ids_by_disp {
        for (group, wid) in (1_u32..).zip(parked) {
            group_for_wid.insert(wid, group);
        }
    }

    for w in windows.iter_mut() {
        if w.is_in_stage_strip
            && let Some(&group) = group_for_wid.get(&w.window_id)
        {
            w.stage = Some(SavedStage {
                group,
                is_active: false,
                is_heuristic: true,
            });
        }
    }
}

/// Group saved [`WindowSnapshot`]s sitting in `display_uuid`'s Stage Manager strip by `group`.
#[must_use]
pub fn build_stage_strip_groups(
    windows: &[WindowSnapshot],
    display_uuid: &str,
) -> Vec<StageStripGroup> {
    let mut by_group: BTreeMap<u32, Vec<StageStripItem>> = BTreeMap::new();
    for (idx, w) in windows.iter().enumerate() {
        if !w.display_uuid.eq_ignore_ascii_case(display_uuid) {
            continue;
        }
        let Some(stage) = w.stage else {
            continue;
        };
        if stage.is_active {
            continue;
        }
        by_group
            .entry(stage.group.max(1))
            .or_default()
            .push(StageStripItem {
                window_id: u32::try_from(idx + 1).unwrap_or(u32::MAX),
                app_name: w.app.name.clone(),
                bundle_id: w.app.bundle_id.clone(),
                title: w.title.clone(),
            });
    }
    by_group
        .into_iter()
        .map(|(group, items)| StageStripGroup {
            group,
            display_uuid: display_uuid.to_owned(),
            items,
        })
        .collect()
}

/// Group live [`LiveWindow`]s sitting in `display_uuid`'s Stage Manager strip by `group`.
#[must_use]
pub fn build_live_stage_strip_groups(
    windows: &[LiveWindow],
    display_uuid: &str,
) -> Vec<StageStripGroup> {
    let mut by_group: BTreeMap<u32, Vec<StageStripItem>> = BTreeMap::new();
    for w in windows {
        if w.display_uuid
            .as_deref()
            .is_none_or(|d| !d.eq_ignore_ascii_case(display_uuid))
        {
            continue;
        }
        if !w.is_in_stage_strip {
            continue;
        }
        let group = w.stage.map_or(1, |s| s.group.max(1));
        by_group.entry(group).or_default().push(StageStripItem {
            window_id: w.window_id,
            app_name: w.app.name.clone(),
            bundle_id: w.app.bundle_id.clone(),
            title: w.title.clone(),
        });
    }
    by_group
        .into_iter()
        .map(|(group, items)| StageStripGroup {
            group,
            display_uuid: display_uuid.to_owned(),
            items,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AppRef;
    use crate::placement::usable_frame;

    fn disp(uuid: &str, x: f64, w: f64, h: f64) -> DisplayIdentity {
        DisplayIdentity {
            uuid: uuid.to_owned(),
            name: uuid.to_owned(),
            vendor_id: 0,
            model_id: 0,
            serial: 0,
            frame: Rect::new(x, 0.0, w, h),
            visible_frame: Rect::new(x, 25.0, w, h - 25.0),
            is_main: x == 0.0,
            is_built_in: true,
            scale: 2.0,
        }
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "test fixture: each flag is one LiveWindow field under test"
    )]
    fn live(wid: u32, on_screen: bool, srv: Rect, hidden: bool, min: bool, fs: bool) -> LiveWindow {
        LiveWindow {
            window_id: wid,
            pid: i32::try_from(wid * 10).unwrap_or(100),
            app: AppRef::new(Some("com.apple.TextEdit"), "TextEdit"),
            title: Some(format!("Win {wid}")),
            document_path: None,
            index_in_app: 0,
            frame: Rect::new(250.0, 105.0, 600.0, 500.0),
            space_ids: vec![9],
            display_uuid: Some("MAIN".to_owned()),
            is_minimized: min,
            is_full_screen: fs,
            is_on_screen: on_screen,
            is_app_hidden: hidden,
            is_strip_thumbnail: false,
            is_in_stage_strip: false,
            stage: None,
            server_bounds: Some(srv),
        }
    }

    #[test]
    fn thumbnail_classification_works_on_left_and_right_strip_edges() {
        let main = disp("MAIN", 0.0, 1512.0, 918.0);
        // Probe Q4 measurements: 79x97 at x=16, y=459.
        assert!(is_strip_thumbnail_shape(
            Rect::new(16.0, 459.0, 79.0, 97.0),
            &main,
            StripEdge::Left
        ));
        assert!(!is_strip_thumbnail_shape(
            Rect::new(250.0, 105.0, 600.0, 500.0),
            &main,
            StripEdge::Left
        ));
        assert!(is_strip_thumbnail_shape(
            Rect::new(1417.0, 300.0, 79.0, 97.0),
            &main,
            StripEdge::Right
        ));
    }

    #[test]
    fn cluster_thumbnails_merges_within_10pt_and_splits_separate_stages() {
        let items = vec![
            (1, Rect::new(16.0, 100.0, 75.0, 80.0)),
            (2, Rect::new(16.0, 185.0, 75.0, 80.0)), // gap = 5 pt -> same group
            (3, Rect::new(16.0, 300.0, 75.0, 80.0)), // gap = 35 pt -> next group
        ];
        assert_eq!(cluster_thumbnails(&items), vec![vec![1, 2], vec![3]]);
    }

    #[test]
    fn annotate_excludes_hidden_minimized_fullscreen_and_usable_frame_respects_both_edges() {
        let main = disp("MAIN", 0.0, 1512.0, 918.0);
        let stage_left = StageGeometry {
            display_uuid: "MAIN".to_owned(),
            enabled: true,
            strip_edge: StripEdge::Left,
            strip_visible: true,
            inset_pt: 112.0,
        };
        let stage_right = StageGeometry {
            strip_edge: StripEdge::Right,
            ..stage_left.clone()
        };
        assert!((usable_frame(&main, Some(&stage_left)).x - 112.0).abs() < 0.01);
        assert!((usable_frame(&main, Some(&stage_right)).width - 1400.0).abs() < 0.01);

        let mut wins = vec![
            live(
                1,
                true,
                Rect::new(200.0, 100.0, 700.0, 500.0),
                false,
                false,
                false,
            ),
            live(
                2,
                false,
                Rect::new(16.0, 459.0, 79.0, 97.0),
                false,
                false,
                false,
            ),
            live(
                3,
                false,
                Rect::new(16.0, 100.0, 79.0, 97.0),
                true,
                false,
                false,
            ), // hidden
            live(
                4,
                false,
                Rect::new(16.0, 220.0, 79.0, 97.0),
                false,
                true,
                false,
            ), // minimized
            live(
                5,
                true,
                Rect::new(0.0, 0.0, 1512.0, 918.0),
                false,
                false,
                true,
            ), // fullscreen
        ];
        annotate_live_windows(&mut wins, &[main], &[stage_left]);
        assert!(wins[0].stage.unwrap().is_active);
        assert!(wins[1].is_in_stage_strip);
        assert_eq!(wins[1].stage.unwrap().group, 1);
        assert_eq!(wins[2].stage, None);
        assert_eq!(wins[3].stage, None);
        assert_eq!(wins[4].stage, None);
    }
}
