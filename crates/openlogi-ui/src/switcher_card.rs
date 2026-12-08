//! The app switcher card: the rows of tiles the overlay draws while the switcher
//! button is held, and the designer previews and edits.
//!
//! Both draw through [`canvas_card`], so the designer's preview is the card the
//! user actually sees. This module does no layout: every position and size is a
//! rectangle the layout already computed, multiplied by `scale`. Row titles come
//! from the caller, because each binary localizes its own strings.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use crate::switcher_palette::{Palette, custom, relative_luminance};
use gpui::{
    AnyElement, Background, BoxShadow, FontFeatures, FontWeight, Hsla, IntoElement, ParentElement,
    Pixels, SharedString, Styled, StyledImage as _, div, img, linear_color_stop, linear_gradient,
    point, prelude::FluentBuilder as _, px, svg,
};
use openlogi_core::binding::ActionRingIcon;
use openlogi_core::clipboard::{ClipKind, ClipSummary, TextDirection};
use openlogi_core::switcher_layout::{
    AppStatus, CLIPBOARD_FOOTER_H, CLIPBOARD_GRID_CARD_H, CLIPBOARD_GRID_GAP, CLIPBOARD_LIST_GAP,
    CLIPBOARD_LIST_ROW_H, CLIPBOARD_PAGE_HISTORY_ROW, CanvasView, ClipboardSectionMode, Freshness,
    Material, MonthGrid, NetworkTarget, Reading, Rect, RowKind, StatusColors, StatusStyle,
    TileStyle, TileTint, ViewEntry, ViewRow, Visibility, Widget, WidgetView,
    clipboard_grid_columns, logical_px,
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
    /// The tile's own colour fill, if it has one.
    pub tint: Option<TileTint>,
    /// The status of the tile's app and how it is drawn. `None` for a tile that
    /// is not an app.
    pub status: Option<StatusLook>,
}

/// An app's status and how the card shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusLook {
    /// The app's status.
    pub status: AppStatus,
    /// Where its colour is drawn.
    pub style: StatusStyle,
    /// The colours of the statuses.
    pub colors: StatusColors,
}

impl StatusLook {
    fn color(self) -> Hsla {
        custom(self.colors.for_status(self.status))
    }

    /// The colour of the running mark: the status colour, unless the quiet
    /// style leaves active/open apps to the accent while still colouring
    /// minimised or windowless apps.
    fn mark(self, p: &Palette) -> Hsla {
        match (self.style, self.status) {
            (StatusStyle::Subtle, AppStatus::Active | AppStatus::Open) => p.accent,
            _ => self.color(),
        }
    }
}

/// The app a tile stands for, if any, with its status in `view`.
fn status_look(entry: &ViewEntry, view: &CanvasView) -> Option<StatusLook> {
    let (id, open) = match entry {
        ViewEntry::Window(window) => (&window.app.id, true),
        ViewEntry::App(app) => (&app.app.id, app.open),
        ViewEntry::Action(_) | ViewEntry::EmptySlot | ViewEntry::Widget(_) => return None,
    };
    let status = view.app_statuses.get(id).copied().unwrap_or(if open {
        AppStatus::Open
    } else {
        AppStatus::Closed
    });
    Some(StatusLook {
        status,
        style: view.appearance.status_style,
        colors: view.appearance.status_colors,
    })
}

/// Cached two-stop colour palettes `(primary, secondary)` extracted from rendered
/// app icon PNGs on disk, keyed by file path so each icon is decoded once.
static ICON_PALETTES: LazyLock<Mutex<HashMap<String, (Hsla, Hsla)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Fallback two-stop icon palette derived from `name` when no PNG icon is on disk.
fn fallback_icon_palette(name: &str) -> (Hsla, Hsla) {
    let primary = letter_tint(name);
    let secondary = Hsla {
        h: (primary.h + 0.07).fract(),
        s: (primary.s + 0.12).min(0.78),
        l: (primary.l - 0.10).clamp(0.26, 0.58),
        a: 1.0,
    };
    (primary, secondary)
}

/// Extract a vibrant two-stop `(primary, secondary)` colour pair from a rendered
/// app icon PNG on disk using a 12-bin RGB-chroma-weighted hue histogram.
/// Returns `None` if the image has no chromatic pixels (e.g. a purely monochrome
/// icon), so callers fall back to a distinct per-app colour rather than giving
/// every monochrome icon the same grey.
fn extract_png_palette(path: &Path) -> Option<(Hsla, Hsla)> {
    let img = image::open(path).ok()?.into_rgba8();
    let mut bin_weight = [0.0_f32; 12];
    let mut bin_rgb = [(0.0_f32, 0.0_f32, 0.0_f32); 12];

    for pixel in img.pixels() {
        let [r_u8, g_u8, b_u8, a_u8] = pixel.0;
        if a_u8 < 96 {
            continue;
        }
        let alpha = f32::from(a_u8) / 255.0;
        let (r, g, b) = (
            f32::from(r_u8) / 255.0,
            f32::from(g_u8) / 255.0,
            f32::from(b_u8) / 255.0,
        );
        let chroma = r.max(g).max(b) - r.min(g).min(b);
        let hsla = Hsla::from(gpui::Rgba { r, g, b, a: 1.0 });
        if chroma >= 0.12 && (0.16..=0.86).contains(&hsla.l) {
            let l_bell = (1.0 - (hsla.l - 0.52).abs() * 1.75).max(0.15);
            let weight = chroma * chroma * hsla.s * l_bell * alpha;
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "hue is in 0.0..=1.0, clamped to 0..12"
            )]
            let bin = ((hsla.h * 12.0).floor() as usize).min(11);
            bin_weight[bin] += weight;
            bin_rgb[bin].0 += r * weight;
            bin_rgb[bin].1 += g * weight;
            bin_rgb[bin].2 += b * weight;
        }
    }

    let (best_bin, &best_w) = bin_weight
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))?;

    if best_w > 0.35 {
        let avg_hsla = |bin: usize, w: f32| {
            let (r, g, b) = bin_rgb[bin];
            let raw = Hsla::from(gpui::Rgba {
                r: (r / w).clamp(0.0, 1.0),
                g: (g / w).clamp(0.0, 1.0),
                b: (b / w).clamp(0.0, 1.0),
                a: 1.0,
            });
            Hsla {
                h: raw.h,
                s: raw.s.clamp(0.56, 0.94),
                l: raw.l.clamp(0.42, 0.60),
                a: 1.0,
            }
        };
        let primary = avg_hsla(best_bin, best_w);
        let second = bin_weight
            .iter()
            .enumerate()
            .filter(|(idx, w)| *idx != best_bin && **w >= best_w * 0.16)
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map_or_else(
                || Hsla {
                    h: (primary.h + 0.055).fract(),
                    s: (primary.s + 0.06).min(0.95),
                    l: (primary.l - 0.12).clamp(0.28, 0.52),
                    a: 1.0,
                },
                |(bin, &w)| avg_hsla(bin, w),
            );
        return Some((primary, second));
    }

    None
}

/// Extracts and caches the two-stop colour palette `(primary, secondary)` from
/// an app icon PNG on disk (preferring the untinted original `<stem>.color.png`
/// companion when present), returning `None` when `icon_path` is missing or
/// purely monochrome.
#[must_use]
pub fn try_icon_palette(icon_path: Option<&str>) -> Option<(Hsla, Hsla)> {
    let path = icon_path.filter(|p| !p.is_empty())?;
    let color_path = Path::new(path).with_extension("color.png");
    let target_path = if color_path.is_file() {
        color_path.as_path()
    } else {
        Path::new(path)
    };
    let cache_key = target_path.to_str().unwrap_or(path);
    let mut cache = ICON_PALETTES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(&cached) = cache.get(cache_key) {
        return Some(cached);
    }
    let extracted = extract_png_palette(target_path)?;
    cache.insert(cache_key.to_owned(), extracted);
    Some(extracted)
}

/// The two-stop colour palette `(primary, secondary)` for an app icon path,
/// cached in memory after the first read and falling back to a deterministic
/// palette derived from `fallback_name` when no icon file is available.
#[must_use]
pub fn icon_palette(icon_path: Option<&str>, fallback_name: &str) -> (Hsla, Hsla) {
    try_icon_palette(icon_path).unwrap_or_else(|| fallback_icon_palette(fallback_name))
}

/// The fill a tint gives, and whether text on it must be dark.
#[must_use]
pub fn tint_fill(tint: TileTint) -> (Background, bool) {
    tint_fill_with_icon(tint, None, "")
}

/// Like [`tint_fill`], resolving [`TileTint::Icon`] from `icon_path` (or `name`
/// when no icon file is available).
#[must_use]
pub fn tint_fill_with_icon(
    tint: TileTint,
    icon_path: Option<&str>,
    name: &str,
) -> (Background, bool) {
    match tint {
        TileTint::Solid(rgb) => {
            let colour = custom(rgb);
            (colour.into(), relative_luminance(colour) > 0.45)
        }
        TileTint::Gradient { from, to, angle } => {
            let (from, to) = (custom(from), custom(to));
            let light = f32::midpoint(relative_luminance(from), relative_luminance(to)) > 0.45;
            (
                linear_gradient(
                    f32::from(angle),
                    linear_color_stop(from, 0.0),
                    linear_color_stop(to, 1.0),
                ),
                light,
            )
        }
        TileTint::Icon => {
            let (from, to) = icon_palette(icon_path, name);
            let light = f32::midpoint(relative_luminance(from), relative_luminance(to)) > 0.45;
            (
                linear_gradient(
                    135.0,
                    linear_color_stop(from, 0.0),
                    linear_color_stop(to, 1.0),
                ),
                light,
            )
        }
    }
}

/// `p` as it must be for text and icons to stay legible on a tint.
fn palette_on_tint(p: &Palette, light: bool) -> Palette {
    let ink = if light { gpui::black() } else { gpui::white() };
    Palette {
        text: ink,
        label: Hsla { a: 0.78, ..ink },
        glyph: ink,
        accent: ink,
        surface_muted: Hsla { a: 0.20, ..ink },
        ..*p
    }
}

/// The palette a tile's face is drawn with: `p`, made readable on its tint.
#[must_use]
pub fn tile_palette(
    p: &Palette,
    entry: &ViewEntry,
    icons: &BTreeMap<String, String>,
    tint: Option<TileTint>,
) -> Palette {
    tint.map_or(*p, |tint| {
        let (icon_path, name) = entry_icon_and_name(entry, icons).unwrap_or((None, ""));
        palette_on_tint(p, tint_fill_with_icon(tint, icon_path, name).1)
    })
}

/// Tabular numerals feature set so live metrics and badges never jitter.
fn tnum() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}

/// The fallback letter's hue for `name`: stable for one name, spread across the set.
fn letter_hue(name: &str) -> f32 {
    let sum: usize = name.bytes().map(usize::from).sum();
    LETTER_HUES[sum % LETTER_HUES.len()]
}

/// A deterministic muted badge colour for an app without a rendered icon file.
#[must_use]
pub fn letter_tint(name: &str) -> Hsla {
    Hsla {
        h: letter_hue(name),
        s: 0.42,
        l: 0.44,
        a: 1.0,
    }
}

/// The bundled `action-icons/` glyph for `widget`. Shared by the overlay and
/// the designer so both stay identical.
#[must_use]
pub const fn widget_icon(widget: &Widget) -> &'static str {
    match widget {
        Widget::Clock(_) => "action-icons/clock.svg",
        Widget::Cpu => "action-icons/cpu.svg",
        Widget::Memory | Widget::Workspace => "action-icons/layers.svg",
        Widget::Storage => "action-icons/hard-drive.svg",
        Widget::Network => "action-icons/wifi.svg",
        Widget::DeviceBattery => "action-icons/battery.svg",
        Widget::NowPlaying => "action-icons/music.svg",
        Widget::KeyboardLayout => "action-icons/keyboard.svg",
        Widget::Script(_) => "action-icons/terminal.svg",
        Widget::PersianCalendar => "action-icons/calendar-days.svg",
        Widget::Connections => "action-icons/network.svg",
        Widget::NetworkSwitch(_) => "action-icons/power.svg",
        Widget::DataUsage => "action-icons/arrow-left-right.svg",
        Widget::AiUsage(_) => "action-icons/sparkles.svg",
        Widget::KeepAwake => "action-icons/coffee.svg",
        Widget::Volume => "action-icons/volume-2.svg",
        Widget::Clipboard => "action-icons/clipboard-paste.svg",
    }
}

/// What a tile shows: its name, optional subtitle, icon, and running state.
struct Described {
    /// The primary label text.
    name: String,
    /// Optional secondary line (for example the app name under a window title on wide tiles).
    subtitle: Option<String>,
    /// The rendered app icon file, if the entry is an app or window with one.
    icon: Option<String>,
    /// Whether the tile is drawn at full opacity.
    lit: bool,
    /// Whether the running-app indicator is drawn.
    running: bool,
    /// The bundled SVG glyph of an action tile.
    glyph: Option<&'static str>,
}

/// The label text and icon a tile shows.
fn describe(entry: &ViewEntry, icons: &BTreeMap<String, String>) -> Described {
    match entry {
        ViewEntry::Window(window) => {
            let (name, subtitle) = if window.title.is_empty() {
                (window.app.display_name.clone(), None)
            } else if window.title == window.app.display_name {
                (window.title.clone(), None)
            } else {
                (window.title.clone(), Some(window.app.display_name.clone()))
            };
            Described {
                name,
                subtitle,
                icon: icons.get(&window.app.id).cloned(),
                lit: true,
                running: true,
                glyph: None,
            }
        }
        ViewEntry::App(app) => Described {
            name: app.app.display_name.clone(),
            subtitle: None,
            icon: icons.get(&app.app.id).cloned(),
            lit: app.open,
            running: app.open,
            glyph: None,
        },
        ViewEntry::Action(action) => Described {
            name: action.custom_label().unwrap_or_default().to_owned(),
            subtitle: None,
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
            subtitle: None,
            icon: None,
            lit: false,
            running: false,
            glyph: None,
        },
    }
}

/// The icon of a tile `icon_px` wide: an action's squircle glyph badge, an app's
/// rendered icon file, or a tinted rounded monogram without either.
fn icon_element(
    p: &Palette,
    glyph: Option<&'static str>,
    icon: Option<String>,
    name: &str,
    icon_px: f32,
) -> AnyElement {
    if let Some(path) = glyph {
        let badge_border = Hsla {
            a: if p.light { 0.24 } else { 0.30 },
            ..p.accent
        };
        div()
            .w(px(icon_px))
            .h(px(icon_px))
            .flex_none()
            .rounded(px((icon_px * 0.28).max(3.0)))
            .bg(p.accent_soft)
            .border_1()
            .border_color(badge_border)
            .flex()
            .items_center()
            .justify_center()
            .child(
                svg()
                    .path(path)
                    .size(px((icon_px * 0.56).max(6.0)))
                    .flex_none()
                    .text_color(p.glyph),
            )
            .into_any_element()
    } else if let Some(path) = icon {
        let color_path = Path::new(&path).with_extension("color.png");
        let chosen = if color_path.is_file() {
            color_path
        } else {
            std::path::PathBuf::from(path)
        };
        img(chosen)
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
        div()
            .w(px(icon_px))
            .h(px(icon_px))
            .flex_none()
            .rounded(px((icon_px * 0.26).max(3.0)))
            .bg(letter_tint(name))
            .border_1()
            .border_color(gpui::white().opacity(0.14))
            .flex()
            .items_center()
            .justify_center()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(gpui::white())
            .text_size(px((icon_px * 0.48).max(5.0)))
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

/// A crisp notification pill at the top-right corner of its (relative) icon parent,
/// with a cutout border matching the tile fill underneath.
fn badge_pill(label: &str, p: &Palette, cutout: Hsla, scale: f32) -> AnyElement {
    let height = (15.0 * scale).max(6.0);
    div()
        .absolute()
        .top(px(-4.0 * scale))
        .right(px(-6.0 * scale))
        .min_w(px(height))
        .h(px(height))
        .px(px((3.5 * scale).max(1.5)))
        .rounded_full()
        .bg(p.alert)
        .border(px((1.5 * scale).max(1.0)))
        .border_color(cutout)
        .flex()
        .items_center()
        .justify_center()
        .font_weight(FontWeight::BOLD)
        .font_features(tnum())
        .text_size(px((9.5 * scale).max(4.5)))
        .text_color(gpui::white())
        .child(SharedString::from(badge_text(label)))
        .into_any_element()
}

/// Visual chrome of a tile surface: background fill, border colour, border width,
/// selection glow colour, and whether to paint the subtle top specular highlight.
struct SurfaceChrome {
    /// What is painted: `bg`, or a tint's fill over it.
    fill: Background,
    bg: Hsla,
    border: Hsla,
    border_w: f32,
    glow: Hsla,
    specular: bool,
}

/// Compute the resting or selected tile chrome for `p.tile_style`.
fn surface_chrome(p: &Palette, selected: bool, resting_fill: Hsla) -> SurfaceChrome {
    let clear = gpui::transparent_black();
    if selected {
        let bg = match p.tile_style {
            TileStyle::Bare => p.accent_soft,
            TileStyle::Glass => blend_accent_tint(p.tile_glass, p),
            TileStyle::Filled | TileStyle::Icon | TileStyle::Outlined => {
                blend_accent_tint(p.tile_selected, p)
            }
        };
        return SurfaceChrome {
            fill: bg.into(),
            bg,
            border: p.accent,
            border_w: 2.0,
            glow: p.accent_glow,
            specular: p.tile_style != TileStyle::Bare,
        };
    }
    match p.tile_style {
        TileStyle::Filled | TileStyle::Icon => SurfaceChrome {
            fill: resting_fill.into(),
            bg: resting_fill,
            border: p.tile_border,
            border_w: 1.0,
            glow: p.accent_glow,
            specular: true,
        },
        TileStyle::Glass => SurfaceChrome {
            fill: p.tile_glass.into(),
            bg: p.tile_glass,
            border: p.tile_highlight,
            border_w: 1.0,
            glow: p.accent_glow,
            specular: true,
        },
        TileStyle::Outlined => SurfaceChrome {
            fill: clear.into(),
            bg: clear,
            border: p.tile_border,
            border_w: 1.0,
            glow: p.accent_glow,
            specular: false,
        },
        TileStyle::Bare => SurfaceChrome {
            fill: clear.into(),
            bg: clear,
            border: clear,
            border_w: 0.0,
            glow: clear,
            specular: false,
        },
    }
}

/// Extract `(icon_path, display_name)` for an app or window entry.
fn entry_icon_and_name<'a>(
    entry: &'a ViewEntry,
    icons: &'a BTreeMap<String, String>,
) -> Option<(Option<&'a str>, &'a str)> {
    match entry {
        ViewEntry::Window(window) => Some((
            icons.get(&window.app.id).map(String::as_str),
            &window.app.display_name,
        )),
        ViewEntry::App(app) => Some((
            icons.get(&app.app.id).map(String::as_str),
            &app.app.display_name,
        )),
        ViewEntry::Action(action) => Some((None, action.custom_label().unwrap_or_default())),
        ViewEntry::EmptySlot | ViewEntry::Widget(_) => None,
    }
}

/// Apply automatic app-icon colour detection to `chrome` for an app or window tile,
/// keeping a clear visual contrast between unfocused tiles (calm OpenLogi dark/light
/// surface with a subtle icon-colour whisper) and the focused tile (vivid 135°
/// icon-colour gradient, luminous icon-tinted border, and matching outer glow).
fn apply_app_icon_chrome(
    chrome: &mut SurfaceChrome,
    p: &Palette,
    c1: Hsla,
    c2: Hsla,
    selected: bool,
    status: Option<StatusLook>,
) {
    if p.tile_style == TileStyle::Bare {
        return;
    }
    let closed = status.is_some_and(|look| look.status == AppStatus::Closed);
    let active = status.is_some_and(|look| look.status == AppStatus::Active);

    if selected {
        let base = if p.tile_style == TileStyle::Glass {
            p.tile_glass
        } else {
            p.tile_selected
        };
        let (share1, share2) = match (p.light, p.tile_style) {
            (true, TileStyle::Icon) => (0.58, 0.72),
            (true, _) => (0.46, 0.60),
            (false, TileStyle::Icon) => (0.78, 0.90),
            (false, _) => (0.68, 0.80),
        };
        let mut stop1 = mix(base, c1, share1);
        let mut stop2 = mix(base, c2, share2);
        if p.tile_style == TileStyle::Glass {
            stop1.a = 0.56;
            stop2.a = 0.44;
        }
        chrome.bg = stop1;
        chrome.fill = linear_gradient(
            135.0,
            linear_color_stop(stop1, 0.0),
            linear_color_stop(stop2, 1.0),
        );
        chrome.border = Hsla {
            s: (c1.s + 0.12).min(0.98),
            l: if p.light {
                c1.l.clamp(0.36, 0.50)
            } else {
                (c1.l + 0.26).clamp(0.72, 0.88)
            },
            a: 1.0,
            ..c1
        };
        chrome.border_w = 2.25;
        chrome.glow = Hsla {
            a: if p.light { 0.32 } else { 0.54 },
            ..c1
        };
        chrome.specular = true;
        return;
    }

    if p.tile_style == TileStyle::Outlined {
        chrome.border = mix(p.tile_border, c1, if closed { 0.22 } else { 0.46 });
        return;
    }

    let (base_share1, base_share2): (f32, f32) = match (p.light, p.tile_style) {
        (true, TileStyle::Icon) => (0.28, 0.38),
        (true, _) => (0.14, 0.22),
        (false, TileStyle::Icon) => (0.36, 0.48),
        (false, _) => (0.20, 0.28),
    };
    let status_mul = if closed {
        0.45
    } else if active {
        1.25
    } else {
        1.0
    };
    let share1 = (base_share1 * status_mul).clamp(0.06, 0.56);
    let share2 = (base_share2 * status_mul).clamp(0.08, 0.64);
    let base = if p.tile_style == TileStyle::Glass {
        p.tile_glass
    } else {
        p.tile
    };
    let mut stop1 = mix(base, c1, share1);
    let mut stop2 = mix(base, c2, share2);
    if p.tile_style == TileStyle::Glass {
        stop1.a = base.a.max(0.22);
        stop2.a = base.a.max(0.16);
    }
    chrome.bg = stop1;
    chrome.fill = linear_gradient(
        135.0,
        linear_color_stop(stop1, 0.0),
        linear_color_stop(stop2, 1.0),
    );
    let border_share = match p.tile_style {
        TileStyle::Icon => 0.52,
        _ if active => 0.46,
        _ if closed => 0.16,
        _ => 0.32,
    };
    chrome.border = mix(p.tile_border, c1, border_share);
    chrome.border_w = if p.tile_style == TileStyle::Icon || active {
        1.25
    } else {
        1.0
    };
    chrome.specular = true;
}

/// [`surface_chrome`] with automatic app-icon colour detection, the tile's own
/// tint, and its app's status applied. A per-tile tint wins over the automatic
/// icon wash; the selection border and glow stay visible on both.
fn face_chrome(face: &Face<'_>, resting_fill: Hsla) -> SurfaceChrome {
    let p = &face.palette;
    let selected = face.selected == Selected::Yes;
    let mut chrome = surface_chrome(p, selected, resting_fill);

    let is_app_tile = matches!(face.entry, ViewEntry::Window(_) | ViewEntry::App(_));
    if is_app_tile && let Some((icon_path, name)) = entry_icon_and_name(face.entry, face.icons) {
        let (c1, c2) = icon_palette(icon_path, name);
        apply_app_icon_chrome(&mut chrome, p, c1, c2, selected, face.status);
    }

    if let Some(look) = face.status
        && !selected
    {
        match look.style {
            StatusStyle::Subtle => {}
            StatusStyle::Tinted if !is_app_tile => {
                let wash = if look.status == AppStatus::Closed {
                    0.10
                } else {
                    0.26
                };
                let base = if chrome.bg.a > 0.0 { chrome.bg } else { p.tile };
                let mixed = mix(base, look.color(), wash);
                chrome.bg = mixed;
                chrome.fill = mixed.into();
            }
            StatusStyle::Tinted => {
                if matches!(look.status, AppStatus::Minimized | AppStatus::Windowless) {
                    chrome.border = mix(chrome.border, look.color(), 0.55);
                }
            }
            StatusStyle::Bordered => {
                chrome.border = look.color();
                chrome.border_w = if look.status == AppStatus::Closed {
                    1.0
                } else {
                    1.5
                };
            }
        }
    }
    if let Some(tint) = face.tint {
        let (icon_path, name) = entry_icon_and_name(face.entry, face.icons).unwrap_or((None, ""));
        chrome.fill = tint_fill_with_icon(tint, icon_path, name).0;
        if selected {
            chrome.border = p.text;
            chrome.border_w = 2.5;
        }
        chrome.specular = true;
    }
    chrome
}

/// `base` with `share` of `over` mixed in, keeping `base`'s alpha.
fn mix(base: Hsla, over: Hsla, share: f32) -> Hsla {
    let (b, o) = (base.to_rgb(), over.to_rgb());
    Hsla::from(gpui::Rgba {
        r: b.r * (1.0 - share) + o.r * share,
        g: b.g * (1.0 - share) + o.g * share,
        b: b.b * (1.0 - share) + o.b * share,
        a: b.a,
    })
}

/// Gently tint a selected tile surface toward the accent hue without hurting
/// text readability.
fn blend_accent_tint(base: Hsla, p: &Palette) -> Hsla {
    let mix = if p.light { 0.08 } else { 0.14 };
    let b = base.to_rgb();
    let a = p.accent.to_rgb();
    let alpha = base.a.max(if p.tile_style == TileStyle::Glass {
        0.24
    } else {
        1.0
    });
    Hsla::from(gpui::Rgba {
        r: b.r * (1.0 - mix) + a.r * mix,
        g: b.g * (1.0 - mix) + a.g * mix,
        b: b.b * (1.0 - mix) + a.b * mix,
        a: alpha,
    })
}

/// Subtle top specular rim + optional soft accent glow shadow applied to a tile container.
fn decorate_tile_shell(
    mut shell: gpui::Div,
    p: &Palette,
    chrome: &SurfaceChrome,
    corner: Pixels,
    selected: bool,
    scale: f32,
) -> gpui::Div {
    shell = shell.rounded(corner).bg(chrome.fill);
    if chrome.border_w > 0.0 {
        shell = shell
            .border(px(chrome.border_w))
            .border_color(chrome.border);
    }
    if selected {
        shell = shell.shadow(vec![
            BoxShadow {
                color: chrome.glow,
                offset: point(px(0.0), px(0.0)),
                blur_radius: px((14.0 * scale).max(4.0)),
                spread_radius: px(0.5),
                inset: false,
            },
            BoxShadow {
                color: Hsla {
                    a: p.shadow.a * 0.55,
                    ..p.shadow
                },
                offset: point(px(0.0), px((3.0 * scale).max(1.0))),
                blur_radius: px((8.0 * scale).max(2.0)),
                spread_radius: px(0.0),
                inset: false,
            },
        ]);
    }
    if chrome.specular {
        let inset = f32::from(corner).min(12.0 * scale);
        shell = shell.child(
            div()
                .absolute()
                .top_0()
                .left(px(inset))
                .right(px(inset))
                .h(px(1.0))
                .bg(p.tile_highlight),
        );
    }
    shell
}

/// Dock-style luminous status indicator along the bottom of a running app tile:
/// wider pill when frontmost (`Active`), standard pill when `Open`, dual dots
/// when `Minimized`, and a single compact dot when `Windowless`.
fn running_pill(color: Hsla, status: Option<AppStatus>, w: f32, scale: f32) -> AnyElement {
    let pill_h = (2.5 * scale).max(1.5);
    let indicator: AnyElement = match status.unwrap_or(AppStatus::Open) {
        AppStatus::Active => {
            let pill_w = (w * 0.25).clamp(7.0 * scale, 24.0 * scale).max(3.0);
            div()
                .w(px(pill_w))
                .h(px((3.0 * scale).max(2.0)))
                .rounded_full()
                .bg(color)
                .into_any_element()
        }
        AppStatus::Open => {
            let pill_w = (w * 0.17).clamp(5.0 * scale, 18.0 * scale).max(2.0);
            div()
                .w(px(pill_w))
                .h(px(pill_h))
                .rounded_full()
                .bg(color)
                .into_any_element()
        }
        AppStatus::Minimized => {
            let dot = (3.5 * scale).max(1.5);
            div()
                .flex()
                .items_center()
                .gap(px((2.5 * scale).max(1.0)))
                .child(div().size(px(dot)).rounded_full().bg(color))
                .child(div().size(px(dot)).rounded_full().bg(color))
                .into_any_element()
        }
        AppStatus::Windowless | AppStatus::Closed => {
            let dot = (4.0 * scale).max(2.0);
            div()
                .size(px(dot))
                .rounded_full()
                .bg(color)
                .into_any_element()
        }
    };
    div()
        .absolute()
        .bottom(px((3.0 * scale).max(1.0)))
        .left_0()
        .w_full()
        .flex()
        .justify_center()
        .child(indicator)
        .into_any_element()
}

/// The colour of a tile's running mark.
fn mark_color(face: &Face<'_>) -> Hsla {
    if matches!(face.entry, ViewEntry::Window(_) | ViewEntry::App(_))
        && face.status.is_none_or(|look| {
            look.style != StatusStyle::Bordered
                && matches!(look.status, AppStatus::Active | AppStatus::Open)
        })
        && let Some((icon_path, name)) = entry_icon_and_name(face.entry, face.icons)
    {
        let (c1, _) = icon_palette(icon_path, name);
        return Hsla {
            s: (c1.s + 0.08).min(0.98),
            l: if face.palette.light {
                c1.l.min(0.45)
            } else {
                (c1.l + 0.16).clamp(0.66, 0.84)
            },
            ..c1
        };
    }
    face.status
        .map_or(face.palette.accent, |look| look.mark(&face.palette))
}

/// Whether a running mark is drawn at the bottom of `face`.
fn face_shows_running(face: &Face<'_>, described: &Described) -> bool {
    face.status.map_or(described.running, |look| {
        !matches!(look.status, AppStatus::Closed)
    })
}

/// Opacity multiplier for `face` based on app lifecycle status.
fn face_opacity(face: &Face<'_>, described: &Described) -> f32 {
    match face.status.map(|look| look.status) {
        Some(AppStatus::Active | AppStatus::Open) => 1.0,
        Some(AppStatus::Windowless) => 0.86,
        Some(AppStatus::Minimized) => 0.80,
        Some(AppStatus::Closed) => 0.68,
        None if described.lit => 1.0,
        None => 0.72,
    }
}

/// One tile's face: its icon (or tinted monogram / action squircle) and its
/// label. Wide single-row tiles (`2×1`, `3×1`) use a horizontal layout; square,
/// tall, and multi-row tiles scale their icon proportionally.
#[must_use]
pub fn tile_face(face: &Face<'_>) -> AnyElement {
    div()
        .w(px(face.w))
        .h(px(face.h))
        .child(tile_face_inner(face))
        .into_any_element()
}

/// Inner tile face sized to fill its parent container (`size_full`), so an
/// animated wrapper can scale the tile without re-laying out its contents.
fn tile_face_inner(face: &Face<'_>) -> AnyElement {
    let p = face.palette;
    let scale = face.scale;
    let tile_corner = tile_radius_scaled(face.w, face.h, scale, p.radius_scale);
    if matches!(face.entry, ViewEntry::EmptySlot) {
        let empty_bg = Hsla {
            a: p.surface_muted.a * 0.42,
            ..p.surface_muted
        };
        let empty_border = Hsla {
            a: p.tile_border.a * 0.65,
            ..p.tile_border
        };
        return div()
            .size_full()
            .rounded(tile_corner)
            .bg(empty_bg)
            .border_1()
            .border_color(empty_border)
            .into_any_element();
    }
    if let ViewEntry::Widget(view) = face.entry {
        return widget_face(face, view);
    }

    let described = describe(face.entry, face.icons);
    let resting_fill = match face.entry {
        ViewEntry::Action(_) => p.action,
        _ => p.tile,
    };
    let chrome = face_chrome(face, resting_fill);
    let cutout = if chrome.bg.a > 0.4 { chrome.bg } else { p.card };
    let horizontal =
        face.labels && face.w >= face.h * 1.55 && face.h >= 34.0 * scale && face.h < 84.0 * scale;

    if horizontal {
        return horizontal_tile_face(face, &described, &chrome, cutout, tile_corner);
    }
    vertical_tile_face(face, &described, &chrome, cutout, tile_corner)
}

/// Horizontal pill/card layout for wide (`2×1`, `3×1`) app, window, and action tiles.
fn horizontal_tile_face(
    face: &Face<'_>,
    described: &Described,
    chrome: &SurfaceChrome,
    cutout: Hsla,
    corner: Pixels,
) -> AnyElement {
    let p = &face.palette;
    let scale = face.scale;
    let selected = face.selected == Selected::Yes;
    let pad_x = (p.tile_pad + 6.0) * scale;
    let pad_y = (p.tile_pad + 2.0) * scale;
    let icon_px = (face.h * 0.56).clamp(16.0 * scale, 52.0 * scale);
    let mut icon_el = icon_element(
        p,
        described.glyph,
        described.icon.clone(),
        &described.name,
        icon_px,
    );
    if let Some(label) = face.badge {
        icon_el = div()
            .relative()
            .w(px(icon_px))
            .h(px(icon_px))
            .flex_none()
            .child(icon_el)
            .child(badge_pill(label, p, cutout, scale))
            .into_any_element();
    }
    let name_px = (12.5 * scale).max(5.0);
    let sub_px = (10.0 * scale).max(4.5);
    let show_sub = face.h >= 46.0 * scale && described.subtitle.is_some();
    let centered = face.w >= face.h * 2.5;

    let title_el = div()
        .when(!centered, Styled::flex_1)
        .min_w_0()
        .truncate()
        .text_size(px(name_px))
        .line_height(px((name_px * 1.2).ceil()))
        .font_weight(if selected {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(p.text)
        .child(SharedString::from(described.name.clone()));

    let mut text_col = div()
        .when(!centered, Styled::flex_1)
        .min_w_0()
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(1.5 * scale))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(5.0 * scale))
                .child(title_el)
                .when(face_shows_running(face, described), |row| {
                    row.child(
                        div()
                            .flex_none()
                            .size(px((5.5 * scale).max(2.0)))
                            .rounded_full()
                            .bg(mark_color(face)),
                    )
                }),
        );
    if show_sub && let Some(sub) = &described.subtitle {
        text_col = text_col.child(
            div()
                .truncate()
                .text_size(px(sub_px))
                .line_height(px((sub_px * 1.2).ceil()))
                .text_color(p.label)
                .child(SharedString::from(sub.clone())),
        );
    }

    let shell = div()
        .relative()
        .size_full()
        .px(px(pad_x))
        .py(px(pad_y))
        .flex()
        .flex_row()
        .items_center()
        .when(centered, Styled::justify_center)
        .gap(px((8.0 * scale).max(3.0)))
        .opacity(face_opacity(face, described))
        .child(icon_el)
        .child(text_col);
    decorate_tile_shell(shell, p, chrome, corner, selected, scale).into_any_element()
}

/// Square / hero tile layout (`1×1`, `2×2`, `3×3`) with proportional icon scaling.
fn vertical_tile_face(
    face: &Face<'_>,
    described: &Described,
    chrome: &SurfaceChrome,
    cutout: Hsla,
    corner: Pixels,
) -> AnyElement {
    let p = &face.palette;
    let scale = face.scale;
    let selected = face.selected == Selected::Yes;
    let side = face.w.min(face.h);
    let show_label = face.labels && face.h >= 40.0 * scale;
    let is_hero = side >= 100.0 * scale;
    let icon_ratio = match (show_label, is_hero) {
        (true, true) => 0.50,
        (true, false) => 0.48,
        (false, _) => 0.58,
    };
    let icon_px = (side * icon_ratio)
        .clamp(8.0 * scale, 92.0 * scale)
        .max(4.0);
    let mut icon_el = icon_element(
        p,
        described.glyph,
        described.icon.clone(),
        &described.name,
        icon_px,
    );
    if let Some(label) = face.badge {
        icon_el = div()
            .relative()
            .w(px(icon_px))
            .h(px(icon_px))
            .flex_none()
            .child(icon_el)
            .child(badge_pill(label, p, cutout, scale))
            .into_any_element();
    }
    let label_px = (if is_hero {
        13.0
    } else if face.wide {
        12.0
    } else {
        10.5
    } * scale)
        .max(4.5);
    let shows_running = face_shows_running(face, described);
    let bottom_pad = if shows_running {
        p.tile_pad + 4.5
    } else {
        p.tile_pad
    };
    let gap = if is_hero { 6.0 } else { 3.0 } * scale;

    let mut shell = div()
        .relative()
        .w(px(face.w))
        .h(px(face.h))
        .pt(px(p.tile_pad * scale))
        .px(px(p.tile_pad * scale))
        .pb(px(bottom_pad * scale))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(gap))
        .opacity(face_opacity(face, described))
        .child(icon_el);

    if show_label {
        shell = shell.child(
            div()
                .flex_none()
                .w_full()
                .min_w_0()
                .text_center()
                .truncate()
                .text_size(px(label_px))
                .line_height(px((label_px * 1.2).ceil()))
                .text_color(p.text)
                .font_weight(if selected || is_hero {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .child(SharedString::from(described.name.clone())),
        );
    }
    if shows_running {
        shell = shell.child(running_pill(
            mark_color(face),
            face.status.map(|look| look.status),
            face.w,
            scale,
        ));
    }
    decorate_tile_shell(shell, p, chrome, corner, selected, scale).into_any_element()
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
        Widget::PersianCalendar => Some("app_switcher.widget_persian_calendar"),
        Widget::Connections => Some("app_switcher.widget_connections"),
        Widget::DataUsage => Some("app_switcher.widget_data_usage"),
        Widget::KeepAwake => Some("app_switcher.widget_keep_awake"),
        Widget::Volume => Some("app_switcher.widget_volume"),
        Widget::Clipboard => Some("clipboard.widget"),
        Widget::Workspace => Some("nav.workspaces"),
        Widget::NetworkSwitch(_) | Widget::AiUsage(_) | Widget::Script(_) => None,
    }
}

/// The title a widget carries itself, the same in every language: a script's
/// own title, a network's or a product's name. Empty for the others.
#[must_use]
pub fn widget_own_title(widget: &Widget) -> &str {
    match widget {
        Widget::Script(script) => &script.title,
        Widget::NetworkSwitch(NetworkTarget::Wifi) => "Wi-Fi",
        Widget::NetworkSwitch(NetworkTarget::Vpn(name)) => name,
        Widget::AiUsage(tool) => tool.name(),
        _ => "",
    }
}

/// Whether a bar at `percent` is past its warning level for `widget`: 90 or
/// above for a load, 15 or below for a battery.
fn bar_is_alert(widget: &Widget, percent: u8) -> bool {
    match widget {
        Widget::DeviceBattery => percent <= 15,
        Widget::Volume => false,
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

/// The height of the widget header band, in logical px at scale 1.
const TITLE_LINE: f32 = 13.0;

/// The parts of a widget tile `w × h` logical px at `scale`.
pub(crate) fn widget_parts(w: f32, h: f32, scale: f32) -> WidgetParts {
    WidgetParts {
        title: h >= 44.0 * scale,
        secondary: h >= 62.0 * scale,
        primary_px: (h * 0.27).min(w * 0.21).clamp(11.0 * scale, 32.0 * scale),
    }
}

/// Compact header row shared by Bento widgets: small tinted icon, uppercase
/// title, and a subtle live dot on wide interactive tiles.
fn widget_header(face: &Face<'_>, view: &WidgetView, scale: f32) -> AnyElement {
    let p = face.palette;
    let compact = face.w < 78.0 * scale;
    let icon_size = ((if compact { 9.0 } else { 10.5 }) * scale).max(5.0);
    let text_px = ((if compact { 8.5 } else { 9.5 }) * scale).max(4.5);
    let gap_px = ((if compact { 2.5 } else { 4.0 }) * scale).max(1.5);
    let icon_color = if view.reading.freshness == Freshness::Unavailable {
        p.label
    } else {
        p.accent
    };
    let show_dot = view.widget.is_clickable() && face.w >= 88.0 * scale;
    div()
        .flex_none()
        .w_full()
        .h(px(TITLE_LINE * scale))
        .flex()
        .items_center()
        .gap(px(gap_px))
        .child(
            svg()
                .path(widget_icon(&view.widget))
                .size(px(icon_size))
                .flex_none()
                .text_color(icon_color),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(text_px))
                .line_height(px(TITLE_LINE * scale))
                .text_color(p.label)
                .child(SharedString::from(face.title.to_uppercase())),
        )
        .when(show_dot, |row| {
            row.child(
                div()
                    .flex_none()
                    .size(px((4.5 * scale).max(2.0)))
                    .rounded_full()
                    .bg(p.accent),
            )
        })
        .into_any_element()
}

/// Sleek rounded meter bar along the bottom of load/capacity widgets.
fn widget_meter(p: &Palette, widget: &Widget, percent: u8, width: f32, scale: f32) -> AnyElement {
    let clamped = percent.min(100);
    let color = if bar_is_alert(widget, clamped) {
        p.alert
    } else if matches!(widget, Widget::DeviceBattery) {
        p.ok
    } else {
        p.accent
    };
    let bar_h = (4.0 * scale).max(2.0);
    div()
        .flex_none()
        .w(px(width.max(0.0)))
        .h(px(bar_h))
        .rounded_full()
        .bg(p.surface_muted)
        .overflow_hidden()
        .child(
            div()
                .w(px((width * f32::from(clamped) / 100.0).max(0.0)))
                .h_full()
                .rounded_full()
                .bg(color),
        )
        .into_any_element()
}

/// Specialized hero media card for `NowPlaying` on large (`2×2+`) tiles.
fn now_playing_hero(face: &Face<'_>, view: &WidgetView, scale: f32) -> AnyElement {
    let p = face.palette;
    let unavailable = view.reading.freshness == Freshness::Unavailable;
    let emblem = (face.h.min(face.w) * 0.30).clamp(24.0 * scale, 48.0 * scale);
    let track = if unavailable {
        face.note.clone()
    } else {
        SharedString::from(primary_text(&view.reading))
    };
    let artist = if unavailable || view.reading.freshness != Freshness::Fresh {
        SharedString::default()
    } else {
        SharedString::from(view.reading.secondary.clone())
    };
    let paused = view.reading.secondary.starts_with('\u{23f8}');
    let title_px = (13.5 * scale).max(6.0);
    let sub_px = (11.0 * scale).max(5.0);

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .justify_between()
        .gap(px(6.0 * scale))
        .child(
            div()
                .w(px(emblem))
                .h(px(emblem))
                .rounded(px((emblem * 0.28).max(4.0)))
                .bg(if unavailable {
                    p.surface_muted
                } else {
                    p.accent_soft
                })
                .border_1()
                .border_color(if unavailable {
                    p.tile_border
                } else {
                    Hsla {
                        a: 0.30,
                        ..p.accent
                    }
                })
                .flex()
                .items_center()
                .justify_center()
                .child(
                    svg()
                        .path(if unavailable || paused {
                            "action-icons/music.svg"
                        } else {
                            "action-icons/play.svg"
                        })
                        .size(px((emblem * 0.48).max(8.0)))
                        .text_color(if unavailable { p.label } else { p.glyph }),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.0 * scale))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(title_px))
                        .line_height(px((title_px * 1.18).ceil()))
                        .text_color(if unavailable { p.label } else { p.text })
                        .child(track),
                )
                .when(!artist.is_empty(), |col| {
                    col.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .truncate()
                            .text_size(px(sub_px))
                            .line_height(px((sub_px * 1.18).ceil()))
                            .text_color(p.label)
                            .child(artist),
                    )
                }),
        )
        .into_any_element()
}

/// The country whose flag stands for a keyboard layout, by the name macOS gives
/// the layout. A layout of no one country, such as Dvorak, has none.
fn layout_flag(name: &str) -> Option<&'static str> {
    const COUNTRIES: &[(&str, &str)] = &[
        ("u.s.", "US"),
        ("us", "US"),
        ("abc", "US"),
        ("english", "US"),
        ("british", "GB"),
        ("australian", "AU"),
        ("canadian", "CA"),
        ("irish", "IE"),
        ("persian", "IR"),
        ("farsi", "IR"),
        ("arabic", "SA"),
        ("turkish", "TR"),
        ("azerbaijani", "AZ"),
        ("kurdish", "IQ"),
        ("hebrew", "IL"),
        ("urdu", "PK"),
        ("pashto", "AF"),
        ("dari", "AF"),
        ("uzbek", "UZ"),
        ("german", "DE"),
        ("austrian", "AT"),
        ("swiss", "CH"),
        ("french", "FR"),
        ("belgian", "BE"),
        ("dutch", "NL"),
        ("spanish", "ES"),
        ("catalan", "ES"),
        ("latin american", "MX"),
        ("italian", "IT"),
        ("portuguese", "PT"),
        ("brazilian", "BR"),
        ("danish", "DK"),
        ("norwegian", "NO"),
        ("swedish", "SE"),
        ("finnish", "FI"),
        ("icelandic", "IS"),
        ("estonian", "EE"),
        ("latvian", "LV"),
        ("lithuanian", "LT"),
        ("polish", "PL"),
        ("czech", "CZ"),
        ("slovak", "SK"),
        ("slovenian", "SI"),
        ("croatian", "HR"),
        ("serbian", "RS"),
        ("bosnian", "BA"),
        ("macedonian", "MK"),
        ("albanian", "AL"),
        ("hungarian", "HU"),
        ("romanian", "RO"),
        ("bulgarian", "BG"),
        ("greek", "GR"),
        ("russian", "RU"),
        ("ukrainian", "UA"),
        ("belarusian", "BY"),
        ("kazakh", "KZ"),
        ("georgian", "GE"),
        ("armenian", "AM"),
        ("hindi", "IN"),
        ("devanagari", "IN"),
        ("bengali", "IN"),
        ("bangla", "BD"),
        ("nepali", "NP"),
        ("thai", "TH"),
        ("vietnamese", "VN"),
        ("japanese", "JP"),
        ("hiragana", "JP"),
        ("romaji", "JP"),
        ("korean", "KR"),
        ("2-set korean", "KR"),
        ("pinyin", "CN"),
        ("chinese", "CN"),
        ("zhuyin", "TW"),
        ("cangjie", "TW"),
    ];
    let name = name.to_lowercase();
    COUNTRIES
        .iter()
        .find(|(prefix, _)| {
            name.strip_prefix(prefix)
                .is_some_and(|rest| !rest.starts_with(char::is_alphanumeric))
        })
        .map(|(_, country)| *country)
}

/// The flag of a two-letter country code, as its pair of regional indicators.
fn flag_emoji(country: &str) -> Option<String> {
    country
        .bytes()
        .map(|letter| char::from_u32(0x1_F1E6 + u32::from(letter.checked_sub(b'A')?)))
        .collect()
}

/// Tactile keycap presentation for `KeyboardLayout`.
fn keyboard_layout_body(face: &Face<'_>, view: &WidgetView, scale: f32) -> AnyElement {
    let p = face.palette;
    let unavailable = view.reading.freshness == Freshness::Unavailable;
    let text = if unavailable {
        face.note.clone()
    } else {
        SharedString::from(primary_text(&view.reading))
    };
    let flag = (!unavailable)
        .then(|| layout_flag(&text))
        .flatten()
        .and_then(flag_emoji);
    let px_size = (face.h * 0.24)
        .min(face.w * 0.24)
        .clamp(11.0 * scale, 22.0 * scale);
    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .gap(px((6.0 * scale).max(2.0)))
        .children(flag.map(|flag| {
            div()
                .flex_none()
                .text_size(px(px_size * 1.35))
                .line_height(px((px_size * 1.6).ceil()))
                .child(flag)
        }))
        .child(
            div()
                .min_w_0()
                .px(px((8.0 * scale).max(3.0)))
                .py(px((3.5 * scale).max(1.5)))
                .rounded(px((6.0 * scale * p.radius_scale).max(2.0)))
                .bg(p.surface_muted)
                .border_1()
                .border_color(p.tile_border)
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .font_features(tnum())
                .text_size(px(px_size))
                .line_height(px((px_size * 1.15).ceil()))
                .text_color(if unavailable { p.label } else { p.text })
                .child(text),
        )
        .into_any_element()
}

/// Dedicated compact two-line / horizontal layout for `Network` so upload rate
/// never clips or truncates on `1×1` or `2×1` tiles.
fn network_body(face: &Face<'_>, view: &WidgetView, parts: WidgetParts, scale: f32) -> AnyElement {
    let p = face.palette;
    let down_px = (face.h * 0.21)
        .min(face.w * 0.16)
        .clamp(10.0 * scale, 22.0 * scale);
    let up_px = (down_px * 0.78).clamp(8.5 * scale, 15.0 * scale);
    let has_up = parts.secondary
        && !view.reading.secondary.is_empty()
        && view.reading.freshness == Freshness::Fresh;
    // Stack download and upload vertically whenever the tile has room for two
    // lines (`parts.secondary`) unless the tile is extra-wide (`>= 195 px`) so
    // `2×1` tiles give each rate the full width instead of truncating both.
    let side_by_side = has_up && face.w >= 195.0 * scale && face.h < 76.0 * scale;

    if side_by_side {
        return div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .items_end()
            .justify_between()
            .gap(px(6.0 * scale))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .font_features(tnum())
                    .text_size(px(down_px))
                    .line_height(px((down_px * 1.12).ceil()))
                    .text_color(p.text)
                    .child(SharedString::from(primary_text(&view.reading))),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_features(tnum())
                    .text_size(px(up_px))
                    .line_height(px((up_px * 1.15).ceil()))
                    .text_color(p.label)
                    .child(SharedString::from(view.reading.secondary.clone())),
            )
            .into_any_element();
    }

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .justify_end()
        .gap(px((2.0 * scale).max(1.0)))
        .child(
            div()
                .w_full()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .font_features(tnum())
                .text_size(px(down_px))
                .line_height(px((down_px * 1.12).ceil()))
                .text_color(p.text)
                .child(SharedString::from(primary_text(&view.reading))),
        )
        .when(has_up, |col| {
            col.child(
                div()
                    .w_full()
                    .min_w_0()
                    .truncate()
                    .font_features(tnum())
                    .text_size(px(up_px))
                    .line_height(px((up_px * 1.12).ceil()))
                    .text_color(p.label)
                    .child(SharedString::from(view.reading.secondary.clone())),
            )
        })
        .into_any_element()
}

/// Default metric body for Clock, CPU, Memory, Storage, Battery, Script, and compact Now Playing.
fn metric_body(face: &Face<'_>, view: &WidgetView, parts: WidgetParts, scale: f32) -> AnyElement {
    let p = face.palette;
    let has_meter = matches!(
        (view.reading.percent, view.reading.freshness),
        (Some(_), Freshness::Fresh)
    );
    let show_secondary = parts.secondary
        && !view.reading.secondary.is_empty()
        && view.reading.freshness == Freshness::Fresh
        && (!has_meter || face.h >= 64.0 * scale);
    let primary_px = if has_meter && show_secondary && face.h < 76.0 * scale {
        (parts.primary_px * 0.84).max(10.5 * scale)
    } else {
        parts.primary_px
    };
    let sub_px = (9.5 * scale).max(4.5);

    if view.reading.freshness == Freshness::Unavailable {
        return div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .items_end()
            .when(!face.note.is_empty(), |col| {
                col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .truncate()
                        .text_size(px((10.5 * scale).max(4.5)))
                        .line_height(px((12.5 * scale).ceil()))
                        .text_color(p.label)
                        .child(face.note.clone()),
                )
            })
            .into_any_element();
    }

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .justify_end()
        .gap(px((1.5 * scale).max(0.5)))
        .child(
            div()
                .w_full()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .font_features(tnum())
                .text_size(px(primary_px))
                .line_height(px((primary_px * 1.1).ceil()))
                .text_color(p.text)
                .child(SharedString::from(primary_text(&view.reading))),
        )
        .when(show_secondary, |col| {
            col.child(
                div()
                    .w_full()
                    .min_w_0()
                    .truncate()
                    .font_features(tnum())
                    .text_size(px(sub_px))
                    .line_height(px((sub_px * 1.18).ceil()))
                    .text_color(p.label)
                    .child(SharedString::from(view.reading.secondary.clone())),
            )
        })
        .into_any_element()
}

/// The week's first letters, Saturday first.
const WEEK_LETTERS: [&str; 7] = ["ش", "ی", "د", "س", "چ", "پ", "ج"];

/// A month too small for its grid: the month line and today's day, centred.
fn month_compact(
    face: &Face<'_>,
    view: &WidgetView,
    month: &MonthGrid,
    body_h: f32,
    scale: f32,
) -> AnyElement {
    let p = face.palette;
    // Two lines, each 1.3 × the text, must fit the body.
    let head_px = (20.0 * scale).min(body_h / 2.6);
    let today = openlogi_core::persian::digits(&month.today.to_string());
    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .truncate()
        .text_size(px(head_px))
        .line_height(px(head_px * 1.3))
        .text_color(p.text)
        .child(SharedString::from(primary_text(&view.reading)))
        .child(
            div()
                .font_weight(FontWeight::BOLD)
                .text_color(p.accent)
                .child(SharedString::from(today)),
        )
        .into_any_element()
}

/// A month of days, read right to left, with Fridays and holidays in red and
/// today filled.
fn month_body(
    face: &Face<'_>,
    view: &WidgetView,
    month: &MonthGrid,
    body: (f32, f32),
    scale: f32,
) -> AnyElement {
    let p = face.palette;
    let has_footer = !view.reading.secondary.is_empty();
    let fit = month.fit(body.0 / scale, body.1 / scale, has_footer);
    if fit.compact {
        return month_compact(face, view, month, body.1, scale);
    }
    let text_px = fit.text * scale;
    let head_px = fit.head * scale;
    let cell_px = fit.cell * scale;
    let cell = |text: String, color: Hsla, today: bool| {
        div().flex_1().flex().items_center().justify_center().child(
            div()
                .size(px(cell_px * 0.92))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .when(today, |mark| {
                    mark.bg(p.accent_soft).border_1().border_color(p.accent)
                })
                .text_size(px(text_px))
                .text_color(color)
                .when(today, |mark| mark.font_weight(FontWeight::BOLD))
                .child(SharedString::from(text)),
        )
    };
    // A row holds its days in reverse, so Saturday is on the right.
    let week = |cells: Vec<gpui::Div>| {
        div()
            .flex()
            .flex_none()
            .w_full()
            .h(px(cell_px))
            .children(cells.into_iter().rev())
    };
    let mut weeks = Vec::new();
    if fit.weekdays {
        weeks.push(week(
            WEEK_LETTERS
                .into_iter()
                .map(|letter| cell(letter.to_owned(), p.label, false))
                .collect(),
        ));
    }
    let first = month.first_weekday % 7;
    let mut cells: Vec<gpui::Div> = (0..first)
        .map(|_| cell(String::new(), p.label, false))
        .collect();
    for day in 1..=month.days {
        let friday = (first + day - 1) % 7 == 6;
        let off = friday || month.holidays.contains(&day);
        cells.push(cell(
            openlogi_core::persian::digits(&day.to_string()),
            if off { p.alert } else { p.text },
            day == month.today,
        ));
        if cells.len() == 7 {
            weeks.push(week(std::mem::take(&mut cells)));
        }
    }
    if !cells.is_empty() {
        cells.resize_with(7, || cell(String::new(), p.label, false));
        weeks.push(week(cells));
    }
    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .child(
            div()
                .flex_none()
                .w_full()
                .flex()
                .justify_end()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(head_px))
                .line_height(px(head_px * 1.3))
                .text_color(p.text)
                .child(SharedString::from(primary_text(&view.reading))),
        )
        .children(weeks)
        .when(fit.footer, |col| {
            col.child(
                div().flex_none().w_full().flex().justify_end().child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(text_px))
                        .line_height(px(text_px * 1.3))
                        .text_color(p.label)
                        .child(SharedString::from(view.reading.secondary.clone())),
                ),
            )
        })
        .into_any_element()
}

/// The labelled lines of a reading, each with its bar, as many as fit.
fn rows_body(face: &Face<'_>, view: &WidgetView, width: f32, scale: f32) -> AnyElement {
    let p = face.palette;
    let text_px = (10.5 * scale).max(4.5);
    let row_h = 27.0 * scale;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a small positive count of lines"
    )]
    let fits = (((face.h - 34.0 * scale) / row_h).floor().max(1.0)) as usize;
    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(5.0 * scale))
        .children(view.reading.rows.iter().take(fits).map(|row| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.5 * scale))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .gap(px(6.0 * scale))
                        .text_size(px(text_px))
                        .line_height(px((text_px * 1.25).ceil()))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(p.label)
                                .child(SharedString::from(row.label.clone())),
                        )
                        .child(
                            div()
                                .flex_none()
                                .font_features(tnum())
                                .text_color(p.text)
                                .child(SharedString::from(row.value.clone())),
                        ),
                )
                .children(
                    row.percent
                        .map(|percent| widget_meter(&p, &view.widget, percent, width, scale)),
                )
        }))
        .into_any_element()
}

/// A network or keep-awake switch: its state as a pill with a knob.
fn switch_body(face: &Face<'_>, view: &WidgetView, scale: f32) -> AnyElement {
    let p = face.palette;
    let on = view.reading.primary == "On";
    let h = (face.h * 0.26).clamp(12.0 * scale, 26.0 * scale);
    let w = h * 1.8;
    let knob = h - 4.0 * scale;
    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(w))
                .h(px(h))
                .p(px(2.0 * scale))
                .flex()
                .rounded_full()
                .bg(if on { p.ok } else { p.surface_muted })
                .when(on, gpui::Styled::justify_end)
                .child(div().size(px(knob)).rounded_full().bg(gpui::white())),
        )
        .into_any_element()
}

fn widget_face(face: &Face<'_>, view: &WidgetView) -> AnyElement {
    let p = &face.palette;
    let scale = face.scale;
    let selected = face.selected == Selected::Yes;
    let chrome = face_chrome(face, p.tile);
    let corner = tile_radius_scaled(face.w, face.h, scale, p.radius_scale);
    let parts = widget_parts(face.w, face.h, scale);
    let pad_y = (if face.h >= 96.0 * scale { 10.0 } else { 7.5 }) * scale;
    let pad_x = (if face.w >= 96.0 * scale {
        10.0
    } else if face.w < 76.0 * scale {
        5.5
    } else {
        7.5
    }) * scale;
    let bar_w = (face.w - 2.0 * pad_x - 2.0 * chrome.border_w).max(0.0);

    let large = face.w >= 96.0 * scale && face.h >= 96.0 * scale;
    let listed = large && (!view.reading.rows.is_empty() || view.reading.month.is_some());
    // What a month calendar may fill: the face less its padding, border and title row.
    let title_h = if parts.title {
        TITLE_LINE * scale + (3.0 * scale).max(1.0)
    } else {
        0.0
    };
    let body_h = (face.h - 2.0 * pad_y - 2.0 * chrome.border_w - title_h).max(0.0);

    let body = match &view.widget {
        Widget::NowPlaying if large => now_playing_hero(face, view, scale),
        Widget::KeyboardLayout => keyboard_layout_body(face, view, scale),
        Widget::NetworkSwitch(_) | Widget::KeepAwake
            if view.reading.freshness == Freshness::Fresh =>
        {
            switch_body(face, view, scale)
        }
        _ if large && let Some(month) = &view.reading.month => {
            month_body(face, view, month, (bar_w, body_h), scale)
        }
        _ if large && !view.reading.rows.is_empty() => rows_body(face, view, bar_w, scale),
        Widget::Network if view.reading.freshness != Freshness::Unavailable => {
            network_body(face, view, parts, scale)
        }
        _ => metric_body(face, view, parts, scale),
    };

    let meter = match (view.reading.percent, view.reading.freshness) {
        (Some(percent), Freshness::Fresh) if !listed => {
            Some(widget_meter(p, &view.widget, percent, bar_w, scale))
        }
        _ => None,
    };

    let shell = div()
        .relative()
        .size_full()
        .px(px(pad_x))
        .py(px(pad_y))
        .flex()
        .flex_col()
        .justify_between()
        .gap(px((3.0 * scale).max(1.0)))
        .overflow_hidden()
        .children(parts.title.then(|| widget_header(face, view, scale)))
        .child(body)
        .children(meter);

    decorate_tile_shell(shell, p, &chrome, corner, selected, scale).into_any_element()
}

/// Sleek pill tabs across the top of a multi-page card: quiet resting slots,
/// a single bordered active capsule that glides continuously between tabs as
/// `tab_delta_tabs` moves, and labels layered on top.
#[expect(
    clippy::too_many_lines,
    reason = "composes base tab slots, sliding bordered capsule with shadows/accent bar, and proximity-lit labels"
)]
fn page_tabs(
    p: &Palette,
    view: &CanvasView,
    scale: f32,
    page_title: &dyn Fn(usize, &str) -> SharedString,
    tab_delta_tabs: f32,
) -> Vec<AnyElement> {
    let at = |v: u32| px(logical_px(v) * scale);
    let tab_radius_f = 9.0 * scale * p.radius_scale;
    let tab_radius = px(tab_radius_f);
    let mut tabs: Vec<AnyElement> = Vec::new();

    // 1. Base slots: quiet background pills and soft hover border/tint.
    for (index, rect) in view.tabs.iter().enumerate() {
        let pointed = view.tab_cursor.is_some_and(|tab| usize::from(tab) == index);
        let bg = if pointed {
            Hsla {
                a: p.accent_soft.a * 0.55,
                ..p.accent_soft
            }
        } else {
            p.surface_muted
        };
        let border = if pointed {
            Hsla {
                a: 0.45,
                ..p.accent
            }
        } else {
            gpui::transparent_black()
        };
        tabs.push(
            div()
                .absolute()
                .left(at(rect.x))
                .top(at(rect.y))
                .w(at(rect.w))
                .h(at(rect.h))
                .rounded(tab_radius)
                .border(px(if pointed { 1.0 } else { 0.0 }))
                .border_color(border)
                .bg(bg)
                .into_any_element(),
        );
    }

    // 2. Sliding bordered active capsule following `page + tab_delta_tabs`.
    let last = u8::try_from(view.tabs.len().saturating_sub(1)).unwrap_or(u8::MAX);
    let last_f = f32::from(last);
    let raw_target_f = f32::from(view.page) + tab_delta_tabs;
    let clamped_f = raw_target_f.clamp(0.0, last_f);
    if let Some(active_rect) = view.tabs.get(usize::from(view.page)) {
        let lo = (0..=last)
            .rev()
            .find(|&i| f32::from(i) <= clamped_f)
            .unwrap_or(0);
        let hi = lo.saturating_add(1).min(last);
        let frac = clamped_f - f32::from(lo);
        let (lo, hi) = (usize::from(lo), usize::from(hi));
        let r0 = view.tabs.get(lo).copied().unwrap_or(*active_rect);
        let r1 = view.tabs.get(hi).copied().unwrap_or(r0);
        let interp_x = logical_px(r0.x) + (logical_px(r1.x) - logical_px(r0.x)) * frac;
        let interp_w = logical_px(r0.w) + (logical_px(r1.w) - logical_px(r0.w)) * frac;
        let capsule_w = interp_w * scale;
        let overshoot = (raw_target_f - clamped_f).clamp(-0.14, 0.14);
        let capsule_x = interp_x * scale + overshoot * capsule_w * 0.18;
        let bar_w = (capsule_w * 0.30).clamp(14.0 * scale, 32.0 * scale);
        let bar_h = (2.5 * scale).max(1.5);
        let border_col = Hsla {
            a: if p.light { 0.72 } else { 0.85 },
            ..p.accent
        };
        tabs.push(
            div()
                .absolute()
                .left(px(capsule_x))
                .top(at(active_rect.y))
                .w(px(capsule_w))
                .h(at(active_rect.h))
                .rounded(tab_radius)
                .border(px((1.5 * scale).max(1.0)))
                .border_color(border_col)
                .bg(p.tab_active)
                .overflow_hidden()
                .shadow(vec![
                    BoxShadow {
                        color: Hsla {
                            a: 0.24,
                            ..p.shadow
                        },
                        offset: point(px(0.0), px((2.0 * scale).max(0.5))),
                        blur_radius: px((8.0 * scale).max(1.5)),
                        spread_radius: px(0.0),
                        inset: false,
                    },
                    BoxShadow {
                        color: Hsla {
                            a: 0.55,
                            ..p.accent_glow
                        },
                        offset: point(px(0.0), px(0.0)),
                        blur_radius: px((10.0 * scale).max(2.0)),
                        spread_radius: px(0.0),
                        inset: false,
                    },
                ])
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left(px(tab_radius_f * 0.6))
                        .right(px(tab_radius_f * 0.6))
                        .h(px(1.0))
                        .bg(Hsla {
                            a: 0.30,
                            ..p.tile_highlight
                        }),
                )
                .child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left(px((capsule_w - bar_w) * 0.5))
                        .w(px(bar_w))
                        .h(px(bar_h))
                        .rounded_full()
                        .bg(p.accent),
                )
                .into_any_element(),
        );
    }

    // 3. Tab labels layered on top of the gliding capsule.
    for (index, rect) in view.tabs.iter().enumerate() {
        let pointed = view.tab_cursor.is_some_and(|tab| usize::from(tab) == index);
        let name = view.pages.get(index).map_or("", String::as_str);
        let idx_f = f32::from(u8::try_from(index).unwrap_or(u8::MAX));
        let proximity = (1.0 - (idx_f - clamped_f).abs()).clamp(0.0, 1.0);
        let weight = if proximity > 0.45 || pointed {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        };
        let color = mix(
            p.label,
            p.text,
            proximity.max(if pointed { 0.85 } else { 0.0 }),
        );
        tabs.push(
            div()
                .absolute()
                .left(at(rect.x))
                .top(at(rect.y))
                .w(at(rect.w))
                .h(at(rect.h))
                .px(px(6.0 * scale))
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .text_size(px((13.0 * scale).max(5.0)))
                .font_weight(weight)
                .text_color(color)
                .child(div().truncate().child(page_title(index, name)))
                .into_any_element(),
        );
    }
    tabs
}

/// Crisp section header above a row: uppercase micro-title paired with a quiet
/// horizontal rule across the remaining width.
fn row_header(
    p: &Palette,
    title_rect: openlogi_core::switcher_layout::Rect,
    text: &str,
    scale: f32,
) -> AnyElement {
    let at = |v: u32| px(logical_px(v) * scale);
    div()
        .absolute()
        .left(at(title_rect.x))
        .top(at(title_rect.y))
        .w(at(title_rect.w))
        .h(at(title_rect.h))
        .flex()
        .items_center()
        .gap(px((8.0 * scale).max(3.0)))
        .child(
            div()
                .flex_none()
                .max_w(at(title_rect.w))
                .truncate()
                .text_size(px((10.0 * scale).max(4.5)))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.label)
                .child(SharedString::from(text.to_uppercase())),
        )
        .child(div().flex_1().h(px(1.0)).bg(p.surface_muted))
        .into_any_element()
}

/// Draw the card for `view` at `scale`: each row's title, then each tile at its
/// rectangle. `row_title` names each row, `widget_title` each widget and
/// `page_title` each page tab (given its index and the name in the view; the
/// Geometry and appearance metadata for one tile passed to [`canvas_card_with`].
#[derive(Clone, Copy, Debug)]
pub struct TileFrame {
    /// Row identifier.
    pub row_id: u16,
    /// Slot index within the row.
    pub slot: u16,
    /// Scaled x-coordinate inside the card.
    pub x: f32,
    /// Scaled y-coordinate inside the card.
    pub y: f32,
    /// Scaled width of the tile.
    pub w: f32,
    /// Scaled height of the tile.
    pub h: f32,
    /// Scaled corner radius of the tile.
    pub corner: Pixels,
    /// Whether this tile is clickable in interactive mode.
    pub clickable: bool,
    /// Ambient drop shadow colour from the tile's palette.
    pub shadow: Hsla,
    /// Accent glow colour from the tile's palette.
    pub glow: Hsla,
}

/// first page's name is empty) in the caller's locale.
pub fn canvas_card(
    view: &CanvasView,
    scale: f32,
    row_title: &dyn Fn(&ViewRow) -> SharedString,
    widget_title: &dyn Fn(&Widget) -> SharedString,
    widget_note: &dyn Fn(&Widget) -> SharedString,
    page_title: &dyn Fn(usize, &str) -> SharedString,
) -> impl IntoElement + use<> {
    canvas_card_with(
        view,
        scale,
        row_title,
        widget_title,
        widget_note,
        page_title,
        &|_, _, selected| u8::from(selected == Selected::Yes),
        &|_, tile| tile.into_any_element(),
    )
}

/// Localized copy for [`RowKind::Clipboard`] sections rendered inside the
/// switcher card.
#[derive(Clone, Debug)]
pub struct ClipboardLabels {
    /// Action pill on each clipboard item.
    pub copy: SharedString,
    /// Shown when clipboard history is disabled in Settings.
    pub disabled: SharedString,
    /// Shown when clipboard history is enabled but empty.
    pub empty: SharedString,
    /// Shown when the section lists only pinned items and none is pinned.
    pub empty_pinned: SharedString,
    /// Button shown in the empty/disabled state to open the Clipboard Panel.
    pub open_panel: SharedString,
    /// Fallback label for image items without a preview string.
    pub image: SharedString,
    /// Header note while recording is paused.
    pub paused: SharedString,
    /// Header count, `%{count}` replaced by the number of stored items.
    pub items: SharedString,
    /// Footer range: `%{first}`, `%{last}` and `%{count}` replaced.
    pub range: SharedString,
    /// Footer button leading to the clipboard page.
    pub show_more: SharedString,
    /// Footer button on the clipboard page, opening the searchable panel.
    pub search_all: SharedString,
}

impl Default for ClipboardLabels {
    fn default() -> Self {
        Self {
            copy: SharedString::from("Copy"),
            disabled: SharedString::from("Clipboard history is off"),
            empty: SharedString::from("No clipboard history yet"),
            empty_pinned: SharedString::from("Nothing pinned yet"),
            open_panel: SharedString::from("Open Panel"),
            image: SharedString::from("Image"),
            paused: SharedString::from("Paused"),
            items: SharedString::from("%{count} items"),
            range: SharedString::from("%{first}–%{last} of %{count}"),
            show_more: SharedString::from("Show more"),
            search_all: SharedString::from("Search all"),
        }
    }
}

/// Layout rectangles (in logical card coordinates) for one item in a
/// [`RowKind::Clipboard`] section, shared between visual rendering and
/// interactive overlay hit targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipboardItemRects {
    /// Clipboard item identifier (`ClipId.0`).
    pub id: u64,
    /// Outer item card/row rectangle.
    pub card: Rect,
    /// Pin/Unpin button rectangle inside `card`.
    pub pin_btn: Rect,
    /// Delete button rectangle inside `card`.
    pub delete_btn: Rect,
    /// Copy-now button rectangle inside `card`.
    pub copy_btn: Rect,
}

/// The view controls in a [`RowKind::Clipboard`] section's title band.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipboardHeaderRects {
    /// Show the section as a list.
    pub list: Rect,
    /// Show the section as a grid.
    pub grid: Rect,
    /// Show only pinned items, or everything.
    pub pinned: Rect,
    /// Toggle full-screen-height expansion (dedicated Clipboard page only).
    pub full_height: Option<Rect>,
    /// Open the full clipboard panel.
    pub open_panel: Rect,
}

/// Resolved layout of a [`RowKind::Clipboard`] section inside `row.body`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardSectionLayout {
    /// Item rectangles in display order.
    pub items: Vec<ClipboardItemRects>,
    /// Action button rectangle ("Open Panel") when disabled or empty.
    pub open_panel_btn: Option<Rect>,
    /// The view controls, when the row has its title band.
    pub header: Option<ClipboardHeaderRects>,
    /// The footer under the items: their range and the Show more button.
    pub footer: Option<Rect>,
    /// The Show more button inside `footer`.
    pub more_btn: Option<Rect>,
    /// The scrollbar's track, when the history holds more than fits.
    pub scroll_track: Option<Rect>,
    /// Where the items scroll: everything outside it is clipped. Item
    /// rectangles are laid out from its top and drawn `shift` px higher.
    pub items_area: Rect,
    /// How many items show, whole or in part.
    pub shown: usize,
}

/// Width of a clipboard section's scrollbar track, drawn in the card's margin
/// just right of the section so the items span the same width as the tiles.
const CLIP_SCROLL_W: u32 = 3;
/// Gap between the section's right edge and its scrollbar.
const CLIP_SCROLL_GAP: u32 = 4;
/// Width of the footer's Show more button.
const CLIP_MORE_W: u32 = 96;

/// How a Clipboard section scrolls: the logical px of one step (a row, or a
/// line of the grid), the items a step passes, and the farthest it scrolls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipScroll {
    /// Logical px from one row (or grid line) to the next.
    pub step: f32,
    /// Items in one row (or grid line).
    pub per: u32,
    /// The farthest the section scrolls, in logical px: the last item's
    /// bottom edge at the bottom of the items area.
    pub max: f32,
}

/// How the Clipboard section `row` scrolls, counting the items scrolled past.
#[must_use]
pub fn clipboard_scroll(row: &ViewRow) -> ClipScroll {
    let Some(clip) = row.clipboard.as_ref() else {
        return ClipScroll {
            step: 1.0,
            per: 1,
            max: 0.0,
        };
    };
    let area = clipboard_items_area(row.body);
    let (step, gap, per) = match clip.mode {
        ClipboardSectionMode::List => (
            CLIPBOARD_LIST_ROW_H + CLIPBOARD_LIST_GAP,
            CLIPBOARD_LIST_GAP,
            1,
        ),
        ClipboardSectionMode::Grid => (
            CLIPBOARD_GRID_CARD_H + CLIPBOARD_GRID_GAP,
            CLIPBOARD_GRID_GAP,
            clipboard_grid_columns(area.w).max(1),
        ),
    };
    let total = clip
        .offset
        .saturating_add(u32::try_from(clip.items.len()).unwrap_or(u32::MAX));
    let content = total.div_ceil(per) * step;
    let max = content.saturating_sub(gap).saturating_sub(area.h);
    ClipScroll {
        step: logical_px(step),
        per,
        max: logical_px(max),
    }
}

/// The part of a section's body its items scroll in: all but the footer.
/// It spans the body's full width, as the core layout counts the grid's
/// columns from; the scrollbar sits outside it, in the card's margin.
#[must_use]
pub fn clipboard_items_area(body: Rect) -> Rect {
    Rect {
        h: body
            .h
            .saturating_sub(CLIPBOARD_FOOTER_H + CLIPBOARD_LIST_GAP),
        ..body
    }
}

/// Height of the header controls, centred on the title band.
const CLIP_CTRL_H: u32 = 20;
/// Width of one half of the list/grid segmented control.
const CLIP_SEG_W: u32 = 26;
/// Width of a header icon button (pinned only, open panel).
const CLIP_ICON_BTN_W: u32 = 22;
/// Inset of the selected segment's pill inside the segmented track.
const CLIP_SEG_INSET: u32 = 2;
/// Size of an item's icon buttons (pin, delete) in list mode.
const CLIP_LIST_BTN: u32 = 24;
/// Size of an item's icon buttons in grid mode.
const CLIP_GRID_BTN: u32 = 22;
/// Width of an item's Copy button in list and grid mode.
const CLIP_COPY_W: u32 = 64;
/// Inner padding of an item card.
const CLIP_CARD_PAD: u32 = 10;
/// Inset of a card's buttons from its edges.
const CLIP_BTN_INSET: u32 = 6;

fn clipboard_header_rects(title: Rect, show_full_height: bool) -> ClipboardHeaderRects {
    let y = (title.y + title.h / 2).saturating_sub(CLIP_CTRL_H / 2);
    let right = title.x + title.w;
    let at = |x: u32, w: u32| Rect {
        x,
        y,
        w,
        h: CLIP_CTRL_H,
    };
    let open_panel = at(right.saturating_sub(CLIP_ICON_BTN_W), CLIP_ICON_BTN_W);
    let full_height = show_full_height.then(|| {
        at(
            open_panel.x.saturating_sub(CLIP_ICON_BTN_W + 2),
            CLIP_ICON_BTN_W,
        )
    });
    let anchor_x = full_height.map_or(open_panel.x, |fh| fh.x);
    let pinned = at(
        anchor_x.saturating_sub(CLIP_ICON_BTN_W + 2),
        CLIP_ICON_BTN_W,
    );
    // The segmented control, then a gap, then the icon buttons.
    let grid = at(pinned.x.saturating_sub(CLIP_SEG_W + 8), CLIP_SEG_W);
    let list = at(grid.x.saturating_sub(CLIP_SEG_W), CLIP_SEG_W);
    ClipboardHeaderRects {
        list,
        grid,
        pinned,
        full_height,
        open_panel,
    }
}

/// Compute logical card-space rectangles for a [`RowKind::Clipboard`] row.
/// Returns `None` for non-clipboard rows or rows missing clipboard data.
#[must_use]
pub fn clipboard_section_layout(row: &ViewRow) -> Option<ClipboardSectionLayout> {
    if row.kind != RowKind::Clipboard {
        return None;
    }
    let clip = row.clipboard.as_ref()?;
    let body = row.body;
    let header = row
        .title
        .map(|title| clipboard_header_rects(title, row.id == CLIPBOARD_PAGE_HISTORY_ROW));
    if !clip.enabled || clip.items.is_empty() {
        let btn_w = body.w.min(132);
        let btn_h = 26_u32.min(body.h);
        let btn_x = body.x + body.w.saturating_sub(btn_w) / 2;
        let btn_y = body.y
            + body
                .h
                .saturating_sub(btn_h)
                .saturating_sub(8)
                .min(body.h / 2 + 6);
        return Some(ClipboardSectionLayout {
            items: Vec::new(),
            open_panel_btn: Some(Rect {
                x: btn_x,
                y: btn_y,
                w: btn_w,
                h: btn_h,
            }),
            header,
            footer: None,
            more_btn: None,
            scroll_track: None,
            items_area: body,
            shown: 0,
        });
    }

    let area = clipboard_items_area(body);
    let scroll = clipboard_scroll(row);
    // One step more than fits, for the row sliding in at the bottom.
    let laid = Rect {
        h: area.h + clip.shift + to_px(scroll.step),
        ..area
    };
    let items = match clip.mode {
        ClipboardSectionMode::List => clipboard_list_rects(laid, &clip.items),
        ClipboardSectionMode::Grid => clipboard_grid_rects(laid, &clip.items),
    };
    let bottom = area.y + area.h + clip.shift;
    let shown = items.iter().filter(|item| item.card.y < bottom).count();
    let scrolls = scroll.max > 0.0;
    let footer = Rect {
        x: body.x,
        y: body.y + body.h.saturating_sub(CLIPBOARD_FOOTER_H),
        w: body.w,
        h: CLIPBOARD_FOOTER_H,
    };
    let more_btn = Rect {
        x: footer.x + footer.w.saturating_sub(CLIP_MORE_W),
        y: footer.y + 1,
        w: CLIP_MORE_W.min(footer.w),
        h: footer.h.saturating_sub(2),
    };
    let scroll_track = scrolls.then_some(Rect {
        x: body.x + body.w + CLIP_SCROLL_GAP,
        y: area.y,
        w: CLIP_SCROLL_W,
        h: area.h,
    });

    Some(ClipboardSectionLayout {
        items,
        open_panel_btn: None,
        header,
        footer: Some(footer),
        // Only a section holding more than it shows leads to more.
        more_btn: scrolls.then_some(more_btn),
        scroll_track,
        items_area: area,
        shown,
    })
}

/// Whole logical px of a step length.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a positive step of at most a few hundred px"
)]
fn to_px(v: f32) -> u32 {
    v.max(0.0).round() as u32
}

fn clipboard_list_rects(body: Rect, clip_items: &[ClipSummary]) -> Vec<ClipboardItemRects> {
    let mut items = Vec::new();
    for (idx, item) in clip_items.iter().enumerate() {
        let Ok(row_idx) = u32::try_from(idx) else {
            break;
        };
        let y = body.y + row_idx * (CLIPBOARD_LIST_ROW_H + CLIPBOARD_LIST_GAP);
        if y + CLIPBOARD_LIST_ROW_H > body.y + body.h {
            break;
        }
        let card = Rect {
            x: body.x,
            y,
            w: body.w,
            h: CLIPBOARD_LIST_ROW_H,
        };
        let copy_w = CLIP_COPY_W.min(card.w.saturating_sub(16));
        let btn_y = card.y + card.h.saturating_sub(CLIP_LIST_BTN) / 2;
        let inset = card.h.saturating_sub(CLIP_LIST_BTN) / 2;
        let copy_btn = Rect {
            x: card.x + card.w.saturating_sub(copy_w + inset),
            y: btn_y,
            w: copy_w,
            h: CLIP_LIST_BTN,
        };
        let delete_btn = Rect {
            x: copy_btn.x.saturating_sub(CLIP_LIST_BTN + 6),
            y: btn_y,
            w: CLIP_LIST_BTN,
            h: CLIP_LIST_BTN,
        };
        let pin_btn = Rect {
            x: delete_btn.x.saturating_sub(CLIP_LIST_BTN + 2),
            y: btn_y,
            w: CLIP_LIST_BTN,
            h: CLIP_LIST_BTN,
        };
        items.push(ClipboardItemRects {
            id: item.id,
            card,
            pin_btn,
            delete_btn,
            copy_btn,
        });
    }
    items
}

fn clipboard_grid_rects(body: Rect, clip_items: &[ClipSummary]) -> Vec<ClipboardItemRects> {
    let mut items = Vec::new();
    let cols = clipboard_grid_columns(body.w).max(1);
    let gap = CLIPBOARD_GRID_GAP;
    // Each column's edges are rounded from the exact split, so every gap is
    // `gap` and the last column ends flush with the body, as the tiles do.
    let edge = |col: u32| col * (body.w + gap) / cols;
    for (idx, item) in clip_items.iter().enumerate() {
        let Ok(slot_idx) = u32::try_from(idx) else {
            break;
        };
        let col = slot_idx % cols;
        let line = slot_idx / cols;
        let x = body.x + edge(col);
        let col_w = edge(col + 1).saturating_sub(edge(col) + gap);
        let y = body.y + line * (CLIPBOARD_GRID_CARD_H + gap);
        if y + CLIPBOARD_GRID_CARD_H > body.y + body.h {
            break;
        }
        let card = Rect {
            x,
            y,
            w: col_w,
            h: CLIPBOARD_GRID_CARD_H,
        };
        let pin_btn = Rect {
            x: card.x + card.w.saturating_sub(CLIP_GRID_BTN + CLIP_BTN_INSET),
            y: card.y + CLIP_BTN_INSET,
            w: CLIP_GRID_BTN,
            h: CLIP_GRID_BTN,
        };
        let copy_w = CLIP_COPY_W.min(card.w.saturating_sub(2 * CLIP_BTN_INSET));
        let copy_btn = Rect {
            x: card.x + card.w.saturating_sub(copy_w + CLIP_BTN_INSET),
            y: card.y + card.h.saturating_sub(CLIP_GRID_BTN + CLIP_BTN_INSET),
            w: copy_w,
            h: CLIP_GRID_BTN,
        };
        let delete_btn = Rect {
            x: copy_btn.x.saturating_sub(CLIP_GRID_BTN + 2),
            y: copy_btn.y,
            w: CLIP_GRID_BTN,
            h: CLIP_GRID_BTN,
        };
        items.push(ClipboardItemRects {
            id: item.id,
            card,
            pin_btn,
            delete_btn,
            copy_btn,
        });
    }
    items
}

/// A link split for its card: the site (`www.` and the scheme dropped) and
/// what follows it.
fn split_link(url: &str) -> (&str, &str) {
    let url = url.trim();
    let bare = ["https://", "http://", "mailto:"]
        .iter()
        .find_map(|scheme| {
            url.get(..scheme.len())
                .filter(|head| head.eq_ignore_ascii_case(scheme))
                .map(|_| &url[scheme.len()..])
        })
        .unwrap_or(url);
    let bare = bare.strip_prefix("www.").unwrap_or(bare);
    let end = bare.find(['/', '?', '#']).unwrap_or(bare.len());
    let rest = bare[end..].trim_start_matches('/');
    (&bare[..end], rest)
}

fn clip_kind_icon(kind: ClipKind) -> &'static str {
    match kind {
        ClipKind::Text | ClipKind::RichText => "action-icons/type.svg",
        ClipKind::Link => "action-icons/link.svg",
        ClipKind::Image => "action-icons/image.svg",
        ClipKind::Files => "action-icons/file.svg",
        ClipKind::Color => "action-icons/palette.svg",
    }
}

fn clip_kind_tag(kind: ClipKind) -> &'static str {
    match kind {
        ClipKind::Text => "TXT",
        ClipKind::RichText => "RTF",
        ClipKind::Link => "URL",
        ClipKind::Image => "IMG",
        ClipKind::Files => "FILE",
        ClipKind::Color => "HEX",
    }
}

fn clip_item_label(
    item: &ClipSummary,
    show_contents: bool,
    labels: &ClipboardLabels,
) -> SharedString {
    if !show_contents {
        return SharedString::from("• • •");
    }
    let text = item.custom_title.as_deref().unwrap_or(&item.preview).trim();
    if text.is_empty() {
        if item.kind == ClipKind::Image {
            return labels.image.clone();
        }
        return SharedString::from(clip_kind_tag(item.kind));
    }
    let one_line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    SharedString::from(one_line)
}

/// How long ago `then_ms` was, in one short token: `now`, `5m`, `3h`, `2d`, `6w`.
fn clip_age(then_ms: i64, now_ms: i64) -> String {
    let secs = (now_ms.saturating_sub(then_ms) / 1000).max(0);
    match secs {
        0..60 => "now".to_owned(),
        60..3_600 => format!("{}m", secs / 60),
        3_600..86_400 => format!("{}h", secs / 3_600),
        86_400..1_209_600 => format!("{}d", secs / 86_400),
        _ => format!("{}w", secs / 604_800),
    }
}

fn now_unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// The meta line under an item: source app, age, and the copy count when > 1.
fn clip_meta_line(item: &ClipSummary, now_ms: i64) -> SharedString {
    let mut parts: Vec<String> = Vec::new();
    if let Some(app) = item
        .source_app_name
        .as_deref()
        .filter(|name| !name.is_empty())
    {
        parts.push(app.to_owned());
    }
    if let Some(size) = item.image_size {
        parts.push(format!("{}×{}", size.width, size.height));
    } else if item.kind == ClipKind::Files && item.file_count > 1 {
        parts.push(format!("{} files", item.file_count));
    }
    parts.push(clip_age(item.last_copied_ms, now_ms));
    if item.copy_count > 1 {
        parts.push(format!("{}×", item.copy_count));
    }
    SharedString::from(parts.join("  ·  "))
}

/// The title side of a clipboard section's band: its name, a count or paused
/// note, and the rule up to the view controls.
fn clip_header_title(
    palette: &Palette,
    title_rect: Rect,
    controls_w: u32,
    title: &str,
    note: SharedString,
    paused: bool,
    scale: f32,
) -> AnyElement {
    let at = |v: u32| px(logical_px(v) * scale);
    div()
        .absolute()
        .left(at(title_rect.x))
        .top(at(title_rect.y))
        .w(at(title_rect.w.saturating_sub(controls_w + 10)))
        .h(at(title_rect.h))
        .flex()
        .items_center()
        .gap(px((8.0 * scale).max(3.0)))
        .child(
            div()
                .flex_none()
                .text_size(px((10.0 * scale).max(4.5)))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.label)
                .child(SharedString::from(title.to_uppercase())),
        )
        .when(!note.is_empty(), |el| {
            el.child(
                div()
                    .flex_none()
                    .px(px((6.0 * scale).max(2.0)))
                    .rounded(px((8.0 * scale).max(3.0)))
                    .bg(if paused {
                        palette.accent_soft
                    } else {
                        palette.surface_muted
                    })
                    .text_size(px((9.0 * scale).max(4.5)))
                    .text_color(if paused {
                        palette.accent
                    } else {
                        palette.label
                    })
                    .child(note),
            )
        })
        .child(div().flex_1().h(px(1.0)).bg(palette.surface_muted))
        .into_any_element()
}

/// The corner radius of a clipboard control (icon button, segment, Paste)
/// drawn at `scale`. The overlay rounds its hover layer to the same corners.
#[must_use]
pub fn clip_control_radius(scale: f32, radius_scale: f32) -> Pixels {
    px((6.0 * scale * radius_scale).max(2.0))
}

/// The corner radius of the clipboard item card `rect` drawn at `scale`: the
/// one a tile of that size has, so the cards match the tiles above them.
#[must_use]
pub fn clip_card_radius(rect: Rect, scale: f32, radius_scale: f32) -> Pixels {
    tile_radius_scaled(
        logical_px(rect.w) * scale,
        logical_px(rect.h) * scale,
        scale,
        radius_scale,
    )
}

/// The wash a pointer over a clipboard control lays on it, or with `pressed`
/// a press does; `danger` for a destructive one (delete).
#[must_use]
pub fn clip_hover_fill(p: &Palette, danger: bool, pressed: bool) -> Hsla {
    let base = if danger { p.alert } else { p.text };
    let a = match (danger, pressed) {
        (true, false) => 0.16,
        (true, true) => 0.26,
        (false, false) => 0.08,
        (false, true) => 0.14,
    };
    Hsla { a, ..base }
}

/// A square-ish icon button with no fill at rest; `active` gives it the
/// accent wash and an accent glyph, the selected state.
fn clip_icon_button(
    p: &Palette,
    (left, top, width, height): (Pixels, Pixels, Pixels, Pixels),
    icon: &'static str,
    active: bool,
    scale: f32,
) -> gpui::Div {
    div()
        .absolute()
        .left(left)
        .top(top)
        .w(width)
        .h(height)
        .flex()
        .items_center()
        .justify_center()
        .rounded(clip_control_radius(scale, p.radius_scale))
        .when(active, |el| el.bg(p.accent_soft))
        .child(
            svg()
                .path(icon)
                .size(px((12.0 * scale).max(5.0)))
                .flex_none()
                .text_color(if active { p.accent } else { p.label }),
        )
}

#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "composes header title, segmented layout switch, pin filter, full-height toggle, and open-panel button"
)]
fn clip_section_header(
    palette: &Palette,
    title_rect: Rect,
    header: ClipboardHeaderRects,
    title: &str,
    clip: &openlogi_core::switcher_layout::ClipboardViewData,
    full_height_active: bool,
    scale: f32,
    labels: &ClipboardLabels,
) -> AnyElement {
    let at = |v: u32| px(logical_px(v) * scale);
    let frame = |rect: Rect| (at(rect.x), at(rect.y), at(rect.w), at(rect.h));
    let note = if clip.paused {
        labels.paused.clone()
    } else if clip.enabled && !clip.items.is_empty() {
        // What this section holds: the pinned ones, or the history without them.
        let count = clip.offset as usize + clip.items.len();
        SharedString::from(labels.items.replace("%{count}", &count.to_string()))
    } else {
        SharedString::default()
    };
    let controls_w = header.open_panel.x + header.open_panel.w - header.list.x;
    let radius = clip_control_radius(scale, palette.radius_scale);
    // The list/grid choice is one segmented control: a recessed track with
    // the chosen half raised on it, as the page tabs raise the current page.
    let track = Rect {
        w: header.grid.x + header.grid.w - header.list.x,
        ..header.list
    };
    let segment = |rect: Rect, icon: &'static str, chosen: bool| {
        let inset = CLIP_SEG_INSET;
        div()
            .absolute()
            .left(at(rect.x - track.x + inset))
            .top(at(inset))
            .w(at(rect.w.saturating_sub(2 * inset)))
            .h(at(rect.h.saturating_sub(2 * inset)))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px((4.5 * scale * palette.radius_scale).max(1.5)))
            .when(chosen, |el| {
                el.bg(palette.tab_active)
                    .border_1()
                    .border_color(palette.tile_border)
                    .shadow(vec![BoxShadow {
                        color: Hsla {
                            a: 0.18,
                            ..palette.shadow
                        },
                        offset: point(px(0.0), px(0.5 * scale)),
                        blur_radius: px(1.5 * scale),
                        spread_radius: px(0.0),
                        inset: false,
                    }])
            })
            .child(
                svg()
                    .path(icon)
                    .size(px((11.0 * scale).max(5.0)))
                    .flex_none()
                    .text_color(if chosen { palette.text } else { palette.label }),
            )
    };
    let mode = clip.mode;
    let segmented = div()
        .absolute()
        .left(at(track.x))
        .top(at(track.y))
        .w(at(track.w))
        .h(at(track.h))
        .rounded(radius)
        .bg(palette.surface_muted)
        .child(segment(
            header.list,
            "action-icons/list.svg",
            mode == ClipboardSectionMode::List,
        ))
        .child(segment(
            header.grid,
            "action-icons/layout-grid.svg",
            mode == ClipboardSectionMode::Grid,
        ));
    div()
        .child(clip_header_title(
            palette,
            title_rect,
            controls_w,
            title,
            note,
            clip.paused,
            scale,
        ))
        .child(segmented)
        .child(clip_icon_button(
            palette,
            frame(header.pinned),
            "action-icons/pin.svg",
            clip.pinned_only,
            scale,
        ))
        .when_some(header.full_height, |el, fh_rect| {
            el.child(clip_icon_button(
                palette,
                frame(fh_rect),
                "action-icons/maximize.svg",
                full_height_active,
                scale,
            ))
        })
        .child(clip_icon_button(
            palette,
            frame(header.open_panel),
            "action-icons/external-link.svg",
            false,
            scale,
        ))
        .into_any_element()
}

#[expect(
    clippy::too_many_arguments,
    reason = "one clipboard section: its row, data, icons, scale, material and localized copy"
)]
fn render_clipboard_section(
    palette: &Palette,
    row: &ViewRow,
    standalone: bool,
    full_height_active: bool,
    title: &str,
    icons: &BTreeMap<String, String>,
    scale: f32,
    is_liquid: bool,
    labels: &ClipboardLabels,
    children: &mut Vec<AnyElement>,
) {
    let Some(clip) = &row.clipboard else {
        return;
    };
    let Some(layout) = clipboard_section_layout(row) else {
        return;
    };
    if let (Some(title_rect), Some(header)) = (row.title, layout.header) {
        children.push(clip_section_header(
            palette,
            title_rect,
            header,
            title,
            clip,
            full_height_active,
            scale,
            labels,
        ));
    }
    if !clip.enabled || clip.items.is_empty() {
        let message = if !clip.enabled {
            labels.disabled.clone()
        } else if clip.pinned_only {
            labels.empty_pinned.clone()
        } else {
            labels.empty.clone()
        };
        children.push(render_clipboard_empty(
            palette,
            row.body,
            layout.open_panel_btn,
            message,
            scale,
            is_liquid,
            labels,
        ));
        return;
    }

    if let Some(footer) = layout.footer {
        let shown = u32::try_from(layout.shown).unwrap_or(u32::MAX);
        let count = clip
            .offset
            .saturating_add(u32::try_from(clip.items.len()).unwrap_or(u32::MAX));
        children.push(clip_footer(
            palette,
            footer,
            layout.more_btn,
            (clip.offset + 1, clip.offset + shown, count),
            standalone,
            scale,
            labels,
        ));
        if let Some(track) = layout.scroll_track {
            let scroll = clipboard_scroll(row);
            #[expect(
                clippy::cast_precision_loss,
                reason = "a history holds at most 999 items"
            )]
            let at = (clip.offset / scroll.per) as f32 * scroll.step + logical_px(clip.shift);
            children.push(clip_scrollbar(
                palette,
                track,
                at,
                scroll.max,
                area_h(&layout),
                scale,
            ));
        }
    }
    let now_ms = now_unix_ms();
    let items: Vec<AnyElement> = layout
        .items
        .iter()
        .zip(clip.items.iter())
        .map(|(rects, item)| {
            render_clipboard_item(
                palette,
                rects,
                item,
                ClipItemStyle {
                    mode: clip.mode,
                    show_contents: clip.show_contents,
                    is_liquid,
                    now_ms,
                },
                icons,
                scale,
                labels,
            )
        })
        .collect();
    children.push(clip_viewport(layout.items_area, clip.shift, scale, items));
}

fn area_h(layout: &ClipboardSectionLayout) -> f32 {
    logical_px(layout.items_area.h)
}

/// Clip `children`, drawn in card coordinates, to `area`, `shift` logical px
/// higher than laid out: the scrolled part of a Clipboard section. The
/// overlay wraps its click targets in the same viewport.
#[must_use]
pub fn clip_viewport(area: Rect, shift: u32, scale: f32, children: Vec<AnyElement>) -> AnyElement {
    let at = |v: u32| px(logical_px(v) * scale);
    div()
        .absolute()
        .left(at(area.x))
        .top(at(area.y))
        // The scrollbar's room is outside the items area; let the item edge
        // shadows show up to it.
        .w(at(area.w))
        .h(at(area.h))
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .left(-at(area.x))
                .top(-(at(area.y) + at(shift)))
                .children(children),
        )
        .into_any_element()
}

/// The footer under a section's items: which items show, of how many, and
/// the button to more of them.
fn clip_footer(
    palette: &Palette,
    footer: Rect,
    more: Option<Rect>,
    (first, last, count): (u32, u32, u32),
    standalone: bool,
    scale: f32,
    labels: &ClipboardLabels,
) -> AnyElement {
    let at = |v: u32| px(logical_px(v) * scale);
    let range = labels
        .range
        .replace("%{first}", &first.to_string())
        .replace("%{last}", &last.to_string())
        .replace("%{count}", &count.to_string());
    let (label, icon) = if standalone {
        (labels.search_all.clone(), "action-icons/search.svg")
    } else {
        (labels.show_more.clone(), "action-icons/chevrons-down.svg")
    };
    div()
        .child(
            div()
                .absolute()
                .left(at(footer.x + 2))
                .top(at(footer.y))
                .w(at(footer
                    .w
                    .saturating_sub(more.map_or(0, |more| more.w + 8))))
                .h(at(footer.h))
                .flex()
                .items_center()
                .text_size(px((10.0 * scale).max(4.5)))
                .font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
                .text_color(palette.label)
                .child(SharedString::from(range)),
        )
        .when_some(more, |footer_el, more| {
            // A quiet text button: accent label and glyph, no fill at rest;
            // the overlay lays the hover wash over it.
            footer_el.child(
                div()
                    .absolute()
                    .left(at(more.x))
                    .top(at(more.y))
                    .w(at(more.w))
                    .h(at(more.h))
                    .rounded(clip_control_radius(scale, palette.radius_scale))
                    .flex()
                    .items_center()
                    .justify_end()
                    .pr(px((6.0 * scale).max(2.0)))
                    .gap(px((4.0 * scale).max(2.0)))
                    .child(
                        div()
                            .truncate()
                            .text_size(px((10.5 * scale).max(4.5)))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette.accent)
                            .child(label),
                    )
                    .child(
                        svg()
                            .path(icon)
                            .size(px((11.0 * scale).max(4.5)))
                            .flex_none()
                            .text_color(palette.accent),
                    ),
            )
        })
        .into_any_element()
}

/// A thin scrollbar: where the view is (`at` of `max` logical px scrolled)
/// over a viewport `view_h` tall.
fn clip_scrollbar(
    palette: &Palette,
    track: Rect,
    at_px: f32,
    max: f32,
    view_h: f32,
    scale: f32,
) -> AnyElement {
    let track_h = logical_px(track.h);
    let content = view_h + max.max(0.0);
    let thumb_h = (track_h * view_h / content.max(1.0)).clamp(18.0, track_h);
    let travel = track_h - thumb_h;
    let thumb_y = if max > 0.0 {
        travel * (at_px / max).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let left = px(logical_px(track.x) * scale);
    let top = logical_px(track.y);
    let w = px(logical_px(track.w) * scale);
    let radius = px((2.0 * scale).max(1.0));
    div()
        .child(
            div()
                .absolute()
                .left(left)
                .top(px(top * scale))
                .w(w)
                .h(px(track_h * scale))
                .rounded(radius)
                .bg(palette.surface_muted),
        )
        .child(
            div()
                .absolute()
                .left(left)
                .top(px((top + thumb_y) * scale))
                .w(w)
                .h(px(thumb_h * scale))
                .rounded(radius)
                .bg(palette.label),
        )
        .into_any_element()
}

fn render_clipboard_empty(
    palette: &Palette,
    body: Rect,
    open_panel_btn: Option<Rect>,
    message: SharedString,
    scale: f32,
    is_liquid: bool,
    labels: &ClipboardLabels,
) -> AnyElement {
    let at = |v: u32| px(logical_px(v) * scale);
    let card_bg = if is_liquid {
        palette.tile_glass
    } else {
        palette.tile
    };
    let mut container = div()
        .absolute()
        .left(at(body.x))
        .top(at(body.y))
        .w(at(body.w))
        .h(at(body.h))
        .rounded(px((10.0 * scale).max(4.0)))
        .bg(card_bg)
        .border_1()
        .border_color(palette.tile_border)
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px((6.0 * scale).max(2.0)))
        .px(px((12.0 * scale).max(4.0)))
        .child(
            svg()
                .path("action-icons/clipboard-paste.svg")
                .size(px((16.0 * scale).max(7.0)))
                .flex_none()
                .text_color(palette.label),
        )
        .child(
            div()
                .text_size(px((11.5 * scale).max(5.5)))
                .text_color(palette.label)
                .truncate()
                .child(message),
        );
    if let Some(btn) = open_panel_btn {
        container = container.child(
            div()
                .w(at(btn.w))
                .h(at(btn.h))
                .rounded(px((6.0 * scale).max(3.0)))
                .bg(palette.accent_soft)
                .border_1()
                .border_color(palette.accent)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px((10.5 * scale).max(5.0)))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.text)
                .child(labels.open_panel.clone()),
        );
    }
    container.into_any_element()
}

/// The leading visual of an item `size_px` square: its image, its colour, the
/// app it was copied in, or the icon of its kind.
fn render_clipboard_leading(
    palette: &Palette,
    item: &ClipSummary,
    show_contents: bool,
    icons: &BTreeMap<String, String>,
    size_px: f32,
) -> AnyElement {
    let radius = px((size_px * 0.24).max(2.0));
    let frame = || {
        div()
            .flex_none()
            .w(px(size_px))
            .h(px(size_px))
            .rounded(radius)
            .overflow_hidden()
    };
    if show_contents {
        if let Some(rgb) = item.swatch {
            return frame()
                .border_1()
                .border_color(palette.tile_border)
                .bg(gpui::rgb(
                    (u32::from(rgb.r) << 16) | (u32::from(rgb.g) << 8) | u32::from(rgb.b),
                ))
                .into_any_element();
        }
        if let Some(path) = item.thumbnail_path.as_deref() {
            return frame()
                .bg(palette.surface_muted)
                .child(
                    img(Path::new(path))
                        .size_full()
                        .object_fit(gpui::ObjectFit::Cover),
                )
                .into_any_element();
        }
    }
    if let Some(path) = item.source_app_id.as_deref().and_then(|id| icons.get(id)) {
        return img(Path::new(path))
            .flex_none()
            .w(px(size_px))
            .h(px(size_px))
            .into_any_element();
    }
    frame()
        .bg(palette.surface_muted)
        .flex()
        .items_center()
        .justify_center()
        .child(
            svg()
                .path(clip_kind_icon(item.kind))
                .size(px((size_px * 0.55).max(5.0)))
                .flex_none()
                .text_color(palette.label),
        )
        .into_any_element()
}

/// How one clipboard item is drawn, beyond its data.
#[derive(Clone, Copy)]
struct ClipItemStyle {
    mode: ClipboardSectionMode,
    show_contents: bool,
    is_liquid: bool,
    now_ms: i64,
}

#[expect(
    clippy::too_many_lines,
    reason = "renders one clipboard item card in either List or Grid layout"
)]
fn render_clipboard_item(
    palette: &Palette,
    rects: &ClipboardItemRects,
    item: &ClipSummary,
    style: ClipItemStyle,
    icons: &BTreeMap<String, String>,
    scale: f32,
    labels: &ClipboardLabels,
) -> AnyElement {
    let at = |v: u32| px(logical_px(v) * scale);
    let local = |outer: Rect, inner: Rect| (inner.x - outer.x, inner.y - outer.y);
    let pinned = item.pin_key.is_some();
    let card_bg = if style.is_liquid {
        palette.tile_glass
    } else {
        palette.tile
    };
    let border_col = if pinned {
        Hsla {
            a: 0.5,
            ..palette.accent
        }
    } else {
        palette.tile_border
    };
    let item_radius = clip_card_radius(rects.card, scale, palette.radius_scale);
    let label = clip_item_label(item, style.show_contents, labels);
    let meta = clip_meta_line(item, style.now_ms);
    let is_rtl = style.show_contents && item.direction == TextDirection::Rtl;

    let frame = |rect: Rect| {
        let (x, y) = local(rects.card, rect);
        (at(x), at(y), at(rect.w), at(rect.h))
    };
    let pin_el = clip_icon_button(
        palette,
        frame(rects.pin_btn),
        "action-icons/pin.svg",
        pinned,
        scale,
    )
    .into_any_element();
    let delete_el = clip_icon_button(
        palette,
        frame(rects.delete_btn),
        "action-icons/trash-2.svg",
        false,
        scale,
    )
    .into_any_element();
    let (copy_x, copy_y, copy_w, copy_h) = frame(rects.copy_btn);
    // Secondary action button: copies the item without pasting.
    let copy_el = div()
        .absolute()
        .left(copy_x)
        .top(copy_y)
        .w(copy_w)
        .h(copy_h)
        .rounded(clip_control_radius(scale, palette.radius_scale))
        .bg(palette.accent_soft)
        .flex()
        .items_center()
        .justify_center()
        .gap(px((4.0 * scale).max(2.0)))
        .child(
            svg()
                .path("action-icons/copy.svg")
                .size(px((11.0 * scale).max(5.0)))
                .flex_none()
                .text_color(palette.accent),
        )
        .child(
            div()
                .truncate()
                .text_size(px((10.5 * scale).max(5.0)))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.accent)
                .child(labels.copy.clone()),
        )
        .into_any_element();
    let pin_badge = item.pin_key.map(|key| {
        div()
            .flex_none()
            .px(px((5.0 * scale).max(2.0)))
            .rounded(px((4.0 * scale).max(2.0)))
            .bg(palette.surface_muted)
            .text_size(px((9.0 * scale).max(4.5)))
            .font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.accent)
            .child(SharedString::from(format!("⌘{key}")))
    });
    let card = div()
        .absolute()
        .left(at(rects.card.x))
        .top(at(rects.card.y))
        .w(at(rects.card.w))
        .h(at(rects.card.h))
        .rounded(item_radius)
        .bg(card_bg)
        .border_1()
        .border_color(border_col)
        .overflow_hidden();

    match style.mode {
        ClipboardSectionMode::List => {
            let text_right = rects.pin_btn.x.saturating_sub(rects.card.x + 8);
            let lead = 28.0 * scale;
            card.child(
                div()
                    .absolute()
                    .left(at(CLIP_CARD_PAD))
                    .top_0()
                    .h_full()
                    .w(at(text_right.saturating_sub(CLIP_CARD_PAD)))
                    .flex()
                    .items_center()
                    .gap(px((10.0 * scale).max(3.0)))
                    .child(render_clipboard_leading(
                        palette,
                        item,
                        style.show_contents,
                        icons,
                        lead,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px((1.0 * scale).max(0.5)))
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .when(is_rtl, gpui::Styled::text_right)
                                    .text_size(px((12.0 * scale).max(5.5)))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(palette.text)
                                    .child(label),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px((6.0 * scale).max(2.0)))
                                    .children(pin_badge)
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px((9.5 * scale).max(4.5)))
                                            .text_color(palette.label)
                                            .child(meta),
                                    ),
                            ),
                    ),
            )
            .child(pin_el)
            .child(delete_el)
            .child(copy_el)
            .into_any_element()
        }
        ClipboardSectionMode::Grid => {
            let pad = CLIP_CARD_PAD;
            let image = style
                .show_contents
                .then_some(item.thumbnail_path.as_deref())
                .flatten();
            // Below the header line (aligned with the pin), above the buttons.
            let content_top = CLIP_BTN_INSET + CLIP_GRID_BTN + 4;
            let content_h = rects
                .card
                .h
                .saturating_sub(content_top + CLIP_GRID_BTN + CLIP_BTN_INSET + 4);
            let content_box = || {
                div()
                    .absolute()
                    .left(at(pad))
                    .top(at(content_top))
                    .w(at(rects.card.w.saturating_sub(pad * 2)))
                    .h(at(content_h))
                    .overflow_hidden()
            };
            let link = (style.show_contents && item.kind == ClipKind::Link)
                .then(|| split_link(&item.preview));
            let swatch = style.show_contents.then_some(item.swatch).flatten();
            let content = if let Some(path) = image {
                let picture = content_box()
                    .rounded(px((6.0 * scale).max(2.0)))
                    .bg(palette.surface_muted)
                    .child(
                        img(Path::new(path))
                            .size_full()
                            .object_fit(gpui::ObjectFit::Cover),
                    );
                // A file copy keeps its name over the picture.
                if item.kind == ClipKind::Files {
                    picture.child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom_0()
                            .px(px((5.0 * scale).max(2.0)))
                            .py(px((2.0 * scale).max(1.0)))
                            .bg(gpui::hsla(0.0, 0.0, 0.0, 0.55))
                            .truncate()
                            .text_size(px((9.5 * scale).max(4.5)))
                            .text_color(gpui::white())
                            .child(label),
                    )
                } else {
                    picture
                }
            } else if let Some((host, rest)) = link {
                let title = item
                    .custom_title
                    .clone()
                    .map_or_else(|| SharedString::from(host.to_owned()), SharedString::from);
                content_box()
                    .flex()
                    .flex_col()
                    .gap(px((2.0 * scale).max(1.0)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px((5.0 * scale).max(2.0)))
                            .child(
                                svg()
                                    .path("action-icons/link.svg")
                                    .size(px((11.0 * scale).max(5.0)))
                                    .flex_none()
                                    .text_color(palette.accent),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px((12.0 * scale).max(5.5)))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(palette.text)
                                    .child(title),
                            ),
                    )
                    .when(!rest.is_empty(), |el| {
                        el.child(
                            div()
                                .overflow_hidden()
                                .text_size(px((10.0 * scale).max(4.5)))
                                .line_height(px((12.5 * scale).max(5.5)))
                                .text_color(palette.label)
                                .child(SharedString::from(rest.to_owned())),
                        )
                    })
            } else if let Some(rgb) = swatch {
                let side = logical_px(content_h.min(28)) * scale;
                content_box()
                    .flex()
                    .items_center()
                    .gap(px((8.0 * scale).max(3.0)))
                    .child(
                        div()
                            .flex_none()
                            .w(px(side))
                            .h(px(side))
                            .rounded(px((side * 0.24).max(2.0)))
                            .border_1()
                            .border_color(palette.tile_border)
                            .bg(gpui::rgb(
                                (u32::from(rgb.r) << 16)
                                    | (u32::from(rgb.g) << 8)
                                    | u32::from(rgb.b),
                            )),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px((12.0 * scale).max(5.5)))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.text)
                            .child(label),
                    )
            } else {
                content_box()
                    .when(is_rtl, gpui::Styled::text_right)
                    .text_size(px((11.5 * scale).max(5.0)))
                    .line_height(px((14.0 * scale).max(6.0)))
                    .text_color(palette.text)
                    .child(label)
            };
            let header_w = rects.pin_btn.x.saturating_sub(rects.card.x + pad + 4);
            card.child(
                div()
                    .absolute()
                    .left(at(pad))
                    .top(at(CLIP_BTN_INSET))
                    .w(at(header_w))
                    .h(at(CLIP_GRID_BTN))
                    .flex()
                    .items_center()
                    .gap(px((6.0 * scale).max(2.0)))
                    .child(render_clipboard_leading(
                        palette,
                        item,
                        false,
                        icons,
                        16.0 * scale,
                    ))
                    .children(pin_badge)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px((9.5 * scale).max(4.5)))
                            .text_color(palette.label)
                            .child(meta),
                    ),
            )
            .child(content)
            .child(pin_el)
            .child(delete_el)
            .child(copy_el)
            .into_any_element()
        }
    }
}

/// Render a switcher card with caller-supplied z-ordering (`tile_z_tier`,
/// painted lowest-to-highest) and per-tile element wrapping (`wrap_tile`).
#[expect(
    clippy::too_many_arguments,
    reason = "renders the full canvas_card contract plus z-tier and tile wrapper hooks"
)]
pub fn canvas_card_with(
    view: &CanvasView,
    scale: f32,
    row_title: &dyn Fn(&ViewRow) -> SharedString,
    widget_title: &dyn Fn(&Widget) -> SharedString,
    widget_note: &dyn Fn(&Widget) -> SharedString,
    page_title: &dyn Fn(usize, &str) -> SharedString,
    tile_z_tier: &dyn Fn(u16, u16, Selected) -> u8,
    wrap_tile: &dyn Fn(&TileFrame, gpui::Div) -> AnyElement,
) -> impl IntoElement + use<> {
    canvas_card_with_clipboard(
        view,
        scale,
        row_title,
        widget_title,
        widget_note,
        page_title,
        tile_z_tier,
        wrap_tile,
        &ClipboardLabels::default(),
    )
}

/// Render a switcher card with caller-supplied z-ordering, per-tile wrapper,
/// and localized clipboard section labels.
#[expect(
    clippy::too_many_arguments,
    reason = "renders the full canvas_card contract plus z-tier, tile wrapper, and localized clipboard copy"
)]
pub fn canvas_card_with_clipboard(
    view: &CanvasView,
    scale: f32,
    row_title: &dyn Fn(&ViewRow) -> SharedString,
    widget_title: &dyn Fn(&Widget) -> SharedString,
    widget_note: &dyn Fn(&Widget) -> SharedString,
    page_title: &dyn Fn(usize, &str) -> SharedString,
    tile_z_tier: &dyn Fn(u16, u16, Selected) -> u8,
    wrap_tile: &dyn Fn(&TileFrame, gpui::Div) -> AnyElement,
    clipboard_labels: &ClipboardLabels,
) -> impl IntoElement + use<> {
    let rows = canvas_card_rows(
        view,
        scale,
        row_title,
        widget_title,
        widget_note,
        tile_z_tier,
        wrap_tile,
        clipboard_labels,
    );
    canvas_card_shell(view, scale, page_title, 0.0).children(rows)
}

/// Stationary card chrome (surface, specular highlight, and page tabs with a
/// gliding indicator offset by `tab_delta_tabs`).
pub fn canvas_card_shell(
    view: &CanvasView,
    scale: f32,
    page_title: &dyn Fn(usize, &str) -> SharedString,
    tab_delta_tabs: f32,
) -> gpui::Div {
    canvas_card_shell_with_height(
        view,
        scale,
        px(logical_px(view.h) * scale),
        page_title,
        tab_delta_tabs,
    )
}

/// Like [`canvas_card_shell`] with an explicit scaled card height so height
/// transitions animate smoothly between tabs.
pub fn canvas_card_shell_with_height(
    view: &CanvasView,
    scale: f32,
    height_px: Pixels,
    page_title: &dyn Fn(usize, &str) -> SharedString,
    tab_delta_tabs: f32,
) -> gpui::Div {
    let at = |v: u32| px(logical_px(v) * scale);
    let palette = Palette::of(&view.appearance);
    let card_radius = card_radius(scale, palette.radius_scale);
    let is_liquid = view.appearance.material == Material::LiquidGlass;
    let tabs = page_tabs(&palette, view, scale, page_title, tab_delta_tabs);
    decorate_card_shell(
        div().relative().w(at(view.w)).h(height_px),
        &palette,
        card_radius,
        scale,
        is_liquid,
    )
    .children(tabs)
}

/// The row and tile elements of `view` without card shell or page tabs.
#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "renders all row kinds (Clipboard, Workspaces, standard tile rows) at card scale"
)]
pub fn canvas_card_rows(
    view: &CanvasView,
    scale: f32,
    row_title: &dyn Fn(&ViewRow) -> SharedString,
    widget_title: &dyn Fn(&Widget) -> SharedString,
    widget_note: &dyn Fn(&Widget) -> SharedString,
    tile_z_tier: &dyn Fn(u16, u16, Selected) -> u8,
    wrap_tile: &dyn Fn(&TileFrame, gpui::Div) -> AnyElement,
    clipboard_labels: &ClipboardLabels,
) -> Vec<AnyElement> {
    let labels = view.labels == Visibility::Shown;
    let mut children: Vec<AnyElement> = Vec::new();
    let mut tile_layers: Vec<(u8, AnyElement)> = Vec::new();
    let palette = Palette::of(&view.appearance);
    let is_liquid = view.appearance.material == Material::LiquidGlass;
    for row in &view.rows {
        if row.kind == RowKind::Clipboard {
            render_clipboard_section(
                &palette,
                row,
                view.clipboard_page == Some(view.page),
                view.clipboard_full_height,
                row_title(row).as_ref(),
                &view.icons,
                scale,
                is_liquid,
                clipboard_labels,
                &mut children,
            );
            continue;
        }
        if row.kind == RowKind::Workspaces {
            if let Some(title) = row.title {
                children.push(row_header(&palette, title, row_title(row).as_ref(), scale));
            }
            if let Some(ws) = row.workspaces.as_ref() {
                let mut pills = div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(6.0 * scale))
                    .items_center();
                if ws.profiles.is_empty() {
                    pills = pills.child(
                        div()
                            .text_size(px(11.0 * scale))
                            .text_color(palette.text.opacity(0.6))
                            .child("No workspace profiles yet"),
                    );
                } else {
                    for prof in ws.profiles.iter().take(6) {
                        let bg = if prof.is_active {
                            palette.accent
                        } else {
                            palette.tile
                        };
                        pills = pills.child(
                            div()
                                .px(px(10.0 * scale))
                                .py(px(5.0 * scale))
                                .rounded(px(8.0 * scale))
                                .bg(bg)
                                .text_size(px(11.0 * scale))
                                .text_color(palette.text)
                                .child(format!("{} ({})", prof.name, prof.window_count)),
                        );
                    }
                }
                #[expect(
                    clippy::cast_precision_loss,
                    reason = "card layout coordinates are small pixel values"
                )]
                let (x, y, w, h) = (
                    row.body.x as f32 * scale,
                    row.body.y as f32 * scale,
                    row.body.w as f32 * scale,
                    row.body.h as f32 * scale,
                );
                children.push(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(w))
                        .h(px(h))
                        .flex()
                        .items_center()
                        .child(pills)
                        .into_any_element(),
                );
            }
            continue;
        }
        if let Some(title) = row.title {
            children.push(row_header(&palette, title, row_title(row).as_ref(), scale));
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
            let w = logical_px(tile.rect.w) * scale;
            let h = logical_px(tile.rect.h) * scale;
            let x = logical_px(tile.rect.x) * scale;
            let y = logical_px(tile.rect.y) * scale;
            let tile_pal = tile_palette(&palette, &tile.entry, &view.icons, tile.tint);
            let face = Face {
                entry: &tile.entry,
                icons: &view.icons,
                w,
                h,
                scale,
                labels,
                wide: logical_px(tile.rect.w) >= 2.0 * tile_stride(view),
                selected,
                badge: badge_for(&tile.entry, &view.badges),
                title: match &tile.entry {
                    ViewEntry::Widget(widget) => widget_title(&widget.widget),
                    _ => SharedString::default(),
                },
                palette: tile_pal,
                tint: tile.tint,
                status: status_look(&tile.entry, view),
                note: match &tile.entry {
                    ViewEntry::Widget(widget)
                        if widget.reading.freshness == Freshness::Unavailable =>
                    {
                        widget_note(&widget.widget)
                    }
                    _ => SharedString::default(),
                },
            };
            let slot = u16::try_from(index).unwrap_or(u16::MAX);
            let clickable = match &tile.entry {
                ViewEntry::EmptySlot => false,
                ViewEntry::Widget(widget) => widget.widget.is_clickable(),
                ViewEntry::Window(_) | ViewEntry::App(_) | ViewEntry::Action(_) => true,
            };
            let frame = TileFrame {
                row_id: row.id,
                slot,
                x,
                y,
                w,
                h,
                corner: tile_radius_scaled(w, h, scale, tile_pal.radius_scale),
                clickable,
                shadow: tile_pal.shadow,
                glow: tile_pal.accent_glow,
            };
            let tile_el = div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(h))
                .child(tile_face_inner(&face));
            tile_layers.push((
                tile_z_tier(row.id, slot, selected),
                wrap_tile(&frame, tile_el),
            ));
        }
    }
    tile_layers.sort_by_key(|(tier, _)| *tier);
    children.extend(tile_layers.into_iter().map(|(_, el)| el));
    children
}

/// Apply card surface, shadow, top specular highlight, and Liquid Glass sheen.
fn decorate_card_shell(
    card: gpui::Div,
    p: &Palette,
    card_radius: f32,
    scale: f32,
    is_liquid: bool,
) -> gpui::Div {
    let border_color = if is_liquid {
        Hsla {
            a: if p.light { 0.35 } else { 0.28 },
            ..p.card_highlight
        }
    } else {
        p.border
    };
    let top_rim_color = if is_liquid {
        Hsla {
            a: if p.light { 0.92 } else { 0.34 },
            ..p.card_highlight
        }
    } else {
        p.card_highlight
    };
    card.rounded(px(card_radius))
        .bg(p.card)
        .border_1()
        .border_color(border_color)
        .shadow(vec![
            BoxShadow {
                color: p.shadow,
                offset: point(px(0.0), px((16.0 * scale).max(4.0))),
                blur_radius: px((38.0 * scale).max(8.0)),
                spread_radius: px(0.0),
                inset: false,
            },
            BoxShadow {
                color: Hsla {
                    a: p.shadow.a * 0.65,
                    ..p.shadow
                },
                offset: point(px(0.0), px((4.0 * scale).max(1.0))),
                blur_radius: px((12.0 * scale).max(3.0)),
                spread_radius: px(0.0),
                inset: false,
            },
        ])
        .when(is_liquid, |card| {
            let sheen_top = Hsla {
                a: if p.light { 0.28 } else { 0.14 },
                ..gpui::white()
            };
            let sheen_bottom = Hsla {
                a: if p.light { 0.08 } else { 0.05 },
                ..p.accent
            };
            card.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(card_radius))
                    .bg(linear_gradient(
                        135.0,
                        linear_color_stop(sheen_top, 0.0),
                        linear_color_stop(sheen_bottom, 1.0),
                    )),
            )
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left(px(card_radius))
                    .right(px(card_radius))
                    .h(px(1.0))
                    .bg(Hsla {
                        a: if p.light { 0.45 } else { 0.18 },
                        ..p.card_highlight
                    }),
            )
        })
        .child(
            div()
                .absolute()
                .top_0()
                .left(px(card_radius))
                .right(px(card_radius))
                .h(px(1.0))
                .bg(top_rim_color),
        )
}

/// The corner radius of the whole card drawn at `scale`.
#[must_use]
pub const fn card_radius(scale: f32, radius_scale: f32) -> f32 {
    20.0 * scale * radius_scale
}

/// The corner radius of a tile `w` by `h` px drawn at `scale`, scaled by `radius_scale`.
#[must_use]
pub fn tile_radius_scaled(w: f32, h: f32, scale: f32, radius_scale: f32) -> Pixels {
    px((w.min(h) / 4.6).min(12.0 * scale) * radius_scale)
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
    #[test]
    fn a_link_splits_into_its_site_and_what_follows() {
        use super::split_link;
        assert_eq!(
            split_link("https://www.example.com/a/b?c=1"),
            ("example.com", "a/b?c=1")
        );
        assert_eq!(split_link("HTTP://host.local/"), ("host.local", ""));
        assert_eq!(split_link("mailto:me@x.org"), ("me@x.org", ""));
    }

    use super::*;
    use crate::action_icons::embedded_icon;
    use openlogi_core::switcher_layout::{
        ClockStyle, ScriptWidget, SwitcherLayout, SwitcherSources,
    };

    #[test]
    fn a_keyboard_layout_shows_its_country_flag() {
        let flag = |name| super::layout_flag(name).and_then(super::flag_emoji);
        assert_eq!(flag("U.S."), Some("\u{1F1FA}\u{1F1F8}".into()));
        assert_eq!(
            flag("Persian-ISIRI 2901"),
            Some("\u{1F1EE}\u{1F1F7}".into())
        );
        assert_eq!(flag("Dvorak"), None);
        assert_eq!(flag("Usage"), None);
    }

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

    #[test]
    fn every_widget_icon_is_embedded() {
        use openlogi_core::switcher_layout::AiTool;
        let widgets = [
            Widget::Clock(ClockStyle::H24),
            Widget::Cpu,
            Widget::Memory,
            Widget::Storage,
            Widget::Network,
            Widget::DeviceBattery,
            Widget::NowPlaying,
            Widget::KeyboardLayout,
            Widget::PersianCalendar,
            Widget::Connections,
            Widget::NetworkSwitch(NetworkTarget::Wifi),
            Widget::DataUsage,
            Widget::AiUsage(AiTool::Claude),
            Widget::KeepAwake,
            Widget::Volume,
            Widget::Script(ScriptWidget {
                command: "date".to_owned(),
                every_s: 10,
                title: "Date".to_owned(),
                on_choose: String::new(),
            }),
        ];
        for widget in &widgets {
            let path = widget_icon(widget);
            assert!(
                embedded_icon(path).is_some(),
                "widget icon {path} is missing from ACTION_ICONS"
            );
        }
    }

    #[test]
    fn icon_palette_extracts_vibrant_two_stop_colours_from_png() {
        let mut img = image::RgbaImage::new(16, 16);
        for (x, _y, pixel) in img.enumerate_pixels_mut() {
            // Left half vibrant orange, right half vibrant violet.
            *pixel = if x < 8 {
                image::Rgba([249, 115, 22, 255])
            } else {
                image::Rgba([139, 92, 246, 255])
            };
        }
        let temp_path = std::env::temp_dir().join("openlogi-test-icon-palette.png");
        img.save(&temp_path).expect("writes test PNG");
        let path_str = temp_path.to_str().expect("utf8 path");
        let (primary, secondary) = icon_palette(Some(path_str), "Firefox");
        let _ = std::fs::remove_file(&temp_path);
        assert!(primary.s >= 0.45 && secondary.s >= 0.45);
        assert!((primary.h - secondary.h).abs() > 0.15);
    }

    #[test]
    fn a_clipboard_grid_spans_its_section_with_even_gaps_and_no_empty_band() {
        use openlogi_core::clipboard::{ClipKind, ClipSummary, TextDirection};
        use openlogi_core::switcher_layout::{
            CLIPBOARD_GRID_CARD_H, CLIPBOARD_GRID_GAP, CLIPBOARD_LIST_GAP, SwitcherLayout,
            SwitcherSources,
        };
        let mut layout = SwitcherLayout::default_layout();
        let id = layout.add_row(RowKind::Clipboard).expect("room");
        layout.set_clipboard_rows(id, 8).expect("rows");
        layout
            .set_clipboard_mode(id, ClipboardSectionMode::Grid)
            .expect("grid");
        let mut sources = SwitcherSources::default();
        sources.clipboard.enabled = true;
        sources.clipboard.items = (1..=40)
            .map(|id| ClipSummary {
                id,
                kind: ClipKind::Text,
                preview: format!("item {id}"),
                direction: TextDirection::default(),
                source_app_id: None,
                source_app_name: None,
                first_copied_ms: 0,
                last_copied_ms: 0,
                copy_count: 1,
                byte_size: 6,
                pin_key: None,
                custom_title: None,
                image_size: None,
                file_count: 0,
                swatch: None,
                thumbnail_path: None,
                preview_matches: Vec::new(),
                title_matches: Vec::new(),
                last_used_ms: None,
            })
            .collect();
        let view = layout.view(&sources);
        let row = view.rows.iter().find(|row| row.id == id).expect("section");
        let clip = clipboard_section_layout(row).expect("layout");
        let body = row.body;
        let cols = clipboard_grid_columns(body.w);
        let first_line: Vec<Rect> = clip
            .items
            .iter()
            .take(cols as usize)
            .map(|i| i.card)
            .collect();
        assert_eq!(first_line[0].x, body.x);
        let last = first_line.last().expect("a line");
        assert_eq!(last.x + last.w, body.x + body.w, "the grid ends flush");
        for pair in first_line.windows(2) {
            assert_eq!(pair[1].x - (pair[0].x + pair[0].w), CLIPBOARD_GRID_GAP);
        }
        let below = clip.items[cols as usize].card;
        assert_eq!(
            below.y - (first_line[0].y + first_line[0].h),
            CLIPBOARD_GRID_GAP
        );
        // Two lines of cards, then the footer, and nothing under it.
        let lines = 8_u32.div_ceil(cols);
        let items_h = lines * CLIPBOARD_GRID_CARD_H + (lines - 1) * CLIPBOARD_GRID_GAP;
        let footer = clip.footer.expect("footer");
        assert_eq!(footer.y, body.y + items_h + CLIPBOARD_LIST_GAP);
        assert_eq!(footer.y + footer.h, body.y + body.h);
    }

    #[test]
    fn clipboard_header_shows_full_height_only_on_clipboard_page_history_row() {
        let mut layout = SwitcherLayout::default_layout();
        let main_id = layout.add_row(RowKind::Clipboard).expect("room");
        let mut sources = SwitcherSources::default();
        sources.clipboard.enabled = true;
        let main_view = layout.view(&sources);
        let main_row = main_view
            .rows
            .iter()
            .find(|r| r.id == main_id)
            .expect("main clipboard row");
        let main_clip = clipboard_section_layout(main_row).expect("layout");
        assert!(
            main_clip.header.expect("header").full_height.is_none(),
            "Main page clipboard row should not expose full-height toggle"
        );

        let clip_page = SwitcherLayout::clipboard_page(&layout, 0, 0);
        let clip_view = clip_page.view_page(&sources, &[String::new(), String::new()], 1);
        let history_row = clip_view
            .rows
            .iter()
            .find(|r| r.id == CLIPBOARD_PAGE_HISTORY_ROW)
            .expect("history row");
        let history_clip = clipboard_section_layout(history_row).expect("layout");
        assert!(
            history_clip.header.expect("header").full_height.is_some(),
            "Clipboard page history row must expose full-height toggle"
        );
    }

    #[test]
    fn clipboard_labels_default_copy_button_is_copy() {
        assert_eq!(ClipboardLabels::default().copy, "Copy");
    }
}

#[cfg(test)]
mod render_tests {
    use gpui::{Context, IntoElement, Render, TestAppContext, Window, div};
    use openlogi_core::switcher_layout::{
        Appearance, Corners, Presentation, SwitcherLayout, SwitcherSources, Template, Theme,
        TileStyle,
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
        for template in Template::ALL {
            for theme in Theme::ALL {
                for style in TileStyle::ALL {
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
    fn sliding_tab_capsule_renders_across_fractional_deltas(cx: &mut TestAppContext) {
        let mut layout = SwitcherLayout::default_layout();
        let names = vec![
            String::new(),
            "Clipboard".to_owned(),
            "Workspaces".to_owned(),
        ];
        layout.presentation = Presentation::Card;
        let view = layout.view_page(&SwitcherSources::sample(), &names, 1);
        for delta in [-0.5_f32, 0.35, 1.2, -0.08] {
            let view = view.clone();
            let window = cx.add_window(move |_, _| {
                struct ShellHost {
                    view: CanvasView,
                    delta: f32,
                }
                impl Render for ShellHost {
                    fn render(
                        &mut self,
                        _: &mut Window,
                        _: &mut Context<Self>,
                    ) -> impl IntoElement {
                        canvas_card_shell(
                            &self.view,
                            1.0,
                            &|idx, name| SharedString::from(format!("{idx} {name}")),
                            self.delta,
                        )
                    }
                }
                ShellHost { view, delta }
            });
            cx.run_until_parked();
            window
                .update(cx, |_, _, cx| cx.notify())
                .expect("tab shell window is open");
            cx.run_until_parked();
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
            let mut view = Template::CommandCenter.layout().view(&sources);
            view.appearance = Appearance {
                corners,
                tiles: TileStyle::Glass,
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

    #[gpui::test]
    fn wide_action_tiles_draw_cleanly_at_single_and_multi_row_heights(cx: &mut TestAppContext) {
        use openlogi_core::binding::{Action, ActionRingEntry, RingAction};
        let entry = ViewEntry::Action(
            ActionRingEntry::new(RingAction::try_from(Action::OpenSpotlight).unwrap())
                .with_label("Spotlight Search"),
        );
        let icons = BTreeMap::new();
        let palette = Palette::of(&Appearance::default());
        for (w, h) in [(134.0, 64.0), (274.0, 64.0), (274.0, 134.0)] {
            let entry = entry.clone();
            let icons = icons.clone();
            let window = cx.add_window(move |_, _| {
                struct TileHost {
                    entry: ViewEntry,
                    icons: BTreeMap<String, String>,
                    palette: Palette,
                    w: f32,
                    h: f32,
                }
                impl Render for TileHost {
                    fn render(
                        &mut self,
                        _: &mut Window,
                        _: &mut Context<Self>,
                    ) -> impl IntoElement {
                        tile_face(&Face {
                            entry: &self.entry,
                            icons: &self.icons,
                            w: self.w,
                            h: self.h,
                            scale: 1.0,
                            labels: true,
                            wide: true,
                            selected: Selected::Yes,
                            badge: None,
                            title: SharedString::default(),
                            palette: self.palette,
                            note: SharedString::default(),
                            tint: None,
                            status: None,
                        })
                    }
                }
                TileHost {
                    entry,
                    icons,
                    palette,
                    w,
                    h,
                }
            });
            cx.run_until_parked();
            window
                .update(cx, |_, _, cx| cx.notify())
                .expect("the tile window is open");
            cx.run_until_parked();
        }
    }
}
