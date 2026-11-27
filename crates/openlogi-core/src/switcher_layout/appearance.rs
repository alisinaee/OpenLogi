//! How the switcher looks: the theme, the accent, what is behind the tiles and
//! the shape and density of the card. Pure data; the palette that turns it into
//! colours is owned by `openlogi-ui`.

use serde::{Deserialize, Serialize};

/// Lowest card opacity, in percent, that still reads as a card.
pub const MIN_OPACITY: u8 = 20;
/// Default card opacity in percent for translucent, frosted, and liquid glass materials.
pub const DEFAULT_OPACITY: u8 = 80;
/// The opacity of a solid card.
pub const MAX_OPACITY: u8 = 100;

const fn default_opacity() -> u8 {
    DEFAULT_OPACITY
}

/// How the overlay looks. Stored once for the whole switcher.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Appearance {
    /// The base colours.
    pub theme: Theme,
    /// The accent: selection, running dot, level bars.
    pub accent: Accent,
    /// What is behind the tiles.
    pub material: Material,
    /// Card opacity in percent, `MIN_OPACITY..=MAX_OPACITY`. Used by
    /// `Translucent`, `Frosted`, and `LiquidGlass`.
    #[serde(default = "default_opacity")]
    pub opacity: u8,
    /// Corner roundness.
    pub corners: Corners,
    /// How tiles are drawn.
    pub tiles: TileStyle,
    /// Space around and between things.
    pub density: Density,
    /// How app tiles visually communicate running/minimized/closed state.
    pub status_style: StatusStyle,
    /// Colours assigned to each app lifecycle status.
    pub status_colors: StatusColors,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: Theme::default(),
            accent: Accent::default(),
            material: Material::default(),
            opacity: DEFAULT_OPACITY,
            corners: Corners::default(),
            tiles: TileStyle::default(),
            density: Density::default(),
            status_style: StatusStyle::default(),
            status_colors: StatusColors::default(),
        }
    }
}

impl Appearance {
    /// Check the values a config file can set.
    ///
    /// # Errors
    ///
    /// Fails when `opacity` is outside `MIN_OPACITY..=MAX_OPACITY`.
    pub fn validate(&self) -> Result<(), AppearanceError> {
        if (MIN_OPACITY..=MAX_OPACITY).contains(&self.opacity) {
            Ok(())
        } else {
            Err(AppearanceError::Opacity)
        }
    }

    /// Whether this is the default, so the setting is left out of the file.
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// A value the appearance rules refuse.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AppearanceError {
    /// The opacity is outside `MIN_OPACITY..=MAX_OPACITY`.
    #[error("opacity must be between {MIN_OPACITY} and {MAX_OPACITY} percent")]
    Opacity,
}

/// The base colours of the card.
///
/// Append-only: crosses the IPC wire inside `CanvasView`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    /// The dark grey the switcher has always used.
    #[default]
    Graphite,
    /// A deep blue-black.
    Midnight,
    /// A cool, muted grey-blue.
    Slate,
    /// A light card with dark text.
    Paper,
    /// Pure black and white.
    Mono,
    /// Deep cosmic violet-charcoal.
    Aurora,
    /// Arctic frosted slate-blue.
    Nord,
    /// Warm dark umber.
    Espresso,
    /// Soft frosted cool alabaster light card.
    Mist,
}

impl Theme {
    /// Every theme, in picker order.
    pub const ALL: [Self; 9] = [
        Self::Graphite,
        Self::Midnight,
        Self::Slate,
        Self::Aurora,
        Self::Nord,
        Self::Espresso,
        Self::Mono,
        Self::Paper,
        Self::Mist,
    ];
}

/// The accent colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Accent {
    /// The blue the switcher has always used.
    #[default]
    Blue,
    /// Purple.
    Purple,
    /// Pink.
    Pink,
    /// Red.
    Red,
    /// Orange.
    Orange,
    /// Yellow.
    Yellow,
    /// Green.
    Green,
    /// Teal.
    Teal,
    /// Grey.
    Graphite,
    /// A colour the user picked.
    Custom(Rgb),
}

/// An sRGB colour, one byte per channel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgb {
    /// Red, `0..=255`.
    pub r: u8,
    /// Green, `0..=255`.
    pub g: u8,
    /// Blue, `0..=255`.
    pub b: u8,
}

impl Rgb {
    /// Parse a 6-digit hex colour string (`"#RRGGBB"` or `"RRGGBB"`), ignoring
    /// surrounding whitespace and case.
    #[must_use]
    pub fn from_hex(text: &str) -> Option<Self> {
        let trimmed = text.trim();
        let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
        if hex.len() != 6 || !hex.is_ascii() {
            return None;
        }
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        Some(Self { r, g, b })
    }

    /// Format as an uppercase `"#RRGGBB"` string.
    #[must_use]
    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
}

/// What is behind the tiles.
///
/// Append-only: crosses the IPC wire inside `CanvasView`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Material {
    /// An opaque card.
    #[default]
    Solid,
    /// A card that lets the desktop through, at the chosen opacity.
    Translucent,
    /// A translucent card over a blurred desktop, where the platform blurs.
    Frosted,
    /// Apple Liquid Glass material (`NSGlassEffectView` on macOS 26+, frosted
    /// refraction elsewhere) with luminous specular edges and translucent depth.
    LiquidGlass,
}

impl Material {
    /// Every material, in picker order.
    pub const ALL: [Self; 4] = [
        Self::Solid,
        Self::Translucent,
        Self::Frosted,
        Self::LiquidGlass,
    ];
}

/// A custom colour fill applied to an individual tile.
///
/// Append-only: crosses the IPC wire inside `CanvasView`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TileTint {
    /// One solid colour.
    Solid(Rgb),
    /// A two-stop linear gradient, `angle` in degrees (`0..=360`).
    Gradient {
        /// Starting stop colour.
        from: Rgb,
        /// Ending stop colour.
        to: Rgb,
        /// Gradient angle in degrees (`0` = top, `90` = right, `135` = diagonal).
        angle: u16,
    },
    /// Automatically extract the colour palette from the tile's app icon.
    Icon,
}

impl TileTint {
    /// Curated two-stop gradient presets offered in the Tile Inspector.
    pub const PRESETS: [(&'static str, Self); 8] = [
        (
            "ocean",
            Self::Gradient {
                from: Rgb {
                    r: 14,
                    g: 165,
                    b: 233,
                },
                to: Rgb {
                    r: 37,
                    g: 99,
                    b: 235,
                },
                angle: 135,
            },
        ),
        (
            "aurora",
            Self::Gradient {
                from: Rgb {
                    r: 139,
                    g: 92,
                    b: 246,
                },
                to: Rgb {
                    r: 236,
                    g: 72,
                    b: 153,
                },
                angle: 135,
            },
        ),
        (
            "sunset",
            Self::Gradient {
                from: Rgb {
                    r: 249,
                    g: 115,
                    b: 22,
                },
                to: Rgb {
                    r: 225,
                    g: 29,
                    b: 72,
                },
                angle: 135,
            },
        ),
        (
            "emerald",
            Self::Gradient {
                from: Rgb {
                    r: 16,
                    g: 185,
                    b: 129,
                },
                to: Rgb {
                    r: 13,
                    g: 148,
                    b: 136,
                },
                angle: 135,
            },
        ),
        (
            "amber",
            Self::Gradient {
                from: Rgb {
                    r: 245,
                    g: 158,
                    b: 11,
                },
                to: Rgb {
                    r: 234,
                    g: 88,
                    b: 12,
                },
                angle: 135,
            },
        ),
        (
            "indigo",
            Self::Gradient {
                from: Rgb {
                    r: 99,
                    g: 102,
                    b: 241,
                },
                to: Rgb {
                    r: 67,
                    g: 56,
                    b: 202,
                },
                angle: 135,
            },
        ),
        (
            "berry",
            Self::Gradient {
                from: Rgb {
                    r: 244,
                    g: 63,
                    b: 94,
                },
                to: Rgb {
                    r: 147,
                    g: 51,
                    b: 234,
                },
                angle: 135,
            },
        ),
        (
            "midnight",
            Self::Gradient {
                from: Rgb {
                    r: 51,
                    g: 65,
                    b: 85,
                },
                to: Rgb {
                    r: 15,
                    g: 23,
                    b: 42,
                },
                angle: 135,
            },
        ),
    ];
}

/// Runtime lifecycle state of an application shown on a switcher tile.
///
/// Append-only: crosses the IPC wire inside `CanvasView`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppStatus {
    /// Frontmost focused application right now.
    Active,
    /// Running with at least one visible on-screen window.
    Open,
    /// Running, but every window is minimized or the app is hidden.
    Minimized,
    /// Fully closed (not running).
    #[default]
    Closed,
    /// Running with no window left open.
    Windowless,
}

/// How app tiles visually distinguish Active, Open, Minimized, and Closed apps.
///
/// Append-only: crosses the IPC wire inside `CanvasView`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatusStyle {
    /// Quiet Dock-style pill / indicator dot with subtle dim on closed apps.
    #[default]
    Subtle,
    /// Colour-coded tile surface wash + matching indicator dot per status.
    Tinted,
    /// Crisp colour-coded border + status dot while keeping the tile fill neutral.
    Bordered,
}

impl StatusStyle {
    /// Every app-status style, in picker order.
    pub const ALL: [Self; 3] = [Self::Subtle, Self::Tinted, Self::Bordered];
}

/// Custom colours assigned to each [`AppStatus`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StatusColors {
    /// Frontmost active application.
    pub active: Rgb,
    /// Running application with visible window(s).
    pub open: Rgb,
    /// Running application whose windows are minimized or hidden.
    pub minimized: Rgb,
    /// Running application with no window left open.
    pub windowless: Rgb,
    /// Fully closed application.
    pub closed: Rgb,
}

impl Default for StatusColors {
    fn default() -> Self {
        Self {
            active: Rgb {
                r: 59,
                g: 130,
                b: 246,
            },
            open: Rgb {
                r: 16,
                g: 185,
                b: 129,
            },
            minimized: Rgb {
                r: 245,
                g: 158,
                b: 11,
            },
            windowless: Rgb {
                r: 168,
                g: 85,
                b: 247,
            },
            closed: Rgb {
                r: 100,
                g: 116,
                b: 139,
            },
        }
    }
}

impl StatusColors {
    /// The configured RGB colour for `status`.
    #[must_use]
    pub const fn for_status(&self, status: AppStatus) -> Rgb {
        match status {
            AppStatus::Active => self.active,
            AppStatus::Open => self.open,
            AppStatus::Minimized => self.minimized,
            AppStatus::Closed => self.closed,
            AppStatus::Windowless => self.windowless,
        }
    }
}

/// How round the card's corners are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Corners {
    /// Square corners.
    Sharp,
    /// The corners the switcher has always had.
    #[default]
    Soft,
    /// Very round corners.
    Round,
}

/// How a tile is drawn.
///
/// Append-only: crosses the IPC wire inside `CanvasView`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TileStyle {
    /// A filled tile.
    #[default]
    Filled,
    /// A tile with only an outline.
    Outlined,
    /// Icon and label only, no tile surface.
    Bare,
    /// Translucent layered glass tile with subtle specular edge.
    Glass,
    /// Adaptive tile surface, border, and glow tinted from each app's icon colours.
    Icon,
}

impl TileStyle {
    /// Every tile style, in picker order.
    pub const ALL: [Self; 5] = [
        Self::Filled,
        Self::Glass,
        Self::Icon,
        Self::Outlined,
        Self::Bare,
    ];
}

/// Space around and between things.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Density {
    /// Tight.
    Compact,
    /// The spacing the switcher has always used.
    #[default]
    Regular,
    /// Airy.
    Roomy,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_is_the_look_the_switcher_has_always_had() {
        let default = Appearance::default();
        assert_eq!(default.theme, Theme::Graphite);
        assert_eq!(default.accent, Accent::Blue);
        assert_eq!(default.material, Material::Solid);
        assert_eq!(default.corners, Corners::Soft);
        assert_eq!(default.tiles, TileStyle::Filled);
        assert_eq!(default.density, Density::Regular);
        assert!(default.is_default());
    }

    #[test]
    fn opacity_is_checked_at_both_ends() {
        let mut appearance = Appearance {
            opacity: MIN_OPACITY,
            ..Appearance::default()
        };
        assert_eq!(appearance.validate(), Ok(()));
        appearance.opacity = MAX_OPACITY;
        assert_eq!(appearance.validate(), Ok(()));
        appearance.opacity = MIN_OPACITY - 1;
        assert_eq!(appearance.validate(), Err(AppearanceError::Opacity));
        appearance.opacity = MAX_OPACITY + 1;
        assert_eq!(appearance.validate(), Err(AppearanceError::Opacity));
    }

    #[test]
    fn a_custom_accent_round_trips_through_toml() {
        let appearance = Appearance {
            accent: Accent::Custom(Rgb {
                r: 12,
                g: 200,
                b: 99,
            }),
            ..Appearance::default()
        };
        let text = toml::to_string(&appearance).expect("serialises");
        let back: Appearance = toml::from_str(&text).expect("parses back");
        assert_eq!(back, appearance);
    }

    #[test]
    fn unknown_keys_are_refused() {
        let parsed: Result<Appearance, _> = toml::from_str("bogus = 1");
        parsed.unwrap_err();
    }

    #[test]
    fn hex_colours_round_trip_and_reject_invalid_input() {
        let rgb = Rgb::from_hex("#3b82f6").expect("valid hex");
        assert_eq!(
            rgb,
            Rgb {
                r: 0x3b,
                g: 0x82,
                b: 0xf6
            }
        );
        assert_eq!(rgb.to_hex(), "#3B82F6");
        assert_eq!(
            Rgb::from_hex("  ff00aa "),
            Some(Rgb {
                r: 0xff,
                g: 0x00,
                b: 0xaa
            })
        );
        assert_eq!(Rgb::from_hex("#123"), None);
        assert_eq!(Rgb::from_hex("#GGGGGG"), None);
    }
}
