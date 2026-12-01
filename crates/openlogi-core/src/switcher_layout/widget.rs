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
    /// The Persian date, the month, and Iran's official holidays.
    PersianCalendar,
    /// The networks and VPNs connected now.
    Connections,
    /// One network. Choosing it with a click turns it on or off.
    NetworkSwitch(NetworkTarget),
    /// Bytes moved over the physical networks today.
    DataUsage,
    /// How much of an AI tool's allowance is used.
    AiUsage(AiTool),
    /// Whether the computer is kept awake. Choosing it toggles that.
    KeepAwake,
    /// The sound volume. Choosing it mutes or unmutes.
    Volume,
    /// The newest clipboard items. Choosing it opens the clipboard panel.
    Clipboard,
    /// Native workspace status and quick-restore tile. Choosing it opens Workspaces.
    Workspace,
}

/// What a [`Widget::NetworkSwitch`] turns on and off.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkTarget {
    /// The Wi-Fi radio.
    Wifi,
    /// The VPN with this name in the system's settings.
    Vpn(String),
}

/// An AI tool whose usage a tile shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiTool {
    /// Claude Code: today's tokens from its local logs, and the limits when
    /// the user has installed `CodexBar`.
    Claude,
    /// Antigravity, from its own `agy` usage report.
    Antigravity,
    /// Codex, when the user has installed `CodexBar`.
    Codex,
}

impl AiTool {
    /// The tool's product name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Antigravity => "Antigravity",
            Self::Codex => "Codex",
        }
    }
}

impl Widget {
    /// Whether clicking the widget on a canvas that stays open does something.
    /// The one owner of that decision.
    #[must_use]
    pub fn is_clickable(&self) -> bool {
        match self {
            Self::NowPlaying
            | Self::KeyboardLayout
            | Self::NetworkSwitch(_)
            | Self::KeepAwake
            | Self::Volume
            | Self::Clipboard
            | Self::Workspace => true,
            Self::Script(script) => !script.on_choose.is_empty(),
            _ => false,
        }
    }

    /// Whether a held pointer may land on the widget. A network switch takes a
    /// deliberate click only, so letting go of a hold never drops a connection.
    #[must_use]
    pub fn is_selectable(&self) -> bool {
        self.is_clickable() && !matches!(self, Self::NetworkSwitch(_))
    }

    /// Whether choosing it leaves the canvas open, as a toggle does.
    #[must_use]
    pub const fn stays_open(&self) -> bool {
        matches!(
            self,
            Self::NowPlaying
                | Self::KeyboardLayout
                | Self::NetworkSwitch(_)
                | Self::KeepAwake
                | Self::Volume
        )
    }

    /// Whether taking a reading starts another program or reads many files.
    #[must_use]
    pub const fn is_slow(&self) -> bool {
        matches!(
            self,
            Self::Script(_)
                | Self::NowPlaying
                | Self::Connections
                | Self::NetworkSwitch(_)
                | Self::AiUsage(_)
                | Self::Volume
        )
    }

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
            Self::Cpu
            | Self::Memory
            | Self::Network
            | Self::NowPlaying
            | Self::KeyboardLayout
            | Self::Clipboard
            | Self::Workspace => Duration::from_secs(2),
            Self::KeepAwake | Self::Volume | Self::NetworkSwitch(_) => Duration::from_secs(3),
            Self::Connections | Self::DataUsage => Duration::from_secs(5),
            Self::Storage | Self::PersianCalendar => Duration::from_secs(60),
            Self::AiUsage(_) => Duration::from_secs(120),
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
    // Always encoded: a skipped field corrupts the positional bincode IPC.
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
    /// Labelled lines a large tile lists: limits, connections.
    pub rows: Vec<ReadingRow>,
    /// The month a calendar tile draws.
    pub month: Option<MonthGrid>,
}

/// One labelled line of a reading.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadingRow {
    /// What the line is.
    pub label: String,
    /// Its value.
    pub value: String,
    /// A 0..=100 level for its bar.
    pub percent: Option<u8>,
}

/// One month as a calendar tile draws it, in weeks that start on Saturday.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonthGrid {
    /// The weekday of day 1, Saturday being 0.
    pub first_weekday: u8,
    /// How many days the month has.
    pub days: u8,
    /// Today's day.
    pub today: u8,
    /// The official holidays, by day.
    pub holidays: Vec<u8>,
}

/// Smallest day text a calendar draws; below it the month is too small to read.
const MIN_TEXT: f32 = 7.0;
/// Largest day text a calendar draws.
const MAX_TEXT: f32 = 15.0;
/// A day cell's width and height, in multiples of its text size.
const CELL_PER_TEXT: f32 = 1.75;
/// The month header's size, in multiples of the day text.
const HEAD_PER_TEXT: f32 = 1.35;
/// Smallest header size a calendar draws.
const HEAD_MIN: f32 = 10.0;
/// Largest header size a calendar draws.
const HEAD_MAX: f32 = 20.0;
/// A text line's height, in multiples of its font size.
const LINE_PER_TEXT: f32 = 1.3;
/// Bisection steps over the text range; ample for f32 precision.
const FIT_STEPS: u32 = 40;

/// How a month calendar fits a body box, in logical px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonthFit {
    /// Side of one day cell.
    pub cell: f32,
    /// Size of the day numerals.
    pub text: f32,
    /// Size of the month header.
    pub head: f32,
    /// Whether the weekday letters row is drawn.
    pub weekdays: bool,
    /// Whether the holiday footer is drawn.
    pub footer: bool,
    /// Whether the box is too small for the grid; only the header is drawn.
    pub compact: bool,
}

/// The header size for a day text size, clamped to the drawable range.
fn head_for(text: f32) -> f32 {
    (text * HEAD_PER_TEXT).clamp(HEAD_MIN, HEAD_MAX)
}

impl MonthGrid {
    /// Weeks the month spans (5 or 6, 4 possible for a 28-day month on Saturday).
    #[must_use]
    pub fn weeks(&self) -> u8 {
        (self.first_weekday % 7)
            .saturating_add(self.days)
            .saturating_add(6)
            / 7
    }

    /// Fits this month into a body box `w`×`h` (logical px), dropping parts until
    /// the day text stays readable.
    #[must_use]
    pub fn fit(&self, w: f32, h: f32, has_footer: bool) -> MonthFit {
        let weeks = f32::from(self.weeks());
        for (weekdays, footer) in [(true, has_footer), (true, false), (false, false)] {
            let rows = weeks + f32::from(u8::from(weekdays));
            let foot = if footer { LINE_PER_TEXT } else { 0.0 };
            // Whether a grid with day text `text` fits the box. Both sides grow with
            // `text`, so the set of fitting sizes is an interval from its minimum up.
            let holds = |text: f32| {
                let cell = text * CELL_PER_TEXT;
                cell * 7.0 <= w && head_for(text) * LINE_PER_TEXT + rows * cell + foot * text <= h
            };
            if !holds(MIN_TEXT) {
                continue;
            }
            let text = if holds(MAX_TEXT) {
                MAX_TEXT
            } else {
                let (mut lo, mut hi) = (MIN_TEXT, MAX_TEXT);
                for _ in 0..FIT_STEPS {
                    let mid = f32::midpoint(lo, hi);
                    if holds(mid) {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                lo
            };
            return MonthFit {
                cell: text * CELL_PER_TEXT,
                text,
                head: head_for(text),
                weekdays,
                footer,
                compact: false,
            };
        }
        MonthFit {
            cell: 0.0,
            text: 0.0,
            head: (h / LINE_PER_TEXT).clamp(0.0, HEAD_MAX),
            weekdays: false,
            footer: false,
            compact: true,
        }
    }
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
        assert_eq!(
            Widget::Clock(ClockStyle::H24).interval(),
            Duration::from_secs(1)
        );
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

    #[test]
    fn the_clipboard_tile_round_trips_through_toml() {
        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct Holder {
            widget: Widget,
        }
        let held = Holder {
            widget: Widget::Clipboard,
        };
        let text = toml::to_string(&held).expect("serializes");
        let back: Holder = toml::from_str(&text).expect("parses");
        assert_eq!(back, held);
        assert!(text.contains("clipboard"));
    }

    #[test]
    fn the_clipboard_tile_is_clickable_and_refreshes() {
        assert!(Widget::Clipboard.is_clickable());
        assert_eq!(Widget::Clipboard.default_span(), (1, 1));
        assert_eq!(Widget::Clipboard.interval(), Duration::from_secs(2));
    }

    fn month(first_weekday: u8, days: u8) -> MonthGrid {
        MonthGrid {
            first_weekday,
            days,
            today: 1,
            holidays: Vec::new(),
        }
    }

    #[test]
    fn a_month_spans_the_weeks_it_touches() {
        assert_eq!(month(0, 28).weeks(), 4);
        assert_eq!(month(6, 31).weeks(), 6);
        assert_eq!(month(0, 30).weeks(), 5);
    }

    #[test]
    fn every_fit_keeps_its_rows_inside_the_box() {
        for w in (80u16..=400).step_by(10) {
            for h in (80u16..=400).step_by(10) {
                let (w, h) = (f32::from(w), f32::from(h));
                for (first, days) in [(6u8, 31u8), (0, 30)] {
                    let grid = month(first, days);
                    for has_footer in [true, false] {
                        let fit = grid.fit(w, h, has_footer);
                        if fit.compact {
                            continue;
                        }
                        let rows = f32::from(grid.weeks()) + f32::from(u8::from(fit.weekdays));
                        let footer = if fit.footer { fit.text * 1.3 } else { 0.0 };
                        assert!(!fit.footer || has_footer, "{w}x{h}: {fit:?}");
                        assert!(fit.cell * 7.0 <= w + 0.01, "{w}x{h}: {fit:?}");
                        assert!(
                            fit.head * 1.3 + rows * fit.cell + footer <= h + 0.01,
                            "{w}x{h}: {fit:?}"
                        );
                        assert!((7.0..=15.0).contains(&fit.text), "{w}x{h}: {fit:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_tiny_box_is_compact() {
        assert!(month(0, 30).fit(60.0, 60.0, true).compact);
    }

    #[test]
    fn a_big_box_keeps_weekdays_and_footer() {
        let fit = month(6, 31).fit(300.0, 300.0, true);
        assert!(!fit.compact);
        assert!(fit.weekdays);
        assert!(fit.footer);
    }
}
