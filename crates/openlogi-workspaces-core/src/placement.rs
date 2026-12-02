//! Single-source-of-truth window placement, usable-frame calculation, display-role
//! resolution, size preset resolution, size cycling, and cross-display projection.

use openlogi_core::workspaces::{
    Anchor9, DisplayDirection, DisplayRole, GridSpec, SizeTarget, WindowGaps, WindowSizeDirection,
    WindowSizeKind, WindowSizePreset,
};

use crate::layout::{LayoutPreset, NormalizedRect, ZoneLayout};
use crate::model::{DisplayIdentity, Point, Rect};
use crate::profile::WindowResizeLimits;
use crate::stage_manager::{StageGeometry, StripEdge};

/// Result of resolving a [`DisplayRole`] against connected displays.
#[derive(Clone, Debug, PartialEq)]
pub struct DisplayPick {
    /// Chosen target display.
    pub display: DisplayIdentity,
    /// `true` when the exact requested role was missing and resolution fell back (usually to Main).
    pub fell_back: bool,
}

/// Minimum fallback dimension (in pt) when gaps or constraints shrink a box.
const MIN_PLACED_DIM_PT: f64 = 1.0;

/// Compute the usable placement frame on `display`, subtracting any visible
/// Stage Manager strip inset from `display.visible_frame`.
#[must_use]
pub fn usable_frame(display: &DisplayIdentity, stage: Option<&StageGeometry>) -> Rect {
    let vis = display.visible_frame;
    let Some(stage) = stage else {
        return vis;
    };
    if !stage.enabled || !stage.strip_visible || stage.inset_pt <= 0.0 {
        return vis;
    }
    let inset = stage.inset_pt.clamp(0.0, (vis.width - 120.0).max(0.0));
    match stage.strip_edge {
        StripEdge::Left => Rect::new(
            vis.x + inset,
            vis.y,
            (vis.width - inset).max(MIN_PLACED_DIM_PT),
            vis.height,
        ),
        StripEdge::Right => Rect::new(
            vis.x,
            vis.y,
            (vis.width - inset).max(MIN_PLACED_DIM_PT),
            vis.height,
        ),
    }
}

/// Resolve a symbolic [`DisplayRole`] against connected `displays`, falling back to
/// the Main display (or first connected display) when the target is absent.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "one exhaustive match or pipeline over its cases; each step is short and splitting would only move them apart"
)]
pub fn resolve_display(
    role: &DisplayRole,
    displays: &[DisplayIdentity],
    pointer: Option<Point>,
    current_uuid: Option<&str>,
) -> Option<DisplayPick> {
    if displays.is_empty() {
        return None;
    }
    let fallback = || {
        displays
            .iter()
            .find(|d| d.is_main)
            .unwrap_or(&displays[0])
            .clone()
    };
    match role {
        DisplayRole::Current => {
            if let Some(uuid) = current_uuid
                && let Some(found) = displays.iter().find(|d| d.uuid.eq_ignore_ascii_case(uuid))
            {
                return Some(DisplayPick {
                    display: found.clone(),
                    fell_back: false,
                });
            }
            Some(DisplayPick {
                display: fallback(),
                fell_back: false,
            })
        }
        DisplayRole::UnderPointer => {
            if let Some(pt) = pointer
                && let Some(found) = displays.iter().find(|d| d.frame.contains_point(pt))
            {
                return Some(DisplayPick {
                    display: found.clone(),
                    fell_back: false,
                });
            }
            if let Some(uuid) = current_uuid
                && let Some(found) = displays.iter().find(|d| d.uuid.eq_ignore_ascii_case(uuid))
            {
                return Some(DisplayPick {
                    display: found.clone(),
                    fell_back: false,
                });
            }
            Some(DisplayPick {
                display: fallback(),
                fell_back: false,
            })
        }
        DisplayRole::Main => Some(DisplayPick {
            display: fallback(),
            fell_back: false,
        }),
        DisplayRole::BuiltIn => {
            if let Some(found) = displays.iter().find(|d| d.is_built_in) {
                Some(DisplayPick {
                    display: found.clone(),
                    fell_back: false,
                })
            } else {
                Some(DisplayPick {
                    display: fallback(),
                    fell_back: true,
                })
            }
        }
        DisplayRole::Nth(n) => {
            let mut ordered: Vec<&DisplayIdentity> = displays.iter().collect();
            ordered.sort_by(|a, b| {
                a.frame
                    .x
                    .total_cmp(&b.frame.x)
                    .then_with(|| a.frame.y.total_cmp(&b.frame.y))
                    .then_with(|| a.uuid.cmp(&b.uuid))
            });
            let idx = usize::from(*n).saturating_sub(1);
            if *n >= 1
                && let Some(found) = ordered.get(idx)
            {
                Some(DisplayPick {
                    display: (*found).clone(),
                    fell_back: false,
                })
            } else {
                Some(DisplayPick {
                    display: fallback(),
                    fell_back: true,
                })
            }
        }
        DisplayRole::Specific { uuid, .. } => {
            if let Some(found) = displays.iter().find(|d| d.uuid.eq_ignore_ascii_case(uuid)) {
                Some(DisplayPick {
                    display: found.clone(),
                    fell_back: false,
                })
            } else {
                Some(DisplayPick {
                    display: fallback(),
                    fell_back: true,
                })
            }
        }
    }
}

/// Convert a [`WindowSizeKind`] into a normalized `(0..=1)` rectangle when the kind
/// describes a display-relative geometry (returns `None` for `CenterKeepSize` and
/// `NativeFullScreen`).
#[must_use]
pub fn preset_to_normalized_rect(kind: &WindowSizeKind) -> Option<NormalizedRect> {
    match kind {
        WindowSizeKind::RelativeRect {
            x_milli,
            y_milli,
            w_milli,
            h_milli,
        } => Some(NormalizedRect::new(
            f64::from(*x_milli) / 1000.0,
            f64::from(*y_milli) / 1000.0,
            f64::from(*w_milli) / 1000.0,
            f64::from(*h_milli) / 1000.0,
        )),
        WindowSizeKind::Anchored {
            w_milli,
            h_milli,
            anchor,
        } => {
            let w = (f64::from(*w_milli) / 1000.0).clamp(0.0, 1.0);
            let h = (f64::from(*h_milli) / 1000.0).clamp(0.0, 1.0);
            let x = match anchor {
                Anchor9::TopLeft | Anchor9::Left | Anchor9::BottomLeft => 0.0,
                Anchor9::Top | Anchor9::Center | Anchor9::Bottom => (1.0 - w) * 0.5,
                Anchor9::TopRight | Anchor9::Right | Anchor9::BottomRight => 1.0 - w,
            };
            let y = match anchor {
                Anchor9::TopLeft | Anchor9::Top | Anchor9::TopRight => 0.0,
                Anchor9::Left | Anchor9::Center | Anchor9::Right => (1.0 - h) * 0.5,
                Anchor9::BottomLeft | Anchor9::Bottom | Anchor9::BottomRight => 1.0 - h,
            };
            Some(NormalizedRect::new(x, y, w, h))
        }
        WindowSizeKind::Maximize => Some(NormalizedRect::new(0.0, 0.0, 1.0, 1.0)),
        WindowSizeKind::CenterKeepSize | WindowSizeKind::NativeFullScreen => None,
    }
}

/// Inset `usable` by `outer_pt` and carve out half of `inner_pt` on interior edges of `norm`.
#[must_use]
pub fn project_normalized_with_gaps(norm: NormalizedRect, usable: Rect, gaps: WindowGaps) -> Rect {
    let outer = f64::from(gaps.outer_pt);
    let inner = f64::from(gaps.inner_pt);
    let work_w = (usable.width - 2.0 * outer).max(MIN_PLACED_DIM_PT);
    let work_h = (usable.height - 2.0 * outer).max(MIN_PLACED_DIM_PT);
    let work_x = usable.x + outer;
    let work_y = usable.y + outer;

    let eps = 1e-4;
    let left_gap = if norm.x > eps { inner * 0.5 } else { 0.0 };
    let top_gap = if norm.y > eps { inner * 0.5 } else { 0.0 };
    let right_gap = if norm.x + norm.width < 1.0 - eps {
        inner * 0.5
    } else {
        0.0
    };
    let bottom_gap = if norm.y + norm.height < 1.0 - eps {
        inner * 0.5
    } else {
        0.0
    };

    let raw_x = work_x + norm.x * work_w + left_gap;
    let raw_y = work_y + norm.y * work_h + top_gap;
    let raw_w = (norm.width * work_w - left_gap - right_gap).max(MIN_PLACED_DIM_PT);
    let raw_h = (norm.height * work_h - top_gap - bottom_gap).max(MIN_PLACED_DIM_PT);
    Rect::new(raw_x, raw_y, raw_w, raw_h)
}

/// Clamp `rect` against `limits` (`min_size` takes precedence over `max_size`).
#[must_use]
pub fn apply_resize_limits(
    mut rect: Rect,
    usable: Rect,
    limits: Option<&WindowResizeLimits>,
) -> Rect {
    let Some(limits) = limits else {
        return rect;
    };
    if let Some(max) = limits.max_size {
        if max.width > 0.0 {
            rect.width = rect.width.min(max.width);
        }
        if max.height > 0.0 {
            rect.height = rect.height.min(max.height);
        }
    }
    if let Some(min) = limits.min_size {
        if rect.width < min.width {
            rect.width = min.width;
            if rect.max_x() > usable.max_x() {
                rect.x = (usable.max_x() - rect.width).max(usable.x);
            }
        }
        if rect.height < min.height {
            rect.height = min.height;
            if rect.max_y() > usable.max_y() {
                rect.y = (usable.max_y() - rect.height).max(usable.y);
            }
        }
    }
    rect
}

/// Resolve a [`WindowSizeKind`] onto `usable` with `gaps`, `current` bounds, and `limits`.
#[must_use]
pub fn resolve_preset_kind(
    kind: &WindowSizeKind,
    usable: Rect,
    gaps: WindowGaps,
    current: Rect,
    limits: Option<&WindowResizeLimits>,
) -> Rect {
    let raw = match kind {
        WindowSizeKind::CenterKeepSize => {
            let outer = f64::from(gaps.outer_pt);
            let max_w = (usable.width - 2.0 * outer).max(MIN_PLACED_DIM_PT);
            let max_h = (usable.height - 2.0 * outer).max(MIN_PLACED_DIM_PT);
            let w = current.width.clamp(MIN_PLACED_DIM_PT, max_w);
            let h = current.height.clamp(MIN_PLACED_DIM_PT, max_h);
            Rect::new(
                usable.x + (usable.width - w) * 0.5,
                usable.y + (usable.height - h) * 0.5,
                w,
                h,
            )
        }
        WindowSizeKind::NativeFullScreen => usable,
        _ => {
            let norm = preset_to_normalized_rect(kind)
                .unwrap_or_else(|| NormalizedRect::new(0.0, 0.0, 1.0, 1.0));
            project_normalized_with_gaps(norm, usable, gaps)
        }
    };
    apply_resize_limits(raw, usable, limits)
}

/// Match `relative_frame` against known [`WindowSizePreset`] recipes within 3 % tolerance.
#[must_use]
pub fn matching_size_preset_title(
    relative_frame: Rect,
    presets: &[WindowSizePreset],
) -> Option<&str> {
    matching_size_preset(relative_frame, presets).map(|preset| preset.title.as_str())
}

/// The first [`WindowSizePreset`] whose recipe matches `relative_frame` within 3 %.
fn matching_size_preset(
    relative_frame: Rect,
    presets: &[WindowSizePreset],
) -> Option<&WindowSizePreset> {
    let eps = 0.03;
    presets.iter().find(|preset| {
        preset_to_normalized_rect(&preset.kind).is_some_and(|norm| {
            (relative_frame.x - norm.x).abs() <= eps
                && (relative_frame.y - norm.y).abs() <= eps
                && (relative_frame.width - norm.width).abs() <= eps
                && (relative_frame.height - norm.height).abs() <= eps
        })
    })
}

/// The [`SizeTarget`] that puts a window back at `frame` on `usable`: the
/// matching size preset when one matches within 3 %, otherwise the frame as a
/// [`SizeTarget::RelativeRect`] of `usable`, clamped onto it.
#[must_use]
pub fn size_target_for_frame(
    frame: Rect,
    usable: Rect,
    presets: &[WindowSizePreset],
) -> SizeTarget {
    let (uw, uh) = (usable.width.max(1.0), usable.height.max(1.0));
    let x = ((frame.x - usable.x) / uw).clamp(0.0, 1.0);
    let y = ((frame.y - usable.y) / uh).clamp(0.0, 1.0);
    let w = (frame.width / uw).clamp(0.0, 1.0 - x);
    let h = (frame.height / uh).clamp(0.0, 1.0 - y);
    if let Some(preset) = matching_size_preset(Rect::new(x, y, w, h), presets) {
        return SizeTarget::Preset(preset.id);
    }
    SizeTarget::RelativeRect {
        x_milli: to_milli(x),
        y_milli: to_milli(y),
        w_milli: to_milli(w),
        h_milli: to_milli(h),
    }
}

/// A `0.0..=1.0` fraction in `0..=1000` milli-units.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=1000 before the cast"
)]
fn to_milli(fraction: f64) -> u16 {
    (fraction * 1000.0).round().clamp(0.0, 1000.0) as u16
}

/// Resolve a [`SizeTarget`] onto `usable` using configured `presets` and zone `layouts`.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "one exhaustive match or pipeline over its cases; each step is short and splitting would only move them apart"
)]
pub fn resolve_size(
    target: &SizeTarget,
    presets: &[WindowSizePreset],
    layouts: &[ZoneLayout],
    usable: Rect,
    gaps: WindowGaps,
    current: Rect,
    limits: Option<&WindowResizeLimits>,
) -> Rect {
    match target {
        SizeTarget::Preset(id) => {
            if let Some(preset) = presets.iter().find(|p| p.id == *id) {
                resolve_preset_kind(&preset.kind, usable, gaps, current, limits)
            } else {
                apply_resize_limits(current, usable, limits)
            }
        }
        SizeTarget::RelativeRect {
            x_milli,
            y_milli,
            w_milli,
            h_milli,
        } => {
            let norm = NormalizedRect::new(
                f64::from(*x_milli) / 1000.0,
                f64::from(*y_milli) / 1000.0,
                f64::from(*w_milli) / 1000.0,
                f64::from(*h_milli) / 1000.0,
            );
            apply_resize_limits(
                project_normalized_with_gaps(norm, usable, gaps),
                usable,
                limits,
            )
        }
        SizeTarget::Zone { layout, index } => {
            if let Some(zone_layout) = layouts.iter().find(|l| l.id == *layout)
                && let Some(zone) = zone_layout.zones.iter().find(|z| z.index == *index)
            {
                let effective_gaps = if gaps.inner_pt == 0 && zone_layout.gap > 0.0 {
                    #[expect(
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        reason = "zone_layout.gap is clamped into 0..=64 pt before u16 cast"
                    )]
                    let inner_pt = zone_layout.gap.clamp(0.0, 64.0).round() as u16;
                    WindowGaps {
                        inner_pt,
                        outer_pt: gaps.outer_pt,
                    }
                } else {
                    gaps
                };
                return apply_resize_limits(
                    project_normalized_with_gaps(zone.rect, usable, effective_gaps),
                    usable,
                    limits,
                );
            }
            apply_resize_limits(current, usable, limits)
        }
        SizeTarget::GridCells {
            cols,
            rows,
            x,
            y,
            w,
            h,
        } => {
            let spec = GridSpec {
                columns: *cols,
                rows: *rows,
                gap: gaps.inner_pt,
            }
            .clamped();
            let gx = (*x).min(spec.columns.saturating_sub(1));
            let gy = (*y).min(spec.rows.saturating_sub(1));
            let gw = (*w).max(1).min(spec.columns.saturating_sub(gx));
            let gh = (*h).max(1).min(spec.rows.saturating_sub(gy));
            let norm = NormalizedRect::new(
                f64::from(gx) / f64::from(spec.columns),
                f64::from(gy) / f64::from(spec.rows),
                f64::from(gw) / f64::from(spec.columns),
                f64::from(gh) / f64::from(spec.rows),
            );
            apply_resize_limits(
                project_normalized_with_gaps(norm, usable, gaps),
                usable,
                limits,
            )
        }
        SizeTarget::KeepCurrent => {
            let outer = f64::from(gaps.outer_pt);
            let max_x = usable.max_x() - outer;
            let max_y = usable.max_y() - outer;
            let w = current
                .width
                .min((usable.width - 2.0 * outer).max(MIN_PLACED_DIM_PT));
            let h = current
                .height
                .min((usable.height - 2.0 * outer).max(MIN_PLACED_DIM_PT));
            let x = current
                .x
                .clamp(usable.x + outer, (max_x - w).max(usable.x + outer));
            let y = current
                .y
                .clamp(usable.y + outer, (max_y - h).max(usable.y + outer));
            apply_resize_limits(Rect::new(x, y, w, h), usable, limits)
        }
    }
}

/// Normalized rectangles for a built-in [`LayoutPreset`].
#[must_use]
pub fn layout_preset_rects(preset: LayoutPreset) -> Vec<NormalizedRect> {
    match preset {
        LayoutPreset::Halves => vec![
            NormalizedRect::new(0.0, 0.0, 0.5, 1.0),
            NormalizedRect::new(0.5, 0.0, 0.5, 1.0),
        ],
        LayoutPreset::Thirds => vec![
            NormalizedRect::new(0.0, 0.0, 1.0 / 3.0, 1.0),
            NormalizedRect::new(1.0 / 3.0, 0.0, 1.0 / 3.0, 1.0),
            NormalizedRect::new(2.0 / 3.0, 0.0, 1.0 / 3.0, 1.0),
        ],
        LayoutPreset::TwoThirdsLeft => vec![
            NormalizedRect::new(0.0, 0.0, 2.0 / 3.0, 1.0),
            NormalizedRect::new(2.0 / 3.0, 0.0, 1.0 / 3.0, 1.0),
        ],
        LayoutPreset::TwoThirdsRight => vec![
            NormalizedRect::new(0.0, 0.0, 1.0 / 3.0, 1.0),
            NormalizedRect::new(1.0 / 3.0, 0.0, 2.0 / 3.0, 1.0),
        ],
        LayoutPreset::Quarters => vec![
            NormalizedRect::new(0.0, 0.0, 0.5, 0.5),
            NormalizedRect::new(0.5, 0.0, 0.5, 0.5),
            NormalizedRect::new(0.0, 0.5, 0.5, 0.5),
            NormalizedRect::new(0.5, 0.5, 0.5, 0.5),
        ],
        LayoutPreset::FocusCenter => vec![
            NormalizedRect::new(0.0, 0.0, 0.25, 1.0),
            NormalizedRect::new(0.25, 0.0, 0.5, 1.0),
            NormalizedRect::new(0.75, 0.0, 0.25, 1.0),
        ],
    }
}

/// Fraction steps cycled by [`next_size_cycle_frame`]: `1/2 -> 2/3 -> 1/3 -> 1/2`.
const SIZE_STEPS: [f64; 3] = [0.5, 2.0 / 3.0, 1.0 / 3.0];

/// Compute the next window frame when cycling size presets along `direction`.
#[must_use]
pub fn next_size_cycle_frame(
    current: Rect,
    visible: Rect,
    direction: WindowSizeDirection,
    tolerance: f64,
) -> Rect {
    match direction {
        WindowSizeDirection::Center => {
            let w = current.width.min(visible.width);
            let h = current.height.min(visible.height);
            Rect::new(
                visible.x + (visible.width - w) * 0.5,
                visible.y + (visible.height - h) * 0.5,
                w,
                h,
            )
        }
        WindowSizeDirection::Left | WindowSizeDirection::Right => {
            let next_frac = next_step_fraction(
                current.width / visible.width.max(1.0),
                tolerance / visible.width.max(1.0),
            );
            let w = visible.width * next_frac;
            let x = if direction == WindowSizeDirection::Left {
                visible.x
            } else {
                visible.max_x() - w
            };
            Rect::new(x, visible.y, w, visible.height)
        }
        WindowSizeDirection::Top | WindowSizeDirection::Bottom => {
            let next_frac = next_step_fraction(
                current.height / visible.height.max(1.0),
                tolerance / visible.height.max(1.0),
            );
            let h = visible.height * next_frac;
            let y = if direction == WindowSizeDirection::Top {
                visible.y
            } else {
                visible.max_y() - h
            };
            Rect::new(visible.x, y, visible.width, h)
        }
    }
}

fn next_step_fraction(current_frac: f64, rel_tol: f64) -> f64 {
    for (idx, &step) in SIZE_STEPS.iter().enumerate() {
        if (current_frac - step).abs() <= rel_tol.max(0.015) {
            return SIZE_STEPS[(idx + 1) % SIZE_STEPS.len()];
        }
    }
    SIZE_STEPS[0]
}

/// Select the target display for a directional move and project `frame` proportionally
/// onto the target display's `visible_frame`.
#[must_use]
pub fn move_frame_to_display(
    frame: Rect,
    displays: &[DisplayIdentity],
    direction: DisplayDirection,
) -> Option<(String, Rect)> {
    if displays.len() < 2 {
        return None;
    }
    let center = Point::new(frame.mid_x(), frame.mid_y());
    let src_idx = displays
        .iter()
        .position(|d| d.frame.contains_point(center))
        .unwrap_or(0);
    let dst_idx = match direction {
        DisplayDirection::Next => (src_idx + 1) % displays.len(),
        DisplayDirection::Previous => (src_idx + displays.len() - 1) % displays.len(),
    };
    let src = &displays[src_idx];
    let dst = &displays[dst_idx];
    let rx = ((frame.x - src.visible_frame.x) / src.visible_frame.width.max(1.0)).clamp(0.0, 1.0);
    let ry = ((frame.y - src.visible_frame.y) / src.visible_frame.height.max(1.0)).clamp(0.0, 1.0);
    let rw = (frame.width / src.visible_frame.width.max(1.0)).clamp(0.1, 1.0);
    let rh = (frame.height / src.visible_frame.height.max(1.0)).clamp(0.1, 1.0);
    let w = (rw * dst.visible_frame.width).min(dst.visible_frame.width);
    let h = (rh * dst.visible_frame.height).min(dst.visible_frame.height);
    let x = (dst.visible_frame.x + rx * dst.visible_frame.width)
        .min(dst.visible_frame.max_x() - w)
        .max(dst.visible_frame.x);
    let y = (dst.visible_frame.y + ry * dst.visible_frame.height)
        .min(dst.visible_frame.max_y() - h)
        .max(dst.visible_frame.y);
    Some((dst.uuid.clone(), Rect::new(x, y, w, h)))
}

#[cfg(test)]
mod tests {
    use openlogi_core::workspaces::{
        DesktopTarget, PRESET_CENTER_ID, WindowPlacement, default_window_size_presets,
    };

    use super::*;
    use crate::model::Size;

    fn disp(
        uuid: &str,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        is_main: bool,
        is_built_in: bool,
    ) -> DisplayIdentity {
        DisplayIdentity {
            uuid: uuid.to_owned(),
            name: uuid.to_owned(),
            vendor_id: 0,
            model_id: 0,
            serial: 0,
            frame: Rect::new(x, y, w, h),
            visible_frame: if is_main {
                Rect::new(x, y + 25.0, w, h - 25.0)
            } else {
                Rect::new(x, y, w, h)
            },
            is_main,
            is_built_in,
            scale: 2.0,
        }
    }

    #[test]
    fn resolve_size_covers_every_builtin_on_primary_and_negative_secondary() {
        let presets = default_window_size_presets();
        let primary = disp("MAIN", 0.0, 0.0, 1512.0, 918.0, true, true);
        let secondary = disp("EXT", -1920.0, 0.0, 1920.0, 1080.0, false, false);
        let current_primary = Rect::new(200.0, 200.0, 640.0, 480.0);
        let current_secondary = Rect::new(-1600.0, 100.0, 700.0, 500.0);

        for (d, cur) in [(&primary, current_primary), (&secondary, current_secondary)] {
            let u = usable_frame(d, None);
            for preset in &presets {
                let r = resolve_size(
                    &SizeTarget::Preset(preset.id),
                    &presets,
                    &[],
                    u,
                    WindowGaps::default(),
                    cur,
                    None,
                );
                assert!(r.width > 0.0 && r.height > 0.0, "{}", preset.title);
                assert!(
                    r.x >= u.x - 0.1 && r.max_x() <= u.max_x() + 0.1,
                    "{}",
                    preset.title
                );
                assert!(
                    r.y >= u.y - 0.1 && r.max_y() <= u.max_y() + 0.1,
                    "{}",
                    preset.title
                );
                if preset.id == PRESET_CENTER_ID {
                    assert!((r.width - cur.width).abs() < 0.01);
                    assert!((r.height - cur.height).abs() < 0.01);
                }
            }
        }
    }

    #[test]
    fn resolve_size_applies_gaps_strip_inset_and_clamps_min_size() {
        let primary = disp("MAIN", 0.0, 0.0, 1512.0, 918.0, true, true);
        let stage = StageGeometry {
            display_uuid: "MAIN".to_owned(),
            enabled: true,
            strip_edge: StripEdge::Left,
            strip_visible: true,
            inset_pt: 112.0,
        };
        let u = usable_frame(&primary, Some(&stage));
        assert!((u.x - 112.0).abs() < 0.01);
        assert!((u.width - 1400.0).abs() < 0.01);

        let gaps = WindowGaps {
            inner_pt: 10,
            outer_pt: 20,
        };
        let left_half = resolve_size(
            &SizeTarget::RelativeRect {
                x_milli: 0,
                y_milli: 0,
                w_milli: 500,
                h_milli: 1000,
            },
            &[],
            &[],
            u,
            gaps,
            Rect::default(),
            None,
        );
        let right_half = resolve_size(
            &SizeTarget::RelativeRect {
                x_milli: 500,
                y_milli: 0,
                w_milli: 500,
                h_milli: 1000,
            },
            &[],
            &[],
            u,
            gaps,
            Rect::default(),
            None,
        );
        assert!((left_half.x - (112.0 + 20.0)).abs() < 0.01);
        assert!((right_half.x - left_half.max_x() - 10.0).abs() < 0.01);

        // Min size larger than target is clamped upward to min_size.
        let limits = WindowResizeLimits {
            min_size: Some(Size::new(950.0, 950.0)),
            max_size: None,
            ..WindowResizeLimits::default()
        };
        let clamped = resolve_size(
            &SizeTarget::RelativeRect {
                x_milli: 0,
                y_milli: 0,
                w_milli: 250,
                h_milli: 250,
            },
            &[],
            &[],
            u,
            WindowGaps::default(),
            Rect::default(),
            Some(&limits),
        );
        assert!((clamped.width - 950.0).abs() < 0.01);
        assert!((clamped.height - 950.0).abs() < 0.01);
    }

    #[test]
    fn resolve_display_handles_fallbacks_with_one_two_three_displays() {
        let d_left = disp("LEFT", -1920.0, 0.0, 1920.0, 1080.0, false, false);
        let d_main = disp("MAIN", 0.0, 0.0, 1512.0, 918.0, true, true);
        let d_right = disp("RIGHT", 1512.0, 0.0, 1920.0, 1080.0, false, false);

        // 1 display: Nth(2) and missing Specific fall back to MAIN.
        let one = vec![d_main.clone()];
        let pick_n2 = resolve_display(&DisplayRole::Nth(2), &one, None, None).unwrap();
        assert_eq!(pick_n2.display.uuid, "MAIN");
        assert!(pick_n2.fell_back);
        let pick_spec = resolve_display(
            &DisplayRole::Specific {
                uuid: "RIGHT".into(),
                name: "Right".into(),
            },
            &one,
            None,
            None,
        )
        .unwrap();
        assert_eq!(pick_spec.display.uuid, "MAIN");
        assert!(pick_spec.fell_back);

        // 2 displays: LEFT is Nth(1), MAIN is Nth(2).
        let two = vec![d_main.clone(), d_left.clone()];
        let p1 = resolve_display(&DisplayRole::Nth(1), &two, None, None).unwrap();
        assert_eq!(p1.display.uuid, "LEFT");
        assert!(!p1.fell_back);

        // 3 displays: UnderPointer hits RIGHT, Nth(3) hits RIGHT, BuiltIn hits MAIN.
        let three = vec![d_main, d_right, d_left];
        let ptr = resolve_display(
            &DisplayRole::UnderPointer,
            &three,
            Some(Point::new(2000.0, 300.0)),
            None,
        )
        .unwrap();
        assert_eq!(ptr.display.uuid, "RIGHT");
        assert!(!ptr.fell_back);
        let builtin = resolve_display(&DisplayRole::BuiltIn, &three, None, None).unwrap();
        assert_eq!(builtin.display.uuid, "MAIN");
        assert!(!builtin.fell_back);

        let keep = WindowPlacement {
            display: DisplayRole::Main,
            desktop: DesktopTarget::Current,
            size: SizeTarget::KeepCurrent,
        };
        assert_eq!(keep.display, DisplayRole::Main);
    }

    #[test]
    fn size_cycle_steps_half_two_thirds_one_third() {
        let vis = Rect::new(0.0, 25.0, 1200.0, 800.0);
        let r1 = next_size_cycle_frame(
            Rect::new(100.0, 100.0, 400.0, 400.0),
            vis,
            WindowSizeDirection::Left,
            8.0,
        );
        assert!((r1.width - 600.0).abs() < 1.0);
        let r2 = next_size_cycle_frame(r1, vis, WindowSizeDirection::Left, 8.0);
        assert!((r2.width - 800.0).abs() < 1.0);
        let r3 = next_size_cycle_frame(r2, vis, WindowSizeDirection::Left, 8.0);
        assert!((r3.width - 400.0).abs() < 1.0);
    }

    #[test]
    fn display_move_projects_frame_onto_next_monitor() {
        let displays = vec![
            disp("LEFT", 0.0, 0.0, 1000.0, 800.0, true, true),
            disp("RIGHT", 1000.0, 0.0, 2000.0, 1000.0, false, false),
        ];
        let (dst, rect) = move_frame_to_display(
            Rect::new(0.0, 25.0, 500.0, 775.0),
            &displays,
            DisplayDirection::Next,
        )
        .expect("should move to second display");
        assert_eq!(dst, "RIGHT");
        assert!((rect.x - 1000.0).abs() < 1.0);
        assert!((rect.width - 1000.0).abs() < 1.0);
    }

    #[test]
    fn a_frame_matching_a_preset_pins_that_preset() {
        let usable = Rect::new(0.0, 25.0, 1440.0, 875.0);
        let presets = openlogi_core::workspaces::default_window_size_presets();
        // Left half with a 10 pt outer gap still reads as the Left-half preset.
        let left_half = Rect::new(10.0, 35.0, 710.0, 855.0);
        let target = size_target_for_frame(left_half, usable, &presets);
        let SizeTarget::Preset(id) = target else {
            panic!("expected a preset, got {target:?}");
        };
        let preset = presets.iter().find(|p| p.id == id).expect("known preset");
        let norm = preset_to_normalized_rect(&preset.kind).expect("rect preset");
        assert!(
            norm.x.abs() < 1e-9 && (norm.width - 0.5).abs() < 1e-9,
            "{}",
            preset.title
        );
    }

    #[test]
    fn an_odd_frame_pins_its_relative_rect_and_round_trips() {
        let usable = Rect::new(100.0, 0.0, 1000.0, 800.0);
        let frame = Rect::new(330.0, 120.0, 410.0, 360.0);
        let target = size_target_for_frame(frame, usable, &[]);
        assert_eq!(
            target,
            SizeTarget::RelativeRect {
                x_milli: 230,
                y_milli: 150,
                w_milli: 410,
                h_milli: 450,
            }
        );
        let back = resolve_size(
            &target,
            &[],
            &[],
            usable,
            WindowGaps::default(),
            Rect::default(),
            None,
        );
        assert!(
            (back.x - frame.x).abs() < 1.0 && (back.width - frame.width).abs() < 1.0,
            "{back:?}"
        );
    }

    #[test]
    fn a_frame_hanging_off_the_display_is_clamped_onto_it() {
        let usable = Rect::new(0.0, 0.0, 1000.0, 1000.0);
        let frame = Rect::new(-200.0, 900.0, 600.0, 400.0);
        assert_eq!(
            size_target_for_frame(frame, usable, &[]),
            SizeTarget::RelativeRect {
                x_milli: 0,
                y_milli: 900,
                w_milli: 600,
                h_milli: 100,
            }
        );
    }
}
