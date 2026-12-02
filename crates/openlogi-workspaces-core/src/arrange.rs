//! Auto-layout arrangement engine shared by Live mode, the Arrange HUD, and Shortcuts.

use serde::{Deserialize, Serialize};

use openlogi_core::workspaces::{AutoLayoutPreset, WindowGaps};

use crate::layout::NormalizedRect;
use crate::model::{Rect, Size};
use crate::placement::project_normalized_with_gaps;

/// Aspect ratio above which a display is classified as ultrawide (`CenterFocus` offered first).
const ULTRAWIDE_ASPECT: f64 = 2.1;

/// Live or planned window descriptor passed to [`layout_frames`] and [`suggest`].
#[derive(Clone, Debug, PartialEq)]
pub struct ArrangeWindow {
    /// Window ID (or synthetic item index for planned items).
    pub id: u32,
    /// Process ID (`0` when planning unlaunched items).
    pub pid: i32,
    /// Current window rectangle (used for stable left-to-right spatial order).
    pub frame: Rect,
    /// Optional app-reported minimum window dimensions.
    pub min_size: Option<Size>,
    /// Whether this window is currently focused (promoted to main slot in `MainAndStack` / `CenterFocus`).
    pub is_focused: bool,
}

/// Stable identifier pairing a window's process ID and window ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WindowKey {
    /// Process ID.
    pub pid: i32,
    /// Window ID.
    pub window_id: u32,
}

/// One auto-layout offer with computed frames and minimum-size feasibility.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArrangeSuggestion {
    /// Preset family.
    pub preset: AutoLayoutPreset,
    /// Target frames for each input window.
    pub frames: Vec<(WindowKey, Rect)>,
    /// `false` if any window's `min_size` exceeds its assigned rectangle.
    pub fits: bool,
}

fn sorted_spatial(windows: &[ArrangeWindow]) -> Vec<&ArrangeWindow> {
    let mut refs: Vec<&ArrangeWindow> = windows.iter().collect();
    refs.sort_by(|a, b| {
        a.frame
            .mid_x()
            .total_cmp(&b.frame.mid_x())
            .then_with(|| a.frame.mid_y().total_cmp(&b.frame.mid_y()))
            .then_with(|| a.pid.cmp(&b.pid))
            .then_with(|| a.id.cmp(&b.id))
    });
    refs
}

/// Order with the focused window moved to index 0 (maintaining relative left-to-right order for the rest).
fn focused_first<'a>(ordered: &[&'a ArrangeWindow]) -> Vec<&'a ArrangeWindow> {
    let mut out = ordered.to_vec();
    if let Some(pos) = out.iter().position(|w| w.is_focused) {
        let focused = out.remove(pos);
        out.insert(0, focused);
    }
    out
}

fn grid_dimensions(n: usize) -> (usize, usize) {
    match n {
        0 | 1 => (1, 1),
        2 => (2, 1),
        3 | 4 => (2, 2),
        5 | 6 => (3, 2),
        _ => {
            let mut cols = 3usize;
            while cols * cols < n && cols < 6 {
                cols += 1;
            }
            let rows = n.div_ceil(cols);
            (cols, rows)
        }
    }
}

/// Compute target window frames for `preset` over `windows` inside `usable` with `gaps`.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "one exhaustive match or pipeline over its cases; each step is short and splitting would only move them apart"
)]
pub fn layout_frames(
    preset: AutoLayoutPreset,
    windows: &[ArrangeWindow],
    usable: Rect,
    gaps: WindowGaps,
) -> Vec<(WindowKey, Rect)> {
    if windows.is_empty() {
        return Vec::new();
    }
    let spatial = sorted_spatial(windows);
    let n = spatial.len();
    let count_f = f64::from(u32::try_from(n).unwrap_or(1));

    let (ordered, norms): (Vec<&ArrangeWindow>, Vec<NormalizedRect>) = match preset {
        AutoLayoutPreset::Columns => {
            let rects = (0..n)
                .map(|i| {
                    let i_f = f64::from(u32::try_from(i).unwrap_or(0));
                    NormalizedRect::new(i_f / count_f, 0.0, 1.0 / count_f, 1.0)
                })
                .collect();
            (spatial, rects)
        }
        AutoLayoutPreset::Rows => {
            let rects = (0..n)
                .map(|i| {
                    let i_f = f64::from(u32::try_from(i).unwrap_or(0));
                    NormalizedRect::new(0.0, i_f / count_f, 1.0, 1.0 / count_f)
                })
                .collect();
            (spatial, rects)
        }
        AutoLayoutPreset::Grid => {
            let (cols, rows) = grid_dimensions(n);
            let cols_f = f64::from(u32::try_from(cols).unwrap_or(1));
            let rows_f = f64::from(u32::try_from(rows).unwrap_or(1));
            let rects = (0..n)
                .map(|i| {
                    let r = i / cols;
                    let c = i % cols;
                    // On the last incomplete row, expand the last row's cells cleanly if aligned, or keep grid cells.
                    let row_items = if r == rows - 1 { n - r * cols } else { cols };
                    let w_f = f64::from(u32::try_from(row_items.max(1)).unwrap_or(1));
                    let _ = cols_f;
                    NormalizedRect::new(
                        f64::from(u32::try_from(c).unwrap_or(0)) / w_f,
                        f64::from(u32::try_from(r).unwrap_or(0)) / rows_f,
                        1.0 / w_f,
                        1.0 / rows_f,
                    )
                })
                .collect();
            (spatial, rects)
        }
        AutoLayoutPreset::MainAndStack => {
            let ord = focused_first(&spatial);
            let main_w = match n {
                1 => 1.0,
                2 => 2.0 / 3.0,
                _ => 0.5,
            };
            let mut rects = Vec::with_capacity(n);
            rects.push(NormalizedRect::new(0.0, 0.0, main_w, 1.0));
            let side_n = n.saturating_sub(1);
            if side_n > 0 {
                let side_h = 1.0 / f64::from(u32::try_from(side_n).unwrap_or(1));
                for i in 0..side_n {
                    rects.push(NormalizedRect::new(
                        main_w,
                        f64::from(u32::try_from(i).unwrap_or(0)) * side_h,
                        1.0 - main_w,
                        side_h,
                    ));
                }
            }
            (ord, rects)
        }
        AutoLayoutPreset::CenterFocus => {
            let ord = focused_first(&spatial);
            let mut rects = Vec::with_capacity(n);
            if n == 1 {
                rects.push(NormalizedRect::new(1.0 / 6.0, 0.0, 2.0 / 3.0, 1.0));
            } else {
                // Center column holds the focused window (`0.25..0.75`); left wing takes item 1,
                // right wing stacks remaining items.
                rects.push(NormalizedRect::new(0.25, 0.0, 0.5, 1.0));
                rects.push(NormalizedRect::new(0.0, 0.0, 0.25, 1.0));
                let right_n = n.saturating_sub(2);
                if right_n > 0 {
                    let rh = 1.0 / f64::from(u32::try_from(right_n).unwrap_or(1));
                    for i in 0..right_n {
                        rects.push(NormalizedRect::new(
                            0.75,
                            f64::from(u32::try_from(i).unwrap_or(0)) * rh,
                            0.25,
                            rh,
                        ));
                    }
                }
            }
            (ord, rects)
        }
    };

    ordered
        .into_iter()
        .zip(norms)
        .map(|(w, norm)| {
            let rect = project_normalized_with_gaps(norm, usable, gaps);
            (
                WindowKey {
                    pid: w.pid,
                    window_id: w.id,
                },
                rect,
            )
        })
        .collect()
}

/// Generate context-aware auto-layout offers for `windows` on `usable` with `gaps`.
#[must_use]
pub fn suggest(
    windows: &[ArrangeWindow],
    usable: Rect,
    gaps: WindowGaps,
) -> Vec<ArrangeSuggestion> {
    if windows.is_empty() {
        return Vec::new();
    }
    let ultrawide = usable.height > 0.0 && (usable.width / usable.height) > ULTRAWIDE_ASPECT;
    let mut presets = match windows.len() {
        1 => vec![AutoLayoutPreset::Columns, AutoLayoutPreset::CenterFocus],
        2 | 3 => vec![AutoLayoutPreset::Columns, AutoLayoutPreset::MainAndStack],
        _ => vec![AutoLayoutPreset::Grid, AutoLayoutPreset::MainAndStack],
    };
    if ultrawide {
        presets.retain(|p| *p != AutoLayoutPreset::CenterFocus);
        presets.insert(0, AutoLayoutPreset::CenterFocus);
    }

    presets
        .into_iter()
        .map(|preset| {
            let frames = layout_frames(preset, windows, usable, gaps);
            let fits = frames.iter().all(|(key, rect)| {
                windows
                    .iter()
                    .find(|w| w.pid == key.pid && w.id == key.window_id)
                    .and_then(|w| w.min_size)
                    .is_none_or(|min| {
                        rect.width + 0.5 >= min.width && rect.height + 0.5 >= min.height
                    })
            });
            ArrangeSuggestion {
                preset,
                frames,
                fits,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(id: u32, x: f64, focused: bool, min_size: Option<Size>) -> ArrangeWindow {
        ArrangeWindow {
            id,
            pid: 100,
            frame: Rect::new(x, 100.0, 400.0, 300.0),
            min_size,
            is_focused: focused,
        }
    }

    #[test]
    fn suggest_covers_one_through_six_windows_and_stable_left_to_right_order() {
        let usable = Rect::new(0.0, 25.0, 1600.0, 900.0);
        for count in 1..=6 {
            let wins: Vec<ArrangeWindow> = (0..count)
                .rev()
                .map(|i| {
                    win(
                        u32::try_from(i + 1).unwrap(),
                        f64::from(u32::try_from(i).unwrap()) * 200.0,
                        i == 0,
                        None,
                    )
                })
                .collect();
            let offers = suggest(&wins, usable, WindowGaps::default());
            assert!(!offers.is_empty());
            assert!(offers.iter().all(|o| o.frames.len() == count && o.fits));
        }

        // Unsorted input preserves left-to-right spatial order in Columns.
        let wins = vec![win(2, 900.0, false, None), win(1, 100.0, true, None)];
        let cols = layout_frames(
            AutoLayoutPreset::Columns,
            &wins,
            usable,
            WindowGaps::default(),
        );
        assert_eq!(cols[0].0.window_id, 1);
        assert!(cols[0].1.x < cols[1].1.x);
    }

    #[test]
    fn suggest_puts_center_focus_first_on_ultrawide_and_flags_min_size_overflow() {
        let ultrawide = Rect::new(0.0, 25.0, 3440.0, 1415.0);
        let wins = vec![
            win(1, 100.0, false, None),
            win(2, 600.0, true, None),
            win(3, 1200.0, false, None),
        ];
        let offers = suggest(&wins, ultrawide, WindowGaps::default());
        assert_eq!(offers[0].preset, AutoLayoutPreset::CenterFocus);
        // Focused window 2 lands in the center column (0.25..0.75 of 3440 = x ~ 860).
        assert_eq!(offers[0].frames[0].0.window_id, 2);
        assert!((offers[0].frames[0].1.x - 860.0).abs() < 1.0);

        // Min size too large sets `fits = false`.
        let small_disp = Rect::new(0.0, 0.0, 900.0, 600.0);
        let constrained = vec![
            win(1, 0.0, false, Some(Size::new(600.0, 400.0))),
            win(2, 300.0, false, Some(Size::new(600.0, 400.0))),
        ];
        let small_offers = suggest(&constrained, small_disp, WindowGaps::default());
        assert!(!small_offers[0].fits);
    }
}
