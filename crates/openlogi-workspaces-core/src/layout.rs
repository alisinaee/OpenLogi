//! Pure zone layouts, snap-on-drag state machine, window size cycling, and
//! cross-display window movement geometry.

use openlogi_core::workspaces::{DisplayDirection, WindowSizeDirection};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::model::{DisplayIdentity, Point, Rect};

/// Normalized rectangle in `[0.0, 1.0]` display-visible-frame coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NormalizedRect {
    /// Left fraction `0.0..=1.0`.
    pub x: f64,
    /// Top fraction `0.0..=1.0`.
    pub y: f64,
    /// Width fraction `0.0..=1.0`.
    pub width: f64,
    /// Height fraction `0.0..=1.0`.
    pub height: f64,
}

impl NormalizedRect {
    /// Construct a normalized rectangle clamped into `[0.0, 1.0]`.
    #[must_use]
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        let x = x.clamp(0.0, 1.0);
        let y = y.clamp(0.0, 1.0);
        let width = width.clamp(0.0, 1.0 - x);
        let height = height.clamp(0.0, 1.0 - y);
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Project this normalized zone onto a display's `visible_frame` with `gap` px inset.
    #[must_use]
    pub fn to_rect(self, visible: Rect, gap: f64) -> Rect {
        let half = (gap * 0.5).max(0.0);
        let raw_x = visible.x + self.x * visible.width;
        let raw_y = visible.y + self.y * visible.height;
        let raw_w = self.width * visible.width;
        let raw_h = self.height * visible.height;
        Rect::new(
            raw_x + half,
            raw_y + half,
            (raw_w - gap).max(1.0),
            (raw_h - gap).max(1.0),
        )
    }
}

/// One rectangular snap zone inside a [`ZoneLayout`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Zone {
    /// Stable zone UUID.
    pub id: Uuid,
    /// 0-based zone number (also drives Snap Zone `1..=9` hotkeys).
    pub index: u16,
    /// Normalized bounds within the display's usable work area.
    pub rect: NormalizedRect,
    /// Optional human-readable label (e.g. "Editor", "Browser").
    pub label: Option<String>,
}

/// Axis along which a zone is subdivided in the Layout Editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SplitAxis {
    /// Split left / right.
    Vertical,
    /// Split top / bottom.
    Horizontal,
}

/// Built-in zone layout presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayoutPreset {
    /// 50% / 50% columns.
    Halves,
    /// 33% / 33% / 33% columns.
    Thirds,
    /// 66% left / 33% right.
    TwoThirdsLeft,
    /// 33% left / 66% right.
    TwoThirdsRight,
    /// 2×2 quadrants.
    Quarters,
    /// 25% / 50% / 25% ultrawide focus.
    FocusCenter,
}

/// Saved collection of snap zones targeting a display (or all displays when `None`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ZoneLayout {
    /// Stable layout UUID.
    pub id: Uuid,
    /// Display name shown in the Layout Editor & HUD.
    pub name: String,
    /// Optional target display UUID (`None` = applies to any display).
    pub display_uuid: Option<String>,
    /// Gap in points between adjacent zones.
    pub gap: f64,
    /// Ordered snap zones.
    pub zones: Vec<Zone>,
}

impl ZoneLayout {
    /// Generate a layout from a built-in [`LayoutPreset`].
    #[must_use]
    pub fn from_preset(
        id: Uuid,
        preset: LayoutPreset,
        name: impl Into<String>,
        display_uuid: Option<String>,
        gap: f64,
    ) -> Self {
        let rects: Vec<NormalizedRect> = match preset {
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
        };
        let zones = rects
            .into_iter()
            .enumerate()
            .map(|(i, rect)| Zone {
                id: Uuid::from_u128(id.as_u128().wrapping_add((i as u128) + 1)),
                index: u16::try_from(i).unwrap_or(u16::MAX),
                rect,
                label: None,
            })
            .collect();
        Self {
            id,
            name: name.into(),
            display_uuid,
            gap,
            zones,
        }
    }

    /// Subdivide `zone_id` along `axis` at `ratio` (`0.1..=0.9`), returning `true` if found.
    pub fn split_zone(&mut self, zone_id: Uuid, axis: SplitAxis, ratio: f64) -> bool {
        let ratio = ratio.clamp(0.1, 0.9);
        let Some(pos) = self.zones.iter().position(|z| z.id == zone_id) else {
            return false;
        };
        let orig = self.zones[pos].rect;
        let (first, second) = match axis {
            SplitAxis::Vertical => {
                let w1 = orig.width * ratio;
                (
                    NormalizedRect::new(orig.x, orig.y, w1, orig.height),
                    NormalizedRect::new(orig.x + w1, orig.y, orig.width - w1, orig.height),
                )
            }
            SplitAxis::Horizontal => {
                let h1 = orig.height * ratio;
                (
                    NormalizedRect::new(orig.x, orig.y, orig.width, h1),
                    NormalizedRect::new(orig.x, orig.y + h1, orig.width, orig.height - h1),
                )
            }
        };
        self.zones[pos].rect = first;
        let new_id = Uuid::from_u128(zone_id.as_u128().wrapping_mul(31).wrapping_add(7));
        self.zones.insert(
            pos + 1,
            Zone {
                id: new_id,
                index: 0,
                rect: second,
                label: None,
            },
        );
        for (i, z) in self.zones.iter_mut().enumerate() {
            z.index = u16::try_from(i).unwrap_or(u16::MAX);
        }
        true
    }

    /// Compute the pixel rectangle for `zone_index` on `visible_frame`.
    #[must_use]
    pub fn zone_rect(&self, zone_index: u16, visible_frame: Rect) -> Option<Rect> {
        let zone = self.zones.iter().find(|z| z.index == zone_index)?;
        Some(zone.rect.to_rect(visible_frame, self.gap))
    }

    /// Hit-test `point` against all zones on `visible_frame`.
    #[must_use]
    pub fn zone_at(&self, point: Point, visible_frame: Rect) -> Option<&Zone> {
        self.zones
            .iter()
            .find(|z| z.rect.to_rect(visible_frame, 0.0).contains_point(point))
    }
}

/// Wire-safe zone entry rendered by `openlogi-overlay`'s click-through Snap HUD.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SnapOverlayZone {
    /// 0-based zone index.
    pub index: u16,
    /// Global top-left rectangle for this zone.
    pub frame: Rect,
    /// Whether the pointer is currently hovering this zone.
    pub is_highlighted: bool,
    /// Optional zone label.
    pub label: Option<String>,
}

/// Wire-safe snapshot of the active Snap-on-Drag overlay HUD.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SnapOverlayState {
    /// Target display UUID hosting the HUD.
    pub display_uuid: String,
    /// Full display frame in global top-left coordinates.
    pub display_frame: Rect,
    /// Projected zones on this display.
    pub zones: Vec<SnapOverlayZone>,
    /// Currently hovered zone index, if any.
    pub active_zone_index: Option<u16>,
}

/// Command emitted by [`SnapController`] in response to pointer/modifier events.
#[derive(Clone, Debug, PartialEq)]
pub enum SnapCommand {
    /// No overlay or window change.
    None,
    /// Show or update the click-through Snap HUD.
    ShowOverlay(SnapOverlayState),
    /// Hide the Snap HUD without moving any window.
    HideOverlay,
    /// Hide the Snap HUD and move the dragged window into `frame`.
    SnapWindow {
        /// Target frame in global top-left coordinates.
        frame: Rect,
        /// Chosen 0-based zone index.
        zone_index: u16,
    },
}

/// Pure snap-on-drag gesture state machine with monotonic gesture IDs so stale
/// async AX results can never hijack a newer drag.
#[derive(Clone, Debug)]
pub struct SnapController {
    gesture_id: u64,
    drag_origin: Option<Point>,
    drag_active: bool,
    modifier_held: bool,
    min_drag_distance: f64,
    active_zone: Option<(u16, Rect)>,
}

impl SnapController {
    /// Create a snap controller with the given minimum drag threshold in points.
    #[must_use]
    pub const fn new(min_drag_distance: f64) -> Self {
        Self {
            gesture_id: 0,
            drag_origin: None,
            drag_active: false,
            modifier_held: false,
            min_drag_distance,
            active_zone: None,
        }
    }

    /// Current monotonic gesture ID.
    #[must_use]
    pub const fn gesture_id(&self) -> u64 {
        self.gesture_id
    }

    /// Begin tracking a potential window drag at `point`.
    pub fn mouse_down(&mut self, point: Point, modifier_held: bool) -> u64 {
        self.gesture_id = self.gesture_id.wrapping_add(1);
        self.drag_origin = Some(point);
        self.drag_active = false;
        self.modifier_held = modifier_held;
        self.active_zone = None;
        self.gesture_id
    }

    /// Process pointer motion during a drag.
    #[must_use]
    pub fn mouse_dragged(
        &mut self,
        gesture_id: u64,
        point: Point,
        modifier_held: bool,
        display: &DisplayIdentity,
        layout: &ZoneLayout,
    ) -> SnapCommand {
        if gesture_id != self.gesture_id {
            return SnapCommand::None;
        }
        let Some(origin) = self.drag_origin else {
            return SnapCommand::None;
        };
        self.modifier_held = modifier_held;
        if !self.drag_active {
            let dist = ((point.x - origin.x).powi(2) + (point.y - origin.y).powi(2)).sqrt();
            if dist < self.min_drag_distance {
                return SnapCommand::None;
            }
            self.drag_active = true;
        }
        if !self.modifier_held {
            self.active_zone = None;
            return SnapCommand::HideOverlay;
        }
        let hovered = layout.zone_at(point, display.visible_frame);
        let active_idx = hovered.map(|z| z.index);
        self.active_zone =
            hovered.map(|z| (z.index, z.rect.to_rect(display.visible_frame, layout.gap)));

        let zones = layout
            .zones
            .iter()
            .map(|z| SnapOverlayZone {
                index: z.index,
                frame: z.rect.to_rect(display.visible_frame, layout.gap),
                is_highlighted: active_idx == Some(z.index),
                label: z.label.clone(),
            })
            .collect();

        SnapCommand::ShowOverlay(SnapOverlayState {
            display_uuid: display.uuid.clone(),
            display_frame: display.frame,
            zones,
            active_zone_index: active_idx,
        })
    }

    /// Finish the drag and emit [`SnapCommand::SnapWindow`] if a zone was highlighted.
    #[must_use]
    pub fn mouse_up(&mut self, gesture_id: u64) -> SnapCommand {
        if gesture_id != self.gesture_id {
            return SnapCommand::None;
        }
        let chosen = self.active_zone.take();
        let was_active = self.drag_active;
        self.drag_origin = None;
        self.drag_active = false;
        match chosen {
            Some((zone_index, frame)) if self.modifier_held => {
                SnapCommand::SnapWindow { frame, zone_index }
            }
            _ if was_active => SnapCommand::HideOverlay,
            _ => SnapCommand::None,
        }
    }

    /// Abort the active gesture (e.g. `Esc` pressed).
    #[must_use]
    pub fn cancel(&mut self) -> SnapCommand {
        let had = self.drag_active || self.active_zone.is_some();
        self.gesture_id = self.gesture_id.wrapping_add(1);
        self.drag_origin = None;
        self.drag_active = false;
        self.active_zone = None;
        if had {
            SnapCommand::HideOverlay
        } else {
            SnapCommand::None
        }
    }
}

/// Fraction steps cycled by [`next_size_cycle_frame`]: 1/2 → 2/3 → 1/3 → 1/2.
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
    use super::*;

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
    fn snap_controller_enforces_drag_threshold_and_gesture_id() {
        let d = disp("MAIN", 0.0, 1000.0, 800.0);
        let layout =
            ZoneLayout::from_preset(Uuid::nil(), LayoutPreset::Halves, "Halves", None, 10.0);
        let mut ctrl = SnapController::new(20.0);
        let g1 = ctrl.mouse_down(Point::new(100.0, 100.0), true);
        assert_eq!(
            ctrl.mouse_dragged(g1, Point::new(105.0, 105.0), true, &d, &layout),
            SnapCommand::None
        );
        let cmd = ctrl.mouse_dragged(g1, Point::new(750.0, 200.0), true, &d, &layout);
        assert!(matches!(
            cmd,
            SnapCommand::ShowOverlay(ref s) if s.active_zone_index == Some(1)
        ));
        assert_eq!(ctrl.mouse_up(g1 + 99), SnapCommand::None);
        assert!(matches!(
            ctrl.mouse_up(g1),
            SnapCommand::SnapWindow { zone_index: 1, .. }
        ));
    }

    #[test]
    fn display_move_projects_frame_onto_next_monitor() {
        let displays = vec![
            disp("LEFT", 0.0, 1000.0, 800.0),
            disp("RIGHT", 1000.0, 2000.0, 1000.0),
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
}
