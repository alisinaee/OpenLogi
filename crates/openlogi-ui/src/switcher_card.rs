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
    hsla, img, prelude::FluentBuilder as _, px, svg,
};
use crate::switcher_palette::Palette;
use openlogi_core::binding::ActionRingIcon;
use openlogi_core::switcher_layout::{
    CanvasView, Freshness, Reading, TileStyle, ViewEntry, ViewRow, Visibility, Widget, WidgetView,
    logical_px,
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
    /// The Dock badge label for this tile's app, if it has one.
    pub badge: Option<&'a str>,
    /// The title of a widget tile, in the caller's locale. Unused by other tiles.
    pub title: SharedString,
    /// The colours the tile is drawn with.
    pub palette: Palette,
    /// The one muted line an unavailable widget tile shows instead of a value,
    /// in the caller's locale. Empty for every other tile.
    pub note: SharedString,
}

/// The fallback letter's hue for `name`: stable for one name, spread across the set.
fn letter_hue(name: &str) -> f32 {
    let sum: usize = name.bytes().map(usize::from).sum();
    LETTER_HUES[sum % LETTER_HUES.len()]
}

/// What a tile shows: its name, its icon, and whether it is dimmed or dotted.
struct Described {
    /// The label text.
    name: String,
    /// The rendered app icon file, if the entry is an app or window with one.
    icon: Option<String>,
    /// Whether the tile is drawn at full opacity.
    lit: bool,
    /// Whether the running-app dot is drawn.
    running: bool,
    /// The bundled SVG glyph of an action tile.
    glyph: Option<&'static str>,
}

/// The label text and icon a tile shows.
fn describe(entry: &ViewEntry, icons: &BTreeMap<String, String>) -> Described {
    match entry {
        ViewEntry::Window(window) => {
            let name = if window.title.is_empty() {
                window.app.display_name.clone()
            } else {
                window.title.clone()
            };
            Described {
                name,
                icon: icons.get(&window.app.id).cloned(),
                lit: true,
                running: false,
                glyph: None,
            }
        }
        ViewEntry::App(app) => Described {
            name: app.app.display_name.clone(),
            icon: icons.get(&app.app.id).cloned(),
            lit: app.open,
            running: app.open,
            glyph: None,
        },
        ViewEntry::Action(action) => Described {
            name: action.custom_label().unwrap_or_default().to_owned(),
            icon: None,
            lit: true,
            running: false,
            glyph: Some(
                action
                    .custom_icon()
                    .unwrap_or_else(|| ActionRingIcon::for_action(action.action()))
                    .asset_path(),
            ),
        },
        ViewEntry::EmptySlot | ViewEntry::Widget(_) => Described {
            name: String::new(),
            icon: None,
            lit: false,
            running: false,
            glyph: None,
        },
    }
}

/// The icon of a tile `icon_px` wide: an action's glyph, an app's icon file, or
/// the first letter of `name` on a tinted square without either.
fn icon_element(
    p: Palette,
    glyph: Option<&'static str>,
    icon: Option<String>,
    name: &str,
    icon_px: f32,
) -> AnyElement {
    if let Some(path) = glyph {
        svg()
            .path(path)
            .size(px(icon_px))
            .flex_none()
            .text_color(p.glyph)
            .into_any_element()
    } else if let Some(path) = icon {
        img(std::path::PathBuf::from(path))
            .w(px(icon_px))
            .h(px(icon_px))
            .flex_none()
            .into_any_element()
    } else {
        let letter = name
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_default();
        let tint = Hsla {
            h: letter_hue(name),
            s: 0.35,
            l: 0.45,
            a: 1.0,
        };
        div()
            .w(px(icon_px))
            .h(px(icon_px))
            .flex_none()
            .rounded(px(icon_px * 0.25))
            .bg(tint)
            .flex()
            .items_center()
            .justify_center()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(p.text)
            .text_size(px(icon_px * 0.5))
            .child(letter)
            .into_any_element()
    }
}

/// The Dock badge label of the app a tile shows, looked up by display name.
fn badge_for<'a>(entry: &ViewEntry, badges: &'a BTreeMap<String, String>) -> Option<&'a str> {
    let name = match entry {
        ViewEntry::Window(window) => &window.app.display_name,
        ViewEntry::App(app) => &app.app.display_name,
        ViewEntry::Action(_) | ViewEntry::EmptySlot | ViewEntry::Widget(_) => return None,
    };
    badges.get(name).map(String::as_str)
}

/// `label` cut to 3 characters, then an ellipsis.
fn badge_text(label: &str) -> String {
    let mut chars = label.chars();
    let head: String = chars.by_ref().take(3).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

/// A red pill at the top-right corner of its (relative) parent, the icon.
fn badge_pill(label: &str, scale: f32) -> AnyElement {
    let height = (14.0 * scale).max(4.0);
    div()
        .absolute()
        .top(px(-4.0 * scale))
        .right(px(-6.0 * scale))
        .min_w(px(height))
        .h(px(height))
        .px(px(3.0 * scale))
        .rounded_full()
        .bg(hsla(0.0, 0.78, 0.52, 1.0))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px((10.0 * scale).max(4.0)))
        .text_color(gpui::white())
        .child(SharedString::from(badge_text(label)))
        .into_any_element()
}

/// One tile's face: its icon, or the first letter of its name without one, and
/// its name under it. The selected tile is outlined in the accent colour.
#[must_use]
pub fn tile_face(face: &Face<'_>) -> AnyElement {
    let p = face.palette;
    let side = face.w.min(face.h);
    let tile_corner = tile_radius_scaled(face.w, face.h, face.scale, p.radius_scale);
    if matches!(face.entry, ViewEntry::EmptySlot) {
        // An empty slot is a quiet outline, not a tile with a missing name.
        return div()
            .w(px(face.w))
            .h(px(face.h))
            .rounded(tile_corner)
            .bg(gpui::white().opacity(0.03))
            .border_1()
            .border_color(gpui::white().opacity(0.08))
            .into_any_element();
    }
    if let ViewEntry::Widget(view) = face.entry {
        return widget_face(face, view);
    }
    let Described {
        name,
        icon,
        lit,
        running,
        glyph,
    } = describe(face.entry, face.icons);
    let show_label = face.labels && face.h >= 40.0 * face.scale;
    let icon_ratio = if show_label { 0.48 } else { 0.55 };
    let icon_px = (side * icon_ratio).clamp(4.0, 64.0 * face.scale);
    let icon_el = icon_element(p, glyph, icon, &name, icon_px);
    let icon_el = match face.badge {
        Some(label) => div()
            .relative()
            .w(px(icon_px))
            .h(px(icon_px))
            .flex_none()
            .child(icon_el)
            .child(badge_pill(label, face.scale))
            .into_any_element(),
        None => icon_el,
    };
    let fill = match face.entry {
        ViewEntry::Action(_) => p.action,
        ViewEntry::Window(_) | ViewEntry::App(_) | ViewEntry::EmptySlot | ViewEntry::Widget(_) => {
            p.tile
        }
    };
    let fill = if face.selected == Selected::Yes {
        p.tile_selected
    } else {
        fill
    };
    let label_px = (if face.wide { 13.0 } else { 11.0 } * face.scale).max(4.0);
    let (bg, border) = tile_surface(p, face.selected == Selected::Yes, fill);
    let bottom_pad = if running {
        p.tile_pad + 4.0
    } else {
        p.tile_pad
    };
    let mut root = div()
        .w(px(face.w))
        .h(px(face.h))
        .pt(px(p.tile_pad * face.scale))
        .px(px(p.tile_pad * face.scale))
        .pb(px(bottom_pad * face.scale))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(2.0 * face.scale))
        .rounded(tile_corner)
        .border_2()
        .border_color(border)
        .bg(bg)
        .opacity(if lit { 1.0 } else { 0.8 })
        .relative()
        .child(icon_el);
    if running {
        root = root.child(
            div()
                .absolute()
                .bottom(px(1.5 * face.scale))
                .left_0()
                .w_full()
                .flex()
                .justify_center()
                .child(
                    div()
                        .size(px((4.0 * face.scale).max(1.0)))
                        .rounded_full()
                        .bg(p.accent),
                ),
        );
    }
    if show_label {
        root = root.child(
            div()
                .flex_none()
                .max_w(px((face.w - 8.0 * face.scale).max(0.0)))
                .truncate()
                .text_size(px(label_px))
                .line_height(px((label_px * 1.25).ceil()))
                .text_color(p.text)
                .when(face.selected == Selected::Yes, |label| {
                    label.font_weight(FontWeight::SEMIBOLD)
                })
                .child(SharedString::from(name)),
        );
    }
    root.into_any_element()
}

/// The locale key of a widget's title, or `None` for a script widget, which
/// carries its own title. Callers resolve it in their own catalog.
#[must_use]
pub const fn widget_title_key(widget: &Widget) -> Option<&'static str> {
    match widget {
        Widget::Clock(_) => Some("app_switcher.widget_clock"),
        Widget::Cpu => Some("app_switcher.widget_cpu"),
        Widget::Memory => Some("app_switcher.widget_memory"),
        Widget::Storage => Some("app_switcher.widget_storage"),
        Widget::Network => Some("app_switcher.widget_network"),
        Widget::DeviceBattery => Some("app_switcher.widget_battery"),
        Widget::NowPlaying => Some("app_switcher.widget_now_playing"),
        Widget::KeyboardLayout => Some("app_switcher.widget_keyboard"),
        Widget::Script(_) => None,
    }
}


/// Whether a bar at `percent` is past its warning level for `widget`: 90 or
/// above for a load, 15 or below for a battery.
fn bar_is_alert(widget: &Widget, percent: u8) -> bool {
    match widget {
        Widget::DeviceBattery => percent <= 15,
        _ => percent >= 90,
    }
}

/// The primary text a reading draws: its value, `…` while waiting, and nothing
/// without one (the tile's note says why).
fn primary_text(reading: &Reading) -> String {
    match reading.freshness {
        Freshness::Waiting => "…".to_owned(),
        Freshness::Unavailable => String::new(),
        Freshness::Fresh => reading.primary.clone(),
    }
}

/// A widget tile: title, value, detail and an optional level bar.
/// The text bands a widget tile has room for, and its primary value's size.
/// The one decision of what a tile draws at its size; [`widget_face`] only draws it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct WidgetParts {
    /// Whether the title band is drawn.
    pub(crate) title: bool,
    /// Whether the secondary line is drawn.
    pub(crate) secondary: bool,
    /// The primary value's font size in logical px.
    pub(crate) primary_px: f32,
}

/// The height of the title band, in logical px at scale 1.
const TITLE_LINE: f32 = 14.0;

/// The parts of a widget tile `w × h` logical px at `scale`.
pub(crate) fn widget_parts(w: f32, h: f32, scale: f32) -> WidgetParts {
    WidgetParts {
        title: h >= 44.0 * scale,
        secondary: h >= 64.0 * scale,
        primary_px: (h * 0.32).min(w * 0.22).clamp(11.0 * scale, 34.0 * scale),
    }
}

fn widget_face(face: &Face<'_>, view: &WidgetView) -> AnyElement {
    let p = face.palette;
    let scale = face.scale;
    let fill = if face.selected == Selected::Yes {
        p.tile_selected
    } else {
        p.tile
    };
    let (bg, border) = tile_surface(p, face.selected == Selected::Yes, fill);
    let parts = widget_parts(face.w, face.h, scale);
    let pad = 8.0 * scale;
    let mut root = div()
        .w(px(face.w))
        .h(px(face.h))
        .p(px(pad))
        .flex()
        .flex_col()
        .justify_between()
        .rounded(tile_radius_scaled(face.w, face.h, scale, p.radius_scale))
        .border_2()
        .border_color(border)
        .bg(bg)
        .relative()
        .overflow_hidden()
        .children(parts.title.then(|| {
            div()
                .flex_none()
                .h(px(TITLE_LINE * scale))
                .line_height(px(TITLE_LINE * scale))
                .truncate()
                .text_size(px((10.0 * scale).max(4.0)))
                .text_color(p.label)
                .child(SharedString::from(face.title.to_uppercase()))
        }));
    let mut body = div().flex().flex_col();
    if view.reading.freshness == Freshness::Unavailable {
        if !face.note.is_empty() {
            body = body.child(
                div()
                    .truncate()
                    .text_size(px((11.0 * scale).max(4.0)))
                    .text_color(p.label)
                    .child(face.note.clone()),
            );
        }
    } else {
        body = body.child(
            div()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(parts.primary_px))
                .text_color(p.text)
                .child(SharedString::from(primary_text(&view.reading))),
        );
        if parts.secondary
            && !view.reading.secondary.is_empty()
            && view.reading.freshness == Freshness::Fresh
        {
            body = body.child(
                div()
                    .truncate()
                    .text_size(px((10.0 * scale).max(4.0)))
                    .text_color(p.label)
                    .child(SharedString::from(view.reading.secondary.clone())),
            );
        }
    }
    root = root.child(body);
    match (view.reading.percent, view.reading.freshness) {
        (Some(percent), Freshness::Fresh) => {
            let percent = percent.min(100);
            let color = if bar_is_alert(&view.widget, percent) {
                p.alert
            } else {
                p.accent
            };
            let bar_w = (face.w - 2.0 * pad).max(0.0);
            root = root.child(
                div()
                    .w(px(bar_w))
                    .h(px((3.0 * scale).max(1.0)))
                    .rounded_full()
                    .bg(gpui::white().opacity(0.08))
                    .child(
                        div()
                            .w(px(bar_w * f32::from(percent) / 100.0))
                            .h_full()
                            .rounded_full()
                            .bg(color),
                    ),
            );
        }
        _ => root = root.child(div().h(px((3.0 * scale).max(1.0)))),
    }
    root.into_any_element()
}

/// The fill and outline of a tile in `style`. A selected tile always shows the
/// accent outline; a bare selected tile also gets a faint accent fill.
fn tile_surface(p: Palette, selected: bool, fill: Hsla) -> (Hsla, Hsla) {
    let clear = gpui::transparent_black();
    match (p.tile_style, selected) {
        (TileStyle::Bare, true) => (
            Hsla {
                a: 0.10,
                ..p.accent
            },
            p.accent,
        ),
        (_, true) => (fill, p.accent),
        (TileStyle::Filled, false) => (fill, fill),
        (TileStyle::Outlined, false) => (clear, p.border),
        (TileStyle::Bare, false) => (clear, clear),
    }
}

/// One small tile per page, at its tab rectangle: the shown page lit, the one
/// under the pointer outlined.
fn page_tabs(
    p: Palette,
    view: &CanvasView,
    scale: f32,
    page_title: &dyn Fn(usize, &str) -> SharedString,
) -> Vec<AnyElement> {
    let at = |v: u32| px(logical_px(v) * scale);
    let mut tabs: Vec<AnyElement> = Vec::new();
    for (index, rect) in view.tabs.iter().enumerate() {
        let current = usize::from(view.page) == index;
        let pointed = view.tab_cursor.is_some_and(|tab| usize::from(tab) == index);
        let name = view.pages.get(index).map_or("", String::as_str);
        tabs.push(
            div()
                .absolute()
                .left(at(rect.x))
                .top(at(rect.y))
                .w(at(rect.w))
                .h(at(rect.h))
                .px(px(4.0 * scale))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0 * scale * p.radius_scale))
                .border_2()
                .border_color(if pointed {
                    p.accent
                } else {
                    gpui::transparent_black()
                })
                .bg(gpui::white().opacity(if current { 0.16 } else { 0.06 }))
                .overflow_hidden()
                .text_size(px((11.0 * scale).max(4.0)))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if current { p.text } else { p.label })
                .child(div().truncate().child(page_title(index, name)))
                .into_any_element(),
        );
    }
    tabs
}

/// Draw the card for `view` at `scale`: each row's title, then each tile at its
/// rectangle. `row_title` names each row, `widget_title` each widget and
/// `page_title` each page tab (given its index and the name in the view; the
/// first page's name is empty) in the caller's locale.
pub fn canvas_card(
    view: &CanvasView,
    scale: f32,
    row_title: &dyn Fn(&ViewRow) -> SharedString,
    widget_title: &dyn Fn(&Widget) -> SharedString,
    widget_note: &dyn Fn(&Widget) -> SharedString,
    page_title: &dyn Fn(usize, &str) -> SharedString,
) -> impl IntoElement + use<> {
    let at = |v: u32| px(logical_px(v) * scale);
    let labels = view.labels == Visibility::Shown;
    let mut children: Vec<AnyElement> = Vec::new();
    let p = Palette::of(&view.appearance);
    children.extend(page_tabs(p, view, scale, page_title));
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
                    .text_color(p.label)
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
                badge: badge_for(&tile.entry, &view.badges),
                title: match &tile.entry {
                    ViewEntry::Widget(widget) => widget_title(&widget.widget),
                    _ => SharedString::default(),
                },
                palette: p,
                note: match &tile.entry {
                    ViewEntry::Widget(widget) if widget.reading.freshness == Freshness::Unavailable => {
                        widget_note(&widget.widget)
                    }
                    _ => SharedString::default(),
                },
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
    let card_radius = 18.0 * scale * p.radius_scale;
    div()
        .relative()
        .w(at(view.w))
        .h(at(view.h))
        .rounded(px(card_radius))
        .bg(p.card)
        .border_1()
        .border_color(p.border)
        .shadow_lg()
        .child(
            // A 1 px highlight along the top edge, inset past the corner curves.
            div()
                .absolute()
                .top_0()
                .left(px(card_radius))
                .right(px(card_radius))
                .h(px(1.0))
                .bg(gpui::white().opacity(0.06)),
        )
        .children(children)
}

/// The corner radius of a tile `w` by `h` px drawn at `scale`, scaled by `radius_scale`.
#[must_use]
pub fn tile_radius_scaled(w: f32, h: f32, scale: f32, radius_scale: f32) -> Pixels {
    px((w.min(h) / 5.0).min(10.0 * scale) * radius_scale)
}

/// The corner radius of a tile `w` by `h` px drawn at `scale`, so a layer over
/// the tile can follow its corners.
#[must_use]
pub fn tile_radius(w: f32, h: f32, scale: f32) -> Pixels {
    tile_radius_scaled(w, h, scale, 1.0)
}

/// One cell plus one gap, in layout px: the stride a tile of width `w` cells spans.
fn tile_stride(view: &CanvasView) -> f32 {
    logical_px(view.cell.px() + view.cell.gap())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badge_text_keeps_three_characters_then_an_ellipsis() {
        assert_eq!(badge_text("51"), "51");
        assert_eq!(badge_text("999"), "999");
        assert_eq!(badge_text("1234"), "123…");
    }

    #[test]
    fn bars_alert_at_ninety_and_a_battery_at_fifteen() {
        assert!(bar_is_alert(&Widget::Cpu, 90));
        assert!(!bar_is_alert(&Widget::Cpu, 89));
        assert!(bar_is_alert(&Widget::DeviceBattery, 15));
        assert!(!bar_is_alert(&Widget::DeviceBattery, 16));
        assert!(!bar_is_alert(&Widget::DeviceBattery, 95));
    }

    #[test]
    fn waiting_and_unavailable_readings_draw_placeholders() {
        let mut reading = Reading::default();
        assert_eq!(primary_text(&reading), "…");
        reading.freshness = Freshness::Unavailable;
        // No dash: the tile's note line says why there is no value.
        assert_eq!(primary_text(&reading), "");
        reading.freshness = Freshness::Fresh;
        reading.primary = "37%".to_owned();
        assert_eq!(primary_text(&reading), "37%");
    }

    #[test]
    fn the_same_name_always_gets_the_same_letter_tint() {
        assert_eq!(letter_hue("Safari"), letter_hue("Safari"));
        assert!(LETTER_HUES.contains(&letter_hue("Mail")));
    }

    #[test]
    fn tile_radius_scaled_respects_radius_scale() {
        let base = tile_radius(48.0, 48.0, 1.0);
        assert_eq!(tile_radius_scaled(48.0, 48.0, 1.0, 1.0), base);
        assert_eq!(tile_radius_scaled(48.0, 48.0, 1.0, 0.0), px(0.0));
        assert_eq!(tile_radius_scaled(48.0, 48.0, 1.0, 1.5), base * 1.5);
    }
}

#[cfg(test)]
mod render_tests {
    use gpui::{Context, IntoElement, Render, TestAppContext, Window, div};
    use openlogi_core::switcher_layout::{
        Appearance, Corners, SwitcherSources, Template, Theme, TileStyle,
    };

    use super::*;

    /// A window that draws one card of a fixed view.
    struct CardHost {
        view: CanvasView,
        scale: f32,
    }

    impl Render for CardHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().child(canvas_card(
                &self.view,
                self.scale,
                &|row: &ViewRow| SharedString::from(row.name.clone()),
                &|widget: &Widget| SharedString::from(format!("{widget:?}")),
                &|_: &Widget| SharedString::from("unavailable"),
                &|index: usize, name: &str| SharedString::from(format!("{index} {name}")),
            ))
        }
    }

    #[gpui::test]
    fn every_template_theme_and_tile_style_draws_a_card_at_three_scales(cx: &mut TestAppContext) {
        let themes = [
            Theme::Graphite,
            Theme::Midnight,
            Theme::Slate,
            Theme::Paper,
            Theme::Mono,
        ];
        let styles = [TileStyle::Filled, TileStyle::Outlined, TileStyle::Bare];
        for template in Template::ALL {
            for theme in themes {
                for style in styles {
                    let mut view = template.layout().view(&SwitcherSources::sample());
                    view.appearance = Appearance {
                        theme,
                        tiles: style,
                        ..Appearance::default()
                    };
                    for scale in [0.5_f32, 1.0, 2.0] {
                        let view = view.clone();
                        let window = cx.add_window(move |_, _| CardHost { view, scale });
                        cx.run_until_parked();
                        window
                            .update(cx, |_, _, cx| cx.notify())
                            .expect("the card window is open");
                        cx.run_until_parked();
                    }
                }
            }
        }
    }

    #[gpui::test]
    fn corners_badges_and_unavailable_widgets_draw_cleanly(cx: &mut TestAppContext) {
        let mut sources = SwitcherSources::sample();
        sources.badges.insert("Safari".to_owned(), "12".to_owned());
        sources.readings.insert(
            Widget::NowPlaying,
            Reading {
                freshness: Freshness::Unavailable,
                ..Reading::default()
            },
        );
        for corners in [Corners::Sharp, Corners::Soft, Corners::Round] {
            let mut view = Template::Dashboard.layout().view(&sources);
            view.appearance = Appearance {
                corners,
                tiles: TileStyle::Outlined,
                ..Appearance::default()
            };
            let window = cx.add_window(move |_, _| CardHost { view, scale: 1.0 });
            cx.run_until_parked();
            window
                .update(cx, |_, _, cx| cx.notify())
                .expect("the card window is open");
            cx.run_until_parked();
        }
    }
}

#[cfg(test)]
mod widget_parts_tests {
    use super::*;

    #[test]
    fn the_title_band_needs_forty_four_scaled_px() {
        assert!(!widget_parts(100.0, 43.0, 1.0).title);
        assert!(widget_parts(100.0, 44.0, 1.0).title);
        assert!(!widget_parts(100.0, 87.0, 2.0).title);
        assert!(widget_parts(100.0, 88.0, 2.0).title);
    }

    #[test]
    fn the_secondary_line_needs_sixty_four_scaled_px() {
        assert!(!widget_parts(100.0, 63.0, 1.0).secondary);
        assert!(widget_parts(100.0, 64.0, 1.0).secondary);
    }

    #[test]
    fn the_primary_value_never_shrinks_below_its_floor_or_grows_past_its_cap() {
        assert!((widget_parts(1.0, 1.0, 1.0).primary_px - 11.0).abs() < f32::EPSILON);
        assert!((widget_parts(1000.0, 1000.0, 1.0).primary_px - 34.0).abs() < f32::EPSILON);
        assert!((widget_parts(1000.0, 1000.0, 2.0).primary_px - 68.0).abs() < f32::EPSILON);
    }
}
