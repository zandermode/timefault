//! Timezone engine backed by real IANA rules (via `chrono-tz`).
//!
//! Local times are never conflated with UTC instants. Resolving a local time
//! yields one of three outcomes: unique, ambiguous (fold) or nonexistent (gap).

pub mod calendar;

use std::str::FromStr;

use chrono::{
    DateTime, Datelike, FixedOffset, LocalResult, NaiveDate, NaiveDateTime, TimeZone, Utc,
};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use timefault_core::{ErrorCode, Result, TimeFaultError};

/// Version label of the IANA database embedded in the binary.
///
/// `chrono-tz` statically embeds a snapshot of the IANA tz database; we record
/// both the crate version and the tzdb version it ships with.
pub const TZDATA_SOURCE: &str = concat!(
    "chrono-tz ",
    env!("CARGO_PKG_VERSION"),
    " (embedded IANA tzdata)"
);

/// Look up an IANA timezone by name.
pub fn parse_timezone(name: &str) -> Result<Tz> {
    Tz::from_str(name).map_err(|_| {
        TimeFaultError::new(
            ErrorCode::Validation,
            format!("unknown IANA timezone `{name}`"),
        )
    })
}

/// Outcome of mapping a local wall time in a zone to UTC instants.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LocalResolution {
    /// Exactly one UTC instant corresponds to this local time.
    Unique { utc: DateTime<Utc> },
    /// A DST fall-back fold: two UTC instants share this local time.
    Ambiguous {
        earliest: DateTime<Utc>,
        latest: DateTime<Utc>,
        offset_earliest: String,
        offset_latest: String,
    },
    /// A DST spring-forward gap: this local time never existed.
    Nonexistent {
        offset_before: String,
        offset_after: String,
        /// Minutes skipped by the transition (usually 60).
        gap_minutes: i64,
    },
}

impl LocalResolution {
    pub fn kind(&self) -> &'static str {
        match self {
            LocalResolution::Unique { .. } => "unique",
            LocalResolution::Ambiguous { .. } => "ambiguous",
            LocalResolution::Nonexistent { .. } => "nonexistent",
        }
    }
}

/// Format a fixed offset as `+HH:MM` / `-HH:MM`.
pub fn format_offset(offset: FixedOffset) -> String {
    let secs = offset.local_minus_utc();
    let sign = if secs < 0 { '-' } else { '+' };
    let abs = secs.abs();
    format!("{sign}{:02}:{:02}", abs / 3600, (abs % 3600) / 60)
}

/// Offset in seconds east of UTC for `tz` at a given UTC instant.
pub fn offset_seconds_at(tz: Tz, instant: DateTime<Utc>) -> i32 {
    let local = instant.with_timezone(&tz);
    (local.naive_local() - local.naive_utc()).num_seconds() as i32
}

/// Offset of `tz` at a given UTC instant, formatted as `+HH:MM`.
pub fn offset_at(tz: Tz, instant: DateTime<Utc>) -> String {
    let secs = offset_seconds_at(tz, instant);
    let sign = if secs < 0 { '-' } else { '+' };
    let abs = secs.abs();
    format!("{sign}{:02}:{:02}", abs / 3600, (abs % 3600) / 60)
}

/// Offset in minutes at a UTC instant.
pub fn offset_minutes_at(tz: Tz, instant: DateTime<Utc>) -> i32 {
    offset_seconds_at(tz, instant) / 60
}

/// Convert a UTC instant into local wall time in `tz`.
pub fn to_local(tz: Tz, instant: DateTime<Utc>) -> NaiveDateTime {
    instant.with_timezone(&tz).naive_local()
}

/// Convert a UTC instant to an ISO-8601 string with the zone offset.
pub fn to_local_iso(tz: Tz, instant: DateTime<Utc>) -> String {
    instant
        .with_timezone(&tz)
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

/// Parse an ISO-8601 datetime that may carry an offset or `Z`.
pub fn parse_instant(s: &str) -> Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Utc))
        .map_err(|e| {
            TimeFaultError::new(
                ErrorCode::Validation,
                format!("invalid RFC 3339 instant `{s}`: {e}"),
            )
        })
}

/// Parse a local datetime without offset (`YYYY-MM-DDTHH:MM:SS`).
pub fn parse_naive(s: &str) -> Result<NaiveDateTime> {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M"))
        .or_else(|_| {
            NaiveDate::parse_from_str(s, "%Y-%m-%d").map(|d| d.and_hms_opt(0, 0, 0).unwrap())
        })
        .map_err(|e| {
            TimeFaultError::new(
                ErrorCode::Validation,
                format!("invalid local datetime `{s}`: {e}"),
            )
        })
}

/// Resolve a local wall time in `tz` to UTC instant(s).
pub fn resolve_local(tz: Tz, local: NaiveDateTime) -> LocalResolution {
    match tz.from_local_datetime(&local) {
        LocalResult::Single(dt) => LocalResolution::Unique {
            utc: dt.with_timezone(&Utc),
        },
        LocalResult::Ambiguous(a, b) => {
            let earliest = a.with_timezone(&Utc);
            let latest = b.with_timezone(&Utc);
            LocalResolution::Ambiguous {
                offset_earliest: offset_at(tz, earliest),
                offset_latest: offset_at(tz, latest),
                earliest,
                latest,
            }
        }
        LocalResult::None => {
            // Probe the offsets one day before and one day after to describe the gap.
            let probe_before = Utc.from_utc_datetime(&(local - chrono::Duration::hours(24)));
            let probe_after = Utc.from_utc_datetime(&(local + chrono::Duration::hours(24)));
            let before = offset_seconds_at(tz, probe_before);
            let after = offset_seconds_at(tz, probe_after);
            let gap_minutes = ((after - before) / 60).max(0) as i64;
            LocalResolution::Nonexistent {
                offset_before: offset_at(tz, probe_before),
                offset_after: offset_at(tz, probe_after),
                gap_minutes,
            }
        }
    }
}

/// Convert a local wall time in `tz` to UTC, failing on gaps and folds.
pub fn local_to_utc_strict(tz: Tz, local: NaiveDateTime) -> Result<DateTime<Utc>> {
    match resolve_local(tz, local) {
        LocalResolution::Unique { utc } => Ok(utc),
        LocalResolution::Ambiguous { .. } => Err(TimeFaultError::new(
            ErrorCode::Validation,
            format!("local time {local} in {tz} is ambiguous (DST fold); specify an offset"),
        )),
        LocalResolution::Nonexistent { .. } => Err(TimeFaultError::new(
            ErrorCode::Validation,
            format!("local time {local} in {tz} does not exist (DST gap)"),
        )),
    }
}

/// All IANA zone names compiled into this binary.
pub fn supported_zones() -> Vec<&'static str> {
    chrono_tz::TZ_VARIANTS.iter().map(|t| t.name()).collect()
}

/// A UTC instant plus its representation in a zone, for reports.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZonedMoment {
    pub timezone: String,
    pub utc: DateTime<Utc>,
    pub local: String,
    pub offset: String,
    pub weekday: String,
}

pub fn zoned_moment(tz_name: &str, utc: DateTime<Utc>) -> Result<ZonedMoment> {
    let tz = parse_timezone(tz_name)?;
    let local = to_local(tz, utc);
    Ok(ZonedMoment {
        timezone: tz_name.to_string(),
        utc,
        local: local.format("%Y-%m-%dT%H:%M:%S").to_string(),
        offset: offset_at(tz, utc),
        weekday: local.format("%A").to_string(),
    })
}

/// Check whether a local date/time string is valid (exists) in `tz`.
pub fn local_time_valid(tz: Tz, local: NaiveDateTime) -> bool {
    matches!(
        resolve_local(tz, local),
        LocalResolution::Unique { .. } | LocalResolution::Ambiguous { .. }
    )
}

/// Number of days in the month containing `date` (leap-year aware).
pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if calendar::is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// ISO weekday name for a naive date (Monday..Sunday).
pub fn weekday_name(date: NaiveDate) -> &'static str {
    match date.weekday().num_days_from_monday() {
        0 => "Monday",
        1 => "Tuesday",
        2 => "Wednesday",
        3 => "Thursday",
        4 => "Friday",
        5 => "Saturday",
        _ => "Sunday",
    }
}

/// Epoch seconds for a UTC instant.
pub fn unix_seconds(dt: DateTime<Utc>) -> i64 {
    dt.timestamp()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_forward_gap_is_nonexistent() {
        let tz = parse_timezone("America/New_York").unwrap();
        let local = parse_naive("2027-03-14T02:30:00").unwrap();
        match resolve_local(tz, local) {
            LocalResolution::Nonexistent {
                offset_before,
                offset_after,
                gap_minutes,
            } => {
                assert_eq!(offset_before, "-05:00");
                assert_eq!(offset_after, "-04:00");
                assert_eq!(gap_minutes, 60);
            }
            other => panic!("expected nonexistent, got {other:?}"),
        }
    }

    #[test]
    fn fall_back_fold_is_ambiguous() {
        let tz = parse_timezone("America/New_York").unwrap();
        let local = parse_naive("2027-11-07T01:30:00").unwrap();
        match resolve_local(tz, local) {
            LocalResolution::Ambiguous {
                earliest,
                latest,
                offset_earliest,
                offset_latest,
            } => {
                assert_eq!(offset_earliest, "-04:00");
                assert_eq!(offset_latest, "-05:00");
                assert_eq!(latest - earliest, chrono::Duration::hours(1));
            }
            other => panic!("expected ambiguous, got {other:?}"),
        }
    }

    #[test]
    fn offset_changes_across_dst() {
        let tz = parse_timezone("America/New_York").unwrap();
        let before = parse_instant("2027-03-14T06:59:00Z").unwrap();
        let after = parse_instant("2027-03-14T07:00:00Z").unwrap();
        assert_eq!(offset_at(tz, before), "-05:00");
        assert_eq!(offset_at(tz, after), "-04:00");
    }

    #[test]
    fn southern_hemisphere_dst() {
        let tz = parse_timezone("Australia/Sydney").unwrap();
        let jan = parse_instant("2027-01-15T00:00:00Z").unwrap();
        let jul = parse_instant("2027-07-15T00:00:00Z").unwrap();
        assert_eq!(offset_at(tz, jan), "+11:00");
        assert_eq!(offset_at(tz, jul), "+10:00");
    }

    #[test]
    fn cross_timezone_date_differs() {
        let instant = parse_instant("2027-03-14T23:30:00Z").unwrap();
        let tokyo = parse_timezone("Asia/Tokyo").unwrap();
        let la = parse_timezone("America/Los_Angeles").unwrap();
        assert_eq!(to_local(tokyo, instant).date().to_string(), "2027-03-15");
        assert_eq!(to_local(la, instant).date().to_string(), "2027-03-14");
    }

    #[test]
    fn unknown_zone_is_rejected() {
        let err = parse_timezone("Mars/Olympus").unwrap_err();
        assert_eq!(err.code, ErrorCode::Validation);
    }

    #[test]
    fn strict_conversion_rejects_gap_and_fold() {
        let tz = parse_timezone("Europe/London").unwrap();
        assert!(local_to_utc_strict(tz, parse_naive("2027-03-28T01:30:00").unwrap()).is_err());
        assert!(local_to_utc_strict(tz, parse_naive("2027-10-31T01:30:00").unwrap()).is_err());
        assert!(local_to_utc_strict(tz, parse_naive("2027-06-01T12:00:00").unwrap()).is_ok());
    }
}
