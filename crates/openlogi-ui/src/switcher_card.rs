//! The app switcher card: the rows of windows and apps that the Actions Ring
//! overlay draws while the switcher button is held.
//!
//! The overlay and the settings app both draw this card, so the settings
//! preview is the same card the user sees on the desktop, not an imitation.
//! Row labels come from the caller, because each binary localizes its own
//! strings.

use std::path::PathBuf;

use gpui::{
    AnyElement, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Size, Styled, div, img, px, size,
};
use openlogi_core::switcher_layout::{CanvasView, ViewEntry};
use openlogi_core::switcher_rows::{SwitcherRow, SwitcherView};

/// Tile width and height, and the gap between tiles in a row.
pub const TILE_W: f32 = 88.0;
pub const TILE_H: f32 = 88.0;
pub const TILE_GAP: f32 = 8.0;
const ICON: f32 = 36.0;
const ROW_LABEL_H: f32 = 16.0;
const ROW_GAP: f32 = 12.0;
pub const CARD_PAD: f32 = 14.0;

/// The card's fill, shared so the settings editor draws the same surface.
pub const CARD: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.10,
    a: 0.94,
};
const TILE: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.20,
    a: 1.0,
};
const SELECTED: Hsla = Hsla {
    h: 0.58,
    s: 0.75,
    l: 0.56,
    a: 1.0,
};
const LABEL: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.62,
    a: 1.0,
};
const TEXT: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.92,
    a: 1.0,
};

/// One tile of a row: what it names, its icon when the agent sent one, and
/// whether its app is running.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub icon: Option<PathBuf>,
    pub running: bool,
}

/// The entries of `row`, in the order the agent sent them.
pub fn entries(view: &SwitcherView, row: SwitcherRow) -> Vec<Entry> {
    let entry = |app: &openlogi_core::app::ForegroundApp, running: bool, title: &str| Entry {
        name: if title.is_empty() {
            app.display_name.clone()
        } else {
            title.to_owned()
        },
        icon: view.icons.get(&app.id).map(PathBuf::from),
        running,
    };
    match row {
        SwitcherRow::Windows => view
            .windows
            .iter()
            .map(|window| entry(&window.app, true, &window.title))
            .collect(),
        app_row => view
            .rows
            .row(app_row)
            .iter()
            .map(|app| entry(&app.app, app.open, ""))
            .collect(),
    }
}

/// The rows that hold at least one entry, top first, with their entries.
pub fn filled_rows(view: &SwitcherView) -> Vec<(SwitcherRow, Vec<Entry>)> {
    SwitcherRow::ALL
        .into_iter()
        .map(|row| (row, entries(view, row)))
        .filter(|(_, entries)| !entries.is_empty())
        .collect()
}

/// The size of the card: as wide as its longest row, and one labelled band
/// per filled row.
pub fn card_size(view: &SwitcherView) -> Size<gpui::Pixels> {
    let rows = filled_rows(view);
    let widest = rows
        .iter()
        .map(|(_, entries)| entries.len())
        .max()
        .unwrap_or(1);
    let count = widest as f32;
    let bands = rows.len() as f32;
    size(
        px(count * TILE_W + (count - 1.0).max(0.0) * TILE_GAP + 2.0 * CARD_PAD),
        px(bands * (ROW_LABEL_H + TILE_H) + (bands - 1.0).max(0.0) * ROW_GAP + 2.0 * CARD_PAD),
    )
}

/// One tile: its icon, or the first letter of its name without one, and its
/// name under it. The selected tile is outlined in the accent colour.
pub fn tile(entry: &Entry, selected: bool) -> impl IntoElement + use<> {
    let face = match &entry.icon {
        Some(icon) => img(icon.clone()).w(px(ICON)).h(px(ICON)).into_any_element(),
        None => {
            let letter = entry
                .name
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_default();
            div()
                .w(px(ICON))
                .h(px(ICON))
                .rounded(px(8.0))
                .bg(LABEL)
                .flex()
                .items_center()
                .justify_center()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(TEXT)
                .child(letter)
                .into_any_element()
        }
    };
    div()
        .w(px(TILE_W))
        .h(px(TILE_H))
        .p(px(6.0))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .rounded(px(10.0))
        .border_2()
        .border_color(if selected { SELECTED } else { TILE })
        .bg(TILE)
        .opacity(if entry.running { 1.0 } else { 0.55 })
        .child(face)
        .child(
            div()
                .max_w(px(TILE_W - 12.0))
                .truncate()
                .text_size(px(11.0))
                .text_color(TEXT)
                .child(SharedString::from(entry.name.clone())),
        )
}

/// Draw the card for `view`, outlining the entry the cursor is on. `row_label`
/// names each band in the caller's locale.
pub fn card(
    view: &SwitcherView,
    row_label: impl Fn(SwitcherRow) -> SharedString,
) -> impl IntoElement {
    let selected = view.row.zip(view.column);
    let bands = filled_rows(view)
        .into_iter()
        .map(|(row, entries)| {
            let selected_index = selected
                .filter(|(r, _)| *r == row)
                .map(|(_, column)| usize::from(column));
            band(&entries, selected_index, row_label(row))
        })
        .collect::<Vec<_>>();
    div()
        .flex()
        .flex_col()
        .gap(px(ROW_GAP))
        .items_center()
        .p(px(CARD_PAD))
        .rounded(px(14.0))
        .bg(CARD)
        .shadow_lg()
        .children(bands)
}

/// One labelled band of the card: its label over a row of tiles, with the
/// tile at `selected` outlined. Exposed so the settings editor can wrap each
/// band in its own drop target while drawing the same tiles.
pub fn band(entries: &[Entry], selected: Option<usize>, label: SharedString) -> impl IntoElement + use<> {
    let tiles: Vec<_> = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| tile(entry, selected == Some(index)).into_any_element())
        .collect();
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(4.0))
        .child(
            div()
                .h(px(ROW_LABEL_H))
                .text_size(px(11.0))
                .text_color(LABEL)
                .child(label),
        )
        .child(div().flex().flex_row().justify_center().gap(px(TILE_GAP)).children(tiles))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use openlogi_core::app::ForegroundApp;
    use openlogi_core::switcher_rows::{RowApp, SwitcherRows, SwitcherWindow};

    use super::*;

    fn app(id: &str) -> ForegroundApp {
        ForegroundApp {
            id: id.into(),
            display_name: id.to_uppercase(),
        }
    }

    fn view() -> SwitcherView {
        SwitcherView::new(
            vec![SwitcherWindow {
                id: 1,
                pid: 10,
                app: app("a"),
                title: String::new(),
            }],
            SwitcherRows {
                pinned: vec![RowApp {
                    app: app("p"),
                    open: false,
                }],
                recent: Vec::new(),
                most_used: Vec::new(),
            },
            BTreeMap::from([("a".to_owned(), "/icons/a.png".to_owned())]),
        )
    }

    #[test]
    fn rows_without_entries_are_not_drawn() {
        let rows = filled_rows(&view());
        let kinds: Vec<_> = rows.iter().map(|(row, _)| *row).collect();
        assert_eq!(kinds, [SwitcherRow::Windows, SwitcherRow::Pinned]);
    }

    #[test]
    fn a_window_is_named_by_its_app_and_an_app_by_its_row_entry() {
        let rows = filled_rows(&view());
        assert_eq!(
            rows[0].1,
            [Entry {
                name: "A".into(),
                icon: Some(PathBuf::from("/icons/a.png")),
                running: true,
            }],
            "titles are empty, so the app's name stands in"
        );
        assert_eq!(
            rows[1].1,
            [Entry {
                name: "P".into(),
                icon: None,
                running: false,
            }],
            "a pinned app that is not running is drawn faded, with no icon sent"
        );
    }

    #[test]
    fn the_card_is_as_wide_as_its_longest_row_and_as_tall_as_its_bands() {
        let one = card_size(&view());
        let mut wide = view();
        wide.windows.extend((2..=5).map(|id| SwitcherWindow {
            id,
            pid: 10,
            app: app("a"),
            title: String::new(),
        }));
        let widened = card_size(&wide);
        assert!(widened.width > one.width);
        assert!(one.height > px(2.0 * TILE_H), "two bands are drawn");
    }
}

/// The shared face of a canvas cell: its icon, or the first letter of its name,
/// and its name under it, filling `w` by `h` pixels. The selected cell is
/// outlined in the accent colour.
fn cell_face(entry: &Entry, selected: bool, w: f32, h: f32) -> impl IntoElement + use<> {
    let icon_px = (h * 0.4).clamp(12.0, ICON);
    let face = match &entry.icon {
        Some(icon) => img(icon.clone())
            .w(px(icon_px))
            .h(px(icon_px))
            .into_any_element(),
        None => {
            let letter = entry
                .name
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_default();
            div()
                .w(px(icon_px))
                .h(px(icon_px))
                .rounded(px(6.0))
                .bg(LABEL)
                .flex()
                .items_center()
                .justify_center()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(TEXT)
                .child(letter)
                .into_any_element()
        }
    };
    div()
        .w(px(w))
        .h(px(h))
        .p(px(4.0))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(2.0))
        .rounded(px(8.0))
        .border_2()
        .border_color(if selected { SELECTED } else { TILE })
        .bg(TILE)
        .opacity(if entry.running { 1.0 } else { 0.55 })
        .child(face)
        .child(
            div()
                .max_w(px(w - 8.0))
                .truncate()
                .text_size(px((w * 0.12).clamp(8.0, 11.0)))
                .text_color(TEXT)
                .child(SharedString::from(entry.name.clone())),
        )
}

/// The entry shown for a canvas cell: a window, an app, or an action's name.
fn canvas_entry(entry: &ViewEntry, running_ids: &[String]) -> Entry {
    match entry {
        ViewEntry::Window(window) => Entry {
            name: if window.title.is_empty() {
                window.app.display_name.clone()
            } else {
                window.title.clone()
            },
            icon: None,
            running: true,
        },
        ViewEntry::App(app) => Entry {
            name: app.app.display_name.clone(),
            icon: None,
            running: app.open || running_ids.contains(&app.app.id),
        },
        ViewEntry::Action(action) => Entry {
            name: action.custom_label().unwrap_or_default().to_owned(),
            icon: None,
            running: true,
        },
    }
}

/// Draw the canvas `view` at `scale`: each enabled section at its rectangle,
/// each filled cell in its grid box, and the cursor's cell outlined. Every
/// position and size is the layout's own, multiplied by `scale`, so the overlay
/// and the editor's preview draw the same thing.
pub fn canvas_card(view: &CanvasView, scale: f32) -> impl IntoElement + use<> {
    let at = |v: u32| px(v as f32 * scale);
    let running: Vec<String> = Vec::new();
    let sections: Vec<AnyElement> = view
        .sections
        .iter()
        .map(|section| {
            let cells: Vec<AnyElement> = section
                .cells
                .iter()
                .filter_map(|cell| {
                    let rect = section.grid.cell_rect(section.rect, cell.at.0, cell.at.1)?;
                    let selected = view.cursor == Some((section.id, cell.at));
                    let entry = canvas_entry(&cell.entry, &running);
                    Some(
                        div()
                            .absolute()
                            .left(at(rect.x - section.rect.x))
                            .top(at(rect.y - section.rect.y))
                            .child(cell_face(
                                &entry,
                                selected,
                                rect.w as f32 * scale,
                                rect.h as f32 * scale,
                            ))
                            .into_any_element(),
                    )
                })
                .collect();
            div()
                .absolute()
                .left(at(section.rect.x))
                .top(at(section.rect.y))
                .w(at(section.rect.w))
                .h(at(section.rect.h))
                .rounded(px(12.0 * scale))
                .bg(CARD)
                .children(cells)
                .into_any_element()
        })
        .collect();
    div()
        .relative()
        .w(at(view.canvas.w))
        .h(at(view.canvas.h))
        .rounded(px(14.0 * scale))
        .bg(CARD)
        .shadow_lg()
        .children(sections)
}
