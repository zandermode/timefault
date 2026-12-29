//! Calendar Chaos helpers: leap years, month/quarter/year boundaries and ISO weeks.

use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc, Weekday};
use serde::{Deserialize, Serialize};

use crate::{days_in_month, weekday_name};

/// Gregorian leap year rule.
pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// Last calendar day of `month` in `year`.
pub fn last_day_of_month(year: i32, month: u32) -> Option<NaiveDate> {
    let d = days_in_month(year, month);
    if d == 0 {
        return None;
    }
    NaiveDate::from_ymd_opt(year, month, d)
}

/// Last occurrence of `weekday` in the given month.
pub fn last_weekday_of_month(year: i32, month: u32, weekday: Weekday) -> Option<NaiveDate> {
    let mut d = last_day_of_month(year, month)?;
    for _ in 0..7 {
        if d.weekday() == weekday {
            return Some(d);
        }
        d = d.pred_opt()?;
    }
    None
}

/// Quarter (1..=4) containing `month`.
pub fn quarter_of(month: u32) -> u32 {
    (month - 1) / 3 + 1
}

/// Last calendar day of the quarter containing `month`.
pub fn end_of_quarter(year: i32, month: u32) -> Option<NaiveDate> {
    let q = quarter_of(month);
    last_day_of_month(year, q * 3)
}

/// ISO-8601 week-year and week number.
pub fn iso_week(date: NaiveDate) -> (i32, u32) {
    let w = date.iso_week();
    (w.year(), w.week())
}

/// Days remaining until the next month boundary (1..=31).
pub fn days_to_month_end(date: NaiveDate) -> u32 {
    days_in_month(date.year(), date.month()) - date.day()
}

/// A calendar boundary probe result, included in reports.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalendarFacts {
    pub date: String,
    pub weekday: String,
    pub is_leap_year: bool,
    pub days_in_month: u32,
    pub quarter: u32,
    pub iso_year: i32,
    pub iso_week: u32,
    pub last_day_of_month: String,
    pub unix_timestamp: i64,
}

pub fn facts_at(utc: DateTime<Utc>) -> CalendarFacts {
    let d = utc.date_naive();
    let (iy, iw) = iso_week(d);
    CalendarFacts {
        date: d.to_string(),
        weekday: weekday_name(d).to_string(),
        is_leap_year: is_leap_year(d.year()),
        days_in_month: days_in_month(d.year(), d.month()),
        quarter: quarter_of(d.month()),
        iso_year: iy,
        iso_week: iw,
        last_day_of_month: last_day_of_month(d.year(), d.month())
            .map(|x| x.to_string())
            .unwrap_or_default(),
        unix_timestamp: utc.timestamp(),
    }
}

/// Add months with end-of-month clamping (Jan 31 + 1 month = Feb 28/29).
pub fn add_months_clamped(date: NaiveDate, months: i32) -> Option<NaiveDate> {
    let total = date.year() * 12 + (date.month() as i32 - 1) + months;
    let y = total.div_euclid(12);
    let m = (total.rem_euclid(12) + 1) as u32;
    let d = date.day().min(days_in_month(y, m));
    NaiveDate::from_ymd_opt(y, m, d)
}

/// Next midnight UTC after `utc` (for boundary arithmetic).
pub fn next_midnight_utc(utc: DateTime<Utc>) -> DateTime<Utc> {
    let d = utc.date_naive().succ_opt().unwrap_or(utc.date_naive());
    d.and_hms_opt(0, 0, 0)
        .map(|n| n.and_utc())
        .unwrap_or(utc + Duration::days(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leap_year_rules() {
        assert!(is_leap_year(2024));
        assert!(is_leap_year(2000));
        assert!(!is_leap_year(1900));
        assert!(!is_leap_year(2100));
        assert!(!is_leap_year(2027));
        assert!(is_leap_year(2028));
    }

    #[test]
    fn february_lengths() {
        assert_eq!(
            last_day_of_month(2028, 2).unwrap().to_string(),
            "2028-02-29"
        );
        assert_eq!(
            last_day_of_month(2027, 2).unwrap().to_string(),
            "2027-02-28"
        );
        assert!(last_day_of_month(2027, 13).is_none());
    }

    #[test]
    fn last_friday_of_month() {
        assert_eq!(
            last_weekday_of_month(2027, 4, Weekday::Fri)
                .unwrap()
                .to_string(),
            "2027-04-30"
        );
        assert_eq!(
            last_weekday_of_month(2027, 3, Weekday::Wed)
                .unwrap()
                .to_string(),
            "2027-03-31"
        );
    }

    #[test]
    fn iso_week_year_boundary() {
        // 2027-01-01 is a Friday belonging to ISO week 2026-W53.
        let d = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        assert_eq!(iso_week(d), (2026, 53));
        let d2 = NaiveDate::from_ymd_opt(2024, 12, 30).unwrap();
        assert_eq!(iso_week(d2), (2025, 1));
    }

    #[test]
    fn quarter_ends() {
        assert_eq!(end_of_quarter(2027, 2).unwrap().to_string(), "2027-03-31");
        assert_eq!(end_of_quarter(2027, 11).unwrap().to_string(), "2027-12-31");
        assert_eq!(end_of_quarter(2028, 5).unwrap().to_string(), "2028-06-30");
    }

    #[test]
    fn month_clamping() {
        let jan31 = NaiveDate::from_ymd_opt(2027, 1, 31).unwrap();
        assert_eq!(
            add_months_clamped(jan31, 1).unwrap().to_string(),
            "2027-02-28"
        );
        let jan31_2028 = NaiveDate::from_ymd_opt(2028, 1, 31).unwrap();
        assert_eq!(
            add_months_clamped(jan31_2028, 1).unwrap().to_string(),
            "2028-02-29"
        );
        assert_eq!(
            add_months_clamped(jan31, 13).unwrap().to_string(),
            "2028-02-29"
        );
    }
}
