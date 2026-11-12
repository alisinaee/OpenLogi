//! Every colour the switcher card draws, derived from an [`Appearance`]. The one
//! owner of switcher colours: nothing else in the workspace holds one.

use gpui::{Hsla, Rgba};
use openlogi_core::switcher_layout::{
    Accent, Appearance, Corners, Material, Rgb, Theme, TileLook, TileStyle, logical_px,
};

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
    /// Amber of a bar that is nearing its limit.
    pub warning: Hsla,
    /// The Close button's disc, at rest, on hover and while pressed.
    pub control: Hsla,
    /// See [`control`](Self::control).
    pub control_hover: Hsla,
    /// See [`control`](Self::control).
    pub control_pressed: Hsla,
    /// The Close button's glyph.
    pub control_icon: Hsla,
    /// The glyph a badge or a control draws on its fill.
    pub on_fill: Hsla,
    /// A widget's faint fill and its outline.
    pub widget_fill: Hsla,
    /// See [`widget_fill`](Self::widget_fill).
    pub widget_outline: Hsla,
    /// The 1 px light line along a filled tile's top inside edge.
    pub tile_highlight: Hsla,
    /// The soft drop shadow under a filled tile.
    pub tile_shadow: Hsla,
    /// A selected page tab's fill, and an unselected one's.
    pub tab_current: Hsla,
    /// See [`tab_current`](Self::tab_current).
    pub tab_fill: Hsla,
    /// The pill behind text drawn straight on the card (unselected tab names,
    /// row titles). Present only when the card is see-through enough, below
    /// [`PILL_BELOW`], that the label colours alone would not read.
    pub pill: Option<Hsla>,
    /// The colour of text on [`pill`](Self::pill), picked for contrast against it.
    pub pill_text: Hsla,
    /// The dimming behind a full-screen card.
    pub backdrop: Hsla,
    /// A selected widget's fill.
    pub widget_selected: Hsla,
    /// How round the card's corners are, relative to the default corners.
    pub radius_scale: f32,
    /// The corner style the user picked, which tile radii follow.
    pub corners: Corners,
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
            label: hsl(0.58, 0.05, 0.68, 1.0),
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

/// How a tile's fill is lit by the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileState {
    /// The pointer is elsewhere.
    Rest,
    /// The pointer is over the tile: its fill lightens by 4%.
    Hover,
    /// The button is held on the tile: its fill darkens by 3%.
    Pressed,
}

/// The card's effective opacity below which text drawn straight on it gets a pill.
pub const PILL_BELOW: f32 = 0.7;
/// The alpha of that pill, the least that keeps its text readable over a
/// see-through card.
const PILL_ALPHA: f32 = 0.6;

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

/// `colour` with its alpha taken as 1, so a comparison ignores transparency.
fn opaque(mut colour: Hsla) -> Hsla {
    colour.a = 1.0;
    colour
}

/// `top` painted over `bottom`, as an opaque colour.
fn over(top: Hsla, bottom: Hsla) -> Hsla {
    let (t, b) = (top.to_rgb(), opaque(bottom).to_rgb());
    let mix = |t: f32, b: f32| t * top.a + b * (1.0 - top.a);
    gpui::Rgba {
        r: mix(t.r, b.r),
        g: mix(t.g, b.g),
        b: mix(t.b, b.b),
        a: 1.0,
    }
    .into()
}

/// The action tile's fill, the same in every theme.
const ACTION: Hsla = hsl(150.0 / 360.0, 0.10, 0.19, 1.0);
/// Red of a bar at its limit, and of a badge.
const ALERT: Hsla = hsl(0.0, 0.78, 0.52, 1.0);
const WARNING: Hsla = hsl(38.0 / 360.0, 0.92, 0.52, 1.0);

impl Palette {
    /// `colour` moved `amount` of lightness toward the theme's lit side: lighter
    /// on a dark theme, darker on a light one, so a shift shows on both.
    #[must_use]
    pub fn shifted(&self, colour: Hsla, amount: f32) -> Hsla {
        let lift = if self.card.l > 0.5 { -1.0 } else { 1.0 };
        Hsla {
            l: (colour.l + lift * amount).clamp(0.0, 1.0),
            ..colour
        }
    }

    /// The fill of a tile whose base is `base`, in `state`. A selected tile is
    /// 5% lighter, then the pointer state applies.
    #[must_use]
    pub fn shade(&self, base: Hsla, state: TileState, selected: bool) -> Hsla {
        let lit = if selected {
            self.shifted(base, 0.05)
        } else {
            base
        };
        match state {
            TileState::Rest => lit,
            TileState::Hover => self.shifted(lit, 0.04),
            TileState::Pressed => self.shifted(lit, -0.03),
        }
    }

    /// The 1 px border of a filled tile whose fill is `fill`: 6% lighter.
    #[must_use]
    pub fn tile_edge(&self, fill: Hsla) -> Hsla {
        self.shifted(fill, 0.06)
    }

    /// The colour of an unselected tab name or row title: the pill's text when a
    /// pill is drawn behind it, otherwise the label colour.
    #[must_use]
    pub fn card_text(&self) -> Hsla {
        self.pill.map_or(self.label, |_| self.pill_text)
    }

    /// The glow round a selected tile: the accent at 35%.
    #[must_use]
    pub const fn glow(&self) -> Hsla {
        Hsla {
            a: 0.35,
            ..self.accent
        }
    }

    /// This palette with one tile's own look over it: a tint takes the fill's
    /// hue and the selection ring's colour, keeping each part's lightness and
    /// saturation; a style replaces the switcher's tile style.
    #[must_use]
    pub fn with_tile_look(&self, look: &TileLook) -> Self {
        let mut tinted = *self;
        if let Some(tint) = look.tint {
            let colour = accent_colour(tint);
            tinted.tile = Hsla {
                h: colour.h,
                ..self.tile
            };
            tinted.tile_selected = Hsla {
                h: colour.h,
                ..self.tile_selected
            };
            tinted.accent = colour;
        }
        if let Some(style) = look.style {
            tinted.tile_style = style;
        }
        tinted
    }

    /// The palette `appearance` gives. The default appearance gives the colours
    /// the switcher has always used.
    #[must_use]
    pub fn of(appearance: &Appearance) -> Self {
        let base = base(appearance.theme);
        let shift = if base.light { -0.05 } else { 0.05 };
        let mut card = base.card;
        card.a = card_alpha(appearance);
        let tile = base.tile;
        let text = base.text;
        let pill = (card.a < PILL_BELOW).then(|| Hsla {
            a: PILL_ALPHA,
            ..tile
        });
        let pill_text = pill.map_or(text, |pill| {
            let backdrop = over(pill, card);
            if contrast(opaque(text), backdrop) >= contrast(opaque(base.label), backdrop) {
                text
            } else {
                base.label
            }
        });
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
            accent: accent_colour(appearance.accent),
            label: base.label,
            text,
            // An action tile is dark in every theme, so its glyph is light.
            glyph: if base.light {
                hsl(0.0, 0.0, 1.0, 1.0)
            } else {
                text
            },
            alert: ALERT,
            warning: WARNING,
            control: if base.light {
                hsl(0.0, 0.0, 0.0, 0.12)
            } else {
                hsl(0.0, 0.0, 0.0, 0.35)
            },
            control_hover: if base.light {
                hsl(0.0, 0.0, 0.0, 0.20)
            } else {
                hsl(0.0, 0.0, 0.0, 0.5)
            },
            control_pressed: if base.light {
                hsl(0.0, 0.0, 0.0, 0.30)
            } else {
                hsl(0.0, 0.0, 0.0, 0.65)
            },
            control_icon: if base.light {
                hsl(0.0, 0.0, 0.12, 1.0)
            } else {
                hsl(0.0, 0.0, 1.0, 1.0)
            },
            on_fill: hsl(0.0, 0.0, 1.0, 1.0),
            widget_fill: hsl(0.0, 0.0, 1.0, 0.03),
            widget_outline: hsl(0.0, 0.0, 1.0, 0.08),
            tile_highlight: hsl(0.0, 0.0, 1.0, 0.06),
            tile_shadow: hsl(0.0, 0.0, 0.0, 0.22),
            tab_current: hsl(0.0, 0.0, 1.0, 0.16),
            tab_fill: hsl(0.0, 0.0, 1.0, 0.06),
            pill,
            pill_text,
            backdrop: hsl(0.0, 0.0, 0.0, 0.45),
            widget_selected: hsl(0.0, 0.0, 1.0, 0.08),
            radius_scale: radius_scale(appearance.corners),
            corners: appearance.corners,
            tile_style: appearance.tiles,
            tile_pad: logical_px(
                openlogi_core::switcher_layout::Metrics::of(appearance.density).tile_pad,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_appearance_keeps_the_original_colours() {
        let palette = Palette::of(&Appearance::default());
        assert_eq!(palette.card, hsl(0.0, 0.0, 0.11, 0.96));
        assert_eq!(palette.border, hsl(0.0, 0.0, 1.0, 0.08));
        assert_eq!(palette.tile, hsl(0.0, 0.0, 0.20, 1.0));
        assert_eq!(palette.tile_selected, hsl(0.0, 0.0, 0.25, 1.0));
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
            let checks = [
                (
                    opaque(palette.text),
                    opaque(palette.tile_selected),
                    "text on selected tile",
                ),
                (
                    opaque(palette.text),
                    opaque(palette.shade(palette.tile, TileState::Hover, false)),
                    "text on hovered tile",
                ),
                (
                    opaque(palette.text),
                    opaque(palette.shade(palette.tile, TileState::Pressed, false)),
                    "text on pressed tile",
                ),
                (
                    opaque(palette.glyph),
                    opaque(palette.shade(palette.action, TileState::Hover, false)),
                    "glyph on hovered action tile",
                ),
                (
                    opaque(palette.glyph),
                    opaque(palette.action),
                    "glyph on action tile",
                ),
                (
                    opaque(palette.label),
                    over(palette.widget_fill, card),
                    "label on widget",
                ),
                (
                    opaque(palette.label),
                    over(palette.widget_selected, card),
                    "label on selected widget",
                ),
                (
                    opaque(palette.label),
                    over(palette.tab_fill, card),
                    "label on tab",
                ),
                (
                    opaque(palette.text),
                    over(palette.tab_current, card),
                    "text on current tab",
                ),
                (
                    opaque(palette.control_icon),
                    over(palette.control, card),
                    "close glyph on its disc",
                ),
            ];
            let failing: Vec<String> = checks
                .into_iter()
                .filter(|(fore, back, _)| contrast(*fore, *back) < 4.5)
                .map(|(fore, back, what)| format!("{what}: {:.2}", contrast(fore, back)))
                .collect();
            assert!(failing.is_empty(), "{theme:?}: {failing:?}");
        }
    }

    #[test]
    fn see_through_cards_put_a_pill_behind_unselected_card_text() {
        for theme in [
            Theme::Graphite,
            Theme::Midnight,
            Theme::Slate,
            Theme::Paper,
            Theme::Mono,
        ] {
            for material in [Material::Translucent, Material::Frosted] {
                for opacity in [20_u8, 50, 100] {
                    let appearance = Appearance {
                        theme,
                        material,
                        opacity,
                        ..Appearance::default()
                    };
                    let palette = Palette::of(&appearance);
                    let context = format!("{theme:?} {material:?} opacity {opacity}");
                    let text = palette.card_text();
                    let card = opaque(palette.card);
                    if let Some(pill) = palette.pill {
                        assert!(palette.card.a < PILL_BELOW, "{context}: pill on a dense card");
                        assert!(pill.a >= 0.6, "{context}: pill alpha {}", pill.a);
                        let ratio = contrast(opaque(text), over(pill, card));
                        assert!(ratio >= 4.5, "{context}: card text on pill {ratio:.2}");
                    } else {
                        assert!(
                            palette.card.a >= PILL_BELOW,
                            "{context}: no pill on a see-through card"
                        );
                        let ratio = contrast(opaque(text), card);
                        assert!(ratio >= 4.5, "{context}: card text on card {ratio:.2}");
                    }
                }
            }
        }
    }

    #[test]
    fn an_opaque_card_draws_no_pill_and_keeps_the_label_colour() {
        let palette = Palette::of(&Appearance::default());
        assert!(palette.pill.is_none());
        assert_eq!(palette.card_text(), palette.label);
    }

    #[test]
    fn a_tinted_tile_keeps_its_label_readable_in_every_theme_and_accent() {
        let accents = [
            Accent::Blue,
            Accent::Purple,
            Accent::Pink,
            Accent::Red,
            Accent::Orange,
            Accent::Yellow,
        ];
        for theme in [
            Theme::Graphite,
            Theme::Midnight,
            Theme::Slate,
            Theme::Paper,
            Theme::Mono,
        ] {
            for tint in accents {
                let appearance = Appearance {
                    theme,
                    ..Appearance::default()
                };
                let look = TileLook {
                    tint: Some(tint),
                    style: None,
                };
                let tinted = Palette::of(&appearance).with_tile_look(&look);
                let text = contrast(opaque(tinted.text), opaque(tinted.tile));
                assert!(
                    text >= 4.5,
                    "{theme:?} {tint:?}: label on a tinted tile {text:.2}"
                );
            }
        }
    }

    #[test]
    fn a_tile_look_inherits_what_it_does_not_set() {
        let base = Palette::of(&Appearance::default());
        assert_eq!(base.with_tile_look(&TileLook::default()), base);
        let styled = base.with_tile_look(&TileLook {
            tint: None,
            style: Some(TileStyle::Bare),
        });
        assert_eq!(styled.tile, base.tile, "no tint keeps the fill");
        assert_eq!(styled.tile_style, TileStyle::Bare);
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
}
