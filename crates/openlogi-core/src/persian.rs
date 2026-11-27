//! The Persian (Solar Hijri) calendar and Iran's official holidays, offline.

mod holidays;

use holidays::HOLIDAYS;

/// Month names, first month first.
const MONTHS: [&str; 12] = [
    "فروردین",
    "اردیبهشت",
    "خرداد",
    "تیر",
    "مرداد",
    "شهریور",
    "مهر",
    "آبان",
    "آذر",
    "دی",
    "بهمن",
    "اسفند",
];
/// Weekday names, Saturday first, as the Persian week starts.
const WEEKDAYS: [&str; 7] = [
    "شنبه",
    "یکشنبه",
    "دوشنبه",
    "سه‌شنبه",
    "چهارشنبه",
    "پنجشنبه",
    "جمعه",
];
/// 1 Farvardin 1400 (21 March 2021) in days since 1970-01-01.
const EPOCH_1400: i64 = 18_707;

/// A date in the Persian calendar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PersianDate {
    /// The year, such as 1405.
    pub year: i32,
    /// The month, `1..=12`.
    pub month: u8,
    /// The day, `1..=31`.
    pub day: u8,
}

/// Whether `year` has a 30-day Esfand, by the 33-year cycle, which is exact
/// for every year this calendar is used with.
const fn is_leap(year: i32) -> bool {
    matches!(year.rem_euclid(33), 1 | 5 | 9 | 13 | 17 | 22 | 26 | 30)
}

/// The number of days in `month` of `year`.
#[must_use]
pub const fn month_len(year: i32, month: u8) -> u8 {
    match month {
        1..=6 => 31,
        7..=11 => 30,
        _ if is_leap(year) => 30,
        _ => 29,
    }
}

impl PersianDate {
    /// The date `days` days after 1970-01-01. Dates before 1 Farvardin 1400
    /// give that day.
    #[must_use]
    pub fn from_unix_days(days: i64) -> Self {
        let mut left = (days - EPOCH_1400).max(0);
        let (mut year, mut month) = (1400, 1u8);
        loop {
            let len = i64::from(month_len(year, month));
            if left < len {
                break;
            }
            left -= len;
            month += 1;
            if month > 12 {
                month = 1;
                year += 1;
            }
        }
        let day = u8::try_from(left + 1).unwrap_or(1);
        Self { year, month, day }
    }

    /// The month's name.
    #[must_use]
    pub fn month_name(self) -> &'static str {
        MONTHS[usize::from(self.month.clamp(1, 12)) - 1]
    }

    /// `۳ آذر ۱۴۰۵`.
    #[must_use]
    pub fn text(self) -> String {
        format!(
            "{} {} {}",
            digits(&self.day.to_string()),
            self.month_name(),
            digits(&self.year.to_string())
        )
    }

    /// The official holiday on this date, if it is one.
    #[must_use]
    pub fn holiday(self) -> Option<&'static str> {
        HOLIDAYS
            .iter()
            .find(|(y, m, d, _)| (*y, *m, *d) == (self.year, self.month, self.day))
            .map(|(_, _, _, name)| *name)
    }

    /// The first official holiday after this date.
    #[must_use]
    pub fn next_holiday(self) -> Option<(Self, &'static str)> {
        HOLIDAYS.iter().find_map(|&(year, month, day, name)| {
            let date = Self { year, month, day };
            (date > self).then_some((date, name))
        })
    }

    /// The official holidays of this date's month, by day.
    #[must_use]
    pub fn month_holidays(self) -> Vec<u8> {
        HOLIDAYS
            .iter()
            .filter(|(y, m, _, _)| (*y, *m) == (self.year, self.month))
            .map(|(_, _, d, _)| *d)
            .collect()
    }
}

/// The weekday of the day `days` after 1970-01-01 (a Thursday), Saturday being 0.
#[must_use]
pub fn weekday(days: i64) -> u8 {
    u8::try_from((days + 5).rem_euclid(7)).unwrap_or(0)
}

/// The name of a weekday, Saturday being 0.
#[must_use]
pub fn weekday_name(weekday: u8) -> &'static str {
    WEEKDAYS[usize::from(weekday % 7)]
}

/// `text` with its ASCII digits replaced by Persian ones.
#[must_use]
pub fn digits(text: &str) -> String {
    text.chars()
        .map(|c| match c.to_digit(10) {
            Some(d) => char::from_u32(0x06F0 + d).unwrap_or(c),
            None => c,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i32, month: u8, day: u8) -> PersianDate {
        PersianDate { year, month, day }
    }

    #[test]
    fn known_dates_convert() {
        // 24 November 2026, a Tuesday.
        assert_eq!(PersianDate::from_unix_days(20_781), date(1405, 9, 3));
        assert_eq!(weekday_name(weekday(20_781)), "سه‌شنبه");
        // Nowruz 1404 (21 March 2025) follows the leap year 1403.
        assert_eq!(PersianDate::from_unix_days(20_168), date(1404, 1, 1));
        assert_eq!(PersianDate::from_unix_days(20_167), date(1403, 12, 30));
        assert_eq!(date(1405, 9, 3).text(), "۳ آذر ۱۴۰۵");
    }

    #[test]
    fn holidays_are_found_and_in_order() {
        assert!(date(1405, 1, 13).holiday().is_some());
        assert!(date(1405, 1, 15).holiday().is_none());
        assert!(
            date(1405, 9, 3)
                .next_holiday()
                .is_some_and(|(d, _)| d > date(1405, 9, 3))
        );
        assert!(HOLIDAYS.is_sorted_by_key(|(y, m, d, _)| (*y, *m, *d)));
    }
}
