//! How the switcher looks: the theme, the accent, what is behind the tiles and
//! the shape and density of the card. Pure data; the palette that turns it into
//! colours is owned by `openlogi-ui`.

use serde::{Deserialize, Serialize};

/// Lowest card opacity, in percent, that still reads as a card.
pub const MIN_OPACITY: u8 = 20;
/// The opacity of a solid card.
pub const MAX_OPACITY: u8 = 100;

/// How the overlay looks. Stored once for the whole switcher.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Appearance {
    /// The base colours.
    pub theme: Theme,
    /// The accent: selection, running dot, level bars.
    pub accent: Accent,
    /// What is behind the tiles.
    pub material: Material,
    /// Card opacity in percent, `MIN_OPACITY..=MAX_OPACITY`. Used by
    /// `Translucent` and `Frosted`.
    pub opacity: u8,
    /// Corner roundness.
    pub corners: Corners,
    /// How tiles are drawn.
    pub tiles: TileStyle,
    /// Space around and between things.
    pub density: Density,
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

/// What is behind the tiles.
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
        let mut appearance = Appearance::default();
        appearance.opacity = MIN_OPACITY;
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
            accent: Accent::Custom(Rgb { r: 12, g: 200, b: 99 }),
            ..Appearance::default()
        };
        let text = toml::to_string(&appearance).expect("serialises");
        let back: Appearance = toml::from_str(&text).expect("parses back");
        assert_eq!(back, appearance);
    }

    #[test]
    fn unknown_keys_are_refused() {
        let parsed: Result<Appearance, _> = toml::from_str("bogus = 1");
        assert!(parsed.is_err());
    }
}
