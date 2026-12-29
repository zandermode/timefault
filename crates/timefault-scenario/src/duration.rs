//! Human-readable duration parsing (`5m`, `1h30m`, `500ms`, `-1h`, `2d`).

use chrono::Duration;
use timefault_core::{ErrorCode, Result, TimeFaultError};

const NANOS_PER_MICRO: i64 = 1_000;
const NANOS_PER_MILLI: i64 = 1_000_000;
const NANOS_PER_SECOND: i64 = 1_000_000_000;
const NANOS_PER_MINUTE: i64 = 60 * NANOS_PER_SECOND;
const NANOS_PER_HOUR: i64 = 60 * NANOS_PER_MINUTE;
const NANOS_PER_DAY: i64 = 24 * NANOS_PER_HOUR;
const NANOS_PER_WEEK: i64 = 7 * NANOS_PER_DAY;

/// Parse a signed duration string into a `chrono::Duration`.
///
/// Accepted units: `ns`, `us`, `ms`, `s`, `m`, `h`, `d`, `w`. Components may
/// be concatenated (`1h30m`). A leading `-` or `+` applies to the whole value.
pub fn parse_duration(input: &str) -> Result<Duration> {
    let s = input.trim();
    if s.is_empty() {
        return Err(invalid(input, "duration is empty"));
    }
    let (sign, rest) = if let Some(r) = s.strip_prefix('-') {
        (-1i64, r)
    } else if let Some(r) = s.strip_prefix('+') {
        (1i64, r)
    } else {
        (1i64, s)
    };
    if rest.is_empty() {
        return Err(invalid(input, "duration has no value"));
    }
    let bytes = rest.as_bytes();
    let mut i = 0usize;
    let mut total: i128 = 0;
    let mut components = 0usize;
    while i < bytes.len() {
        let num_start = i;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
            i += 1;
        }
        if num_start == i {
            return Err(invalid(input, format!("expected a number at byte {i}")));
        }
        let num_str = &rest[num_start..i];
        let value: f64 = num_str
            .parse()
            .map_err(|_| invalid(input, format!("invalid number `{num_str}`")))?;
        let unit_start = i;
        while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
            i += 1;
        }
        let unit = &rest[unit_start..i];
        let factor: i64 = match unit {
            "ns" => 1,
            "us" | "µs" => NANOS_PER_MICRO,
            "ms" => NANOS_PER_MILLI,
            "s" => NANOS_PER_SECOND,
            "m" => NANOS_PER_MINUTE,
            "h" => NANOS_PER_HOUR,
            "d" => NANOS_PER_DAY,
            "w" => NANOS_PER_WEEK,
            "" => return Err(invalid(input, "missing unit (ns, us, ms, s, m, h, d, w)")),
            other => return Err(invalid(input, format!("unknown unit `{other}`"))),
        };
        total += (value * factor as f64).round() as i128;
        components += 1;
        if components > 8 {
            return Err(invalid(input, "too many duration components"));
        }
    }
    let signed = total * sign as i128;
    if signed > i64::MAX as i128 || signed < i64::MIN as i128 {
        return Err(invalid(input, "duration overflows"));
    }
    Ok(Duration::nanoseconds(signed as i64))
}

/// Parse a duration that must not be negative.
pub fn parse_non_negative_duration(input: &str) -> Result<Duration> {
    let d = parse_duration(input)?;
    if d < Duration::zero() {
        return Err(invalid(input, "duration must not be negative"));
    }
    Ok(d)
}

/// Parse a duration strictly greater than zero.
pub fn parse_positive_duration(input: &str) -> Result<Duration> {
    let d = parse_duration(input)?;
    if d <= Duration::zero() {
        return Err(invalid(input, "duration must be greater than zero"));
    }
    Ok(d)
}

/// Format nanoseconds as a compact human-readable duration.
pub fn format_nanos(nanos: i64) -> String {
    if nanos == 0 {
        return "0s".to_string();
    }
    let sign = if nanos < 0 { "-" } else { "" };
    let mut n = (nanos as i128).abs();
    let units: [(i128, &str); 5] = [
        (NANOS_PER_DAY as i128, "d"),
        (NANOS_PER_HOUR as i128, "h"),
        (NANOS_PER_MINUTE as i128, "m"),
        (NANOS_PER_SECOND as i128, "s"),
        (NANOS_PER_MILLI as i128, "ms"),
    ];
    let mut out = String::new();
    for (factor, unit) in units {
        let q = n / factor;
        if q > 0 {
            out.push_str(&format!("{q}{unit}"));
            n %= factor;
        }
    }
    if out.is_empty() {
        out = format!("{n}ns");
    }
    format!("{sign}{out}")
}

fn invalid(input: &str, why: impl Into<String>) -> TimeFaultError {
    TimeFaultError::new(
        ErrorCode::Validation,
        format!("invalid duration `{input}`: {}", why.into()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_units() {
        assert_eq!(parse_duration("5m").unwrap(), Duration::minutes(5));
        assert_eq!(parse_duration("1h30m").unwrap(), Duration::minutes(90));
        assert_eq!(
            parse_duration("500ms").unwrap(),
            Duration::milliseconds(500)
        );
        assert_eq!(parse_duration("2d").unwrap(), Duration::days(2));
        assert_eq!(parse_duration("1w").unwrap(), Duration::days(7));
        assert_eq!(parse_duration("-1h").unwrap(), Duration::hours(-1));
        assert_eq!(
            parse_duration("1.5s").unwrap(),
            Duration::milliseconds(1500)
        );
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse_duration("").is_err());
        assert!(parse_duration("5").is_err());
        assert!(parse_duration("5x").is_err());
        assert!(parse_duration("abc").is_err());
        assert!(parse_non_negative_duration("-5s").is_err());
    }

    #[test]
    fn formats() {
        assert_eq!(format_nanos(0), "0s");
        assert_eq!(format_nanos(90_000_000_000), "1m30s");
        assert_eq!(format_nanos(-3_600_000_000_000), "-1h");
    }
}
