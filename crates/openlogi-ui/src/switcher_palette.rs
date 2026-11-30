//! Every colour the switcher card draws, derived from an [`Appearance`]. The one
//! owner of switcher colours: nothing else in the workspace holds one.

use gpui::{Hsla, Rgba};
use openlogi_core::switcher_layout::{
    Accent, Appearance, Corners, Material, Rgb, Theme, TileStyle,
};

/// The colours and shapes a card is drawn with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// Whether this theme uses a light card surface (`Paper`, `Mist`).
    pub light: bool,
    /// The card's fill (with material opacity applied).
    pub card: Hsla,
    /// Crisp outer hairline border around the card.
    pub border: Hsla,
    /// Subtle top inner specular rim on the card.
    pub card_highlight: Hsla,
    /// Resting fill for `Filled` tiles.
    pub tile: Hsla,
    /// Subtle hairline border on resting `Filled` / `Outlined` tiles.
    pub tile_border: Hsla,
    /// Layered translucent surface for `Glass` tiles.
    pub tile_glass: Hsla,
    /// Top specular highlight along tiles.
    pub tile_highlight: Hsla,
    /// Elevated fill of a selected or hovered tile.
    pub tile_selected: Hsla,
    /// Resting fill of an action or shortcut tile (theme-aware in dark and light).
    pub action: Hsla,
    /// Selection outline, running indicator, active widget accent.
    pub accent: Hsla,
    /// Translucent accent wash for icon badges, active tints, and bare selection.
    pub accent_soft: Hsla,
    /// Soft halo shadow behind the selected tile.
    pub accent_glow: Hsla,
    /// Quiet theme-aware surface for empty slots, meter tracks, dividers, and keycaps.
    pub surface_muted: Hsla,
    /// Active page tab pill surface.
    pub tab_active: Hsla,
    /// Row titles, muted widget captions, and secondary lines.
    pub label: Hsla,
    /// Primary text on tiles, widgets, and active tabs.
    pub text: Hsla,
    /// Action tile glyph colour, legible on `action` / `accent_soft` in every theme.
    pub glyph: Hsla,
    /// Alert meter fill and Dock notification badge colour.
    pub alert: Hsla,
    /// Healthy semantic status colour (battery healthy / active indicator).
    pub ok: Hsla,
    /// Ambient drop shadow colour for elevated cards and tiles.
    pub shadow: Hsla,
    /// How round the card's corners are, relative to the default corners.
    pub radius_scale: f32,
    /// How a tile is drawn.
    pub tile_style: TileStyle,
    /// Padding inside a tile, in logical px at scale 1, from the density.
    pub tile_pad: f32,
}

/// The base colours one theme gives: lightness and hue for each part.
struct Base {
    card: Hsla,
    tile: Hsla,
    text: Hsla,
    label: Hsla,
    light: bool,
}

const fn hsl(h: f32, s: f32, l: f32, a: f32) -> Hsla {
    Hsla { h, s, l, a }
}

fn base(theme: Theme) -> Base {
    match theme {
        Theme::Graphite => Base {
            card: hsl(0.62, 0.04, 0.10, 1.0),
            tile: hsl(0.62, 0.04, 0.165, 1.0),
            text: hsl(0.0, 0.0, 0.95, 1.0),
            label: hsl(0.62, 0.04, 0.65, 1.0),
            light: false,
        },
        Theme::Midnight => Base {
            card: hsl(0.64, 0.34, 0.085, 1.0),
            tile: hsl(0.64, 0.26, 0.155, 1.0),
            text: hsl(0.64, 0.12, 0.95, 1.0),
            label: hsl(0.64, 0.14, 0.66, 1.0),
            light: false,
        },
        Theme::Slate => Base {
            card: hsl(0.59, 0.16, 0.13, 1.0),
            tile: hsl(0.59, 0.14, 0.205, 1.0),
            text: hsl(0.59, 0.08, 0.95, 1.0),
            label: hsl(0.59, 0.10, 0.68, 1.0),
            light: false,
        },
        Theme::Paper => Base {
            card: hsl(0.0, 0.0, 0.95, 1.0),
            tile: hsl(0.0, 0.0, 1.00, 1.0),
            text: hsl(0.0, 0.0, 0.11, 1.0),
            label: hsl(0.0, 0.0, 0.39, 1.0),
            light: true,
        },
        Theme::Mono => Base {
            card: hsl(0.0, 0.0, 0.02, 1.0),
            tile: hsl(0.0, 0.0, 0.10, 1.0),
            text: hsl(0.0, 0.0, 1.00, 1.0),
            label: hsl(0.0, 0.0, 0.66, 1.0),
            light: false,
        },
        Theme::Aurora => Base {
            card: hsl(0.74, 0.28, 0.09, 1.0),
            tile: hsl(0.74, 0.24, 0.165, 1.0),
            text: hsl(0.74, 0.10, 0.95, 1.0),
            label: hsl(0.74, 0.14, 0.67, 1.0),
            light: false,
        },
        Theme::Nord => Base {
            card: hsl(0.61, 0.21, 0.18, 1.0),
            tile: hsl(0.61, 0.19, 0.25, 1.0),
            text: hsl(0.60, 0.24, 0.94, 1.0),
            label: hsl(0.60, 0.18, 0.72, 1.0),
            light: false,
        },
        Theme::Espresso => Base {
            card: hsl(0.07, 0.22, 0.095, 1.0),
            tile: hsl(0.07, 0.19, 0.165, 1.0),
            text: hsl(0.08, 0.16, 0.94, 1.0),
            label: hsl(0.08, 0.14, 0.66, 1.0),
            light: false,
        },
        Theme::Mist => Base {
            card: hsl(0.60, 0.22, 0.94, 1.0),
            tile: hsl(0.60, 0.30, 0.99, 1.0),
            text: hsl(0.61, 0.24, 0.13, 1.0),
            label: hsl(0.61, 0.14, 0.38, 1.0),
            light: true,
        },
    }
}

/// The accent's colour. `Blue` is the switcher's default selection colour.
fn accent_colour(accent: Accent) -> Hsla {
    match accent {
        Accent::Blue => hsl(0.59, 0.85, 0.58, 1.0),
        Accent::Purple => hsl(0.75, 0.74, 0.63, 1.0),
        Accent::Pink => hsl(0.92, 0.78, 0.62, 1.0),
        Accent::Red => hsl(0.0, 0.78, 0.58, 1.0),
        Accent::Orange => hsl(0.07, 0.88, 0.56, 1.0),
        Accent::Yellow => hsl(0.13, 0.90, 0.54, 1.0),
        Accent::Green => hsl(0.39, 0.64, 0.46, 1.0),
        Accent::Teal => hsl(0.50, 0.72, 0.46, 1.0),
        Accent::Graphite => hsl(0.60, 0.06, 0.62, 1.0),
        Accent::Custom(rgb) => custom(rgb),
    }
}

/// An [`Rgb`] as a drawing colour.
#[must_use]
pub fn custom(rgb: Rgb) -> Hsla {
    let channel = |value: u8| f32::from(value) / 255.0;
    Hsla::from(Rgba {
        r: channel(rgb.r),
        g: channel(rgb.g),
        b: channel(rgb.b),
        a: 1.0,
    })
}

/// The alpha of the card: an opaque card stays richly solid (0.96), while
/// translucent and frosted materials follow the chosen opacity.
fn card_alpha(appearance: &Appearance) -> f32 {
    match appearance.material {
        Material::Solid => 0.96,
        Material::Translucent | Material::Frosted => f32::from(appearance.opacity) / 100.0,
        // The system's glass sits behind the card; only a wash of the theme
        // colour lies over it, so the opacity slider sets how strong that is.
        Material::LiquidGlass => f32::from(appearance.opacity) / 100.0 * 0.55,
    }
}

/// The corner multiplier.
const fn radius_scale(corners: Corners) -> f32 {
    match corners {
        Corners::Sharp => 0.0,
        Corners::Soft => 1.0,
        Corners::Round => 1.45,
    }
}

/// Red of a bar at its limit, and of a Dock badge.
const ALERT: Hsla = hsl(0.0, 0.80, 0.54, 1.0);
/// Amber-orange fallback for alert bars when the chosen accent is itself red.
const ALERT_ON_RED: Hsla = hsl(0.09, 0.92, 0.55, 1.0);

/// Whether `colour` sits close enough to pure red that `ALERT` would blend into it.
fn is_red(colour: Hsla) -> bool {
    colour.s >= 0.4 && colour.l > 0.15 && colour.l < 0.85 && (colour.h <= 0.05 || colour.h >= 0.95)
}

/// Relative luminance in sRGB, `0.0..=1.0`, for picking a legible glyph colour.
pub(crate) fn relative_luminance(colour: Hsla) -> f32 {
    let rgb = colour.to_rgb();
    let lin = |c: f32| {
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(rgb.r) + 0.7152 * lin(rgb.g) + 0.0722 * lin(rgb.b)
}

/// Neutral chrome tokens split cleanly by light vs dark card polarity.
struct ChromeTokens {
    border: Hsla,
    card_highlight: Hsla,
    tile_border: Hsla,
    tile_glass: Hsla,
    tile_highlight: Hsla,
    surface_muted: Hsla,
    tab_active: Hsla,
    shadow: Hsla,
}

fn chrome_tokens(light: bool) -> ChromeTokens {
    if light {
        ChromeTokens {
            border: hsl(0.0, 0.0, 0.0, 0.12),
            card_highlight: hsl(0.0, 0.0, 1.0, 0.82),
            tile_border: hsl(0.0, 0.0, 0.0, 0.085),
            tile_glass: hsl(0.0, 0.0, 1.0, 0.62),
            tile_highlight: hsl(0.0, 0.0, 1.0, 0.85),
            surface_muted: hsl(0.0, 0.0, 0.0, 0.065),
            tab_active: hsl(0.0, 0.0, 1.0, 0.94),
            shadow: hsl(0.0, 0.0, 0.0, 0.16),
        }
    } else {
        ChromeTokens {
            border: hsl(0.0, 0.0, 1.0, 0.13),
            card_highlight: hsl(0.0, 0.0, 1.0, 0.15),
            tile_border: hsl(0.0, 0.0, 1.0, 0.09),
            tile_glass: hsl(0.0, 0.0, 1.0, 0.075),
            tile_highlight: hsl(0.0, 0.0, 1.0, 0.12),
            surface_muted: hsl(0.0, 0.0, 1.0, 0.075),
            tab_active: hsl(0.0, 0.0, 1.0, 0.15),
            shadow: hsl(0.0, 0.0, 0.0, 0.45),
        }
    }
}

impl Palette {
    /// The palette `appearance` gives.
    #[must_use]
    pub fn of(appearance: &Appearance) -> Self {
        let base = base(appearance.theme);
        let chrome = chrome_tokens(base.light);
        let shift = if base.light { -0.055 } else { 0.075 };
        let mut card = base.card;
        card.a = card_alpha(appearance);
        let is_liquid = appearance.material == Material::LiquidGlass;
        let mut tile = base.tile;
        if is_liquid {
            tile.a = if base.light { 0.72 } else { 0.58 };
        }
        let text = base.text;
        let accent = accent_colour(appearance.accent);
        let alert = if is_red(accent) { ALERT_ON_RED } else { ALERT };
        let ok = if base.light {
            hsl(0.40, 0.68, 0.36, 1.0)
        } else {
            hsl(0.40, 0.68, 0.52, 1.0)
        };
        let tile_selected = hsl(
            tile.h,
            tile.s,
            (tile.l + shift).clamp(0.05, 0.97),
            if is_liquid { 0.82 } else { 1.0 },
        );
        let action = if base.light {
            hsl(
                tile.h,
                tile.s,
                (tile.l - 0.02).clamp(0.92, 0.99),
                if is_liquid { 0.78 } else { 1.0 },
            )
        } else {
            hsl(
                tile.h,
                (tile.s + 0.04).min(0.35),
                (tile.l + 0.025).min(0.30),
                if is_liquid { 0.68 } else { 1.0 },
            )
        };
        let accent_soft = Hsla {
            a: if base.light { 0.14 } else { 0.17 },
            ..accent
        };
        let accent_glow = Hsla {
            a: if base.light { 0.24 } else { 0.34 },
            ..accent
        };
        let glyph = if base.light {
            if relative_luminance(accent) > 0.32 {
                text
            } else {
                accent
            }
        } else if relative_luminance(accent) < 0.18 {
            text
        } else {
            hsl(
                accent.h,
                (accent.s * 0.85).min(0.95),
                accent.l.max(0.68),
                1.0,
            )
        };

        Self {
            light: base.light,
            card,
            border: chrome.border,
            card_highlight: chrome.card_highlight,
            tile,
            tile_border: chrome.tile_border,
            tile_glass: chrome.tile_glass,
            tile_highlight: chrome.tile_highlight,
            tile_selected,
            action,
            accent,
            accent_soft,
            accent_glow,
            surface_muted: chrome.surface_muted,
            tab_active: chrome.tab_active,
            label: base.label,
            text,
            glyph,
            alert,
            ok,
            shadow: chrome.shadow,
            radius_scale: radius_scale(appearance.corners),
            tile_style: appearance.tiles,
            tile_pad: openlogi_core::switcher_layout::logical_px(
                openlogi_core::switcher_layout::Metrics::of(appearance.density).tile_pad,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The WCAG 2.x contrast ratio of two colours.
    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let (la, lb) = (relative_luminance(a), relative_luminance(b));
        let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    fn opaque(mut colour: Hsla) -> Hsla {
        colour.a = 1.0;
        colour
    }

    #[test]
    fn the_default_appearance_is_dark_filled_with_blue_accent() {
        let palette = Palette::of(&Appearance::default());
        assert!(!palette.light);
        assert!((palette.card.a - 0.96).abs() < f32::EPSILON);
        assert!((palette.radius_scale - 1.0).abs() < f32::EPSILON);
        assert_eq!(palette.tile_style, TileStyle::Filled);
        assert_eq!(palette.alert, ALERT);
    }

    #[test]
    fn every_theme_keeps_text_readable_on_tiles_actions_and_card() {
        for theme in Theme::ALL {
            let appearance = Appearance {
                theme,
                ..Appearance::default()
            };
            let palette = Palette::of(&appearance);
            let card = opaque(palette.card);
            assert!(
                contrast(opaque(palette.text), opaque(palette.tile)) >= 4.5,
                "{theme:?}: text on tile"
            );
            assert!(
                contrast(opaque(palette.text), opaque(palette.action)) >= 4.5,
                "{theme:?}: text on action"
            );
            assert!(
                contrast(opaque(palette.text), opaque(palette.tile_selected)) >= 4.5,
                "{theme:?}: text on selected tile"
            );
            assert!(
                contrast(opaque(palette.label), card) >= 4.5,
                "{theme:?}: label on card"
            );
            assert!(
                contrast(opaque(palette.label), opaque(palette.tile)) >= 4.5,
                "{theme:?}: label on tile"
            );
        }
    }

    #[test]
    fn a_custom_accent_is_the_colour_the_user_picked() {
        let appearance = Appearance {
            accent: Accent::Custom(Rgb { r: 255, g: 0, b: 0 }),
            ..Appearance::default()
        };
        let accent = Palette::of(&appearance).accent;
        assert!((accent.h - 0.0).abs() < 0.01);
        assert!((accent.s - 1.0).abs() < 0.01);
        assert!((accent.l - 0.5).abs() < 0.01);
    }

    #[test]
    fn translucent_cards_follow_the_opacity() {
        let appearance = Appearance {
            material: Material::Translucent,
            opacity: 50,
            ..Appearance::default()
        };
        assert!((Palette::of(&appearance).card.a - 0.5).abs() < f32::EPSILON);
    }

    #[test]
    fn sharp_corners_have_no_radius() {
        let appearance = Appearance {
            corners: Corners::Sharp,
            ..Appearance::default()
        };
        assert!(Palette::of(&appearance).radius_scale.abs() < f32::EPSILON);
    }

    #[test]
    fn red_accents_shift_alert_away_from_accent() {
        for accent in [Accent::Red, Accent::Custom(Rgb { r: 255, g: 0, b: 0 })] {
            let palette = Palette::of(&Appearance {
                accent,
                ..Appearance::default()
            });
            assert_ne!(palette.alert, palette.accent);
            assert_eq!(palette.alert, ALERT_ON_RED);
        }
        let graphite = Palette::of(&Appearance {
            accent: Accent::Graphite,
            ..Appearance::default()
        });
        assert_eq!(graphite.alert, ALERT);
    }
}
