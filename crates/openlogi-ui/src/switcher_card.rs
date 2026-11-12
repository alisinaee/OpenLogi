//! The app switcher card: the rows of tiles the overlay draws while the switcher
//! button is held, and the designer previews and edits.
//!
//! Both draw through [`canvas_card`], so the designer's preview is the card the
//! user actually sees. This module does no layout: every position and size is a
//! rectangle the layout already computed, multiplied by `scale`. Row titles come
//! from the caller, because each binary localizes its own strings.

use std::collections::BTreeMap;

use crate::switcher_palette::{Palette, TileState};
use gpui::{
    AbsoluteLength, AnyElement, BoxShadow, EdgesRefinement, FontWeight, Hsla, InteractiveElement,
    IntoElement, ParentElement, Pixels, SharedString, Styled, div, img, linear_color_stop,
    linear_gradient, point, prelude::FluentBuilder as _, px, svg,
};
use openlogi_core::binding::ActionRingIcon;
use openlogi_core::switcher_layout::{
    CanvasView, Corners, Freshness, Reading, Rect, TITLE_H, TileStyle, ViewEntry, ViewRow,
    ViewTile, Visibility, Widget, WidgetView, logical_px,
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
    /// Whether the pointer is over the tile, or the button is held on it.
    pub state: TileState,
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
    p: &Palette,
    glyph: Option<&'static str>,
    icon: Option<String>,
    name: &str,
    icon_px: f32,
) -> AnyElement {
    if let Some(path) = glyph {
        svg()
            .path(path)
            .size(px(icon_px))
            .text_color(p.glyph)
            .into_any_element()
    } else if let Some(path) = icon {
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
            h: letter_hue(name),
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
fn badge_pill(p: &Palette, label: &str, scale: f32) -> AnyElement {
    let height = (14.0 * scale).max(4.0);
    div()
        .absolute()
        .top(px(-4.0 * scale))
        .right(px(-6.0 * scale))
        .min_w(px(height))
        .h(px(height))
        .px(px(3.0 * scale))
        .rounded_full()
        .bg(p.alert)
        .flex()
        .items_center()
        .justify_center()
        .text_size(px((10.0 * scale).max(4.0)))
        .text_color(p.on_fill)
        .child(SharedString::from(badge_text(label)))
        .into_any_element()
}

/// Width of the selected tile's ring, outside its border, in logical px.
const RING: f32 = 2.0;

/// Set `el`'s border to `width` px in `colour`. GPUI's border helpers fix the
/// width, so the style's width is set directly, to scale with the card.
fn bordered<E: Styled>(mut el: E, width: f32, colour: Hsla) -> E {
    let edge = Some(AbsoluteLength::from(px(width)));
    el.style().border_widths = EdgesRefinement {
        top: edge,
        right: edge,
        bottom: edge,
        left: edge,
    };
    el.border_color(colour)
}

/// How a tile is framed: its fill, its border (width in logical px and colour),
/// and whether it has a drop shadow and a 1 px top highlight.
struct TileFrame {
    fill: Hsla,
    border: Option<(f32, Hsla)>,
    shadow: bool,
    highlight: bool,
}

/// The frame of a tile of `base` colour in the tile style of `p`.
fn tile_frame(p: &Palette, base: Hsla, selected: bool, state: TileState) -> TileFrame {
    let clear = gpui::transparent_black();
    match p.tile_style {
        TileStyle::Filled => {
            let fill = p.shade(base, state, selected);
            TileFrame {
                fill,
                border: Some((1.0, p.tile_edge(fill))),
                shadow: true,
                highlight: true,
            }
        }
        // The outline is the label colour at 22%, as the plan's Outlined style sets.
        TileStyle::Outlined => TileFrame {
            fill: clear,
            border: Some((1.5, Hsla { a: 0.22, ..p.text })),
            shadow: false,
            highlight: false,
        },
        // A bare selected tile keeps a faint accent fill under its ring.
        TileStyle::Bare => TileFrame {
            fill: if selected {
                Hsla {
                    a: 0.10,
                    ..p.accent
                }
            } else {
                clear
            },
            border: None,
            shadow: false,
            highlight: false,
        },
    }
}

/// The drop shadow of a filled tile and the glow of a selected one, at `s`.
fn tile_shadows(p: &Palette, frame: &TileFrame, selected: bool, s: f32) -> Vec<BoxShadow> {
    let mut shadows = Vec::new();
    if frame.shadow {
        shadows.push(BoxShadow {
            color: p.tile_shadow,
            offset: point(px(0.0), px(2.0 * s)),
            blur_radius: px(6.0 * s),
            spread_radius: px(0.0),
            inset: false,
        });
    }
    if selected {
        shadows.push(BoxShadow {
            color: p.glow(),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(10.0 * s),
            spread_radius: px(0.0),
            inset: false,
        });
    }
    shadows
}

/// The accent ring of a selected tile `w`×`h` with corner `radius`: it sits
/// outside the border, so it is larger by the ring on each side.
fn selection_ring(w: f32, h: f32, radius: f32, p: &Palette, s: f32) -> gpui::Div {
    let ring = div()
        .absolute()
        .left(px(-RING * s))
        .top(px(-RING * s))
        .w(px(w + 2.0 * RING * s))
        .h(px(h + 2.0 * RING * s))
        .rounded(px(radius + RING * s));
    bordered(ring, RING * s, p.accent)
}

/// The pill centred on a tile's bottom edge, three points above it, so it
/// never shares a line with the name.
fn running_pill(p: &Palette, s: f32) -> gpui::Div {
    div()
        .absolute()
        .bottom(px(3.0 * s))
        .left_0()
        .w_full()
        .flex()
        .justify_center()
        .child(
            div()
                .w(px((10.0 * s).max(2.0)))
                .h(px((3.0 * s).max(1.0)))
                .rounded_full()
                .bg(p.accent),
        )
}

/// One tile's face: its icon, or the first letter of its name without one, and
/// its name under it. The selected tile gets an accent ring and glow.
#[must_use]
pub fn tile_face(face: &Face<'_>) -> AnyElement {
    let p = face.palette;
    let side = face.w.min(face.h);
    if matches!(face.entry, ViewEntry::EmptySlot) {
        // An empty slot is a quiet outline, not a tile with a missing name.
        return div()
            .w(px(face.w))
            .h(px(face.h))
            .rounded(tile_corner_radius(p.corners, face.w, face.h, face.scale))
            .bg(p.widget_fill)
            .border_1()
            .border_color(p.widget_outline)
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
    let label_shown = face.labels && face.h >= 64.0 * face.scale;
    let icon_px = tile_icon_px(side, label_shown, face.scale);
    let icon_el = icon_element(&p, glyph, icon, &name, icon_px);
    let icon_el = match face.badge {
        Some(label) => div()
            .relative()
            .child(icon_el)
            .child(badge_pill(&p, label, face.scale))
            .into_any_element(),
        None => icon_el,
    };
    let selected = face.selected == Selected::Yes;
    let base = match face.entry {
        ViewEntry::Action(_) => p.action,
        ViewEntry::Window(_) | ViewEntry::App(_) | ViewEntry::EmptySlot | ViewEntry::Widget(_) => {
            p.tile
        }
    };
    let frame = tile_frame(&p, base, selected, face.state);
    let radius = f32::from(tile_corner_radius(p.corners, face.w, face.h, face.scale));
    let s = face.scale;
    let label_px = (if face.wide { 13.0 } else { 11.0 } * s).max(4.0);
    let mut root = div()
        .w(px(face.w))
        .h(px(face.h))
        .p(px(p.tile_pad * s))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(2.0 * s))
        .rounded(px(radius))
        .bg(frame.fill)
        .opacity(if lit { 1.0 } else { 0.55 })
        .relative();
    if let Some((width, colour)) = frame.border {
        root = bordered(root, width * s, colour);
    }
    let shadows = tile_shadows(&p, &frame, selected, s);
    if !shadows.is_empty() {
        root = root.shadow(shadows);
    }
    if frame.highlight {
        root = root.child(
            div()
                .absolute()
                .top(px(s))
                .left(px(radius))
                .right(px(radius))
                .h(px(s))
                .bg(p.tile_highlight),
        );
    }
    if selected {
        root = root.child(selection_ring(face.w, face.h, radius, &p, s));
    }
    root = root.child(icon_el);
    if running {
        root = root.child(running_pill(&p, s));
    }
    if label_shown {
        root = root.child(
            div()
                .max_w(px((face.w - 8.0 * s).max(0.0)))
                .truncate()
                .text_size(px(label_px))
                .text_color(p.text)
                .when(selected, |label| label.font_weight(FontWeight::SEMIBOLD))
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

/// How a bar at `percent` is drawn for `widget`: accent while it is fine, amber
/// as it nears its limit, red at the limit. A load turns amber at 75 and red at
/// 90; a battery turns amber at 30 and red at 15 and below.
fn bar_tone(widget: &Widget, percent: u8) -> BarTone {
    match widget {
        Widget::DeviceBattery => match percent {
            0..=15 => BarTone::Alert,
            16..=30 => BarTone::Warning,
            _ => BarTone::Accent,
        },
        _ => match percent {
            90.. => BarTone::Alert,
            75..=89 => BarTone::Warning,
            _ => BarTone::Accent,
        },
    }
}

/// The colour a bar of `tone` is drawn in.
fn bar_colour(p: &Palette, tone: BarTone) -> Hsla {
    match tone {
        BarTone::Accent => p.normal_bar(),
        BarTone::Warning => p.warning,
        BarTone::Alert => p.alert,
    }
}

/// How a bar's level reads: see [`bar_tone`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BarTone {
    Accent,
    Warning,
    Alert,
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

/// The bands a widget tile stacks, top to bottom, with their measured heights.
/// The one decision of what a tile draws at its size; [`widget_face`] only draws
/// it. A band of height `0` is not drawn. Heights are logical px at the tile's
/// scale, and every band sets its line height to its own height, so the drawn
/// text cannot be taller than the band it sits in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct WidgetParts {
    /// Height of the title band.
    pub(crate) title_h: f32,
    /// The primary value's font size in logical px.
    pub(crate) primary_px: f32,
    /// Height of the primary band, `primary_px` times [`PRIMARY_LINE_RATIO`].
    pub(crate) primary_h: f32,
    /// Height of the secondary line.
    pub(crate) secondary_h: f32,
    /// Height of the level bar.
    pub(crate) bar_h: f32,
    /// Padding plus border on each side of the tile, in logical px.
    pub(crate) inset: f32,
}

/// Padding between a tile's border and its content, at scale 1.
const TILE_PAD: f32 = 8.0;
/// Width of a tile's border, at scale 1.
const TILE_BORDER: f32 = 2.0;
/// The height of the title band, in logical px at scale 1.
const TITLE_LINE: f32 = 14.0;
/// The height of the secondary line, in logical px at scale 1.
const SECONDARY_LINE: f32 = 14.0;
/// The height of the level bar, in logical px at scale 1.
const BAR_LINE: f32 = 3.0;
/// Line height of the primary value as a multiple of its font size.
pub(crate) const PRIMARY_LINE_RATIO: f32 = 1.2;
/// Smallest primary font size, at scale 1: the value shrinks to here before a
/// band is dropped.
const PRIMARY_MIN_PX: f32 = 13.0;
/// Largest primary font size, at scale 1.
const PRIMARY_MAX_PX: f32 = 34.0;

/// Which bands a tile keeps, in the order they are dropped when it is too small.
/// `(title, secondary, bar)`: the full stack first, then without the secondary
/// line, then without the title, and last without the bar.
const BAND_OPTIONS: [(bool, bool, bool); 4] = [
    (true, true, true),
    (true, false, true),
    (false, false, true),
    (false, false, false),
];

/// The parts of a widget tile `w × h` logical px at `scale`. The primary value
/// takes the size its shape asks for, shrinks within its clamp to make room,
/// and only then does a band go, so the stack always fits inside `h` less the
/// inset on each side. Below even the minimum, the value alone takes the space.
pub(crate) fn widget_parts(w: f32, h: f32, scale: f32) -> WidgetParts {
    let inset = (TILE_PAD + TILE_BORDER) * scale;
    let inner = (h - 2.0 * inset).max(0.0);
    let min_primary = PRIMARY_MIN_PX * scale;
    let wanted = (h * 0.32)
        .min(w * 0.22)
        .clamp(min_primary, PRIMARY_MAX_PX * scale);
    for (title, secondary, bar) in BAND_OPTIONS {
        let title_h = if title { TITLE_LINE * scale } else { 0.0 };
        let secondary_h = if secondary { SECONDARY_LINE * scale } else { 0.0 };
        let bar_h = if bar { (BAR_LINE * scale).max(1.0) } else { 0.0 };
        let room = inner - title_h - secondary_h - bar_h;
        if room >= min_primary * PRIMARY_LINE_RATIO {
            let primary_px = wanted.min(room / PRIMARY_LINE_RATIO);
            return WidgetParts {
                title_h,
                primary_px,
                primary_h: primary_px * PRIMARY_LINE_RATIO,
                secondary_h,
                bar_h,
                inset,
            };
        }
    }
    let primary_px = inner / PRIMARY_LINE_RATIO;
    WidgetParts {
        title_h: 0.0,
        primary_px,
        primary_h: inner,
        secondary_h: 0.0,
        bar_h: 0.0,
        inset,
    }
}

/// The one dimmed note of a tile with nothing to show (Now Playing with no
/// player), centred in the tile rather than a dash in a corner.
fn idle_note(root: gpui::Div, p: &Palette, note: SharedString) -> gpui::Div {
    root.child(
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .text_color(p.label)
            .opacity(0.7)
            .truncate()
            .child(note),
    )
}

fn widget_face(face: &Face<'_>, view: &WidgetView) -> AnyElement {
    let p = face.palette;
    let scale = face.scale;
    let fill = if face.selected == Selected::Yes {
        p.tile_selected
    } else {
        p.tile
    };
    let parts = widget_parts(face.w, face.h, scale);
    let pad = TILE_PAD * scale;
    let root = div()
        .w(px(face.w))
        .h(px(face.h))
        .p(px(pad))
        .flex()
        .flex_col()
        .justify_between()
        .rounded(tile_corner_radius(p.corners, face.w, face.h, scale))
        .bg(fill)
        .relative()
        .overflow_hidden()
        .children((parts.title_h > 0.0).then(|| {
            div()
                .flex_none()
                .h(px(parts.title_h))
                .line_height(px(parts.title_h))
                .truncate()
                .text_size(px(11.0 * scale))
                .text_color(p.label)
                .child(SharedString::from(face.title.to_uppercase()))
        }));
    let border = TILE_BORDER * scale;
    let root = bordered(
        root,
        border,
        if face.selected == Selected::Yes {
            p.accent
        } else {
            fill
        },
    );
    if matches!(view.widget, Widget::NowPlaying) && view.reading.freshness == Freshness::Unavailable
    {
        return idle_note(root, &p, face.note.clone()).into_any_element();
    }
    let mut body = div().flex().flex_col().flex_none().child(
        div()
            .flex_none()
            .h(px(parts.primary_h))
            .line_height(px(parts.primary_h))
            .truncate()
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(parts.primary_px))
            .text_color(p.text)
            .child(SharedString::from(primary_text(&view.reading))),
    );
    let secondary_text = if view.reading.freshness == Freshness::Unavailable {
        face.note.clone()
    } else if view.reading.freshness == Freshness::Fresh {
        SharedString::from(view.reading.secondary.clone())
    } else {
        SharedString::default()
    };
    if parts.secondary_h > 0.0 && !secondary_text.is_empty() {
        body = body.child(
            div()
                .flex_none()
                .h(px(parts.secondary_h))
                .line_height(px(parts.secondary_h))
                .truncate()
                .text_size(px(11.0 * scale))
                .text_color(p.label)
                .child(secondary_text),
        );
    }
    let root = root.child(body);
    let bar_w = (face.w - 2.0 * parts.inset).max(0.0);
    let root = match (view.reading.percent, view.reading.freshness) {
        _ if parts.bar_h <= 0.0 => root,
        (Some(percent), Freshness::Fresh) => {
            let percent = percent.min(100);
            let color = bar_colour(&p, bar_tone(&view.widget, percent));
            root.child(
                div()
                    .w(px(bar_w))
                    .h(px(parts.bar_h))
                    .rounded_full()
                    .bg(p.widget_outline)
                    .child(
                        div()
                            .w(px(bar_w * f32::from(percent) / 100.0))
                            .h_full()
                            .rounded_full()
                            .bg(color),
                    ),
            )
        }
        _ => root.child(div().h(px(parts.bar_h))),
    };
    root.into_any_element()
}

/// Horizontal padding on each side of a row title's pill, in logical px at scale 1.
const ROW_PILL_PAD: f32 = 6.0;

/// The page tabs in their strip: one small tile per page, placed at its strip
/// rectangle less the scroll, the strip clipped at its edges, and a soft fade on
/// each side that has tabs scrolled out of view. The shown page is lit and the
/// one under the pointer outlined.
fn page_tabs(
    p: &Palette,
    view: &CanvasView,
    scale: f32,
    page_title: &dyn Fn(usize, &str) -> SharedString,
) -> Vec<AnyElement> {
    let at = |v: f32| px(v * scale);
    if view.tabs.is_empty() || view.tab_strip.w == 0 {
        return Vec::new();
    }
    let strip = view.tab_strip;
    let scroll = logical_px(view.tab_scroll);
    let mut tabs: Vec<AnyElement> = Vec::new();
    for (index, rect) in view.tabs.iter().enumerate() {
        let current = usize::from(view.page) == index;
        let pointed = view.tab_cursor.is_some_and(|tab| usize::from(tab) == index);
        let name = view.pages.get(index).map_or("", String::as_str);
        tabs.push(
            div()
                .absolute()
                .left(at(logical_px(rect.x) - scroll))
                .top(at(logical_px(rect.y)))
                .w(at(logical_px(rect.w)))
                .h(at(logical_px(rect.h)))
                .px(px(4.0 * scale))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0 * scale))
                .border_2()
                .border_color(if pointed {
                    p.accent
                } else {
                    gpui::transparent_black()
                })
                .bg(if current {
                    p.tab_current
                } else {
                    p.pill.unwrap_or(p.tab_fill)
                })
                .overflow_hidden()
                .text_size(px((11.0 * scale).max(4.0)))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if current {
                    p.tab_current_text
                } else {
                    p.card_text()
                })
                .child(div().truncate().child(page_title(index, name)))
                .into_any_element(),
        );
    }
    let mut out: Vec<AnyElement> = vec![
        div()
            .absolute()
            .left(at(logical_px(strip.x)))
            .top(at(logical_px(strip.y)))
            .w(at(logical_px(strip.w)))
            .h(at(logical_px(strip.h)))
            .overflow_hidden()
            .children(tabs)
            .into_any_element(),
    ];
    let (left_clipped, right_clipped) = view.tab_fades();
    let fade = px(STRIP_FADE * scale);
    let clear = p.card.opacity(0.0);
    if left_clipped {
        out.push(
            div()
                .absolute()
                .left(at(logical_px(strip.x)))
                .top(at(logical_px(strip.y)))
                .w(fade)
                .h(at(logical_px(strip.h)))
                .bg(linear_gradient(
                    90.,
                    linear_color_stop(p.card, 0.),
                    linear_color_stop(clear, 1.),
                ))
                .into_any_element(),
        );
    }
    if right_clipped {
        out.push(
            div()
                .absolute()
                .left(at(logical_px(strip.x + strip.w)) - fade)
                .top(at(logical_px(strip.y)))
                .w(fade)
                .h(at(logical_px(strip.h)))
                .bg(linear_gradient(
                    90.,
                    linear_color_stop(clear, 0.),
                    linear_color_stop(p.card, 1.),
                ))
                .into_any_element(),
        );
    }
    out
}

/// The width of the soft fade at a clipped side of the tab strip, in logical px.
const STRIP_FADE: f32 = 12.0;

/// Draw the card for `view` at `scale`, with no tile pressed. See
/// [`canvas_card_pressed`], which this calls with `pressed` unset.
pub fn canvas_card(
    view: &CanvasView,
    scale: f32,
    hovered: Option<(u16, u16)>,
    row_title: &dyn Fn(&ViewRow) -> SharedString,
    widget_title: &dyn Fn(&Widget) -> SharedString,
    widget_note: &dyn Fn(&Widget) -> SharedString,
    page_title: &dyn Fn(usize, &str) -> SharedString,
) -> impl IntoElement + use<> {
    canvas_card_pressed(
        view,
        scale,
        hovered,
        None,
        row_title,
        widget_title,
        widget_note,
        page_title,
    )
}

/// Draw the card for `view` at `scale`: each row's title, then each tile at its
/// rectangle, then the name chip of a selected small tile. `hovered` is the
/// tile under the pointer, by row id and slot, lit at its hover state; `pressed`
/// is the tile whose button is held, drawn at its pressed state and taking
/// precedence over the hover. `row_title` names each row, `widget_title` each
/// widget and `page_title` each page tab (given its index and the name in the
/// view; the first page's name is empty) in the caller's locale.
#[expect(
    clippy::too_many_arguments,
    reason = "the card takes its view, scale, two pointer states and three label reader closures"
)]
pub fn canvas_card_pressed(
    view: &CanvasView,
    scale: f32,
    hovered: Option<(u16, u16)>,
    pressed: Option<(u16, u16)>,
    row_title: &dyn Fn(&ViewRow) -> SharedString,
    widget_title: &dyn Fn(&Widget) -> SharedString,
    widget_note: &dyn Fn(&Widget) -> SharedString,
    page_title: &dyn Fn(usize, &str) -> SharedString,
) -> impl IntoElement + use<> {
    let at = |v: u32| px(logical_px(v) * scale);
    let labels = view.labels == Visibility::Shown;
    let mut children: Vec<AnyElement> = Vec::new();
    let p = Palette::of(&view.appearance);
    children.extend(page_tabs(&p, view, scale, page_title));
    let mut chips: Vec<AnyElement> = Vec::new();
    let cell = logical_px(view.cell.px());
    let gap = logical_px(view.cell.gap());
    for row in &view.rows {
        if let Some(title) = row.title {
            let label = row_title(row).to_uppercase();
            children.push(
                div()
                    .debug_selector(|| "row-title-pill".to_string())
                    .absolute()
                    .left(at(title.x))
                    .top(at(title.y))
                    .max_w(at(title.w))
                    .h(at(title.h))
                    .flex()
                    .flex_none()
                    .items_center()
                    .px(px(ROW_PILL_PAD * scale))
                    .rounded(px(6.0 * scale))
                    .overflow_hidden()
                    .when_some(p.pill, |band, pill| band.bg(pill))
                    .text_size(px((11.0 * scale).max(4.0)))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.card_text())
                    .child(
                        div()
                            .debug_selector(|| "row-title-text".to_string())
                            .truncate()
                            .child(SharedString::from(label)),
                    )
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
            let key = (row.id, u16::try_from(index).unwrap_or(u16::MAX));
            let state = if pressed == Some(key) {
                TileState::Pressed
            } else if hovered == Some(key) {
                TileState::Hover
            } else {
                TileState::Rest
            };
            if selected == Selected::Yes {
                chips.extend(selected_chip(view, tile, &p, scale));
            }
            let face = Face {
                entry: &tile.entry,
                icons: &view.icons,
                w: logical_px(tile.rect.w) * scale,
                h: logical_px(tile.rect.h) * scale,
                scale,
                labels,
                wide: is_wide(logical_px(tile.rect.w), cell, gap),
                selected,
                state,
                badge: badge_for(&tile.entry, &view.badges),
                title: match &tile.entry {
                    ViewEntry::Widget(widget) => widget_title(&widget.widget),
                    _ => SharedString::default(),
                },
                palette: p.with_tile_look(&tile.look),
                note: match &tile.entry {
                    ViewEntry::Widget(widget)
                        if widget.reading.freshness == Freshness::Unavailable =>
                    {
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
    // The chips come last, so each one draws over its neighbours.
    children.extend(chips);
    div()
        .relative()
        .w(at(view.w))
        .h(at(view.h))
        .rounded(px(18.0 * scale))
        .bg(p.card)
        .border_1()
        .border_color(p.border)
        .shadow_lg()
        .child(
            // A 1 px highlight along the top edge, inset past the corner curves.
            div()
                .absolute()
                .top_0()
                .left(px(18.0 * scale))
                .right(px(18.0 * scale))
                .h(px(1.0))
                .bg(p.tab_fill),
        )
        .children(children)
}

/// The corner radius of a tile of `w`×`h` px at `scale`, from the card's corner
/// style. The radius follows the tile's shorter side, with a cap: sharp is 4,
/// soft is 22% of that side up to 14, round is 32% up to 22 (logical px).
#[must_use]
pub fn tile_corner_radius(corners: Corners, w: f32, h: f32, scale: f32) -> Pixels {
    let side = w.min(h);
    let logical = match corners {
        Corners::Sharp => 4.0,
        Corners::Soft => (side / scale * 0.22).min(14.0),
        Corners::Round => (side / scale * 0.32).min(22.0),
    };
    px(logical * scale)
}

/// The icon's side in px in a tile whose shorter side is `side` px: 64% of it
/// with no label, 50% with one, at most 96 logical px.
#[must_use]
pub fn tile_icon_px(side: f32, label_shown: bool, scale: f32) -> f32 {
    let share = if label_shown { 0.50 } else { 0.64 };
    (side * share).clamp(4.0, 96.0 * scale)
}

/// Whether a tile `w` logical px wide gets the larger name size: at least two
/// cells and the gap between them (`w >= 2 * cell + gap`).
#[must_use]
pub fn is_wide(w: f32, cell: f32, gap: f32) -> bool {
    w >= 2.0 * cell + gap
}

/// A box in logical px: a tile's rectangle, or the name chip's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LogicalBox {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

/// The gap between a small tile and its name chip, in logical px. The chip is
/// one title line high.
const CHIP_GAP: f32 = 4.0;
/// The chip's padding on each side of its text, in logical px.
const CHIP_PAD: f32 = 8.0;
/// The width of a character in the chip's text, in logical px, as the layout
/// estimates tab widths.
const CHIP_CHAR_W: f32 = 6.5;

/// Where the name chip of a small selected tile goes: centred under the tile,
/// and clamped so it stays inside a card `card_w` × `card_h` logical px. A chip
/// wider than the card is cut to the card's width.
#[must_use]
pub fn name_chip_box(tile: LogicalBox, name_chars: usize, card_w: f32, card_h: f32) -> LogicalBox {
    let chip_h = logical_px(TITLE_H);
    let chars = f32::from(u16::try_from(name_chars).unwrap_or(u16::MAX));
    let w = (chars * CHIP_CHAR_W + 2.0 * CHIP_PAD).min(card_w.max(0.0));
    let centre = tile.x + tile.w / 2.0;
    let x = (centre - w / 2.0).clamp(0.0, (card_w - w).max(0.0));
    let below = tile.y + tile.h + CHIP_GAP;
    let y = below.min(card_h - chip_h).max(0.0);
    LogicalBox { x, y, w, h: chip_h }
}

/// A tile's rectangle in logical px.
fn tile_box(rect: Rect) -> LogicalBox {
    LogicalBox {
        x: logical_px(rect.x),
        y: logical_px(rect.y),
        w: logical_px(rect.w),
        h: logical_px(rect.h),
    }
}

/// The name chip of `tile` when it is a small tile, its name shown, and the
/// card shows labels; `None` otherwise.
fn selected_chip(
    view: &CanvasView,
    tile: &ViewTile,
    p: &Palette,
    scale: f32,
) -> Option<AnyElement> {
    let small = logical_px(tile.rect.h) < 64.0;
    if !small || view.labels != Visibility::Shown {
        return None;
    }
    let name = describe(&tile.entry, &view.icons).name;
    if name.is_empty() {
        return None;
    }
    Some(name_chip_element(
        p,
        tile_box(tile.rect),
        &name,
        (logical_px(view.w), logical_px(view.h)),
        scale,
    ))
}

/// The name of a selected small tile, drawn as a chip under it at `scale`.
fn name_chip_element(
    p: &Palette,
    tile: LogicalBox,
    name: &str,
    (card_w, card_h): (f32, f32),
    scale: f32,
) -> AnyElement {
    let chip = name_chip_box(tile, name.chars().count(), card_w, card_h);
    div()
        .absolute()
        .left(px(chip.x * scale))
        .top(px(chip.y * scale))
        .w(px(chip.w * scale))
        .h(px(chip.h * scale))
        .px(px(CHIP_PAD * scale))
        .flex()
        .items_center()
        .rounded(px(chip.h * scale / 2.0))
        .bg(p.tile_selected)
        .text_size(px((11.0 * scale).max(4.0)))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.text)
        .truncate()
        .child(SharedString::from(name.to_owned()))
        .into_any_element()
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
        assert_eq!(bar_tone(&Widget::Cpu, 90), BarTone::Alert);
        assert_eq!(bar_tone(&Widget::Cpu, 89), BarTone::Warning);
        assert_eq!(bar_tone(&Widget::DeviceBattery, 15), BarTone::Alert);
        assert_eq!(bar_tone(&Widget::DeviceBattery, 16), BarTone::Warning);
        assert_eq!(bar_tone(&Widget::DeviceBattery, 30), BarTone::Warning);
        assert_eq!(bar_tone(&Widget::DeviceBattery, 31), BarTone::Accent);
        assert_eq!(bar_tone(&Widget::DeviceBattery, 95), BarTone::Accent);
    }

    #[test]
    fn memory_at_seventy_one_percent_is_not_red() {
        // The owner saw a red memory bar at 71 %. The load rule is red from 90.
        assert_eq!(bar_tone(&Widget::Memory, 71), BarTone::Accent);
        assert_eq!(bar_tone(&Widget::Memory, 75), BarTone::Warning);
        assert_eq!(bar_tone(&Widget::Memory, 90), BarTone::Alert);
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
}

#[cfg(test)]
mod render_tests {
    use gpui::{Context, IntoElement, Render, TestAppContext, Window, div};
    use openlogi_core::switcher_layout::{
        Appearance, Header, SwitcherLayout, SwitcherSources, Template, Theme, TileStyle,
    };

    use super::*;

    /// A window that draws one card of a fixed view.
    struct CardHost {
        view: CanvasView,
        scale: f32,
        hovered: Option<(u16, u16)>,
    }

    impl Render for CardHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().child(canvas_card(
                &self.view,
                self.scale,
                self.hovered,
                &|row: &ViewRow| SharedString::from(row.name.clone()),
                &|widget: &Widget| SharedString::from(format!("{widget:?}")),
                &|_: &Widget| SharedString::from("unavailable"),
                &|index: usize, name: &str| SharedString::from(format!("{index} {name}")),
            ))
        }
    }

    #[gpui::test]
    fn six_long_named_pages_scroll_in_a_strip_at_three_scales(cx: &mut TestAppContext) {
        let names: Vec<String> = std::iter::once(String::new())
            .chain((1..6).map(|page| format!("Page {page} {}", "W".repeat(25))))
            .collect();
        let layout = SwitcherLayout::default_layout();
        for selected in 0..names.len() {
            for scale in [0.75_f32, 1.0, 1.5] {
                let view = layout.view_page_with_header(
                    &SwitcherSources::sample(),
                    &names,
                    u8::try_from(selected).unwrap_or(0),
                    Header::Band,
                );
                assert_eq!(view.tabs.len(), names.len());
                let window = cx.add_window(move |_, _| CardHost {
                    view,
                    scale,
                    hovered: None,
                });
                cx.run_until_parked();
                window
                    .update(cx, |_, _, cx| cx.notify())
                    .expect("the card window is open");
                cx.run_until_parked();
            }
        }
    }

    #[gpui::test]
    fn every_template_theme_style_and_pointer_state_draws_a_card_at_three_scales(
        cx: &mut TestAppContext,
    ) {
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
                    // Each state: the pointer is nowhere, or on the first tile.
                    let first = view.rows.first().map(|row| (row.id, 0_u16));
                    for hovered in [None, first] {
                        for scale in [0.5_f32, 1.0, 2.0] {
                            let view = view.clone();
                            let window = cx.add_window(move |_, _| CardHost {
                                view,
                                scale,
                                hovered,
                            });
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
    }
}

#[cfg(test)]
mod row_title_render_tests {
    use gpui::{
        Context, FontWeight, IntoElement, Render, TestAppContext, TextRun, VisualTestContext,
        Window, div,
    };
    use openlogi_core::switcher_layout::{
        Appearance, Header, Material, SwitcherLayout, SwitcherSources,
    };

    use super::*;

    /// A window that draws the first titled row of a view, with its title
    /// set to `title`, so the only row title pill on the card is under test.
    struct TitleHost {
        view: CanvasView,
        title: &'static str,
    }

    impl Render for TitleHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let title = self.title;
            div().child(canvas_card(
                &self.view,
                1.0,
                None,
                &|_: &ViewRow| SharedString::from(title),
                &|widget: &Widget| SharedString::from(format!("{widget:?}")),
                &|_: &Widget| SharedString::from("unavailable"),
                &|index: usize, name: &str| SharedString::from(format!("{index} {name}")),
            ))
        }
    }

    #[gpui::test]
    fn a_row_title_is_drawn_in_full_inside_its_pill_on_a_translucent_card(cx: &mut TestAppContext) {
        for title in ["PINNED", "WINDOWS", "MOST USED"] {
            let mut view = SwitcherLayout::default_layout().view_page_with_header(
                &SwitcherSources::sample(),
                &[String::new()],
                0,
                Header::Band,
            );
            view.appearance = Appearance {
                material: Material::Frosted,
                opacity: 20,
                ..Appearance::default()
            };
            view.rows.retain(|row| row.title.is_some());
            view.rows.truncate(1);
            assert!(!view.rows.is_empty(), "the sample layout has a titled row");
            let window = cx.add_window(move |_, _| TitleHost { view, title });
            let mut visual = VisualTestContext::from_window(window.into(), cx);
            visual.run_until_parked();

            let pill = visual
                .debug_bounds("row-title-pill")
                .expect("the row title pill is drawn");
            let text = visual
                .debug_bounds("row-title-text")
                .expect("the row title text is drawn");
            let measured = visual.update(|window, _| {
                let mut font = window.text_style().font();
                font.weight = FontWeight::MEDIUM;
                let run = TextRun {
                    len: title.len(),
                    font,
                    color: gpui::black(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                f32::from(
                    window
                        .text_system()
                        .shape_line(SharedString::from(title), px(11.0), &[run], None)
                        .width,
                )
            });
            let (pill_l, pill_w) = (f32::from(pill.origin.x), f32::from(pill.size.width));
            let (text_l, text_w) = (f32::from(text.origin.x), f32::from(text.size.width));
            assert!(
                text_w + 0.5 >= measured,
                "{title}: text box {text_w} px is narrower than its {measured} px text (truncated)"
            );
            assert!(
                pill_w + 0.5 >= measured,
                "{title}: pill {pill_w} px cannot hold its {measured} px text"
            );
            assert!(
                (pill_w - (measured + 2.0 * ROW_PILL_PAD)).abs() < 1.0,
                "{title}: pill {pill_w} px is not sized by its {measured} px text plus padding"
            );
            assert!(
                text_l >= pill_l && text_l + text_w <= pill_l + pill_w,
                "{title}: text box at {text_l} (+{text_w}) is not inside pill at {pill_l} (+{pill_w})"
            );
        }
    }
}

#[cfg(test)]
mod widget_parts_tests {
    use super::*;
    use openlogi_core::switcher_layout::{CellSize, ClockStyle, ScriptWidget};

    /// The tile's bands stacked from its inner top, as `(top, bottom)` pairs.
    fn stacked(parts: &WidgetParts) -> Vec<(f32, f32)> {
        let mut top = parts.inset;
        [parts.title_h, parts.primary_h, parts.secondary_h, parts.bar_h]
            .into_iter()
            .filter(|height| *height > 0.0)
            .map(|height| {
                let band = (top, top + height);
                top += height;
                band
            })
            .collect()
    }

    /// One of each widget kind, so every kind's tile is checked.
    fn every_kind() -> Vec<Widget> {
        vec![
            Widget::Clock(ClockStyle::H24),
            Widget::Cpu,
            Widget::Memory,
            Widget::Storage,
            Widget::Network,
            Widget::DeviceBattery,
            Widget::NowPlaying,
            Widget::KeyboardLayout,
            Widget::Script(ScriptWidget {
                command: "true".to_owned(),
                every_s: 2,
                title: "Script".to_owned(),
                on_choose: String::new(),
            }),
        ]
    }

    #[test]
    fn every_kind_fits_its_tile_without_overlap_at_every_size_and_scale() {
        // Tile sides for 1×1, 2×1 and 2×2 spans at every cell size.
        let spans: [(u8, u8); 3] = [(1, 1), (2, 1), (2, 2)];
        for widget in every_kind() {
            for size in CellSize::ALL {
                let cell = f32::from(u16::try_from(size.px()).unwrap_or_default());
                let gap = f32::from(u16::try_from(size.gap()).unwrap_or_default());
                for scale in [0.75_f32, 1.0, 1.5] {
                    for (cols, rows) in spans {
                        let w = cell * f32::from(cols) + gap * f32::from(cols - 1);
                        let h = cell * f32::from(rows) + gap * f32::from(rows - 1);
                        let (w, h) = (w * scale, h * scale);
                        let parts = widget_parts(w, h, scale);
                        let context = format!(
                            "{widget:?} span {cols}x{rows} cell {} scale {scale}",
                            size.short()
                        );
                        let bands = stacked(&parts);
                        let mut previous_bottom = parts.inset;
                        for (top, bottom) in &bands {
                            assert!(
                                *top + 1e-3 >= previous_bottom,
                                "{context}: band starting at {top} overlaps the one above"
                            );
                            assert!(*bottom >= *top, "{context}: negative band");
                            previous_bottom = *bottom;
                        }
                        assert!(
                            previous_bottom + parts.inset <= h + 1e-3,
                            "{context}: bands end at {previous_bottom} in a tile {h} tall"
                        );
                        assert!(parts.inset * 2.0 <= h + 1e-3, "{context}: inset exceeds tile");
                        assert!(parts.primary_px > 0.0, "{context}: primary has no size");
                    }
                }
            }
        }
    }

    #[test]
    fn a_roomy_tile_keeps_every_band_at_the_wanted_primary_size() {
        // 2×1 at scale 1: the clock's usual tile.
        let parts = widget_parts(200.0, 96.0, 1.0);
        assert!(parts.title_h > 0.0);
        assert!(parts.secondary_h > 0.0);
        assert!(parts.bar_h > 0.0);
        assert!((parts.primary_px - 96.0 * 0.32).abs() < 1e-3);
    }

    #[test]
    fn a_tile_that_is_short_shrinks_the_primary_before_dropping_the_secondary() {
        // Inner height 50: the full stack leaves 19 px for the value, above its floor.
        let parts = widget_parts(200.0, 70.0, 1.0);
        assert!(parts.secondary_h > 0.0, "the secondary line should survive");
        assert!(parts.primary_px < 22.4, "the value should shrink to make room");
        assert!(parts.primary_px >= PRIMARY_MIN_PX - 1e-3);
    }

    #[test]
    fn a_tile_too_short_for_the_floor_drops_the_secondary_line_first() {
        // Inner height 40: the value at its 13 px floor no longer fits beside
        // the secondary line, but fits beside the title and the bar.
        let parts = widget_parts(200.0, 60.0, 1.0);
        assert!(parts.secondary_h <= 0.0, "the secondary line should go");
        assert!(parts.title_h > 0.0, "the title should stay");
        assert!(parts.bar_h > 0.0, "the bar should stay");
    }

    #[test]
    fn the_primary_value_never_grows_past_its_cap_at_any_scale() {
        let parts = widget_parts(1000.0, 1000.0, 2.0);
        assert!((parts.primary_px - PRIMARY_MAX_PX * 2.0).abs() < f32::EPSILON);
    }

    #[test]
    fn the_primary_band_height_is_its_size_times_the_line_ratio() {
        let parts = widget_parts(200.0, 96.0, 1.5);
        assert!((parts.primary_h - parts.primary_px * PRIMARY_LINE_RATIO).abs() < 1e-3);
    }
}

#[cfg(test)]
mod tile_look_tests {
    use super::*;

    #[test]
    fn corner_radius_follows_the_style_and_its_cap() {
        // A 100×60 tile at scale 1: the shorter side is 60.
        assert_eq!(
            tile_corner_radius(Corners::Sharp, 100.0, 60.0, 1.0),
            px(4.0)
        );
        assert!(
            (f32::from(tile_corner_radius(Corners::Soft, 100.0, 60.0, 1.0)) - 13.2).abs() < 0.01
        );
        assert!(
            (f32::from(tile_corner_radius(Corners::Round, 100.0, 60.0, 1.0)) - 19.2).abs() < 0.01
        );
        // Past the caps: a 100 px side is capped at 14 (soft) and 22 (round).
        assert_eq!(
            tile_corner_radius(Corners::Soft, 100.0, 100.0, 1.0),
            px(14.0)
        );
        assert_eq!(
            tile_corner_radius(Corners::Round, 100.0, 100.0, 1.0),
            px(22.0)
        );
    }

    #[test]
    fn corner_radius_scales_with_the_card() {
        let at_one = f32::from(tile_corner_radius(Corners::Soft, 100.0, 60.0, 1.0));
        let at_one_and_a_half = f32::from(tile_corner_radius(Corners::Soft, 150.0, 90.0, 1.5));
        assert!((at_one * 1.5 - at_one_and_a_half).abs() < 0.01);
    }

    #[test]
    fn icon_is_larger_without_a_label_and_capped() {
        assert!((tile_icon_px(60.0, false, 1.0) - 38.4).abs() < 0.01);
        assert!((tile_icon_px(60.0, true, 1.0) - 30.0).abs() < 0.01);
        assert!(
            (tile_icon_px(400.0, false, 1.0) - 96.0).abs() < 0.01,
            "capped at 96"
        );
        assert!(
            (tile_icon_px(400.0, false, 1.5) - 144.0).abs() < 0.01,
            "cap scales"
        );
    }

    #[test]
    fn an_outlined_tile_has_no_fill_and_a_faint_label_coloured_outline() {
        let p = Palette::of(&openlogi_core::switcher_layout::Appearance {
            tiles: TileStyle::Outlined,
            ..Default::default()
        });
        let frame = tile_frame(&p, p.tile, false, TileState::Rest);
        assert_eq!(frame.fill, gpui::transparent_black());
        let (width, outline) = frame.border.expect("an outlined tile has a border");
        assert!((width - 1.5).abs() < f32::EPSILON);
        assert!((outline.a - 0.22).abs() < f32::EPSILON);
        assert!((outline.l - p.text.l).abs() < f32::EPSILON);
    }

    #[test]
    fn a_filled_tile_has_a_border_a_highlight_and_a_shadow() {
        let p = Palette::of(&openlogi_core::switcher_layout::Appearance::default());
        let frame = tile_frame(&p, p.tile, false, TileState::Rest);
        let (width, edge) = frame.border.expect("a filled tile has a 1 px border");
        assert!((width - 1.0).abs() < f32::EPSILON);
        assert!(
            (edge.l - (frame.fill.l + 0.06)).abs() < 0.001,
            "border 6% lighter"
        );
        assert!(frame.highlight && frame.shadow);
    }

    #[test]
    fn a_bare_tile_has_no_fill_and_no_border_until_selected() {
        let p = Palette::of(&openlogi_core::switcher_layout::Appearance {
            tiles: TileStyle::Bare,
            ..Default::default()
        });
        let rest = tile_frame(&p, p.tile, false, TileState::Hover);
        assert_eq!(rest.fill, gpui::transparent_black());
        assert!(rest.border.is_none() && !rest.shadow && !rest.highlight);
        let selected = tile_frame(&p, p.tile, true, TileState::Rest);
        assert!(selected.fill.a > 0.0 && selected.border.is_none());
    }

    #[test]
    fn hover_and_pressed_shift_the_fill_and_selection_adds_five_percent() {
        let p = Palette::of(&openlogi_core::switcher_layout::Appearance::default());
        let rest = p.shade(p.tile, TileState::Rest, false);
        assert!((p.shade(p.tile, TileState::Hover, false).l - (rest.l + 0.04)).abs() < 0.001);
        assert!((p.shade(p.tile, TileState::Pressed, false).l - (rest.l - 0.03)).abs() < 0.001);
        assert!((p.shade(p.tile, TileState::Rest, true).l - (rest.l + 0.05)).abs() < 0.001);
    }

    #[test]
    fn the_name_chip_stays_inside_the_card_at_every_edge() {
        let card = (300.0_f32, 200.0_f32);
        // A small tile in the top-left, the bottom-right, and at the bottom middle.
        let corners = [
            LogicalBox {
                x: 0.0,
                y: 0.0,
                w: 40.0,
                h: 40.0,
            },
            LogicalBox {
                x: 260.0,
                y: 160.0,
                w: 40.0,
                h: 40.0,
            },
            LogicalBox {
                x: 130.0,
                y: 160.0,
                w: 40.0,
                h: 40.0,
            },
        ];
        for tile in corners {
            for chars in [0_usize, 1, 12, 40, 200] {
                let chip = name_chip_box(tile, chars, card.0, card.1);
                assert!(
                    chip.x >= 0.0 && chip.x + chip.w <= card.0 + 0.001,
                    "x of {tile:?}: {chip:?}"
                );
                assert!(
                    chip.y >= 0.0 && chip.y + chip.h <= card.1 + 0.001,
                    "y of {tile:?}: {chip:?}"
                );
            }
        }
    }

    #[test]
    fn the_name_chip_sits_under_its_tile_and_centres_on_it() {
        let tile = LogicalBox {
            x: 100.0,
            y: 20.0,
            w: 40.0,
            h: 40.0,
        };
        let chip = name_chip_box(tile, 6, 400.0, 300.0);
        assert!((chip.y - (tile.y + tile.h + 4.0)).abs() < f32::EPSILON);
        assert!((chip.x + chip.w / 2.0 - (tile.x + tile.w / 2.0)).abs() < f32::EPSILON);
    }

    #[test]
    fn a_tile_is_wide_from_two_cells_and_one_gap() {
        // Two 60 px cells and an 8 px gap make 128 px; 127 is not wide.
        assert!(is_wide(128.0, 60.0, 8.0));
        assert!(!is_wide(127.9, 60.0, 8.0));
    }
}
