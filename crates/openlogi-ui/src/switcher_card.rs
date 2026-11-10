//! The app switcher card: the rows of tiles the overlay draws while the switcher
//! button is held, and the designer previews and edits.
//!
//! Both draw through [`canvas_card`], so the designer's preview is the card the
//! user actually sees. This module does no layout: every position and size is a
//! rectangle the layout already computed, multiplied by `scale`. Row titles come
//! from the caller, because each binary localizes its own strings.

use std::collections::BTreeMap;

use gpui::{
    AnyElement, FontWeight, Hsla, IntoElement, ParentElement, Pixels, SharedString, Styled, div,
    img, px,
};
use openlogi_core::switcher_layout::{CanvasView, ViewEntry, ViewRow, Visibility, logical_px};

/// The card's fill, shared so the designer draws the same surface.
pub const CARD: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.11,
    a: 0.94,
};
/// The card's outline.
const BORDER: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 1.0,
    a: 0.08,
};
/// A tile's fill.
const TILE: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.20,
    a: 1.0,
};
/// A selected tile's fill.
const TILE_SELECTED: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.27,
    a: 1.0,
};
/// A shortcut or other action tile's fill.
const ACTION: Hsla = Hsla {
    h: 150.0 / 360.0,
    s: 0.10,
    l: 0.19,
    a: 1.0,
};
/// The selection outline, also the hover outline of a clickable tile.
pub const SELECTED: Hsla = Hsla {
    h: 0.58,
    s: 0.75,
    l: 0.56,
    a: 1.0,
};
/// Row titles, and the fallback letter's tint.
const LABEL: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.62,
    a: 1.0,
};
/// Tile names.
const TEXT: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.92,
    a: 1.0,
};
/// Muted hues for the letter a tile falls back to when it has no icon.
const LETTER_HUES: [f32; 8] = [0.02, 0.09, 0.33, 0.47, 0.58, 0.67, 0.78, 0.92];

/// Whether a tile is the selected one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selected {
    /// The pointer is on this tile.
    Yes,
    /// It is not.
    No,
}

/// Everything one tile face needs to draw itself at a scale.
pub struct Face<'a> {
    /// What the tile shows.
    pub entry: &'a ViewEntry,
    /// Rendered icon file per app id.
    pub icons: &'a BTreeMap<String, String>,
    /// The tile's width in drawn px (layout size × scale).
    pub w: f32,
    /// The tile's height in drawn px (layout size × scale).
    pub h: f32,
    /// The scale the tile is drawn at, used for text and icon sizes.
    pub scale: f32,
    /// Whether the name is drawn under the icon.
    pub labels: bool,
    /// Whether the tile is wide enough for the larger name size.
    pub wide: bool,
    /// Whether the pointer is on this tile.
    pub selected: Selected,
}

/// The fallback letter's hue for `name`: stable for one name, spread across the set.
fn letter_hue(name: &str) -> f32 {
    let sum: usize = name.bytes().map(usize::from).sum();
    LETTER_HUES[sum % LETTER_HUES.len()]
}

/// The label text and icon path a tile shows.
fn describe(entry: &ViewEntry, icons: &BTreeMap<String, String>) -> (String, Option<String>, bool) {
    match entry {
        ViewEntry::Window(window) => {
            let name = if window.title.is_empty() {
                window.app.display_name.clone()
            } else {
                window.title.clone()
            };
            (name, icons.get(&window.app.id).cloned(), true)
        }
        ViewEntry::App(app) => (
            app.app.display_name.clone(),
            icons.get(&app.app.id).cloned(),
            app.open,
        ),
        ViewEntry::Action(action) => (
            action.custom_label().unwrap_or_default().to_owned(),
            None,
            true,
        ),
        ViewEntry::EmptySlot => (String::new(), None, false),
    }
}

/// One tile's face: its icon, or the first letter of its name without one, and
/// its name under it. The selected tile is outlined in the accent colour.
#[must_use]
pub fn tile_face(face: &Face<'_>) -> AnyElement {
    let side = face.w.min(face.h);
    if matches!(face.entry, ViewEntry::EmptySlot) {
        // An empty slot is a quiet outline, not a tile with a missing name.
        return div()
            .w(px(face.w))
            .h(px(face.h))
            .rounded(tile_radius(face.w, face.h, face.scale))
            .bg(gpui::white().opacity(0.03))
            .border_1()
            .border_color(gpui::white().opacity(0.08))
            .into_any_element();
    }
    let (name, icon, running) = describe(face.entry, face.icons);
    let icon_px = (side * 0.55).clamp(4.0, 64.0 * face.scale);
    let icon_el = if let Some(path) = icon {
        img(std::path::PathBuf::from(path))
            .w(px(icon_px))
            .h(px(icon_px))
            .into_any_element()
    } else {
        let letter = name
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_default();
        let tint = Hsla {
            h: letter_hue(&name),
            s: 0.35,
            l: 0.45,
            a: 1.0,
        };
        div()
            .w(px(icon_px))
            .h(px(icon_px))
            .rounded(px(icon_px * 0.25))
            .bg(tint)
            .flex()
            .items_center()
            .justify_center()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(TEXT)
            .text_size(px(icon_px * 0.5))
            .child(letter)
            .into_any_element()
    };
    let fill = match face.entry {
        ViewEntry::Action(_) => ACTION,
        ViewEntry::Window(_) | ViewEntry::App(_) | ViewEntry::EmptySlot => TILE,
    };
    let fill = if face.selected == Selected::Yes {
        TILE_SELECTED
    } else {
        fill
    };
    let label_px = (if face.wide { 13.0 } else { 11.0 } * face.scale).max(4.0);
    let mut root = div()
        .w(px(face.w))
        .h(px(face.h))
        .p(px(4.0 * face.scale))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(2.0 * face.scale))
        .rounded(tile_radius(face.w, face.h, face.scale))
        .border_2()
        .border_color(if face.selected == Selected::Yes {
            SELECTED
        } else {
            fill
        })
        .bg(fill)
        .opacity(if running { 1.0 } else { 0.55 })
        .child(icon_el);
    if face.labels && face.h >= 40.0 * face.scale {
        root = root.child(
            div()
                .max_w(px((face.w - 8.0 * face.scale).max(0.0)))
                .truncate()
                .text_size(px(label_px))
                .text_color(TEXT)
                .child(SharedString::from(name)),
        );
    }
    root.into_any_element()
}

/// Draw the card for `view` at `scale`: each row's title, then each tile at its
/// rectangle. `row_title` names each row in the caller's locale.
pub fn canvas_card(
    view: &CanvasView,
    scale: f32,
    row_title: &dyn Fn(&ViewRow) -> SharedString,
) -> impl IntoElement + use<> {
    let at = |v: u32| px(logical_px(v) * scale);
    let labels = view.labels == Visibility::Shown;
    let mut children: Vec<AnyElement> = Vec::new();
    for row in &view.rows {
        if let Some(title) = row.title {
            children.push(
                div()
                    .absolute()
                    .left(at(title.x))
                    .top(at(title.y))
                    .w(at(title.w))
                    .h(at(title.h))
                    .text_size(px((11.0 * scale).max(4.0)))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(LABEL)
                    .child(SharedString::from(row_title(row).to_uppercase()))
                    .into_any_element(),
            );
        }
        for (index, tile) in row.tiles.iter().enumerate() {
            let selected = if view
                .cursor
                .is_some_and(|(id, slot)| id == row.id && usize::from(slot) == index)
            {
                Selected::Yes
            } else {
                Selected::No
            };
            let face = Face {
                entry: &tile.entry,
                icons: &view.icons,
                w: logical_px(tile.rect.w) * scale,
                h: logical_px(tile.rect.h) * scale,
                scale,
                labels,
                wide: logical_px(tile.rect.w) >= 2.0 * tile_stride(view),
                selected,
            };
            children.push(
                div()
                    .absolute()
                    .left(at(tile.rect.x))
                    .top(at(tile.rect.y))
                    .child(tile_face(&face))
                    .into_any_element(),
            );
        }
    }
    div()
        .relative()
        .w(at(view.w))
        .h(at(view.h))
        .rounded(px(18.0 * scale))
        .bg(CARD)
        .border_1()
        .border_color(BORDER)
        .shadow_lg()
        .children(children)
}

/// The corner radius of a tile `w` by `h` px drawn at `scale`, so a layer over
/// the tile can follow its corners.
#[must_use]
pub fn tile_radius(w: f32, h: f32, scale: f32) -> Pixels {
    px((w.min(h) / 5.0).min(10.0 * scale))
}

/// One cell plus one gap, in layout px: the stride a tile of width `w` cells spans.
fn tile_stride(view: &CanvasView) -> f32 {
    logical_px(view.cell.px() + view.cell.gap())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_name_always_gets_the_same_letter_tint() {
        assert_eq!(letter_hue("Safari"), letter_hue("Safari"));
        assert!(LETTER_HUES.contains(&letter_hue("Mail")));
    }
}
