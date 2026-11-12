//! Live tiles: what a widget measures and what it shows right now.

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// A live tile: what it measures or shows.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Widget {
    /// The time, with the date under it.
    Clock(ClockStyle),
    /// Processor load, in percent.
    Cpu,
    /// Memory in use, in percent.
    Memory,
    /// Free space on the startup disk.
    Storage,
    /// Download and upload speed.
    Network,
    /// Battery of the first connected Logitech device that reports one.
    DeviceBattery,
    /// The track playing in Spotify or Music. Choosing it toggles play and pause.
    NowPlaying,
    /// The current keyboard input source. Choosing it selects the next one.
    KeyboardLayout,
    /// The output of the user's own command.
    Script(ScriptWidget),
}

impl Widget {
    /// The size in cells a widget tile is placed at from the designer: 1×1.
    /// Widgets never push other tiles; the user resizes one afterwards.
    #[must_use]
    pub const fn default_span(&self) -> (u8, u8) {
        (1, 1)
    }

    /// How often a showing canvas refreshes this widget. The one owner of
    /// refresh rates.
    #[must_use]
    pub fn interval(&self) -> Duration {
        match self {
            Self::Clock(_) => Duration::from_secs(1),
            Self::Cpu | Self::Memory | Self::Network | Self::NowPlaying | Self::KeyboardLayout => {
                Duration::from_secs(2)
            }
            Self::Storage => Duration::from_secs(60),
            Self::DeviceBattery => Duration::from_secs(30),
            Self::Script(script) => Duration::from_secs(u64::from(script.every_s)),
        }
    }
}

/// 24-hour or 12-hour clock.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ClockStyle {
    /// `14:05`.
    #[default]
    H24,
    /// `2:05 PM`.
    H12,
}

/// A command whose output a tile shows.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ScriptWidget {
    /// Run with `/bin/sh -c`. Line 1 of its output is the value, line 2 the detail.
    pub command: String,
    /// Seconds between runs while the overlay is open, `2..=3600`.
    pub every_s: u16,
    /// Title drawn on the tile, at most `MAX_NAME_CHARS` characters.
    pub title: String,
    /// Command run when the tile is chosen. Empty for none.
    /// Never skipped on serialize: a `Widget` is a key of the bincode IPC's
    /// `readings` map, so its fields must always be encoded.
    #[serde(default)]
    pub on_choose: String,
}

/// What a widget shows right now.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reading {
    /// The main value, short: "14:05", "37%", "212 GB".
    pub primary: String,
    /// A second line: the date, "of 500 GB", the artist. May be empty.
    pub secondary: String,
    /// A 0..=100 level for the bar, when the value is a share.
    pub percent: Option<u8>,
    /// Whether the value can be trusted.
    pub freshness: Freshness,
}

/// How good a reading is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Freshness {
    /// Not measured yet.
    #[default]
    Waiting,
    /// Measured within the widget's interval.
    Fresh,
    /// This system or this moment has no value (no player running, not macOS).
    Unavailable,
}

impl Reading {
    /// A reading with no value for this system or moment.
    #[must_use]
    pub fn unavailable() -> Self {
        Self {
            freshness: Freshness::Unavailable,
            ..Self::default()
        }
    }
}

/// A widget tile in a view, with what it shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetView {
    /// Which widget.
    pub widget: Widget,
    /// What it shows now.
    pub reading: Reading,
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn each_widget_refreshes_at_its_own_rate() {
        assert_eq!(Widget::Clock(ClockStyle::H24).interval(), Duration::from_secs(1));
        assert_eq!(Widget::Cpu.interval(), Duration::from_secs(2));
        assert_eq!(Widget::Memory.interval(), Duration::from_secs(2));
        assert_eq!(Widget::Storage.interval(), Duration::from_secs(60));
        assert_eq!(Widget::DeviceBattery.interval(), Duration::from_secs(30));
    }

    #[test]
    fn a_script_widget_refreshes_at_its_own_interval() {
        let script = Widget::Script(ScriptWidget {
            command: "date".to_owned(),
            every_s: 17,
            title: "Date".to_owned(),
            on_choose: String::new(),
        });
        assert_eq!(script.interval(), Duration::from_secs(17));
    }

    #[test]
    fn every_widget_takes_one_cell() {
        assert_eq!(Widget::NowPlaying.default_span(), (1, 1));
        assert_eq!(Widget::Storage.default_span(), (1, 1));
    }

    #[test]
    fn an_unavailable_reading_has_no_value() {
        let reading = Reading::unavailable();
        assert_eq!(reading.freshness, Freshness::Unavailable);
        assert!(reading.primary.is_empty());
        assert_eq!(reading.percent, None);
    }
}
