//! Pure zone-editing rules for the Layout Editor: even grids, merging a set of
//! zones into one rectangle, and the zone name a window is tagged with.
//!
//! Nothing here touches the agent or the draft. The editor calls these on
//! `ZoneLayout` values and writes the results back through the usual paths.

use openlogi_workspaces_core::layout::{NormalizedRect, Zone, ZoneLayout};
use openlogi_workspaces_core::model::AppRef;
use uuid::Uuid;

/// Largest row or column count the grid steppers offer.
pub(super) const MAX_GRID_DIM: u16 = 6;

/// Area tolerance for the exact-rectangle test on normalized coordinates.
const AREA_EPS: f64 = 1e-6;

/// Tolerance for matching a zone edge to a grid line.
const GRID_EPS: f64 = 1e-4;

/// Why a set of zones cannot be merged into one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MergeError {
    /// Fewer than two zones are selected.
    TooFew,
    /// The selected zones leave a gap, overlap, or do not fill their bounding box.
    NotRectangle,
}

/// Step a grid dimension by `delta`, staying within `1..=MAX_GRID_DIM`.
pub(super) fn step_grid_dim(current: u16, delta: i16) -> u16 {
    let next = i32::from(current) + i32::from(delta);
    u16::try_from(next.clamp(1, i32::from(MAX_GRID_DIM))).unwrap_or(1)
}

/// The `(rows, cols)` of `layout` when it is an even grid — every zone the
/// same `1/cols` x `1/rows` cell and one zone per cell — else `None` (a
/// merged, split or uneven preset layout has no grid size to show).
pub(super) fn grid_dims(layout: &ZoneLayout) -> Option<(u16, u16)> {
    let first = layout.zones.first()?;
    if first.rect.width <= 0.0 || first.rect.height <= 0.0 {
        return None;
    }
    let cols = (1.0 / first.rect.width).round();
    let rows = (1.0 / first.rect.height).round();
    if !(1.0..=f64::from(MAX_GRID_DIM)).contains(&cols)
        || !(1.0..=f64::from(MAX_GRID_DIM)).contains(&rows)
    {
        return None;
    }
    let (cell_w, cell_h) = (1.0 / cols, 1.0 / rows);
    let on_cell = |z: &Zone| {
        (z.rect.width - cell_w).abs() < GRID_EPS
            && (z.rect.height - cell_h).abs() < GRID_EPS
            && ((z.rect.x / cell_w) - (z.rect.x / cell_w).round()).abs() < GRID_EPS
            && ((z.rect.y / cell_h) - (z.rect.y / cell_h).round()).abs() < GRID_EPS
    };
    let mut cells: Vec<(i64, i64)> = Vec::with_capacity(layout.zones.len());
    for zone in &layout.zones {
        if !on_cell(zone) {
            return None;
        }
        #[expect(
            clippy::cast_possible_truncation,
            reason = "cell indices are rounded and bounded by MAX_GRID_DIM"
        )]
        cells.push((
            (zone.rect.y / cell_h).round() as i64,
            (zone.rect.x / cell_w).round() as i64,
        ));
    }
    cells.sort_unstable();
    cells.dedup();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "both values were range-checked against MAX_GRID_DIM above"
    )]
    let (rows, cols) = (rows as u16, cols as u16);
    (cells.len() == usize::from(rows) * usize::from(cols) && layout.zones.len() == cells.len())
        .then_some((rows, cols))
}

/// An even `rows` x `cols` grid of zones in row-major order, both dimensions
/// clamped to `1..=MAX_GRID_DIM`.
pub(super) fn grid_layout(rows: u16, cols: u16, gap: f64) -> ZoneLayout {
    let rows = rows.clamp(1, MAX_GRID_DIM);
    let cols = cols.clamp(1, MAX_GRID_DIM);
    let row_frac = 1.0 / f64::from(rows);
    let col_frac = 1.0 / f64::from(cols);
    let mut zones = Vec::with_capacity(usize::from(rows) * usize::from(cols));
    for row in 0..rows {
        for col in 0..cols {
            let index = u16::try_from(zones.len()).unwrap_or(u16::MAX);
            zones.push(Zone {
                id: Uuid::new_v4(),
                index,
                rect: NormalizedRect::new(
                    f64::from(col) * col_frac,
                    f64::from(row) * row_frac,
                    col_frac,
                    row_frac,
                ),
                label: None,
            });
        }
    }
    ZoneLayout {
        id: Uuid::nil(),
        name: format!("{rows}x{cols}"),
        display_uuid: None,
        gap,
        zones,
    }
}

/// The bounding rectangle of the selected zones, when they tile it exactly.
///
/// Zones are inside their bounding box by construction, so the union is a
/// rectangle exactly when the zones do not overlap and their areas add up to
/// the box's area. Ids that are not in `layout` are ignored.
pub(super) fn merge_bounds(
    layout: &ZoneLayout,
    ids: &[Uuid],
) -> Result<NormalizedRect, MergeError> {
    let picked: Vec<&Zone> = layout
        .zones
        .iter()
        .filter(|z| ids.contains(&z.id))
        .collect();
    if picked.len() < 2 {
        return Err(MergeError::TooFew);
    }
    let x0 = picked
        .iter()
        .map(|z| z.rect.x)
        .fold(f64::INFINITY, f64::min);
    let y0 = picked
        .iter()
        .map(|z| z.rect.y)
        .fold(f64::INFINITY, f64::min);
    let x1 = picked
        .iter()
        .map(|z| z.rect.x + z.rect.width)
        .fold(f64::NEG_INFINITY, f64::max);
    let y1 = picked
        .iter()
        .map(|z| z.rect.y + z.rect.height)
        .fold(f64::NEG_INFINITY, f64::max);
    let box_area = (x1 - x0) * (y1 - y0);
    let total_area: f64 = picked.iter().map(|z| z.rect.width * z.rect.height).sum();
    if (box_area - total_area).abs() > AREA_EPS {
        return Err(MergeError::NotRectangle);
    }
    for (i, a) in picked.iter().enumerate() {
        for b in &picked[i + 1..] {
            let overlap_w =
                (a.rect.x + a.rect.width).min(b.rect.x + b.rect.width) - a.rect.x.max(b.rect.x);
            let overlap_h =
                (a.rect.y + a.rect.height).min(b.rect.y + b.rect.height) - a.rect.y.max(b.rect.y);
            if overlap_w > AREA_EPS && overlap_h > AREA_EPS {
                return Err(MergeError::NotRectangle);
            }
        }
    }
    Ok(NormalizedRect::new(x0, y0, x1 - x0, y1 - y0))
}

/// Replace the selected zones with one zone covering their bounding box.
///
/// The merged zone keeps the id of the earliest selected zone and takes its
/// position in the order; indices are renumbered. Returns that id.
pub(super) fn merge_zones(layout: &mut ZoneLayout, ids: &[Uuid]) -> Result<Uuid, MergeError> {
    let rect = merge_bounds(layout, ids)?;
    let first = layout
        .zones
        .iter()
        .position(|z| ids.contains(&z.id))
        .ok_or(MergeError::TooFew)?;
    let keep = layout.zones[first].id;
    layout.zones.retain(|z| !ids.contains(&z.id));
    layout.zones.insert(
        first,
        Zone {
            id: keep,
            index: 0,
            rect,
            label: None,
        },
    );
    reindex(layout);
    Ok(keep)
}

/// Renumber zones `0..n` in their current order.
pub(super) fn reindex(layout: &mut ZoneLayout) {
    for (i, z) in layout.zones.iter_mut().enumerate() {
        z.index = u16::try_from(i).unwrap_or(u16::MAX);
    }
}

/// Identity of the app a saved window belongs to: its bundle id, else its name.
pub(super) fn app_key(app: &AppRef) -> String {
    app.bundle_id.clone().unwrap_or_else(|| app.name.clone())
}

/// The zone name stored on a window snapped into `zone`: its label, or its
/// one-based number when it has none.
pub(super) fn zone_name(zone: &Zone) -> String {
    zone.label
        .clone()
        .unwrap_or_else(|| format!("Zone {}", zone.index + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids_of(layout: &ZoneLayout) -> Vec<Uuid> {
        layout.zones.iter().map(|z| z.id).collect()
    }

    fn assert_close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }

    #[test]
    fn steps_stay_within_bounds() {
        assert_eq!(step_grid_dim(1, -1), 1);
        assert_eq!(step_grid_dim(3, 1), 4);
        assert_eq!(step_grid_dim(6, 1), 6);
        assert_eq!(step_grid_dim(2, -5), 1);
    }

    #[test]
    fn grid_is_even_row_major_and_tiles_the_work_area() {
        let layout = grid_layout(2, 3, 8.0);
        assert_eq!(layout.zones.len(), 6);
        assert_eq!(layout.gap, 8.0);
        for (i, z) in layout.zones.iter().enumerate() {
            assert_eq!(usize::from(z.index), i);
            assert_close(z.rect.width, 1.0 / 3.0);
            assert_close(z.rect.height, 0.5);
        }
        assert_close(layout.zones[1].rect.x, 1.0 / 3.0);
        assert_close(layout.zones[3].rect.y, 0.5);
        let area: f64 = layout
            .zones
            .iter()
            .map(|z| z.rect.width * z.rect.height)
            .sum();
        assert_close(area, 1.0);
    }

    #[test]
    fn grid_clamps_dimensions() {
        assert_eq!(grid_layout(0, 9, 0.0).zones.len(), 6);
        assert_eq!(grid_layout(0, 0, 0.0).zones.len(), 1);
    }

    #[test]
    fn merging_adjacent_pair_yields_their_union() {
        let mut layout = grid_layout(1, 3, 0.0);
        let ids = ids_of(&layout);
        let merged = merge_zones(&mut layout, &ids[0..2]).expect("adjacent pair merges");
        assert_eq!(merged, ids[0]);
        assert_eq!(layout.zones.len(), 2);
        assert_close(layout.zones[0].rect.width, 2.0 / 3.0);
        assert_eq!(layout.zones[0].index, 0);
        assert_eq!(layout.zones[1].index, 1);
        assert_close(layout.zones[1].rect.x, 2.0 / 3.0);
    }

    #[test]
    fn merging_an_l_shape_is_rejected() {
        let layout = grid_layout(2, 2, 0.0);
        let ids = ids_of(&layout);
        assert_eq!(
            merge_bounds(&layout, &[ids[0], ids[1], ids[2]]),
            Err(MergeError::NotRectangle)
        );
    }

    #[test]
    fn merging_a_diagonal_pair_is_rejected() {
        let layout = grid_layout(2, 2, 0.0);
        let ids = ids_of(&layout);
        assert_eq!(
            merge_bounds(&layout, &[ids[0], ids[3]]),
            Err(MergeError::NotRectangle)
        );
    }

    #[test]
    fn merging_non_adjacent_zones_is_rejected() {
        let layout = grid_layout(1, 3, 0.0);
        let ids = ids_of(&layout);
        assert_eq!(
            merge_bounds(&layout, &[ids[0], ids[2]]),
            Err(MergeError::NotRectangle)
        );
    }

    #[test]
    fn merging_needs_two_zones() {
        let layout = grid_layout(2, 2, 0.0);
        let ids = ids_of(&layout);
        assert_eq!(merge_bounds(&layout, &[]), Err(MergeError::TooFew));
        assert_eq!(merge_bounds(&layout, &[ids[0]]), Err(MergeError::TooFew));
        assert_eq!(
            merge_bounds(&layout, &[ids[0], Uuid::nil()]),
            Err(MergeError::TooFew)
        );
    }

    #[test]
    fn merging_a_two_by_two_block_covers_the_whole_grid() {
        let mut layout = grid_layout(2, 2, 0.0);
        let ids = ids_of(&layout);
        merge_zones(&mut layout, &ids).expect("the full grid is a rectangle");
        assert_eq!(layout.zones.len(), 1);
        assert_close(layout.zones[0].rect.width, 1.0);
        assert_close(layout.zones[0].rect.height, 1.0);
    }

    #[test]
    fn zone_name_prefers_label_then_number() {
        let mut zone = grid_layout(1, 2, 0.0).zones.remove(1);
        assert_eq!(zone_name(&zone), "Zone 2");
        zone.label = Some("Editor".into());
        assert_eq!(zone_name(&zone), "Editor");
    }

    #[test]
    fn grid_dims_reads_back_every_even_grid() {
        for rows in 1..=MAX_GRID_DIM {
            for cols in 1..=MAX_GRID_DIM {
                assert_eq!(grid_dims(&grid_layout(rows, cols, 8.0)), Some((rows, cols)));
            }
        }
    }

    #[test]
    fn grid_dims_follows_the_quarters_preset() {
        use openlogi_workspaces_core::layout::LayoutPreset;
        let quarters = ZoneLayout::from_preset(Uuid::nil(), LayoutPreset::Quarters, "Q", None, 8.0);
        assert_eq!(grid_dims(&quarters), Some((2, 2)));
    }

    #[test]
    fn grid_dims_is_none_for_merged_or_uneven_layouts() {
        use openlogi_workspaces_core::layout::LayoutPreset;
        let mut merged = grid_layout(2, 2, 0.0);
        let ids = ids_of(&merged);
        merge_zones(&mut merged, &[ids[0], ids[1]]).expect("adjacent pair merges");
        assert_eq!(grid_dims(&merged), None);
        let two_thirds =
            ZoneLayout::from_preset(Uuid::nil(), LayoutPreset::TwoThirdsLeft, "2/3", None, 0.0);
        assert_eq!(grid_dims(&two_thirds), None);
    }
}
