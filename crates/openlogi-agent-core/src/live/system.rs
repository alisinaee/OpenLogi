//! The samplers: one reading per widget, taken on the sampler's thread.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use chrono::{Local, NaiveDateTime};
use openlogi_core::clipboard::truncate_graphemes;
use openlogi_core::device::prettify_codename;
use openlogi_core::switcher_layout::{ClockStyle, Freshness, Reading, ReadingRow, Widget};
use sysinfo::{Disks, Networks, System};

use crate::clipboard::ClipboardManager;
use crate::observable::ObservableState;

/// Least time between two CPU refreshes for the load to mean something.
const CPU_SETTLE: Duration = Duration::from_millis(200);
/// Least time between two network samples so the first open still yields a rate.
const NETWORK_SETTLE: Duration = Duration::from_millis(50);
/// Oldest network baseline that still yields a rate; older ones are reseeded.
const NETWORK_STALE: Duration = Duration::from_secs(5);

/// Last cumulative network byte totals and when they were read, shared across
/// switcher showings so reopening the switcher reports a rate immediately.
static LAST_NETWORK: Mutex<Option<(u64, u64, Instant)>> = Mutex::new(None);

/// What the samplers keep between two readings.
pub(super) struct SamplerState {
    observable: Arc<ObservableState>,
    system: System,
    disks: Disks,
    networks: Networks,
    /// When the CPU was last refreshed.
    cpu_refreshed: Instant,
}

impl SamplerState {
    pub(super) fn new(observable: Arc<ObservableState>) -> Self {
        let mut system = System::new();
        system.refresh_cpu_usage();
        let disks = Disks::new_with_refreshed_list();
        let networks = Networks::new_with_refreshed_list();
        // Seeded last, so slow setup above does not age the baseline.
        let mut last = LAST_NETWORK.lock().unwrap_or_else(PoisonError::into_inner);
        if last.is_none_or(|(_, _, taken)| taken.elapsed() > NETWORK_STALE) {
            let (down, up) = network_totals(&networks, |_| true);
            *last = Some((down, up, Instant::now()));
        }
        drop(last);
        Self {
            observable,
            system,
            disks,
            networks,
            cpu_refreshed: Instant::now(),
        }
    }
}

/// Take the reading of `widget` now.
pub(super) fn sample(widget: &Widget, state: &mut SamplerState) -> Reading {
    match widget {
        Widget::Clock(style) => clock_reading(Local::now().naive_local(), *style),
        Widget::Cpu => cpu(state),
        Widget::Memory => memory(state),
        Widget::Storage => storage(state),
        Widget::Network => network(state),
        Widget::DeviceBattery => battery(state),
        Widget::NowPlaying => super::media::sample(),
        Widget::KeyboardLayout => keyboard_layout(),
        Widget::Script(script) => super::script::sample(script),
        Widget::PersianCalendar => persian_calendar(),
        Widget::Connections => super::network::connections(),
        Widget::NetworkSwitch(target) => super::network::switch_reading(target),
        Widget::DataUsage => super::network::data_usage(&mut state.networks),
        Widget::AiUsage(tool) => {
            super::ai_usage::start(&state.observable, *tool);
            Reading::default()
        }
        Widget::KeepAwake => super::control::keep_awake_reading(),
        Widget::Volume => super::control::volume(),
        Widget::Clipboard => clipboard_reading(state.observable.clipboard()),
        Widget::Workspace => state.observable.workspaces().widget_reading(),
    }
}

/// Most recent clipboard items a tile can list.
const CLIPBOARD_ROWS: usize = 12;
/// Graphemes of one clipboard preview a tile shows.
const CLIPBOARD_PREVIEW_GRAPHEMES: usize = 60;

/// The newest clipboard item and the item count. Previews are put in the
/// reading only when the user has allowed them on the switcher; otherwise the
/// reading carries the count alone.
fn clipboard_reading(clipboard: &ClipboardManager) -> Reading {
    let (settings, _paused, items) = clipboard.recent_summaries(CLIPBOARD_ROWS);
    let count = clipboard.item_count();
    if !settings.show_in_switcher_tile {
        return fresh(count.to_string(), String::new(), None);
    }
    let preview = |text: &str| {
        let one_line = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        truncate_graphemes(&one_line, CLIPBOARD_PREVIEW_GRAPHEMES)
    };
    let mut reading = fresh(
        items
            .first()
            .map(|item| preview(&item.preview))
            .unwrap_or_default(),
        count.to_string(),
        None,
    );
    reading.rows = items
        .iter()
        .map(|item| ReadingRow {
            label: String::new(),
            value: preview(&item.preview),
            percent: None,
        })
        .collect();
    reading
}

pub(super) fn fresh(primary: String, secondary: String, percent: Option<u8>) -> Reading {
    Reading {
        primary,
        secondary,
        percent,
        freshness: Freshness::Fresh,
        ..Reading::default()
    }
}

/// The time and date of `now` in `style`. Day and month names are English.
fn clock_reading(now: NaiveDateTime, style: ClockStyle) -> Reading {
    let time = match style {
        ClockStyle::H24 => now.format("%H:%M"),
        ClockStyle::H12 => now.format("%-I:%M %p"),
    };
    fresh(time.to_string(), now.format("%a %-d %b").to_string(), None)
}

/// Today in the Persian calendar, its month, and the holiday today or next.
fn persian_calendar() -> Reading {
    use chrono::Datelike as _;
    /// `NaiveDate::num_days_from_ce` of 1970-01-01.
    const UNIX_EPOCH_CE: i64 = 719_163;
    let days = i64::from(Local::now().num_days_from_ce()) - UNIX_EPOCH_CE;
    persian_reading(days)
}

fn persian_reading(days: i64) -> Reading {
    use openlogi_core::persian::{PersianDate, digits, month_len, weekday, weekday_name};
    let today = PersianDate::from_unix_days(days);
    let secondary = match (today.holiday(), today.next_holiday()) {
        (Some(name), _) => format!("تعطیل: {name}"),
        (None, Some((next, name))) => format!(
            "{} {}: {name}",
            digits(&next.day.to_string()),
            next.month_name()
        ),
        (None, None) => weekday_name(weekday(days)).to_owned(),
    };
    Reading {
        month: Some(openlogi_core::switcher_layout::MonthGrid {
            first_weekday: weekday(days - i64::from(today.day) + 1),
            days: month_len(today.year, today.month),
            today: today.day,
            holidays: today.month_holidays(),
        }),
        ..fresh(today.text(), secondary, None)
    }
}

/// `used` of `total` as a whole percent, `0..=100`.
fn share(used: u64, total: u64) -> u8 {
    if total == 0 {
        return 0;
    }
    let percent = (u128::from(used) * 100 + u128::from(total) / 2) / u128::from(total);
    u8::try_from(percent.min(100)).unwrap_or(100)
}

fn cpu(state: &mut SamplerState) -> Reading {
    if state.cpu_refreshed.elapsed() < CPU_SETTLE {
        return Reading::default();
    }
    state.system.refresh_cpu_usage();
    state.cpu_refreshed = Instant::now();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a load is clamped to 0..=100 first"
    )]
    let percent = state.system.global_cpu_usage().round().clamp(0.0, 100.0) as u8;
    fresh(format!("{percent}%"), String::new(), Some(percent))
}

fn memory(state: &mut SamplerState) -> Reading {
    state.system.refresh_memory();
    let (used, total) = (state.system.used_memory(), state.system.total_memory());
    let percent = share(used, total);
    fresh(
        format!("{percent}%"),
        format!(
            "{} / {}",
            scaled(used, 1024).number,
            scaled(total, 1024).text()
        ),
        Some(percent),
    )
}

fn storage(state: &mut SamplerState) -> Reading {
    state.disks.refresh(true);
    let startup = state
        .disks
        .list()
        .iter()
        .find(|disk| disk.mount_point() == std::path::Path::new("/"))
        .or_else(|| state.disks.list().first());
    let Some(disk) = startup else {
        return Reading::unavailable();
    };
    let (free, total) = (disk.available_space(), disk.total_space());
    fresh(
        format_bytes(free),
        "free".to_owned(),
        Some(share(total.saturating_sub(free), total)),
    )
}

/// Cumulative received and transmitted bytes over the interfaces `keep` accepts.
pub(super) fn network_totals(networks: &Networks, keep: impl Fn(&str) -> bool) -> (u64, u64) {
    networks
        .iter()
        .filter(|(name, _)| keep(name.as_str()))
        .fold((0u64, 0u64), |(down, up), (_, data)| {
            (
                down.saturating_add(data.total_received()),
                up.saturating_add(data.total_transmitted()),
            )
        })
}

fn network(state: &mut SamplerState) -> Reading {
    let previous = *LAST_NETWORK.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, _, taken)) = previous {
        let elapsed = taken.elapsed();
        if elapsed < NETWORK_SETTLE {
            std::thread::sleep(NETWORK_SETTLE.saturating_sub(elapsed));
        }
    }
    // The gap is measured to the start of the refresh: a slow refresh is not
    // a stale baseline.
    let started = Instant::now();
    state.networks.refresh(true);
    let (down, up) = network_totals(&state.networks, |_| true);
    let now = Instant::now();
    let previous = LAST_NETWORK
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .replace((down, up, now));
    let Some((last_down, last_up, taken)) = previous else {
        return Reading::default();
    };
    if started.saturating_duration_since(taken) > NETWORK_STALE {
        return Reading::default();
    }
    let seconds = now.duration_since(taken).as_secs_f64().max(0.001);
    let speed = |now: u64, before: u64| {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss,
            reason = "a byte rate, rounded; precision beyond 2^52 B/s is irrelevant"
        )]
        let rate = (now.saturating_sub(before) as f64 / seconds) as u64;
        format!("{}/s", format_bytes(rate))
    };
    fresh(
        format!("↓ {}", speed(down, last_down)),
        format!("↑ {}", speed(up, last_up)),
        None,
    )
}

fn battery(state: &SamplerState) -> Reading {
    let found = state.observable.read(|snapshot| {
        snapshot
            .inventory
            .iter()
            .flat_map(|inventory| &inventory.paired)
            .filter(|device| device.online)
            .find_map(|device| {
                let percent = device.battery.as_ref()?.percentage?;
                let name = device
                    .codename
                    .as_deref()
                    .map_or_else(String::new, prettify_codename);
                Some((percent.min(100), name))
            })
    });
    match found {
        Some((percent, name)) => fresh(format!("{percent}%"), name, Some(percent)),
        None => Reading::unavailable(),
    }
}

/// The current keyboard input source, by name.
pub(super) fn keyboard_layout() -> Reading {
    openlogi_inject::input_source_name().map_or_else(Reading::unavailable, |name| {
        fresh(name.chars().take(12).collect(), String::new(), None)
    })
}

/// A byte count scaled to its unit.
struct Scaled {
    /// The number, one decimal under 10 and none above.
    number: String,
    /// The unit name.
    unit: &'static str,
}

impl Scaled {
    fn text(&self) -> String {
        format!("{} {}", self.number, self.unit)
    }
}

/// `bytes` in the largest unit that keeps the number at least 1, with `base`
/// bytes to the next unit.
fn scaled(bytes: u64, base: u32) -> Scaled {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let base = f64::from(base);
    #[expect(
        clippy::cast_precision_loss,
        reason = "display only; a byte count past 2^53 is irrelevant"
    )]
    let mut value = bytes as f64;
    let mut unit = 0;
    while (value >= base || (value >= 999.5 && unit > 0)) && unit < UNITS.len() - 1 {
        value /= base;
        unit += 1;
    }
    let number = if unit == 0 {
        format!("{value:.0}")
    } else if value < 9.95 {
        format!("{value:.1}")
    } else {
        format!("{value:.0}")
    };
    Scaled {
        number,
        unit: UNITS[unit],
    }
}

/// `bytes` as "812 B", "1.2 MB", "212 GB": decimal units, one decimal under 10
/// and none above.
pub(super) fn format_bytes(bytes: u64) -> String {
    scaled(bytes, 1000).text()
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;

    #[test]
    fn format_bytes_table() {
        let table = [
            (0, "0 B"),
            (812, "812 B"),
            (1_000, "1.0 KB"),
            (1_234, "1.2 KB"),
            (80_000, "80 KB"),
            (1_200_000, "1.2 MB"),
            (9_940_000, "9.9 MB"),
            (999_600, "1.0 MB"),
            (212_000_000_000, "212 GB"),
            (500_000_000_000, "500 GB"),
            (2_500_000_000_000, "2.5 TB"),
        ];
        for (bytes, expected) in table {
            assert_eq!(format_bytes(bytes), expected, "{bytes} bytes");
        }
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn off_macos_player_and_layout_are_unavailable() {
        assert_eq!(keyboard_layout().freshness, Freshness::Unavailable);
        assert_eq!(
            super::super::media::sample().freshness,
            Freshness::Unavailable
        );
    }

    #[test]
    fn the_persian_reading_has_today_and_its_month() {
        let reading = persian_reading(20_781);
        assert_eq!(reading.primary, "۳ آذر ۱۴۰۵");
        let month = reading.month.expect("a month");
        // 1 Azar 1405 is a Sunday.
        assert_eq!((month.first_weekday, month.days, month.today), (1, 30, 3));
    }

    #[test]
    fn memory_uses_binary_units() {
        assert_eq!(scaled(16 * 1024 * 1024 * 1024, 1024).text(), "16 GB");
    }

    #[test]
    fn share_rounds_and_clamps() {
        assert_eq!(share(0, 0), 0);
        assert_eq!(share(1, 3), 33);
        assert_eq!(share(2, 3), 67);
        assert_eq!(share(9, 3), 100);
    }

    #[test]
    fn clock_formats_both_styles() {
        let now = NaiveDate::from_ymd_opt(2026, 11, 10)
            .and_then(|date| date.and_hms_opt(14, 5, 9))
            .expect("a valid time");
        let h24 = clock_reading(now, ClockStyle::H24);
        assert_eq!(h24.primary, "14:05");
        assert_eq!(h24.secondary, "Tue 10 Nov");
        assert_eq!(h24.freshness, Freshness::Fresh);
        assert_eq!(clock_reading(now, ClockStyle::H12).primary, "2:05 PM");
    }

    #[test]
    fn network_first_sample_is_fresh_and_persists_baseline() {
        let observable = Arc::new(ObservableState::new("test".to_owned()));
        let mut first = SamplerState::new(Arc::clone(&observable));
        let reading = network(&mut first);
        assert_eq!(reading.freshness, Freshness::Fresh);
        assert!(reading.primary.starts_with("↓ "));
        assert!(reading.secondary.starts_with("↑ "));

        let mut second = SamplerState::new(observable);
        let reopened = network(&mut second);
        assert_eq!(reopened.freshness, Freshness::Fresh);
    }
}

#[cfg(test)]
mod clipboard_tile_tests {
    use openlogi_core::app::ForegroundApp;

    use super::*;
    use crate::clipboard::ClipboardManagerOptions;
    use crate::clipboard::KeySource;
    use crate::clipboard::pasteboard::PasteboardRead;
    use crate::clipboard::payload::{
        CapturedClipboard, PasteboardItemData, PasteboardRepresentation, UTI_UTF8_TEXT,
    };

    const SECRET: &str = "hunter2-do-not-show";

    fn manager(dir: &tempfile::TempDir, show: bool) -> ClipboardManager {
        let settings = openlogi_core::clipboard::ClipboardSettings {
            enabled: true,
            show_in_switcher_tile: show,
            ..openlogi_core::clipboard::ClipboardSettings::default()
        };
        let options = ClipboardManagerOptions {
            store_dir: Some(dir.path().join("clipboard")),
            thumb_dir: Some(dir.path().join("thumbs")),
            key_source: KeySource::Provided([7u8; 32]),
            spawn_live_poller: false,
        };
        ClipboardManager::new(settings, options)
    }

    fn copy(mgr: &ClipboardManager, text: &str, now_ms: i64) {
        let captured = CapturedClipboard {
            items: vec![PasteboardItemData {
                representations: vec![PasteboardRepresentation {
                    uti: UTI_UTF8_TEXT.to_owned(),
                    data: text.as_bytes().to_vec(),
                }],
            }],
        };
        let app = ForegroundApp {
            id: "com.example.editor".to_owned(),
            display_name: "Editor".to_owned(),
        };
        _ = mgr.handle_pasteboard_read(
            PasteboardRead::Captured(captured),
            Some(app),
            false,
            now_ms,
        );
    }

    fn all_text(reading: &Reading) -> String {
        let mut text = format!("{} {}", reading.primary, reading.secondary);
        for row in &reading.rows {
            text.push(' ');
            text.push_str(&row.label);
            text.push(' ');
            text.push_str(&row.value);
        }
        text
    }

    #[test]
    fn hidden_by_default_shows_only_the_count() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let mgr = manager(&tmp, false);
        copy(&mgr, SECRET, 1_000);
        copy(&mgr, "second", 2_000);
        let reading = clipboard_reading(&mgr);
        assert_eq!(reading.primary, "2");
        assert!(reading.secondary.is_empty());
        assert!(reading.rows.is_empty());
        assert!(!all_text(&reading).contains(SECRET));
    }

    #[test]
    fn shown_when_enabled_lists_newest_first() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let mgr = manager(&tmp, true);
        copy(&mgr, "older item", 1_000);
        copy(&mgr, "line one\nline two", 2_000);
        let reading = clipboard_reading(&mgr);
        assert_eq!(reading.primary, "line one line two");
        assert_eq!(reading.secondary, "2");
        assert_eq!(reading.rows.len(), 2);
        assert_eq!(reading.rows[1].value, "older item");
    }

    #[test]
    fn an_empty_history_has_no_preview() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let reading = clipboard_reading(&manager(&tmp, true));
        assert!(reading.primary.is_empty());
        assert!(reading.rows.is_empty());
    }
}
