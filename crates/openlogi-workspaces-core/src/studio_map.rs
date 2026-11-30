//! Pure Workspace Studio canvas geometry, viewport transforms, undo/redo history,
//! draft sessions, grid snapping, linked resize, auto-layout, validation, and
//! responsive 3-column width clamping.

use regex::Regex;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::model::{DisplayIdentity, Point, Rect};
use crate::profile::{TitleMatch, WindowResizeLimits, WorkspaceProfile};

/// Minimum width/height floor for any tile during linked resize (`120 × 80 pt`).
pub const MIN_TILE_WIDTH: f64 = 120.0;
/// Minimum height floor for any tile during linked resize (`120 × 80 pt`).
pub const MIN_TILE_HEIGHT: f64 = 80.0;

/// 2D pan/zoom transform mapping global top-left display coordinates to Studio
/// canvas pixel coordinates (supports negative secondary-monitor origins).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CanvasViewport {
    /// World-space X mapped to canvas X = 0.
    pub origin_x: f64,
    /// World-space Y mapped to canvas Y = 0.
    pub origin_y: f64,
    /// Pixels per world point.
    pub scale: f64,
    /// Canvas horizontal padding in pixels.
    pub pad_x: f64,
    /// Canvas vertical padding in pixels.
    pub pad_y: f64,
}

impl CanvasViewport {
    /// Fit all `displays` inside a `(canvas_w, canvas_h)` viewport with `padding` px margin.
    #[must_use]
    pub fn fit_displays(
        displays: &[DisplayIdentity],
        canvas_w: f64,
        canvas_h: f64,
        padding: f64,
    ) -> Self {
        if displays.is_empty() {
            return Self {
                origin_x: 0.0,
                origin_y: 0.0,
                scale: 0.25,
                pad_x: padding,
                pad_y: padding,
            };
        }
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for d in displays {
            min_x = min_x.min(d.frame.x);
            min_y = min_y.min(d.frame.y);
            max_x = max_x.max(d.frame.max_x());
            max_y = max_y.max(d.frame.max_y());
        }
        let world_w = (max_x - min_x).max(1.0);
        let world_h = (max_y - min_y).max(1.0);
        let avail_w = (canvas_w - padding * 2.0).max(1.0);
        let avail_h = (canvas_h - padding * 2.0).max(1.0);
        let scale = (avail_w / world_w).min(avail_h / world_h).clamp(0.05, 2.0);
        let pad_x = (canvas_w - world_w * scale) * 0.5;
        let pad_y = (canvas_h - world_h * scale) * 0.5;
        Self {
            origin_x: min_x,
            origin_y: min_y,
            scale,
            pad_x,
            pad_y,
        }
    }

    /// Map a world-space point into canvas pixels.
    #[must_use]
    pub fn world_to_canvas(&self, pt: Point) -> Point {
        Point::new(
            (pt.x - self.origin_x) * self.scale + self.pad_x,
            (pt.y - self.origin_y) * self.scale + self.pad_y,
        )
    }

    /// Map a canvas pixel point back into global world coordinates.
    #[must_use]
    pub fn canvas_to_world(&self, pt: Point) -> Point {
        Point::new(
            (pt.x - self.pad_x) / self.scale.max(0.001) + self.origin_x,
            (pt.y - self.pad_y) / self.scale.max(0.001) + self.origin_y,
        )
    }

    /// Map a world rectangle into canvas pixel bounds.
    #[must_use]
    pub fn rect_to_canvas(&self, r: Rect) -> Rect {
        let tl = self.world_to_canvas(r.origin());
        Rect::new(tl.x, tl.y, r.width * self.scale, r.height * self.scale)
    }
}

/// Bounded undo/redo stack for Studio edits (max 100 entries).
#[derive(Clone, Debug)]
pub struct EditHistory<T> {
    undo_stack: Vec<T>,
    redo_stack: Vec<T>,
    max_depth: usize,
}

impl<T: Clone> EditHistory<T> {
    /// Construct an empty history stack with default depth 100.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            max_depth: 100,
        }
    }

    /// Push the previous state before applying a mutation.
    pub fn push(&mut self, previous: T) {
        if self.undo_stack.len() >= self.max_depth {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(previous);
        self.redo_stack.clear();
    }

    /// Undo to the previous state, saving `current` onto the redo stack.
    pub fn undo(&mut self, current: T) -> Option<T> {
        let prev = self.undo_stack.pop()?;
        self.redo_stack.push(current);
        Some(prev)
    }

    /// Redo the last undone state, saving `current` onto the undo stack.
    pub fn redo(&mut self, current: T) -> Option<T> {
        let next = self.redo_stack.pop()?;
        self.undo_stack.push(current);
        Some(next)
    }

    /// Whether an undo step is available.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Whether a redo step is available.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }
}

impl<T: Clone> Default for EditHistory<T> {
    fn default() -> Self {
        Self::new()
    }
}

/// Active Edit-mode session holding a working [`WorkspaceProfile`] and dirty tracking.
#[derive(Clone, Debug)]
pub struct DraftSession {
    original: WorkspaceProfile,
    working: WorkspaceProfile,
    history: EditHistory<WorkspaceProfile>,
}

impl DraftSession {
    /// Start editing `profile`.
    #[must_use]
    pub fn new(profile: WorkspaceProfile) -> Self {
        Self {
            original: profile.clone(),
            working: profile,
            history: EditHistory::new(),
        }
    }

    /// Current working profile.
    #[must_use]
    pub const fn working(&self) -> &WorkspaceProfile {
        &self.working
    }

    /// Mutable access to the current working profile (for live drag previews
    /// before committing a single Undo step on release).
    pub const fn working_mut(&mut self) -> &mut WorkspaceProfile {
        &mut self.working
    }

    /// Whether the working copy differs from the saved baseline.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.working != self.original
    }

    /// Apply a mutation to the working copy and push the previous state to undo history.
    pub fn apply(&mut self, edit: impl FnOnce(&mut WorkspaceProfile)) {
        let prev = self.working.clone();
        edit(&mut self.working);
        if self.working != prev {
            self.history.push(prev);
        }
    }

    /// Undo the last edit.
    pub fn undo(&mut self) -> bool {
        if let Some(prev) = self.history.undo(self.working.clone()) {
            self.working = prev;
            true
        } else {
            false
        }
    }

    /// Redo the last undone edit.
    pub fn redo(&mut self) -> bool {
        if let Some(next) = self.history.redo(self.working.clone()) {
            self.working = next;
            true
        } else {
            false
        }
    }
}

/// Per-monitor grid snapping configuration.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GridSpec {
    /// Number of equal columns (`1..=24`).
    pub columns: u16,
    /// Number of equal rows (`1..=24`).
    pub rows: u16,
    /// Gap between grid cells in points.
    pub gap: f64,
}

impl Default for GridSpec {
    fn default() -> Self {
        Self {
            columns: 6,
            rows: 4,
            gap: 8.0,
        }
    }
}

/// Snap `candidate` to the nearest `grid` cell edges on `visible` unless `disable_snap`
/// (Option key held) is true.
#[must_use]
pub fn snap_rect_to_grid(
    candidate: Rect,
    visible: Rect,
    grid: GridSpec,
    disable_snap: bool,
) -> Rect {
    if disable_snap || grid.columns == 0 || grid.rows == 0 {
        return candidate;
    }
    let cell_w = visible.width / f64::from(grid.columns);
    let cell_h = visible.height / f64::from(grid.rows);
    let snap = |val: f64, origin: f64, step: f64| -> f64 {
        origin + ((val - origin) / step).round() * step
    };
    let left = snap(candidate.x, visible.x, cell_w);
    let top = snap(candidate.y, visible.y, cell_h);
    let right = snap(candidate.max_x(), visible.x, cell_w).max(left + cell_w);
    let bottom = snap(candidate.max_y(), visible.y, cell_h).max(top + cell_h);
    Rect::new(left, top, right - left, bottom - top)
}

/// Resize two horizontally adjacent tiles together along their shared vertical edge,
/// clamping against both tiles' `WindowResizeLimits` and the `120 × 80 pt` floor.
#[must_use]
pub fn linked_resize_horizontal(
    left: Rect,
    left_limits: Option<&WindowResizeLimits>,
    right: Rect,
    right_limits: Option<&WindowResizeLimits>,
    delta_x: f64,
) -> (Rect, Rect) {
    let min_l = left_limits
        .and_then(|l| l.min_size.map(|s| s.width))
        .unwrap_or(MIN_TILE_WIDTH)
        .max(MIN_TILE_WIDTH);
    let min_r = right_limits
        .and_then(|l| l.min_size.map(|s| s.width))
        .unwrap_or(MIN_TILE_WIDTH)
        .max(MIN_TILE_WIDTH);

    let max_grow_left = (right.width - min_r).max(0.0);
    let max_shrink_left = (left.width - min_l).max(0.0);
    let clamped = delta_x.clamp(-max_shrink_left, max_grow_left);

    let new_left = Rect::new(left.x, left.y, left.width + clamped, left.height);
    let new_right = Rect::new(
        right.x + clamped,
        right.y,
        right.width - clamped,
        right.height,
    );
    (new_left, new_right)
}

/// Generate clean auto-layout tile arrangements for `window_count` windows on `visible`.
#[must_use]
pub fn auto_layout_grid(window_count: usize, visible: Rect, gap: f64) -> Vec<Rect> {
    if window_count == 0 {
        return Vec::new();
    }
    let cols = match window_count {
        1 => 1_usize,
        2..=4 => 2,
        _ => 3,
    };
    let rows = window_count.div_ceil(cols);
    let cols_f = f64::from(u32::try_from(cols).unwrap_or(1));
    let rows_f = f64::from(u32::try_from(rows).unwrap_or(1));
    let cell_w = (visible.width - gap * (cols_f + 1.0)) / cols_f;
    let cell_h = (visible.height - gap * (rows_f + 1.0)) / rows_f;
    (0..window_count)
        .map(|idx| {
            let c = f64::from(u32::try_from(idx % cols).unwrap_or(0));
            let r = f64::from(u32::try_from(idx / cols).unwrap_or(0));
            Rect::new(
                visible.x + gap + c * (cell_w + gap),
                visible.y + gap + r * (cell_h + gap),
                cell_w.max(MIN_TILE_WIDTH),
                cell_h.max(MIN_TILE_HEIGHT),
            )
        })
        .collect()
}

/// Validation warning or error found in a [`WorkspaceProfile`] draft.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftProblem {
    /// Optional window snapshot ID associated with this problem.
    pub window_id: Option<Uuid>,
    /// Human-readable diagnostic message.
    pub message: String,
}

/// Validate a profile draft (empty name, invalid title regexes, degenerate frames).
#[must_use]
pub fn validate_profile_draft(profile: &WorkspaceProfile) -> Vec<DraftProblem> {
    let mut problems = Vec::new();
    if profile.name.trim().is_empty() {
        problems.push(DraftProblem {
            window_id: None,
            message: "Profile name cannot be empty.".to_owned(),
        });
    }
    for win in &profile.windows {
        if win.frame.width < 1.0 || win.frame.height < 1.0 {
            problems.push(DraftProblem {
                window_id: Some(win.id),
                message: format!("Window for {} has zero area.", win.app.name),
            });
        }
        if let TitleMatch::Regex(pattern) = &win.title_match
            && Regex::new(pattern).is_err()
        {
            problems.push(DraftProblem {
                window_id: Some(win.id),
                message: format!("Invalid title regex '{pattern}' on {}.", win.app.name),
            });
        }
    }
    problems
}

/// Clamped column widths for the 3-column inline Workspace Studio layout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StudioColumnWidths {
    /// Left profile sidebar width in logical px (`0.0` when hidden).
    pub sidebar_w: f64,
    /// Center canvas width in logical px (guaranteed `>= 360.0` at `>= 960px` total width).
    pub canvas_w: f64,
    /// Right inspector width in logical px (`0.0` when collapsed).
    pub inspector_w: f64,
}

/// Compute non-overlapping, clamped widths for the 3-column Studio so narrow
/// windows (`960 × 640`) never crop panes or loop layout.
#[must_use]
pub fn compute_column_widths(
    total_w: f64,
    sidebar_shown: bool,
    sidebar_pref: f64,
    inspector_shown: bool,
    inspector_pref: f64,
) -> StudioColumnWidths {
    const MIN_CANVAS: f64 = 360.0;
    const MIN_SIDE: f64 = 180.0;
    let mut sidebar_w = if sidebar_shown {
        sidebar_pref.clamp(MIN_SIDE, 320.0)
    } else {
        0.0
    };
    let mut inspector_w = if inspector_shown {
        inspector_pref.clamp(220.0, 380.0)
    } else {
        0.0
    };
    let max_chrome = (total_w - MIN_CANVAS).max(0.0);
    if sidebar_w + inspector_w > max_chrome && (sidebar_w + inspector_w) > 0.0 {
        let ratio = max_chrome / (sidebar_w + inspector_w);
        sidebar_w *= ratio;
        inspector_w *= ratio;
    }
    let canvas_w = (total_w - sidebar_w - inspector_w).max(MIN_CANVAS);
    StudioColumnWidths {
        sidebar_w,
        canvas_w,
        inspector_w,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AppRef, SpacePlacement};
    use crate::profile::WindowSnapshot;

    fn disp(uuid: &str, x: f64, y: f64, w: f64, h: f64) -> DisplayIdentity {
        DisplayIdentity {
            uuid: uuid.to_owned(),
            name: uuid.to_owned(),
            vendor_id: 0,
            model_id: 0,
            serial: 0,
            frame: Rect::new(x, y, w, h),
            visible_frame: Rect::new(x, y + 25.0, w, h - 25.0),
            is_main: x == 0.0 && y == 0.0,
            is_built_in: true,
            scale: 2.0,
        }
    }

    #[test]
    fn viewport_round_trips_negative_secondary_display_coords() {
        let displays = vec![
            disp("LEFT", -1920.0, -200.0, 1920.0, 1080.0),
            disp("MAIN", 0.0, 0.0, 1440.0, 900.0),
        ];
        let vp = CanvasViewport::fit_displays(&displays, 800.0, 500.0, 24.0);
        let world = Point::new(-1500.0, -100.0);
        let canvas = vp.world_to_canvas(world);
        let back = vp.canvas_to_world(canvas);
        assert!((back.x - world.x).abs() < 0.01);
        assert!((back.y - world.y).abs() < 0.01);
    }

    #[test]
    fn linked_resize_clamps_to_minimum_floor() {
        let left = Rect::new(0.0, 0.0, 300.0, 600.0);
        let right = Rect::new(300.0, 0.0, 300.0, 600.0);
        let (l, r) = linked_resize_horizontal(left, None, right, None, 500.0);
        assert!((r.width - MIN_TILE_WIDTH).abs() < 0.01);
        assert!((l.width - (600.0 - MIN_TILE_WIDTH)).abs() < 0.01);
    }

    #[test]
    fn column_widths_guarantee_360px_canvas_at_960px_window() {
        let cols = compute_column_widths(960.0, true, 300.0, true, 360.0);
        assert!(cols.canvas_w >= 360.0);
        assert!((cols.sidebar_w + cols.canvas_w + cols.inspector_w - 960.0).abs() < 0.5);
    }

    #[test]
    fn draft_session_tracks_dirty_and_undo_redo() {
        let p = WorkspaceProfile::new(Uuid::nil(), "Work", "MAIN", 0);
        let mut draft = DraftSession::new(p);
        assert!(!draft.is_dirty());
        draft.apply(|w| w.name = "Focus".to_owned());
        assert!(draft.is_dirty());
        assert_eq!(draft.working().name, "Focus");
        assert!(draft.undo());
        assert!(!draft.is_dirty());
        assert!(draft.redo());
        assert_eq!(draft.working().name, "Focus");
    }

    #[test]
    fn validate_catches_invalid_title_regex() {
        let mut p = WorkspaceProfile::new(Uuid::nil(), "Bad", "MAIN", 0);
        p.windows.push(WindowSnapshot {
            id: Uuid::from_u128(1),
            app: AppRef::new(Some("com.apple.Safari"), "Safari"),
            title: None,
            title_match: TitleMatch::Regex("[unclosed".to_owned()),
            document_path: None,
            index_in_app: 0,
            display_uuid: "MAIN".to_owned(),
            frame: Rect::new(0.0, 0.0, 800.0, 600.0),
            relative_frame: Rect::new(0.0, 0.0, 0.5, 0.5),
            placement: SpacePlacement::Desktop { number: 1 },
            is_minimized: false,
            is_full_screen: false,
            z_index: 0,
            restore: true,
            origin: crate::profile::WindowOrigin::Captured,
            zone_name: None,
            stage: None,
            resize_limits: None,
        });
        let probs = validate_profile_draft(&p);
        assert_eq!(probs.len(), 1);
    }
}
