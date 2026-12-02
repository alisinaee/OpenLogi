//! Single owner for interactive Studio / Live canvas edits:
//! grid snapping, magnetic neighbour/center alignment, 4-sided linked sibling resize,
//! overlap lock, display containment, and Alt/Option bypass.

use openlogi_core::workspaces::CanvasTools;
use uuid::Uuid;

use crate::model::Rect;
use crate::profile::WindowResizeLimits;
use crate::studio_map::{MIN_TILE_HEIGHT, MIN_TILE_WIDTH};

/// Tolerance in points for considering two neighbour edges shared/aligned for link resize.
const LINK_EDGE_TOL_PT: f64 = 2.0;

/// One canvas tile known to the interactive tool engine.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasTile {
    /// Tile UUID.
    pub id: Uuid,
    /// Current bounds in global display points.
    pub rect: Rect,
    /// Optional app-reported minimum/maximum size constraints.
    pub limits: Option<WindowResizeLimits>,
    /// Locked tiles cannot be resized by linked neighbours or displaced.
    pub locked: bool,
}

/// Which edges of a tile are being dragged during a resize operation.
#[expect(
    clippy::struct_excessive_bools,
    reason = "represents independent active resize edges (left, right, top, bottom)"
)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResizeEdges {
    /// Moving left edge.
    pub left: bool,
    /// Moving right edge.
    pub right: bool,
    /// Moving top edge.
    pub top: bool,
    /// Moving bottom edge.
    pub bottom: bool,
}

/// Type of interactive edit applied to a tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind {
    /// Moving a tile without changing width/height.
    Move,
    /// Resizing one or more edges of a tile.
    Resize(ResizeEdges),
}

/// Proposed edit submitted to [`apply_edit`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileEdit {
    /// Target tile UUID.
    pub id: Uuid,
    /// Unsnapped proposed bounds before tools are applied.
    pub proposed: Rect,
    /// Move vs resize edge flags.
    pub kind: EditKind,
}

/// Axis of an alignment guide emitted during a drag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuideOrientation {
    /// Vertical line at constant `position = x`, spanning `start..=end` along Y.
    Vertical,
    /// Horizontal line at constant `position = y`, spanning `start..=end` along X.
    Horizontal,
}

/// Visual alignment guide emitted by grid or magnet snapping.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Guide {
    /// Vertical or horizontal axis.
    pub orientation: GuideOrientation,
    /// Coordinate on the perpendicular axis (`x` for vertical, `y` for horizontal).
    pub position: f64,
    /// Span start on the guide axis.
    pub start: f64,
    /// Span end on the guide axis.
    pub end: f64,
}

/// Output of [`apply_edit`]: updated tile bounds, alignment guides, and linked-neighbour ghosts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EditResult {
    /// Updated rectangles `(tile_id, rect)` (edited tile plus any linked neighbours).
    pub changed: Vec<(Uuid, Rect)>,
    /// Alignment guides to draw over the canvas while dragging.
    pub guides: Vec<Guide>,
    /// Ghost previews of linked neighbours affected by this edit.
    pub ghosts: Vec<(Uuid, Rect)>,
}

fn tile_min_size(limits: Option<&WindowResizeLimits>) -> (f64, f64) {
    let min_w = limits
        .and_then(|l| l.min_size.map(|s| s.width))
        .unwrap_or(MIN_TILE_WIDTH)
        .max(MIN_TILE_WIDTH);
    let min_h = limits
        .and_then(|l| l.min_size.map(|s| s.height))
        .unwrap_or(MIN_TILE_HEIGHT)
        .max(MIN_TILE_HEIGHT);
    (min_w, min_h)
}

fn enforce_min_rect(rect: Rect, min_w: f64, min_h: f64, kind: EditKind, orig: Rect) -> Rect {
    let mut r = rect;
    match kind {
        EditKind::Move => {
            r.width = r.width.max(min_w);
            r.height = r.height.max(min_h);
        }
        EditKind::Resize(edges) => {
            if r.width < min_w {
                if edges.left && !edges.right {
                    r.x = orig.max_x() - min_w;
                }
                r.width = min_w;
            }
            if r.height < min_h {
                if edges.top && !edges.bottom {
                    r.y = orig.max_y() - min_h;
                }
                r.height = min_h;
            }
        }
    }
    r
}

fn grid_lines_for_display(display: Rect, tools: &CanvasTools) -> (Vec<f64>, Vec<f64>) {
    let grid = tools.grid.clamped();
    let step_x = display.width / f64::from(grid.columns);
    let step_y = display.height / f64::from(grid.rows);
    let xs = (0..=grid.columns)
        .map(|i| display.x + f64::from(i) * step_x)
        .collect();
    let ys = (0..=grid.rows)
        .map(|i| display.y + f64::from(i) * step_y)
        .collect();
    (xs, ys)
}

/// A magnet edge: its coordinate, and the span it covers on the other axis.
type MagnetEdge = (f64, f64, f64);

fn magnet_targets(
    edited_id: Uuid,
    tiles: &[CanvasTile],
    display: Rect,
) -> (Vec<MagnetEdge>, Vec<MagnetEdge>) {
    let mut xs = vec![
        (display.x, display.y, display.max_y()),
        (display.mid_x(), display.y, display.max_y()),
        (display.max_x(), display.y, display.max_y()),
    ];
    let mut ys = vec![
        (display.y, display.x, display.max_x()),
        (display.mid_y(), display.x, display.max_x()),
        (display.max_y(), display.x, display.max_x()),
    ];
    for t in tiles {
        if t.id == edited_id {
            continue;
        }
        xs.push((t.rect.x, t.rect.y, t.rect.max_y()));
        xs.push((t.rect.max_x(), t.rect.y, t.rect.max_y()));
        ys.push((t.rect.y, t.rect.x, t.rect.max_x()));
        ys.push((t.rect.max_y(), t.rect.x, t.rect.max_x()));
    }
    (xs, ys)
}

fn snap_coord(
    val: f64,
    grid_vals: &[f64],
    magnet_vals: &[MagnetEdge],
    grid_on: bool,
    magnet_on: bool,
    magnet_thresh: f64,
) -> Option<(f64, Option<MagnetEdge>)> {
    let mut best_grid: Option<(f64, f64)> = None;
    if grid_on {
        for &g in grid_vals {
            let d = (val - g).abs();
            if best_grid.is_none_or(|(_, bd)| d < bd) {
                best_grid = Some((g, d));
            }
        }
    }
    let mut best_magnet: Option<(f64, f64, f64, f64)> = None;
    if magnet_on {
        for &(m, s, e) in magnet_vals {
            let d = (val - m).abs();
            if d <= magnet_thresh && best_magnet.is_none_or(|(_, _, _, bd)| d < bd) {
                best_magnet = Some((m, s, e, d));
            }
        }
    }
    match (best_magnet, best_grid) {
        (Some((m, s, e, md)), Some((g, gd))) => {
            if md <= gd {
                Some((m, Some((m, s, e))))
            } else {
                Some((g, None))
            }
        }
        (Some((m, s, e, _)), None) => Some((m, Some((m, s, e)))),
        (None, Some((g, _))) => Some((g, None)),
        (None, None) => None,
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one exhaustive match or pipeline over its cases; each step is short and splitting would only move them apart"
)]
fn snap_bounds(
    proposed: Rect,
    edited_id: Uuid,
    kind: EditKind,
    tiles: &[CanvasTile],
    display: Rect,
    tools: &CanvasTools,
) -> (Rect, Vec<Guide>) {
    let (grid_cols, grid_rows) = grid_lines_for_display(display, tools);
    let (magnet_cols, magnet_rows) = magnet_targets(edited_id, tiles, display);
    let mag_thresh = f64::from(tools.magnet_threshold_pt.max(1));
    let mut out = proposed;
    let mut guides = Vec::new();

    match kind {
        EditKind::Move => {
            // Check left vs right edge independently; whichever needs less correction wins.
            let left_cand = snap_coord(
                out.x,
                &grid_cols,
                &magnet_cols,
                tools.grid_enabled,
                tools.magnet_enabled,
                mag_thresh,
            );
            let right_cand = snap_coord(
                out.max_x(),
                &grid_cols,
                &magnet_cols,
                tools.grid_enabled,
                tools.magnet_enabled,
                mag_thresh,
            );
            match (left_cand, right_cand) {
                (Some((lx, lg)), Some((rx, rg))) => {
                    if (lx - out.x).abs() <= (rx - out.max_x()).abs() {
                        out.x = lx;
                        if let Some((pos, s, e)) = lg {
                            guides.push(Guide {
                                orientation: GuideOrientation::Vertical,
                                position: pos,
                                start: s.min(out.y),
                                end: e.max(out.max_y()),
                            });
                        }
                    } else {
                        out.x = rx - out.width;
                        if let Some((pos, s, e)) = rg {
                            guides.push(Guide {
                                orientation: GuideOrientation::Vertical,
                                position: pos,
                                start: s.min(out.y),
                                end: e.max(out.max_y()),
                            });
                        }
                    }
                }
                (Some((lx, lg)), None) => {
                    out.x = lx;
                    if let Some((pos, s, e)) = lg {
                        guides.push(Guide {
                            orientation: GuideOrientation::Vertical,
                            position: pos,
                            start: s.min(out.y),
                            end: e.max(out.max_y()),
                        });
                    }
                }
                (None, Some((rx, rg))) => {
                    out.x = rx - out.width;
                    if let Some((pos, s, e)) = rg {
                        guides.push(Guide {
                            orientation: GuideOrientation::Vertical,
                            position: pos,
                            start: s.min(out.y),
                            end: e.max(out.max_y()),
                        });
                    }
                }
                (None, None) => {}
            }

            let top_cand = snap_coord(
                out.y,
                &grid_rows,
                &magnet_rows,
                tools.grid_enabled,
                tools.magnet_enabled,
                mag_thresh,
            );
            let bot_cand = snap_coord(
                out.max_y(),
                &grid_rows,
                &magnet_rows,
                tools.grid_enabled,
                tools.magnet_enabled,
                mag_thresh,
            );
            match (top_cand, bot_cand) {
                (Some((ty, tg)), Some((by, bg))) => {
                    if (ty - out.y).abs() <= (by - out.max_y()).abs() {
                        out.y = ty;
                        if let Some((pos, s, e)) = tg {
                            guides.push(Guide {
                                orientation: GuideOrientation::Horizontal,
                                position: pos,
                                start: s.min(out.x),
                                end: e.max(out.max_x()),
                            });
                        }
                    } else {
                        out.y = by - out.height;
                        if let Some((pos, s, e)) = bg {
                            guides.push(Guide {
                                orientation: GuideOrientation::Horizontal,
                                position: pos,
                                start: s.min(out.x),
                                end: e.max(out.max_x()),
                            });
                        }
                    }
                }
                (Some((ty, tg)), None) => {
                    out.y = ty;
                    if let Some((pos, s, e)) = tg {
                        guides.push(Guide {
                            orientation: GuideOrientation::Horizontal,
                            position: pos,
                            start: s.min(out.x),
                            end: e.max(out.max_x()),
                        });
                    }
                }
                (None, Some((by, bg))) => {
                    out.y = by - out.height;
                    if let Some((pos, s, e)) = bg {
                        guides.push(Guide {
                            orientation: GuideOrientation::Horizontal,
                            position: pos,
                            start: s.min(out.x),
                            end: e.max(out.max_x()),
                        });
                    }
                }
                (None, None) => {}
            }
        }
        EditKind::Resize(edges) => {
            if edges.left
                && let Some((lx, lg)) = snap_coord(
                    out.x,
                    &grid_cols,
                    &magnet_cols,
                    tools.grid_enabled,
                    tools.magnet_enabled,
                    mag_thresh,
                )
            {
                let right = out.max_x();
                if right - lx >= MIN_TILE_WIDTH {
                    out.x = lx;
                    out.width = right - lx;
                    if let Some((pos, s, e)) = lg {
                        guides.push(Guide {
                            orientation: GuideOrientation::Vertical,
                            position: pos,
                            start: s.min(out.y),
                            end: e.max(out.max_y()),
                        });
                    }
                }
            }
            if edges.right
                && let Some((rx, rg)) = snap_coord(
                    out.max_x(),
                    &grid_cols,
                    &magnet_cols,
                    tools.grid_enabled,
                    tools.magnet_enabled,
                    mag_thresh,
                )
                && rx - out.x >= MIN_TILE_WIDTH
            {
                out.width = rx - out.x;
                if let Some((pos, s, e)) = rg {
                    guides.push(Guide {
                        orientation: GuideOrientation::Vertical,
                        position: pos,
                        start: s.min(out.y),
                        end: e.max(out.max_y()),
                    });
                }
            }
            if edges.top
                && let Some((ty, tg)) = snap_coord(
                    out.y,
                    &grid_rows,
                    &magnet_rows,
                    tools.grid_enabled,
                    tools.magnet_enabled,
                    mag_thresh,
                )
            {
                let bot = out.max_y();
                if bot - ty >= MIN_TILE_HEIGHT {
                    out.y = ty;
                    out.height = bot - ty;
                    if let Some((pos, s, e)) = tg {
                        guides.push(Guide {
                            orientation: GuideOrientation::Horizontal,
                            position: pos,
                            start: s.min(out.x),
                            end: e.max(out.max_x()),
                        });
                    }
                }
            }
            if edges.bottom
                && let Some((by, bg)) = snap_coord(
                    out.max_y(),
                    &grid_rows,
                    &magnet_rows,
                    tools.grid_enabled,
                    tools.magnet_enabled,
                    mag_thresh,
                )
                && by - out.y >= MIN_TILE_HEIGHT
            {
                out.height = by - out.y;
                if let Some((pos, s, e)) = bg {
                    guides.push(Guide {
                        orientation: GuideOrientation::Horizontal,
                        position: pos,
                        start: s.min(out.x),
                        end: e.max(out.max_x()),
                    });
                }
            }
        }
    }

    if !tools.show_guides {
        guides.clear();
    }
    (out, guides)
}

fn spans_overlap(a0: f64, a1: f64, b0: f64, b1: f64) -> bool {
    a1.min(b1) - a0.max(b0) > LINK_EDGE_TOL_PT
}

#[expect(
    clippy::too_many_lines,
    reason = "handles all 4 shared-boundary axes symmetrically with neighbor min-size clamping"
)]
fn apply_linked_neighbors(
    orig: &CanvasTile,
    mut target_rect: Rect,
    edges: ResizeEdges,
    tiles: &[CanvasTile],
) -> (Rect, Vec<(Uuid, Rect)>) {
    let mut linked_updates: Vec<(Uuid, Rect)> = Vec::new();
    let (self_min_w, self_min_h) = tile_min_size(orig.limits.as_ref());

    if edges.right {
        let shared_x = orig.rect.max_x();
        let neighbors: Vec<&CanvasTile> = tiles
            .iter()
            .filter(|t| {
                t.id != orig.id
                    && !t.locked
                    && (t.rect.x - shared_x).abs() <= LINK_EDGE_TOL_PT
                    && spans_overlap(t.rect.y, t.rect.max_y(), orig.rect.y, orig.rect.max_y())
            })
            .collect();
        if !neighbors.is_empty() {
            let max_edge = neighbors
                .iter()
                .map(|n| {
                    let (mw, _) = tile_min_size(n.limits.as_ref());
                    n.rect.max_x() - mw
                })
                .fold(f64::INFINITY, f64::min);
            let min_edge = orig.rect.x + self_min_w;
            let new_edge = target_rect.max_x().clamp(min_edge, max_edge.max(min_edge));
            target_rect.width = new_edge - target_rect.x;
            for n in neighbors {
                let nr = Rect::new(
                    new_edge,
                    n.rect.y,
                    (n.rect.max_x() - new_edge).max(MIN_TILE_WIDTH),
                    n.rect.height,
                );
                linked_updates.push((n.id, nr));
            }
        }
    }

    if edges.left {
        let shared_x = orig.rect.x;
        let neighbors: Vec<&CanvasTile> = tiles
            .iter()
            .filter(|t| {
                t.id != orig.id
                    && !t.locked
                    && (t.rect.max_x() - shared_x).abs() <= LINK_EDGE_TOL_PT
                    && spans_overlap(t.rect.y, t.rect.max_y(), orig.rect.y, orig.rect.max_y())
            })
            .collect();
        if !neighbors.is_empty() {
            let min_edge = neighbors
                .iter()
                .map(|n| {
                    let (mw, _) = tile_min_size(n.limits.as_ref());
                    n.rect.x + mw
                })
                .fold(f64::NEG_INFINITY, f64::max);
            let max_edge = orig.rect.max_x() - self_min_w;
            let new_edge = target_rect.x.clamp(min_edge.min(max_edge), max_edge);
            let right = target_rect.max_x();
            target_rect.x = new_edge;
            target_rect.width = right - new_edge;
            for n in neighbors {
                let nr = Rect::new(
                    n.rect.x,
                    n.rect.y,
                    (new_edge - n.rect.x).max(MIN_TILE_WIDTH),
                    n.rect.height,
                );
                linked_updates.push((n.id, nr));
            }
        }
    }

    if edges.bottom {
        let shared_y = orig.rect.max_y();
        let neighbors: Vec<&CanvasTile> = tiles
            .iter()
            .filter(|t| {
                t.id != orig.id
                    && !t.locked
                    && (t.rect.y - shared_y).abs() <= LINK_EDGE_TOL_PT
                    && spans_overlap(t.rect.x, t.rect.max_x(), orig.rect.x, orig.rect.max_x())
            })
            .collect();
        if !neighbors.is_empty() {
            let max_edge = neighbors
                .iter()
                .map(|n| {
                    let (_, mh) = tile_min_size(n.limits.as_ref());
                    n.rect.max_y() - mh
                })
                .fold(f64::INFINITY, f64::min);
            let min_edge = orig.rect.y + self_min_h;
            let new_edge = target_rect.max_y().clamp(min_edge, max_edge.max(min_edge));
            target_rect.height = new_edge - target_rect.y;
            for n in neighbors {
                let nr = Rect::new(
                    n.rect.x,
                    new_edge,
                    n.rect.width,
                    (n.rect.max_y() - new_edge).max(MIN_TILE_HEIGHT),
                );
                linked_updates.push((n.id, nr));
            }
        }
    }

    if edges.top {
        let shared_y = orig.rect.y;
        let neighbors: Vec<&CanvasTile> = tiles
            .iter()
            .filter(|t| {
                t.id != orig.id
                    && !t.locked
                    && (t.rect.max_y() - shared_y).abs() <= LINK_EDGE_TOL_PT
                    && spans_overlap(t.rect.x, t.rect.max_x(), orig.rect.x, orig.rect.max_x())
            })
            .collect();
        if !neighbors.is_empty() {
            let min_edge = neighbors
                .iter()
                .map(|n| {
                    let (_, mh) = tile_min_size(n.limits.as_ref());
                    n.rect.y + mh
                })
                .fold(f64::NEG_INFINITY, f64::max);
            let max_edge = orig.rect.max_y() - self_min_h;
            let new_edge = target_rect.y.clamp(min_edge.min(max_edge), max_edge);
            let bot = target_rect.max_y();
            target_rect.y = new_edge;
            target_rect.height = bot - new_edge;
            for n in neighbors {
                let nr = Rect::new(
                    n.rect.x,
                    n.rect.y,
                    n.rect.width,
                    (new_edge - n.rect.y).max(MIN_TILE_HEIGHT),
                );
                linked_updates.push((n.id, nr));
            }
        }
    }

    (target_rect, linked_updates)
}

fn rects_overlap(a: Rect, b: Rect) -> bool {
    a.x < b.max_x() - 0.5 && a.max_x() > b.x + 0.5 && a.y < b.max_y() - 0.5 && a.max_y() > b.y + 0.5
}

fn prevent_overlap(
    orig: Rect,
    mut rect: Rect,
    kind: EditKind,
    edited_id: Uuid,
    tiles: &[CanvasTile],
    linked_ids: &[Uuid],
) -> Rect {
    for other in tiles {
        if other.id == edited_id || linked_ids.contains(&other.id) {
            continue;
        }
        if !rects_overlap(rect, other.rect) {
            continue;
        }
        match kind {
            EditKind::Move => {
                // Push back along the shortest penetration axis; if still overlapping, revert to orig.
                let push_left = other.rect.x - rect.max_x();
                let push_right = other.rect.max_x() - rect.x;
                let push_up = other.rect.y - rect.max_y();
                let push_down = other.rect.max_y() - rect.y;
                let candidates = [
                    Rect::new(rect.x + push_left, rect.y, rect.width, rect.height),
                    Rect::new(rect.x + push_right, rect.y, rect.width, rect.height),
                    Rect::new(rect.x, rect.y + push_up, rect.width, rect.height),
                    Rect::new(rect.x, rect.y + push_down, rect.width, rect.height),
                ];
                let best = candidates
                    .into_iter()
                    .filter(|c| !rects_overlap(*c, other.rect))
                    .min_by(|a, b| {
                        let da = (a.x - rect.x).hypot(a.y - rect.y);
                        let db = (b.x - rect.x).hypot(b.y - rect.y);
                        da.total_cmp(&db)
                    });
                rect = best.unwrap_or(orig);
            }
            EditKind::Resize(edges) => {
                if edges.right && orig.max_x() <= other.rect.x + 0.5 && rect.max_x() > other.rect.x
                {
                    rect.width = (other.rect.x - rect.x).max(MIN_TILE_WIDTH);
                }
                if edges.left && orig.x >= other.rect.max_x() - 0.5 && rect.x < other.rect.max_x() {
                    let right = rect.max_x();
                    rect.x = other.rect.max_x().min(right - MIN_TILE_WIDTH);
                    rect.width = right - rect.x;
                }
                if edges.bottom && orig.max_y() <= other.rect.y + 0.5 && rect.max_y() > other.rect.y
                {
                    rect.height = (other.rect.y - rect.y).max(MIN_TILE_HEIGHT);
                }
                if edges.top && orig.y >= other.rect.max_y() - 0.5 && rect.y < other.rect.max_y() {
                    let bot = rect.max_y();
                    rect.y = other.rect.max_y().min(bot - MIN_TILE_HEIGHT);
                    rect.height = bot - rect.y;
                }
            }
        }
    }
    rect
}

fn clamp_inside_display(mut rect: Rect, display: Rect, kind: EditKind) -> Rect {
    let w = rect.width.min(display.width);
    let h = rect.height.min(display.height);
    match kind {
        EditKind::Move => {
            rect.width = w;
            rect.height = h;
            rect.x = rect
                .x
                .clamp(display.x, (display.max_x() - w).max(display.x));
            rect.y = rect
                .y
                .clamp(display.y, (display.max_y() - h).max(display.y));
        }
        EditKind::Resize(_) => {
            let x = rect.x.max(display.x);
            let y = rect.y.max(display.y);
            let max_w = (display.max_x() - x).max(MIN_TILE_WIDTH.min(display.width));
            let max_h = (display.max_y() - y).max(MIN_TILE_HEIGHT.min(display.height));
            rect.x = x;
            rect.y = y;
            rect.width = rect.width.min(max_w);
            rect.height = rect.height.min(max_h);
        }
    }
    rect
}

/// Apply an interactive move or resize edit with configured [`CanvasTools`].
///
/// Order: min-size floor → (if not `bypass`) grid vs magnet snap → linked neighbours
/// → overlap lock → keep inside display.
#[must_use]
pub fn apply_edit(
    edit: &TileEdit,
    tiles: &[CanvasTile],
    display: Rect,
    tools: &CanvasTools,
    bypass: bool,
) -> EditResult {
    let Some(orig) = tiles.iter().find(|t| t.id == edit.id) else {
        return EditResult::default();
    };
    if orig.locked {
        return EditResult {
            changed: vec![(orig.id, orig.rect)],
            guides: Vec::new(),
            ghosts: Vec::new(),
        };
    }

    let (min_w, min_h) = tile_min_size(orig.limits.as_ref());
    let mut current = enforce_min_rect(edit.proposed, min_w, min_h, edit.kind, orig.rect);
    let mut guides = Vec::new();

    if !bypass && (tools.grid_enabled || tools.magnet_enabled) {
        let (snapped, g) = snap_bounds(current, orig.id, edit.kind, tiles, display, tools);
        current = enforce_min_rect(snapped, min_w, min_h, edit.kind, orig.rect);
        guides = g;
    }

    let mut linked_updates = Vec::new();
    if !bypass
        && tools.link_enabled
        && let EditKind::Resize(edges) = edit.kind
    {
        let (adj, updates) = apply_linked_neighbors(orig, current, edges, tiles);
        current = adj;
        linked_updates = updates;
    }

    let linked_ids: Vec<Uuid> = linked_updates.iter().map(|(id, _)| *id).collect();
    if !bypass && tools.overlap_lock {
        current = prevent_overlap(orig.rect, current, edit.kind, orig.id, tiles, &linked_ids);
    }

    if tools.keep_inside {
        current = clamp_inside_display(current, display, edit.kind);
    }

    let mut changed = vec![(orig.id, current)];
    changed.extend(linked_updates.iter().copied());
    EditResult {
        changed,
        guides,
        ghosts: linked_updates,
    }
}

#[cfg(test)]
mod tests {
    use openlogi_core::workspaces::GridSpec;

    use super::*;
    use crate::model::Size;

    fn display_1200x600() -> Rect {
        Rect::new(0.0, 0.0, 1200.0, 600.0)
    }

    fn tools_default() -> CanvasTools {
        CanvasTools {
            grid_enabled: true,
            grid: GridSpec {
                columns: 12,
                rows: 6,
                gap: 0,
            },
            show_grid_lines: true,
            magnet_enabled: false,
            magnet_threshold_pt: 8,
            link_enabled: false,
            overlap_lock: false,
            keep_inside: true,
            snap_to_zones: true,
            show_guides: true,
        }
    }

    #[test]
    fn grid_only_snaps_to_nearest_cell_line() {
        let id = Uuid::from_u128(1);
        let tiles = vec![CanvasTile {
            id,
            rect: Rect::new(0.0, 0.0, 400.0, 300.0),
            limits: None,
            locked: false,
        }];
        let res = apply_edit(
            &TileEdit {
                id,
                proposed: Rect::new(92.0, 108.0, 400.0, 300.0),
                kind: EditKind::Move,
            },
            &tiles,
            display_1200x600(),
            &tools_default(),
            false,
        );
        let (_, r) = res.changed[0];
        assert!((r.x - 100.0).abs() < 0.01);
        assert!((r.y - 100.0).abs() < 0.01);
    }

    #[test]
    fn magnet_beats_grid_when_nearer_and_emits_guides() {
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        let tiles = vec![
            CanvasTile {
                id: a,
                rect: Rect::new(0.0, 0.0, 400.0, 300.0),
                limits: None,
                locked: false,
            },
            CanvasTile {
                id: b,
                rect: Rect::new(430.0, 0.0, 200.0, 300.0),
                limits: None,
                locked: false,
            },
        ];
        let mut tools = tools_default();
        tools.magnet_enabled = true;
        tools.magnet_threshold_pt = 8;
        // Grid lines are at 400 and 500; neighbour `b` left edge is at 430.
        // Moving `a` to x = 26 -> right edge is 426 (4 pt from magnet 430 vs 26 pt from grid 400).
        let res = apply_edit(
            &TileEdit {
                id: a,
                proposed: Rect::new(26.0, 0.0, 400.0, 300.0),
                kind: EditKind::Move,
            },
            &tiles,
            display_1200x600(),
            &tools,
            false,
        );
        let (_, r) = res.changed[0];
        assert!((r.max_x() - 430.0).abs() < 0.01);
        assert!(
            res.guides
                .iter()
                .any(|g| g.orientation == GuideOrientation::Vertical
                    && (g.position - 430.0).abs() < 0.01)
        );
    }

    #[test]
    fn link_resizes_two_neighbors_on_horizontal_and_vertical_axes() {
        let main_id = Uuid::from_u128(10);
        let right_top = Uuid::from_u128(11);
        let right_bot = Uuid::from_u128(12);
        let below_a = Uuid::from_u128(13);
        let below_b = Uuid::from_u128(14);

        let mut tools = tools_default();
        tools.grid_enabled = false;
        tools.link_enabled = true;

        // Horizontal link across 2 right neighbors.
        let tiles_h = vec![
            CanvasTile {
                id: main_id,
                rect: Rect::new(0.0, 0.0, 400.0, 600.0),
                limits: None,
                locked: false,
            },
            CanvasTile {
                id: right_top,
                rect: Rect::new(400.0, 0.0, 300.0, 300.0),
                limits: None,
                locked: false,
            },
            CanvasTile {
                id: right_bot,
                rect: Rect::new(400.0, 300.0, 300.0, 300.0),
                limits: Some(WindowResizeLimits {
                    min_size: Some(Size::new(200.0, 100.0)),
                    max_size: None,
                    ..WindowResizeLimits::default()
                }),
                locked: false,
            },
        ];
        let res_h = apply_edit(
            &TileEdit {
                id: main_id,
                proposed: Rect::new(0.0, 0.0, 560.0, 600.0),
                kind: EditKind::Resize(ResizeEdges {
                    right: true,
                    ..ResizeEdges::default()
                }),
            },
            &tiles_h,
            display_1200x600(),
            &tools,
            false,
        );
        // right_bot has min width 200 -> max_x = 700 -> boundary clamps at 500!
        assert_eq!(res_h.changed.len(), 3);
        assert!((res_h.changed[0].1.width - 500.0).abs() < 0.01);
        assert!((res_h.changed[1].1.x - 500.0).abs() < 0.01);
        assert!((res_h.changed[2].1.width - 200.0).abs() < 0.01);

        // Vertical link across 2 bottom neighbors.
        let tiles_v = vec![
            CanvasTile {
                id: main_id,
                rect: Rect::new(0.0, 0.0, 600.0, 300.0),
                limits: None,
                locked: false,
            },
            CanvasTile {
                id: below_a,
                rect: Rect::new(0.0, 300.0, 300.0, 300.0),
                limits: None,
                locked: false,
            },
            CanvasTile {
                id: below_b,
                rect: Rect::new(300.0, 300.0, 300.0, 300.0),
                limits: None,
                locked: false,
            },
        ];
        let res_v = apply_edit(
            &TileEdit {
                id: main_id,
                proposed: Rect::new(0.0, 0.0, 600.0, 420.0),
                kind: EditKind::Resize(ResizeEdges {
                    bottom: true,
                    ..ResizeEdges::default()
                }),
            },
            &tiles_v,
            display_1200x600(),
            &tools,
            false,
        );
        assert_eq!(res_v.changed.len(), 3);
        assert!((res_v.changed[0].1.height - 420.0).abs() < 0.01);
        assert!((res_v.changed[1].1.y - 420.0).abs() < 0.01);
        assert!((res_v.changed[2].1.height - 180.0).abs() < 0.01);
    }

    #[test]
    fn overlap_lock_keep_inside_and_bypass_behave_as_specified() {
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        let tiles = vec![
            CanvasTile {
                id: a,
                rect: Rect::new(0.0, 0.0, 300.0, 300.0),
                limits: None,
                locked: false,
            },
            CanvasTile {
                id: b,
                rect: Rect::new(350.0, 0.0, 300.0, 300.0),
                limits: None,
                locked: false,
            },
        ];
        let mut tools = tools_default();
        tools.grid_enabled = false;
        tools.overlap_lock = true;

        // Overlap lock prevents resizing into `b`.
        let locked_resize = apply_edit(
            &TileEdit {
                id: a,
                proposed: Rect::new(0.0, 0.0, 500.0, 300.0),
                kind: EditKind::Resize(ResizeEdges {
                    right: true,
                    ..ResizeEdges::default()
                }),
            },
            &tiles,
            display_1200x600(),
            &tools,
            false,
        );
        assert!((locked_resize.changed[0].1.max_x() - 350.0).abs() < 0.01);

        // Keep inside prevents escaping display bounds.
        let kept = apply_edit(
            &TileEdit {
                id: a,
                proposed: Rect::new(-80.0, 500.0, 300.0, 300.0),
                kind: EditKind::Move,
            },
            &tiles,
            display_1200x600(),
            &tools,
            false,
        );
        assert!(kept.changed[0].1.x >= 0.0 && kept.changed[0].1.max_y() <= 600.0);

        // Bypass (Option key) skips snapping and overlap lock, keeping free placement inside display.
        tools.grid_enabled = true;
        let bypassed = apply_edit(
            &TileEdit {
                id: a,
                proposed: Rect::new(47.0, 19.0, 420.0, 300.0),
                kind: EditKind::Move,
            },
            &tiles,
            display_1200x600(),
            &tools,
            true,
        );
        assert!((bypassed.changed[0].1.x - 47.0).abs() < 0.01);
        assert!((bypassed.changed[0].1.y - 19.0).abs() < 0.01);
        assert!(bypassed.guides.is_empty());
    }
}
