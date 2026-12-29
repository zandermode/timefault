//! A small, dependency-free 5-field cron expression evaluator with timezone
//! awareness (`minute hour day-of-month month day-of-week`).
//!
//! Supported syntax: `*`, lists (`1,15`), ranges (`1-5`), steps (`*/15`, `1-10/2`),
//! weekday names `SUN..SAT` and month names `JAN..DEC`. Day-of-week `7` is Sunday.
//! When both day-of-month and day-of-week are restricted, either may match
//! (classic Vixie cron semantics).

use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

const MONTH_NAMES: [&str; 12] = [
    "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
];
const DAY_NAMES: [&str; 7] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CronExpr {
    pub minutes: BTreeSet<u8>,
    pub hours: BTreeSet<u8>,
    pub days_of_month: BTreeSet<u8>,
    pub months: BTreeSet<u8>,
    pub days_of_week: BTreeSet<u8>,
    pub dom_restricted: bool,
    pub dow_restricted: bool,
    pub source: String,
}

impl fmt::Display for CronExpr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.source)
    }
}

impl FromStr for CronExpr {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        CronExpr::parse(s)
    }
}

impl CronExpr {
    pub fn parse(expr: &str) -> std::result::Result<Self, String> {
        let fields: Vec<&str> = expr.split_whitespace().collect();
        if fields.len() != 5 {
            return Err(format!(
                "cron expression `{expr}` must have exactly 5 fields, found {}",
                fields.len()
            ));
        }
        let minutes = parse_field(fields[0], 0, 59, &[], false)?;
        let hours = parse_field(fields[1], 0, 23, &[], false)?;
        let days_of_month = parse_field(fields[2], 1, 31, &[], false)?;
        let months = parse_field(fields[3], 1, 12, &MONTH_NAMES, true)?;
        let dow_raw = parse_field(fields[4], 0, 7, &DAY_NAMES, false)?;
        let mut days_of_week: BTreeSet<u8> = dow_raw
            .into_iter()
            .map(|d| if d == 7 { 0 } else { d })
            .collect();
        days_of_week = days_of_week_norm(days_of_week);
        Ok(Self {
            minutes,
            hours,
            days_of_month,
            months,
            days_of_week,
            dom_restricted: fields[2] != "*" && !fields[2].starts_with("*/"),
            dow_restricted: fields[4] != "*" && !fields[4].starts_with("*/"),
            source: expr.to_string(),
        })
    }

    fn day_matches(&self, date: NaiveDate) -> bool {
        let dom_ok = self.days_of_month.contains(&(date.day() as u8));
        let dow_ok = self
            .days_of_week
            .contains(&(date.weekday().num_days_from_sunday() as u8));
        if self.dom_restricted && self.dow_restricted {
            dom_ok || dow_ok
        } else if self.dom_restricted {
            dom_ok
        } else if self.dow_restricted {
            dow_ok
        } else {
            true
        }
    }

    /// Next fire time strictly after `after`, evaluated in `tz`.
    ///
    /// Nonexistent local times (DST gap) are skipped; ambiguous local times
    /// (DST fold) fire on the earliest occurrence only, so a job never fires
    /// twice for one nominal wall time.
    pub fn next_after(&self, tz: Tz, after: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let local_after = after.with_timezone(&tz).naive_local();
        let start = local_after.with_second(0)?.with_nanosecond(0)? + Duration::minutes(1);
        let mut date = start.date();
        // Search at most 8 years ahead (covers Feb 29 schedules).
        for _ in 0..(366 * 8 + 1) {
            if self.months.contains(&(date.month() as u8)) && self.day_matches(date) {
                for &h in &self.hours {
                    for &m in &self.minutes {
                        let Some(naive) = date.and_hms_opt(h as u32, m as u32, 0) else {
                            continue;
                        };
                        if naive < start {
                            continue;
                        }
                        if let Some(utc) = resolve_earliest(tz, naive) {
                            if utc > after {
                                return Some(utc);
                            }
                        }
                    }
                }
            }
            date = date.succ_opt()?;
        }
        None
    }

    /// All fire times in the half-open interval `(after, until]`.
    pub fn occurrences_between(
        &self,
        tz: Tz,
        after: DateTime<Utc>,
        until: DateTime<Utc>,
        cap: usize,
    ) -> Vec<DateTime<Utc>> {
        let mut out = Vec::new();
        let mut cursor = after;
        while out.len() < cap {
            match self.next_after(tz, cursor) {
                Some(next) if next <= until => {
                    out.push(next);
                    cursor = next;
                }
                _ => break,
            }
        }
        out
    }
}

fn days_of_week_norm(s: BTreeSet<u8>) -> BTreeSet<u8> {
    s
}

fn resolve_earliest(tz: Tz, naive: NaiveDateTime) -> Option<DateTime<Utc>> {
    match tz.from_local_datetime(&naive) {
        chrono::LocalResult::Single(dt) => Some(dt.with_timezone(&Utc)),
        chrono::LocalResult::Ambiguous(a, _) => Some(a.with_timezone(&Utc)),
        chrono::LocalResult::None => None,
    }
}

fn parse_field(
    field: &str,
    min: u8,
    max: u8,
    names: &[&str],
    one_based_names: bool,
) -> std::result::Result<BTreeSet<u8>, String> {
    let mut out = BTreeSet::new();
    for part in field.split(',') {
        if part.is_empty() {
            return Err(format!("empty list item in `{field}`"));
        }
        let (range_part, step) = match part.split_once('/') {
            Some((r, s)) => {
                let step: u8 = s
                    .parse()
                    .map_err(|_| format!("invalid step `{s}` in `{field}`"))?;
                if step == 0 {
                    return Err(format!("step must be > 0 in `{field}`"));
                }
                (r, step)
            }
            None => (part, 1),
        };
        let (start, end) = if range_part == "*" {
            (min, max)
        } else if let Some((a, b)) = range_part.split_once('-') {
            (
                parse_value(a, min, max, names, one_based_names)?,
                parse_value(b, min, max, names, one_based_names)?,
            )
        } else {
            let v = parse_value(range_part, min, max, names, one_based_names)?;
            if part.contains('/') {
                (v, max)
            } else {
                (v, v)
            }
        };
        if start > end {
            return Err(format!("range start {start} > end {end} in `{field}`"));
        }
        let mut v = start;
        while v <= end {
            out.insert(v);
            match v.checked_add(step) {
                Some(next) => v = next,
                None => break,
            }
        }
    }
    if out.is_empty() {
        return Err(format!("field `{field}` matches nothing"));
    }
    Ok(out)
}

fn parse_value(
    s: &str,
    min: u8,
    max: u8,
    names: &[&str],
    one_based_names: bool,
) -> std::result::Result<u8, String> {
    let upper = s.to_ascii_uppercase();
    if let Some(pos) = names.iter().position(|n| *n == upper) {
        let v = if one_based_names {
            pos as u8 + 1
        } else {
            pos as u8
        };
        return Ok(v);
    }
    let v: u8 = s.parse().map_err(|_| format!("invalid value `{s}`"))?;
    if v < min || v > max {
        return Err(format!("value {v} out of range {min}..={max}"));
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn parses_and_fires_daily() {
        let c = CronExpr::parse("0 2 * * *").unwrap();
        let tz: Tz = "America/New_York".parse().unwrap();
        let after = Utc.with_ymd_and_hms(2027, 3, 13, 12, 0, 0).unwrap();
        let next = c.next_after(tz, after).unwrap();
        // 2027-03-14 02:00 does not exist in New York (spring forward), so the
        // job must fire on the next valid day rather than silently vanish or
        // fire at a wrong offset.
        let local = next.with_timezone(&tz);
        assert_eq!(local.to_string(), "2027-03-15 02:00:00 EDT");
    }

    #[test]
    fn fires_before_dst_transition() {
        let c = CronExpr::parse("0 1 * * *").unwrap();
        let tz: Tz = "America/New_York".parse().unwrap();
        let after = Utc.with_ymd_and_hms(2027, 3, 14, 0, 0, 0).unwrap();
        let next = c.next_after(tz, after).unwrap();
        assert_eq!(
            next.with_timezone(&tz).to_string(),
            "2027-03-14 01:00:00 EST"
        );
        assert_eq!(next, Utc.with_ymd_and_hms(2027, 3, 14, 6, 0, 0).unwrap());
    }

    #[test]
    fn fold_fires_once() {
        let c = CronExpr::parse("30 1 * * *").unwrap();
        let tz: Tz = "America/New_York".parse().unwrap();
        let after = Utc.with_ymd_and_hms(2027, 11, 7, 0, 0, 0).unwrap();
        let occ = c.occurrences_between(tz, after, after + Duration::hours(12), 10);
        assert_eq!(
            occ.len(),
            1,
            "01:30 occurs twice on fall-back day, must fire once"
        );
        assert_eq!(occ[0], Utc.with_ymd_and_hms(2027, 11, 7, 5, 30, 0).unwrap());
        // 01:30 EDT (earliest)
    }

    #[test]
    fn month_end_and_lists() {
        let c = CronExpr::parse("0 0 28-31 * *").unwrap();
        let tz: Tz = "UTC".parse().unwrap();
        let after = Utc.with_ymd_and_hms(2027, 2, 1, 0, 0, 0).unwrap();
        let occ = c.occurrences_between(
            tz,
            after,
            Utc.with_ymd_and_hms(2027, 3, 2, 0, 0, 0).unwrap(),
            10,
        );
        let days: Vec<u32> = occ.iter().map(|d| d.day()).collect();
        assert_eq!(days, vec![28]);
    }

    #[test]
    fn weekday_and_dom_or_semantics() {
        let c = CronExpr::parse("0 0 15 * MON").unwrap();
        let tz: Tz = "UTC".parse().unwrap();
        let after = Utc.with_ymd_and_hms(2027, 2, 28, 0, 0, 0).unwrap();
        let occ = c.occurrences_between(
            tz,
            after,
            Utc.with_ymd_and_hms(2027, 3, 20, 0, 0, 0).unwrap(),
            20,
        );
        // Mondays: 1, 8, 15 + the 15th (already Monday) => 1, 8, 15
        let days: Vec<u32> = occ.iter().map(|d| d.day()).collect();
        assert_eq!(days, vec![1, 8, 15]);
    }

    #[test]
    fn rejects_bad_expressions() {
        assert!(CronExpr::parse("* * * *").is_err());
        assert!(CronExpr::parse("60 * * * *").is_err());
        assert!(CronExpr::parse("*/0 * * * *").is_err());
        assert!(CronExpr::parse("5-1 * * * *").is_err());
    }
}
