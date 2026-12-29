//! Assertion evaluation against the virtual clock, timezone database and
//! scheduler simulation.

use chrono::{DateTime, Datelike, SecondsFormat, Utc};
use chrono_tz::Tz;
use timefault_clock::{ClockEvent, ClockSnapshot};
use timefault_distributed::ClusterSim;
use timefault_scenario::{
    format_nanos, parse_duration, parse_non_negative_duration, parse_utc, Assertion, ResolutionKind,
};
use timefault_scheduler::SchedulerSim;
use timefault_timezone::calendar;
use timefault_timezone::{
    days_in_month, offset_at, parse_naive, parse_timezone, resolve_local, to_local, weekday_name,
    LocalResolution,
};

use crate::record::AssertionResult;

fn ok(assertion_type: &str, expected: String, actual: String) -> AssertionResult {
    AssertionResult {
        assertion_type: assertion_type.to_string(),
        passed: true,
        expected,
        actual,
        message: None,
    }
}

fn fail(
    assertion_type: &str,
    expected: String,
    actual: String,
    message: impl Into<String>,
) -> AssertionResult {
    AssertionResult {
        assertion_type: assertion_type.to_string(),
        passed: false,
        expected,
        actual,
        message: Some(message.into()),
    }
}

fn tz_or(env_tz: Tz, timezone: &Option<String>) -> Result<Tz, String> {
    match timezone {
        Some(name) => parse_timezone(name).map_err(|e| e.message),
        None => Ok(env_tz),
    }
}

fn fmt_local(tz: Tz, instant: DateTime<Utc>) -> String {
    to_local(tz, instant)
        .format("%Y-%m-%dT%H:%M:%S")
        .to_string()
}

fn fmt_utc(dt: DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

/// Evaluate one assertion at the current clock snapshot.
pub fn evaluate_assertion(
    assertion: &Assertion,
    snap: &ClockSnapshot,
    history: &[ClockEvent],
    env_tz: Tz,
    sim: Option<&SchedulerSim>,
    cluster: Option<&ClusterSim>,
) -> AssertionResult {
    match assertion {
        Assertion::LocalTimeValid { timezone, local } => {
            let tz = match tz_or(env_tz, timezone) {
                Ok(t) => t,
                Err(e) => {
                    return fail(
                        "local_time_valid",
                        "valid timezone".into(),
                        "invalid".into(),
                        e,
                    )
                }
            };
            let naive = match local {
                Some(l) => match parse_naive(l) {
                    Ok(n) => n,
                    Err(e) => {
                        return fail(
                            "local_time_valid",
                            format!("valid local {l}"),
                            "invalid".into(),
                            e.message,
                        )
                    }
                },
                None => to_local(tz, snap.wall),
            };
            let res = resolve_local(tz, naive);
            let kind = res.kind();
            if kind == "nonexistent" {
                fail(
                    "local_time_valid",
                    format!("{naive} exists in {tz}"),
                    kind.into(),
                    "local time falls in a DST gap",
                )
            } else {
                ok(
                    "local_time_valid",
                    format!("{naive} exists in {tz}"),
                    kind.into(),
                )
            }
        }
        Assertion::LocalTime { expected } => {
            let actual = fmt_local(env_tz, snap.wall);
            if &actual == expected {
                ok("local_time", expected.clone(), actual)
            } else {
                fail(
                    "local_time",
                    expected.clone(),
                    actual.clone(),
                    format!("expected {expected}, got {actual}"),
                )
            }
        }
        Assertion::LocalTimeIs { timezone, expected } => {
            let tz = match tz_or(env_tz, &Some(timezone.clone())) {
                Ok(t) => t,
                Err(e) => return fail("local_time_is", expected.clone(), "invalid".into(), e),
            };
            let actual = fmt_local(tz, snap.wall);
            if &actual == expected {
                ok("local_time_is", expected.clone(), actual)
            } else {
                fail(
                    "local_time_is",
                    expected.clone(),
                    actual.clone(),
                    format!("in {timezone}: expected {expected}, got {actual}"),
                )
            }
        }
        Assertion::TimezoneOffset { expected, timezone } => {
            let tz = match tz_or(env_tz, timezone) {
                Ok(t) => t,
                Err(e) => return fail("timezone_offset", expected.clone(), "invalid".into(), e),
            };
            let actual = offset_at(tz, snap.wall);
            if &actual == expected {
                ok("timezone_offset", expected.clone(), actual)
            } else {
                fail(
                    "timezone_offset",
                    expected.clone(),
                    actual.clone(),
                    format!("expected offset {expected}, got {actual}"),
                )
            }
        }
        Assertion::UtcTime { expected } => {
            let actual = fmt_utc(snap.wall);
            match DateTime::parse_from_rfc3339(expected) {
                Ok(exp) if exp.with_timezone(&Utc) == snap.wall => {
                    ok("utc_time", expected.clone(), actual)
                }
                Ok(_) => fail(
                    "utc_time",
                    expected.clone(),
                    actual.clone(),
                    format!("expected {expected}, got {actual}"),
                ),
                Err(e) => fail(
                    "utc_time",
                    expected.clone(),
                    actual,
                    format!("invalid expected instant: {e}"),
                ),
            }
        }
        Assertion::UnixTimestamp { expected } => {
            let actual = snap.wall.timestamp();
            if actual == *expected {
                ok("unix_timestamp", expected.to_string(), actual.to_string())
            } else {
                fail(
                    "unix_timestamp",
                    expected.to_string(),
                    actual.to_string(),
                    format!("expected {expected}, got {actual}"),
                )
            }
        }
        Assertion::UnixTimestampFits32BitSigned => {
            let ts = snap.wall.timestamp();
            if ts <= i32::MAX as i64 && ts >= i32::MIN as i64 {
                ok(
                    "unix_timestamp_fits_32_bit_signed",
                    "<= 2147483647".into(),
                    ts.to_string(),
                )
            } else {
                fail(
                    "unix_timestamp_fits_32_bit_signed",
                    "<= 2147483647".into(),
                    ts.to_string(),
                    "timestamp overflows i32",
                )
            }
        }
        Assertion::UnixTimestampOverflows32BitSigned => {
            let ts = snap.wall.timestamp();
            if ts > i32::MAX as i64 || ts < i32::MIN as i64 {
                ok(
                    "unix_timestamp_overflows_32_bit_signed",
                    "> 2147483647".into(),
                    ts.to_string(),
                )
            } else {
                fail(
                    "unix_timestamp_overflows_32_bit_signed",
                    "> 2147483647".into(),
                    ts.to_string(),
                    "timestamp still fits in i32",
                )
            }
        }
        Assertion::Weekday { expected } => {
            let actual = weekday_name(to_local(env_tz, snap.wall).date()).to_string();
            if &actual == expected {
                ok("weekday", expected.clone(), actual)
            } else {
                fail(
                    "weekday",
                    expected.clone(),
                    actual.clone(),
                    format!("expected {expected}, got {actual}"),
                )
            }
        }
        Assertion::IsLeapYear { expected } => {
            let year = to_local(env_tz, snap.wall).year();
            let actual = calendar::is_leap_year(year);
            if actual == *expected {
                ok("is_leap_year", expected.to_string(), actual.to_string())
            } else {
                fail(
                    "is_leap_year",
                    expected.to_string(),
                    actual.to_string(),
                    format!("year {year}: expected leap={expected}, got {actual}"),
                )
            }
        }
        Assertion::DaysInMonth { expected } => {
            let local = to_local(env_tz, snap.wall);
            let actual = days_in_month(local.year(), local.month());
            if actual == *expected {
                ok("days_in_month", expected.to_string(), actual.to_string())
            } else {
                fail(
                    "days_in_month",
                    expected.to_string(),
                    actual.to_string(),
                    format!("expected {expected}, got {actual}"),
                )
            }
        }
        Assertion::LocalResolution {
            local,
            expected,
            timezone,
        } => {
            let tz = match tz_or(env_tz, timezone) {
                Ok(t) => t,
                Err(e) => {
                    return fail(
                        "local_resolution",
                        format!("{expected:?}"),
                        "invalid".into(),
                        e,
                    )
                }
            };
            let naive = match parse_naive(local) {
                Ok(n) => n,
                Err(e) => {
                    return fail(
                        "local_resolution",
                        format!("{expected:?}"),
                        "invalid".into(),
                        e.message,
                    )
                }
            };
            let res = resolve_local(tz, naive);
            let actual_kind = res.kind();
            let expected_kind = match expected {
                ResolutionKind::Unique => "unique",
                ResolutionKind::Ambiguous => "ambiguous",
                ResolutionKind::Nonexistent => "nonexistent",
            };
            let actual_detail = match &res {
                LocalResolution::Unique { utc } => format!("unique @ {}", fmt_utc(*utc)),
                LocalResolution::Ambiguous {
                    earliest,
                    latest,
                    offset_earliest,
                    offset_latest,
                } => format!(
                    "ambiguous @ {} ({offset_earliest}) / {} ({offset_latest})",
                    fmt_utc(*earliest),
                    fmt_utc(*latest)
                ),
                LocalResolution::Nonexistent {
                    offset_before,
                    offset_after,
                    gap_minutes,
                } => {
                    format!("nonexistent gap {gap_minutes}m {offset_before} -> {offset_after}")
                }
            };
            if actual_kind == expected_kind {
                ok("local_resolution", expected_kind.to_string(), actual_detail)
            } else {
                fail(
                    "local_resolution",
                    expected_kind.to_string(),
                    actual_detail,
                    format!("{local} in {tz} is {actual_kind}, expected {expected_kind}"),
                )
            }
        }
        Assertion::MonotonicNonDecreasing => {
            let mut prev = 0u64;
            let mut violated: Option<(u64, u64)> = None;
            for ev in history {
                if ev.monotonic_before_nanos < prev
                    || ev.monotonic_after_nanos < ev.monotonic_before_nanos
                {
                    violated = Some((ev.monotonic_before_nanos, ev.monotonic_after_nanos));
                    break;
                }
                prev = ev.monotonic_after_nanos;
            }
            if snap.monotonic_nanos < prev {
                violated = Some((prev, snap.monotonic_nanos));
            }
            match violated {
                None => ok(
                    "monotonic_non_decreasing",
                    "non-decreasing".into(),
                    format!("{} events ok", history.len()),
                ),
                Some((a, b)) => fail(
                    "monotonic_non_decreasing",
                    "non-decreasing".into(),
                    format!("{a} -> {b}"),
                    "monotonic clock moved backwards",
                ),
            }
        }
        Assertion::MonotonicEquals { expected } => {
            let actual = snap.monotonic_nanos;
            match parse_non_negative_duration(expected) {
                Ok(d) => {
                    let exp = d.num_nanoseconds().unwrap_or(-1).max(0) as u64;
                    let actual_s = timefault_scenario::format_nanos(actual as i64);
                    if exp == actual {
                        ok("monotonic_equals", expected.clone(), actual_s)
                    } else {
                        fail(
                            "monotonic_equals",
                            expected.clone(),
                            actual_s.clone(),
                            format!("expected {expected}, got {actual_s}"),
                        )
                    }
                }
                Err(e) => fail(
                    "monotonic_equals",
                    expected.clone(),
                    "invalid".into(),
                    e.message,
                ),
            }
        }
        Assertion::MonotonicAtLeast { expected } => {
            let actual = snap.monotonic_nanos;
            match parse_non_negative_duration(expected) {
                Ok(d) => {
                    let exp = d.num_nanoseconds().unwrap_or(0).max(0) as u64;
                    let actual_s = timefault_scenario::format_nanos(actual as i64);
                    if actual >= exp {
                        ok("monotonic_at_least", expected.clone(), actual_s)
                    } else {
                        fail(
                            "monotonic_at_least",
                            expected.clone(),
                            actual_s.clone(),
                            format!("expected >= {expected}, got {actual_s}"),
                        )
                    }
                }
                Err(e) => fail(
                    "monotonic_at_least",
                    expected.clone(),
                    "invalid".into(),
                    e.message,
                ),
            }
        }
        Assertion::WallBefore { expected } => {
            let actual = fmt_utc(snap.wall);
            match DateTime::parse_from_rfc3339(expected) {
                Ok(exp) => {
                    let exp = exp.with_timezone(&Utc);
                    if snap.wall < exp {
                        ok("wall_before", expected.clone(), actual)
                    } else {
                        fail(
                            "wall_before",
                            expected.clone(),
                            actual.clone(),
                            format!("wall {actual} is not before {expected}"),
                        )
                    }
                }
                Err(e) => fail(
                    "wall_before",
                    expected.clone(),
                    actual,
                    format!("invalid expected: {e}"),
                ),
            }
        }
        Assertion::WallAfter { expected } => {
            let actual = fmt_utc(snap.wall);
            match DateTime::parse_from_rfc3339(expected) {
                Ok(exp) => {
                    let exp = exp.with_timezone(&Utc);
                    if snap.wall > exp {
                        ok("wall_after", expected.clone(), actual)
                    } else {
                        fail(
                            "wall_after",
                            expected.clone(),
                            actual.clone(),
                            format!("wall {actual} is not after {expected}"),
                        )
                    }
                }
                Err(e) => fail(
                    "wall_after",
                    expected.clone(),
                    actual,
                    format!("invalid expected: {e}"),
                ),
            }
        }
        Assertion::ClockFrozen { expected } => {
            if snap.frozen == *expected {
                ok(
                    "clock_frozen",
                    expected.to_string(),
                    snap.frozen.to_string(),
                )
            } else {
                fail(
                    "clock_frozen",
                    expected.to_string(),
                    snap.frozen.to_string(),
                    format!("expected frozen={expected}, got {}", snap.frozen),
                )
            }
        }
        Assertion::RateEquals { expected } => {
            if (snap.rate - expected).abs() < 1e-9 {
                ok("rate_equals", expected.to_string(), snap.rate.to_string())
            } else {
                fail(
                    "rate_equals",
                    expected.to_string(),
                    snap.rate.to_string(),
                    format!("expected rate {expected}, got {}", snap.rate),
                )
            }
        }
        Assertion::DriftEquals { drift_ppm } => {
            if snap.drift_ppm == *drift_ppm {
                ok(
                    "drift_equals",
                    drift_ppm.to_string(),
                    snap.drift_ppm.to_string(),
                )
            } else {
                fail(
                    "drift_equals",
                    drift_ppm.to_string(),
                    snap.drift_ppm.to_string(),
                    format!("expected drift {drift_ppm}, got {}", snap.drift_ppm),
                )
            }
        }
        Assertion::SchedulerExecutions { job, expected } => match sim {
            None => fail(
                "scheduler_executions",
                expected.to_string(),
                "no scheduler".into(),
                "scenario has no enabled scheduler simulation",
            ),
            Some(s) => {
                let actual = s.executions(job);
                if actual == *expected {
                    ok(
                        "scheduler_executions",
                        expected.to_string(),
                        actual.to_string(),
                    )
                } else {
                    fail(
                        "scheduler_executions",
                        expected.to_string(),
                        actual.to_string(),
                        format!("job `{job}`: expected {expected} executions, got {actual}"),
                    )
                }
            }
        },
        Assertion::SchedulerAttempts { job, expected } => match sim {
            None => fail(
                "scheduler_attempts",
                expected.to_string(),
                "no scheduler".into(),
                "scenario has no enabled scheduler simulation",
            ),
            Some(s) => {
                let actual = s.attempts(job);
                if actual == *expected {
                    ok(
                        "scheduler_attempts",
                        expected.to_string(),
                        actual.to_string(),
                    )
                } else {
                    fail(
                        "scheduler_attempts",
                        expected.to_string(),
                        actual.to_string(),
                        format!("job `{job}`: expected {expected} attempts, got {actual}"),
                    )
                }
            }
        },
        Assertion::SchedulerNoDuplicates { job } => match sim {
            None => fail(
                "scheduler_no_duplicates",
                "0 duplicates".into(),
                "no scheduler".into(),
                "scenario has no enabled scheduler simulation",
            ),
            Some(s) => {
                let dup = s.duplicate_slots();
                let scope = job.clone().unwrap_or_else(|| "all jobs".into());
                if dup == 0 {
                    ok(
                        "scheduler_no_duplicates",
                        format!("0 duplicates ({scope})"),
                        "0".into(),
                    )
                } else {
                    fail(
                        "scheduler_no_duplicates",
                        format!("0 duplicates ({scope})"),
                        dup.to_string(),
                        format!("{dup} duplicate slot execution(s) detected"),
                    )
                }
            }
        },
        Assertion::SchedulerMaxExecutions { job, max } => match sim {
            None => fail(
                "scheduler_max_executions",
                max.to_string(),
                "no scheduler".into(),
                "scenario has no enabled scheduler simulation",
            ),
            Some(s) => {
                let actual = s.executions(job);
                if actual <= *max {
                    ok(
                        "scheduler_max_executions",
                        format!("<= {max}"),
                        actual.to_string(),
                    )
                } else {
                    fail(
                        "scheduler_max_executions",
                        format!("<= {max}"),
                        actual.to_string(),
                        format!("job `{job}` executed {actual} times, max {max}"),
                    )
                }
            }
        },
        Assertion::NodeWall { node, expected } => {
            let at = "node_wall";
            match cluster {
                None => fail(
                    at,
                    expected.clone(),
                    "no cluster".into(),
                    "scenario has no cluster simulation",
                ),
                Some(c) => match (c.node_wall(node), parse_utc(expected)) {
                    (Ok(actual), Ok(exp)) => {
                        if actual == exp {
                            ok(at, fmt_utc(exp), fmt_utc(actual))
                        } else {
                            fail(
                                at,
                                fmt_utc(exp),
                                fmt_utc(actual),
                                format!("node `{node}` wall time differs from expected"),
                            )
                        }
                    }
                    (Err(e), _) => fail(at, expected.clone(), "error".into(), e.message),
                    (_, Err(e)) => fail(at, expected.clone(), "error".into(), e.message),
                },
            }
        }
        Assertion::NodeSkewAtMost { node, max } => {
            let at = "node_skew_at_most";
            match cluster {
                None => fail(
                    at,
                    format!("|skew| <= {max}"),
                    "no cluster".into(),
                    "scenario has no cluster simulation",
                ),
                Some(c) => match (c.skew_nanos(node), parse_non_negative_duration(max)) {
                    (Ok(skew), Ok(limit)) => {
                        let limit_ns = limit.num_nanoseconds().unwrap_or(i64::MAX);
                        if skew.abs() <= limit_ns {
                            ok(at, format!("|skew| <= {max}"), format_nanos(skew))
                        } else {
                            fail(
                                at,
                                format!("|skew| <= {max}"),
                                format_nanos(skew),
                                format!("node `{node}` skew exceeds {max}"),
                            )
                        }
                    }
                    (Err(e), _) | (_, Err(e)) => {
                        fail(at, format!("|skew| <= {max}"), "error".into(), e.message)
                    }
                },
            }
        }
        Assertion::NodeSkewAtLeast { node, min } => {
            let at = "node_skew_at_least";
            match cluster {
                None => fail(
                    at,
                    format!("skew >= {min}"),
                    "no cluster".into(),
                    "scenario has no cluster simulation",
                ),
                Some(c) => match (c.skew_nanos(node), parse_duration(min)) {
                    (Ok(skew), Ok(floor)) => {
                        let floor_ns = floor.num_nanoseconds().unwrap_or(i64::MIN);
                        if skew >= floor_ns {
                            ok(at, format!("skew >= {min}"), format_nanos(skew))
                        } else {
                            fail(
                                at,
                                format!("skew >= {min}"),
                                format_nanos(skew),
                                format!("node `{node}` skew is below {min}"),
                            )
                        }
                    }
                    (Err(e), _) | (_, Err(e)) => {
                        fail(at, format!("skew >= {min}"), "error".into(), e.message)
                    }
                },
            }
        }
        Assertion::ClusterMaxSkewAtMost { max } => {
            let at = "cluster_max_skew_at_most";
            match cluster {
                None => fail(
                    at,
                    format!("max |skew| <= {max}"),
                    "no cluster".into(),
                    "scenario has no cluster simulation",
                ),
                Some(c) => match parse_non_negative_duration(max) {
                    Ok(limit) => {
                        let limit_ns = limit.num_nanoseconds().unwrap_or(i64::MAX);
                        let actual = c.max_abs_skew_nanos();
                        if actual <= limit_ns {
                            ok(at, format!("max |skew| <= {max}"), format_nanos(actual))
                        } else {
                            fail(
                                at,
                                format!("max |skew| <= {max}"),
                                format_nanos(actual),
                                "cluster skew exceeds limit",
                            )
                        }
                    }
                    Err(e) => fail(
                        at,
                        format!("max |skew| <= {max}"),
                        "error".into(),
                        e.message,
                    ),
                },
            }
        }
        Assertion::MessagesDelivered { expected }
        | Assertion::MessagesDropped { expected }
        | Assertion::MessagesPending { expected } => {
            let (at, label, actual) = match assertion {
                Assertion::MessagesDelivered { .. } => (
                    "messages_delivered",
                    "delivered",
                    cluster.map(|c| c.message_counts().0),
                ),
                Assertion::MessagesDropped { .. } => (
                    "messages_dropped",
                    "dropped",
                    cluster.map(|c| c.message_counts().1),
                ),
                _ => (
                    "messages_pending",
                    "pending",
                    cluster.map(|c| c.message_counts().2),
                ),
            };
            match cluster {
                None => fail(
                    at,
                    format!("{label} == {expected}"),
                    "no cluster".into(),
                    "scenario has no cluster simulation",
                ),
                Some(c) => {
                    let actual = actual.unwrap_or(0);
                    if actual == *expected {
                        ok(at, format!("{label} == {expected}"), actual.to_string())
                    } else {
                        let (delivered, dropped, pending) = c.message_counts();
                        fail(
                            at,
                            format!("{label} == {expected}"),
                            actual.to_string(),
                            format!("{delivered} delivered, {dropped} dropped, {pending} pending"),
                        )
                    }
                }
            }
        }
    }
}

/// Format helper re-exported for report rendering.
pub fn offset_string(tz: Tz, instant: DateTime<Utc>) -> String {
    offset_at(tz, instant)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use timefault_clock::VirtualClock;

    fn snap_at(y: i32, m: u32, d: u32, h: u32, mi: u32, s: u32) -> (VirtualClock, ClockSnapshot) {
        let start = Utc.with_ymd_and_hms(y, m, d, h, mi, s).unwrap();
        let c = VirtualClock::new(start);
        let snap = c.snapshot();
        (c, snap)
    }

    #[test]
    fn detects_nonexistent_and_ambiguous() {
        let tz: Tz = "America/New_York".parse().unwrap();
        let (_c, snap) = snap_at(2027, 3, 14, 12, 0, 0);
        let r = evaluate_assertion(
            &Assertion::LocalResolution {
                local: "2027-03-14T02:30:00".into(),
                expected: ResolutionKind::Nonexistent,
                timezone: None,
            },
            &snap,
            &[],
            tz,
            None,
            None,
        );
        assert!(r.passed, "{r:?}");
    }

    #[test]
    fn monotonic_check_catches_regression() {
        let (_c, snap) = snap_at(2027, 1, 1, 0, 0, 0);
        let history = vec![ClockEvent {
            seq: 1,
            kind: timefault_clock::ClockEventKind::Advance,
            wall_before: Utc.with_ymd_and_hms(2027, 1, 1, 0, 0, 0).unwrap(),
            wall_after: Utc.with_ymd_and_hms(2027, 1, 1, 1, 0, 0).unwrap(),
            monotonic_before_nanos: 0,
            monotonic_after_nanos: 1_000_000_000,
            note: None,
        }];
        let r = evaluate_assertion(
            &Assertion::MonotonicNonDecreasing,
            &snap,
            &history,
            Tz::UTC,
            None,
            None,
        );
        assert!(!r.passed, "snapshot monotonic (0) < history (1s) must fail");
    }
}
