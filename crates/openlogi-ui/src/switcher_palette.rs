//! Every colour the switcher card draws, derived from an [`Appearance`]. The one
//! owner of switcher colours: nothing else in the workspace holds one.

use gpui::{Hsla, Rgba};
use openlogi_core::switcher_layout::{Accent, Appearance, Corners, Material, Rgb, Theme, TileStyle};

/// The colours and shapes a card is drawn with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// The card's fill.
    pub card: Hsla,
    /// The card's outline.
    pub border: Hsla,
    /// A tile's fill.
    pub tile: Hsla,
    /// A selected tile's fill.
    pub tile_selected: Hsla,
    /// A shortcut or other action tile's fill.
    pub action: Hsla,
    /// The selection outline and the hover outline of a clickable tile.
    pub accent: Hsla,
    /// Row titles and the fallback letter's tint.
    pub label: Hsla,
    /// Tile names.
    pub text: Hsla,
    /// The white glyph an action tile draws.
    pub glyph: Hsla,
    /// Red of a bar at its limit, and of a badge.
    pub alert: Hsla,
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
            card: hsl(0.0, 0.0, 0.11, 1.0),
            tile: hsl(0.0, 0.0, 0.20, 1.0),
            text: hsl(0.0, 0.0, 0.92, 1.0),
            label: hsl(0.0, 0.0, 0.62, 1.0),
            light: false,
        },
        Theme::Midnight => Base {
            card: hsl(0.63, 0.30, 0.09, 1.0),
            tile: hsl(0.63, 0.22, 0.17, 1.0),
            text: hsl(0.63, 0.10, 0.94, 1.0),
            label: hsl(0.63, 0.10, 0.62, 1.0),
            light: false,
        },
        Theme::Slate => Base {
            card: hsl(0.58, 0.10, 0.16, 1.0),
            tile: hsl(0.58, 0.08, 0.25, 1.0),
            text: hsl(0.58, 0.05, 0.93, 1.0),
            label: hsl(0.58, 0.05, 0.62, 1.0),
            light: false,
        },
        Theme::Paper => Base {
            card: hsl(0.0, 0.0, 0.96, 1.0),
            tile: hsl(0.0, 0.0, 1.00, 1.0),
            text: hsl(0.0, 0.0, 0.13, 1.0),
            label: hsl(0.0, 0.0, 0.42, 1.0),
            light: true,
        },
        Theme::Mono => Base {
            card: hsl(0.0, 0.0, 0.00, 1.0),
            tile: hsl(0.0, 0.0, 0.10, 1.0),
            text: hsl(0.0, 0.0, 1.00, 1.0),
            label: hsl(0.0, 0.0, 0.62, 1.0),
            light: false,
        },
    }
}

/// The accent's colour. `Blue` is the switcher's original selection colour.
fn accent_colour(accent: Accent) -> Hsla {
    match accent {
        Accent::Blue => hsl(0.58, 0.75, 0.56, 1.0),
        Accent::Purple => hsl(0.75, 0.70, 0.60, 1.0),
        Accent::Pink => hsl(0.92, 0.75, 0.60, 1.0),
        Accent::Red => hsl(0.0, 0.75, 0.56, 1.0),
        Accent::Orange => hsl(0.07, 0.85, 0.56, 1.0),
        Accent::Yellow => hsl(0.13, 0.90, 0.55, 1.0),
        Accent::Green => hsl(0.36, 0.60, 0.46, 1.0),
        Accent::Teal => hsl(0.50, 0.70, 0.45, 1.0),
        Accent::Graphite => hsl(0.0, 0.0, 0.60, 1.0),
        Accent::Custom(rgb) => custom(rgb),
    }
}

fn custom(rgb: Rgb) -> Hsla {
    let channel = |value: u8| f32::from(value) / 255.0;
    Hsla::from(Rgba {
        r: channel(rgb.r),
        g: channel(rgb.g),
        b: channel(rgb.b),
        a: 1.0,
    })
}

/// The alpha of the card: an opaque card keeps the original 0.96, and the
/// other materials use the chosen opacity.
fn card_alpha(appearance: &Appearance) -> f32 {
    match appearance.material {
        Material::Solid => 0.96,
        Material::Translucent | Material::Frosted => f32::from(appearance.opacity) / 100.0,
    }
}

/// The corner multiplier.
const fn radius_scale(corners: Corners) -> f32 {
    match corners {
        Corners::Sharp => 0.0,
        Corners::Soft => 1.0,
        Corners::Round => 1.5,
    }
}

/// The action tile's fill, the same in every theme.
const ACTION: Hsla = hsl(150.0 / 360.0, 0.10, 0.19, 1.0);
/// Red of a bar at its limit, and of a badge.
const ALERT: Hsla = hsl(0.0, 0.78, 0.52, 1.0);
/// Amber-orange fallback for alert bars when the chosen accent is itself red.
const ALERT_ON_RED: Hsla = hsl(0.09, 0.90, 0.55, 1.0);

/// Whether `colour` sits close enough to pure red that `ALERT` would blend into it.
fn is_red(colour: Hsla) -> bool {
    colour.s >= 0.4 && colour.l > 0.15 && colour.l < 0.85 && (colour.h <= 0.05 || colour.h >= 0.95)
}

impl Palette {
    /// The palette `appearance` gives. The default appearance gives the colours
    /// the switcher has always used.
    #[must_use]
    pub fn of(appearance: &Appearance) -> Self {
        let base = base(appearance.theme);
        let shift = if base.light { -0.07 } else { 0.07 };
        let mut card = base.card;
        card.a = card_alpha(appearance);
        let tile = base.tile;
        let text = base.text;
        let accent = accent_colour(appearance.accent);
        let alert = if is_red(accent) { ALERT_ON_RED } else { ALERT };
        let outline = if base.light {
            hsl(0.0, 0.0, 0.0, 0.08)
        } else {
            hsl(0.0, 0.0, 1.0, 0.08)
        };
        Self {
            card,
            border: outline,
            tile,
            tile_selected: hsl(tile.h, tile.s, tile.l + shift, 1.0),
            action: ACTION,
            accent,
            label: base.label,
            text,
            glyph: text,
            alert,
            radius_scale: radius_scale(appearance.corners),
            tile_style: appearance.tiles,
            tile_pad: openlogi_core::switcher_layout::Metrics::of(appearance.density).tile_pad
                as f32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The WCAG 2.x contrast ratio of two colours.
    fn contrast(a: Hsla, b: Hsla) -> f32 {
        fn luminance(colour: Hsla) -> f32 {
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
        let (la, lb) = (luminance(a), luminance(b));
        let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    fn opaque(mut colour: Hsla) -> Hsla {
        colour.a = 1.0;
        colour
    }

    #[test]
    fn the_default_appearance_keeps_the_original_colours() {
        let palette = Palette::of(&Appearance::default());
        assert_eq!(palette.card, hsl(0.0, 0.0, 0.11, 0.96));
        assert_eq!(palette.border, hsl(0.0, 0.0, 1.0, 0.08));
        assert_eq!(palette.tile, hsl(0.0, 0.0, 0.20, 1.0));
        assert_eq!(palette.tile_selected, hsl(0.0, 0.0, 0.27, 1.0));
        assert_eq!(palette.action, ACTION);
        assert_eq!(palette.accent, hsl(0.58, 0.75, 0.56, 1.0));
        assert_eq!(palette.label, hsl(0.0, 0.0, 0.62, 1.0));
        assert_eq!(palette.text, hsl(0.0, 0.0, 0.92, 1.0));
        assert_eq!(palette.glyph, hsl(0.0, 0.0, 0.92, 1.0));
        assert_eq!(palette.alert, ALERT);
        assert!((palette.radius_scale - 1.0).abs() < f32::EPSILON);
        assert_eq!(palette.tile_style, TileStyle::Filled);
    }

    #[test]
    fn every_theme_keeps_text_readable_on_tiles_and_card() {
        let themes = [
            Theme::Graphite,
            Theme::Midnight,
            Theme::Slate,
            Theme::Paper,
            Theme::Mono,
        ];
        for theme in themes {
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
                contrast(opaque(palette.label), card) >= 4.5,
                "{theme:?}: label on card"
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
