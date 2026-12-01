//! Display identity matching, stable monitor-set keys, and frame remapping
//! across differing resolutions or monitor arrangements.

use std::collections::BTreeMap;

use crate::model::{DisplayIdentity, Rect};
use crate::profile::WindowSnapshot;

/// Result of matching a profile's saved displays onto currently connected displays.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DisplayMapping {
    /// Saved display UUID → matched live display UUID.
    pub saved_to_live: BTreeMap<String, String>,
    /// Saved display UUIDs that had no exact or hardware match and fell back to
    /// the primary display.
    pub fallback_displays: Vec<String>,
}

/// Compute a canonical, order-independent key identifying a set of connected
/// monitors (used by Auto-Profile matching).
#[must_use]
pub fn monitor_set_key(displays: &[DisplayIdentity]) -> String {
    let mut keys: Vec<String> = displays
        .iter()
        .map(|d| {
            if d.uuid.is_empty() {
                format!("{}:{}:{}", d.vendor_id, d.model_id, d.serial)
            } else {
                d.uuid.to_ascii_uppercase()
            }
        })
        .collect();
    keys.sort();
    keys.dedup();
    keys.join("+")
}

/// Match `saved` displays onto `live` displays in priority order:
/// 1. Exact UUID match (case-insensitive)
/// 2. Hardware identity (`vendor_id`, `model_id`, `serial` when non-zero)
/// 3. Built-in panel match
/// 4. Primary (`is_main`) display match
/// 5. Primary live display fallback
#[must_use]
pub fn match_displays(saved: &[DisplayIdentity], live: &[DisplayIdentity]) -> DisplayMapping {
    let mut mapping = DisplayMapping::default();
    if live.is_empty() {
        return mapping;
    }
    let primary = live.iter().find(|d| d.is_main).unwrap_or(&live[0]);

    for s in saved {
        let matched = live
            .iter()
            .find(|l| !s.uuid.is_empty() && l.uuid.eq_ignore_ascii_case(&s.uuid))
            .or_else(|| {
                (s.vendor_id != 0 && s.model_id != 0).then(|| {
                    live.iter().find(|l| {
                        l.vendor_id == s.vendor_id
                            && l.model_id == s.model_id
                            && (s.serial == 0 || l.serial == s.serial)
                    })
                })?
            })
            .or_else(|| s.is_built_in.then(|| live.iter().find(|l| l.is_built_in))?)
            .or_else(|| s.is_main.then_some(primary));

        if let Some(target) = matched {
            mapping
                .saved_to_live
                .insert(s.uuid.clone(), target.uuid.clone());
        } else {
            mapping
                .saved_to_live
                .insert(s.uuid.clone(), primary.uuid.clone());
            mapping.fallback_displays.push(s.uuid.clone());
        }
    }
    mapping
}

/// Project `snapshot`'s saved frame onto `target_display`.
///
/// If `saved_display` had the same `visible_frame` within 1pt, the exact saved
/// frame is preserved; otherwise `snapshot.relative_frame` is projected onto
/// `target_display.visible_frame` and clamped inside it.
#[must_use]
pub fn remap_frame(
    snapshot: &WindowSnapshot,
    saved_display: Option<&DisplayIdentity>,
    target_display: &DisplayIdentity,
) -> Rect {
    let vis = target_display.visible_frame;
    if let Some(saved) = saved_display
        && rects_close(saved.visible_frame, vis, 1.0)
    {
        return clamp_to_visible(snapshot.frame, vis);
    }

    let rel = snapshot.relative_frame;
    let width = (rel.width.clamp(0.05, 1.0) * vis.width)
        .max(120.0)
        .min(vis.width);
    let height = (rel.height.clamp(0.05, 1.0) * vis.height)
        .max(80.0)
        .min(vis.height);
    let x = vis.x + rel.x.clamp(0.0, 1.0) * vis.width;
    let y = vis.y + rel.y.clamp(0.0, 1.0) * vis.height;
    clamp_to_visible(Rect::new(x, y, width, height), vis)
}

fn rects_close(a: Rect, b: Rect, tol: f64) -> bool {
    (a.x - b.x).abs() <= tol
        && (a.y - b.y).abs() <= tol
        && (a.width - b.width).abs() <= tol
        && (a.height - b.height).abs() <= tol
}

fn clamp_to_visible(frame: Rect, vis: Rect) -> Rect {
    let width = frame.width.min(vis.width).max(1.0);
    let height = frame.height.min(vis.height).max(1.0);
    let max_x = (vis.max_x() - width).max(vis.x);
    let max_y = (vis.max_y() - height).max(vis.y);
    let x = frame.x.clamp(vis.x, max_x);
    let y = frame.y.clamp(vis.y, max_y);
    Rect::new(x, y, width, height)
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::{match_displays, monitor_set_key, remap_frame};
    use crate::model::{AppRef, DisplayIdentity, Rect, SpacePlacement};
    use crate::profile::{TitleMatch, WindowOrigin, WindowSnapshot};

    fn display(uuid: &str, w: f64, h: f64, is_main: bool) -> DisplayIdentity {
        DisplayIdentity {
            uuid: uuid.into(),
            name: uuid.into(),
            vendor_id: 1,
            model_id: 2,
            serial: 0,
            frame: Rect::new(0.0, 0.0, w, h),
            visible_frame: Rect::new(0.0, 25.0, w, h - 25.0),
            is_main,
            is_built_in: is_main,
            scale: 2.0,
        }
    }

    #[test]
    fn monitor_set_key_is_order_independent() {
        let a = display("BBB", 2560.0, 1440.0, false);
        let b = display("AAA", 1440.0, 900.0, true);
        assert_eq!(monitor_set_key(&[a.clone(), b.clone()]), "AAA+BBB");
        assert_eq!(monitor_set_key(&[b, a]), "AAA+BBB");
    }

    #[test]
    fn remap_frame_scales_via_relative_frame_on_resolution_change() {
        let saved_d = display("D1", 1440.0, 900.0, true);
        let live_d = display("D1", 2560.0, 1440.0, true);
        let win = WindowSnapshot {
            id: Uuid::from_u128(1),
            app: AppRef::new(Some("com.apple.Safari"), "Safari"),
            title: None,
            title_match: TitleMatch::Any,
            document_path: None,
            index_in_app: 0,
            display_uuid: "D1".into(),
            frame: Rect::new(0.0, 25.0, 720.0, 875.0),
            relative_frame: Rect::new(0.0, 0.0, 0.5, 1.0),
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
        };
        let mapped = remap_frame(&win, Some(&saved_d), &live_d);
        assert!((mapped.width - 1280.0).abs() < 1.0);
        assert!((mapped.height - 1415.0).abs() < 1.0);
        assert_eq!(
            match_displays(&[saved_d], &[live_d])
                .fallback_displays
                .len(),
            0
        );
    }
}
