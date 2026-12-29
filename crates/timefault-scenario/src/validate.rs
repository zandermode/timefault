//! Strict semantic validation of scenario documents.

use std::collections::BTreeSet;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use timefault_core::{ErrorCode, TimeFaultError};

use crate::cron::CronExpr;
use crate::duration::{parse_duration, parse_non_negative_duration, parse_positive_duration};
use crate::model::*;

const MAX_STEPS: usize = 10_000;
const MAX_DURATION_DAYS: i64 = 365 * 100;

/// Parse a scenario from YAML or JSON text.
pub fn parse_scenario(text: &str) -> Result<ScenarioDocument, TimeFaultError> {
    // serde_yaml is a superset of JSON, so it handles both formats.
    let doc: ScenarioDocument = serde_yaml::from_str(text).map_err(|e| {
        let loc = e
            .location()
            .map(|l| format!(" at line {}, column {}", l.line(), l.column()))
            .unwrap_or_default();
        TimeFaultError::new(
            ErrorCode::Validation,
            format!("scenario failed to parse{loc}: {e}"),
        )
    })?;
    Ok(doc)
}

/// Parse and validate in one step.
pub fn load_scenario(text: &str) -> Result<ScenarioDocument, TimeFaultError> {
    let doc = parse_scenario(text)?;
    doc.validate()?;
    Ok(doc)
}

impl ScenarioDocument {
    /// Validate all rules, returning every violation found.
    pub fn validate_all(&self) -> Vec<TimeFaultError> {
        let mut errs = Vec::new();
        let mut push = |path: &str, msg: String| {
            errs.push(TimeFaultError::validation(path, msg));
        };

        if self.schema_version != "1.0" {
            push(
                "/schema_version",
                format!(
                    "unsupported schema_version `{}` (expected \"1.0\")",
                    self.schema_version
                ),
            );
        }

        // --- scenario meta ---
        let id = &self.scenario.id;
        if id.is_empty() || id.len() > 64 {
            push("/scenario/id", "id must be 1..=64 characters".into());
        } else if !id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        {
            push(
                "/scenario/id",
                "id must contain only lowercase letters, digits, '-' and '_'".into(),
            );
        }
        if self.scenario.name.trim().is_empty() {
            push("/scenario/name", "name must not be empty".into());
        }
        if let Some(t) = &self.scenario.timeout {
            if let Err(e) = parse_positive_duration(t) {
                push("/scenario/timeout", e.message);
            }
        }

        // --- environment ---
        let env_tz = match Tz::from_str(&self.environment.timezone) {
            Ok(tz) => Some(tz),
            Err(_) => {
                push(
                    "/environment/timezone",
                    format!("unknown IANA timezone `{}`", self.environment.timezone),
                );
                None
            }
        };
        if let Err(e) = DateTime::parse_from_rfc3339(&self.environment.start) {
            push(
                "/environment/start",
                format!("start must be RFC 3339 with offset: {e}"),
            );
        }
        if let Some(ms) = &self.environment.monotonic_start {
            if let Err(e) = parse_non_negative_duration(ms) {
                push("/environment/monotonic_start", e.message);
            }
        }

        if self.clock.wall_clock == ClockMode::System
            || self.clock.monotonic_clock == ClockMode::System
        {
            // Allowed, but the runner reports these as non-virtual domains.
        }

        // --- steps ---
        if self.steps.is_empty() {
            push("/steps", "a scenario needs at least one step".into());
        }
        if self.steps.len() > MAX_STEPS {
            push("/steps", format!("too many steps (max {MAX_STEPS})"));
        }
        let mut step_ids = BTreeSet::new();
        for (i, step) in self.steps.iter().enumerate() {
            let base = format!("/steps/{i}");
            if let Some(sid) = &step.id {
                if sid.trim().is_empty() {
                    push(&format!("{base}/id"), "step id must not be empty".into());
                } else if !step_ids.insert(sid.clone()) {
                    push(&format!("{base}/id"), format!("duplicate step id `{sid}`"));
                }
            }
            if let Some(after) = &step.after {
                match parse_non_negative_duration(after) {
                    Ok(d) if d > chrono::Duration::days(MAX_DURATION_DAYS) => {
                        push(&format!("{base}/after"), "after exceeds 100 years".into())
                    }
                    Ok(_) => {}
                    Err(e) => push(&format!("{base}/after"), e.message),
                }
            }
            if let Some(action) = &step.wall_clock {
                validate_wall_action(&base, action, &mut push);
            }
            if let Some(action) = &step.monotonic_clock {
                match action {
                    MonoAction::Advance { duration } => {
                        if let Err(e) = parse_non_negative_duration(duration) {
                            push(&format!("{base}/monotonic_clock/duration"), e.message);
                        }
                    }
                    MonoAction::Freeze | MonoAction::Unfreeze => {}
                }
            }
            for (j, assertion) in step.assertions.iter().enumerate() {
                validate_assertion(
                    &format!("{base}/assertions/{j}"),
                    assertion,
                    env_tz,
                    &mut push,
                );
            }
        }

        // --- scheduler ---
        if let Some(sched) = &self.scheduler {
            let mut job_ids = BTreeSet::new();
            for (i, job) in sched.jobs.iter().enumerate() {
                let base = format!("/scheduler/jobs/{i}");
                if job.id.trim().is_empty() {
                    push(&format!("{base}/id"), "job id must not be empty".into());
                } else if !job_ids.insert(job.id.clone()) {
                    push(
                        &format!("{base}/id"),
                        format!("duplicate job id `{}`", job.id),
                    );
                }
                match &job.schedule {
                    ScheduleSpec::Cron { expr, timezone } => {
                        if let Err(e) = CronExpr::parse(expr) {
                            push(&format!("{base}/schedule/expr"), e);
                        }
                        if Tz::from_str(timezone).is_err() {
                            push(
                                &format!("{base}/schedule/timezone"),
                                format!("unknown IANA timezone `{timezone}`"),
                            );
                        }
                    }
                    ScheduleSpec::Interval { every } => {
                        if let Err(e) = parse_positive_duration(every) {
                            push(&format!("{base}/schedule/every"), e.message);
                        }
                    }
                    ScheduleSpec::Delay { delay } => {
                        if let Err(e) = parse_non_negative_duration(delay) {
                            push(&format!("{base}/schedule/delay"), e.message);
                        }
                    }
                }
                if let Some(d) = &job.retry_delay {
                    if let Err(e) = parse_non_negative_duration(d) {
                        push(&format!("{base}/retry_delay"), e.message);
                    }
                }
                if let Some(d) = &job.expire_after {
                    if let Err(e) = parse_positive_duration(d) {
                        push(&format!("{base}/expire_after"), e.message);
                    }
                }
                if let Some(d) = &job.duration {
                    if let Err(e) = parse_non_negative_duration(d) {
                        push(&format!("{base}/duration"), e.message);
                    }
                }
                if let Some(d) = &job.timeout {
                    if let Err(e) = parse_positive_duration(d) {
                        push(&format!("{base}/timeout"), e.message);
                    }
                }
            }
        }

        errs
    }

    /// Validate and return the first violation.
    pub fn validate(&self) -> Result<(), TimeFaultError> {
        match self.validate_all().into_iter().next() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// True when a scheduler simulation is configured and enabled.
    pub fn scheduler_enabled(&self) -> bool {
        self.scheduler.as_ref().map(|s| s.enabled).unwrap_or(false)
    }

    /// All scheduler job ids declared in the scenario.
    pub fn job_ids(&self) -> Vec<&str> {
        self.scheduler
            .as_ref()
            .map(|s| s.jobs.iter().map(|j| j.id.as_str()).collect())
            .unwrap_or_default()
    }
}

fn validate_wall_action<F: FnMut(&str, String)>(base: &str, action: &WallAction, push: &mut F) {
    let p = format!("{base}/wall_clock");
    match action {
        WallAction::Advance { duration } => {
            if let Err(e) = parse_non_negative_duration(duration) {
                push(&format!("{p}/duration"), e.message);
            }
        }
        WallAction::Rewind { duration } => {
            if let Err(e) = parse_non_negative_duration(duration) {
                push(&format!("{p}/duration"), e.message);
            }
        }
        WallAction::Jump { duration } | WallAction::NtpOffset { offset: duration } => {
            if let Err(e) = parse_duration(duration) {
                push(&format!("{p}/duration"), e.message);
            }
        }
        WallAction::Set { to } => {
            if let Err(e) = DateTime::parse_from_rfc3339(to) {
                push(&format!("{p}/to"), format!("invalid RFC 3339 instant: {e}"));
            }
        }
        WallAction::Freeze | WallAction::Unfreeze => {}
        WallAction::Rate { rate } => {
            if !rate.is_finite() || *rate < 0.0 {
                push(
                    &format!("{p}/rate"),
                    "rate must be a finite number >= 0".into(),
                );
            }
        }
        WallAction::Drift { drift_ppm } => {
            if !(-999_999..=1_000_000).contains(drift_ppm) {
                push(
                    &format!("{p}/drift_ppm"),
                    "drift_ppm must be within -999999..=1000000".into(),
                );
            }
        }
        WallAction::Tick { real } => {
            if let Err(e) = parse_non_negative_duration(real) {
                push(&format!("{p}/real"), e.message);
            }
        }
        WallAction::SyncDelay { duration } => {
            if let Err(e) = parse_non_negative_duration(duration) {
                push(&format!("{p}/duration"), e.message);
            }
        }
    }
}

fn validate_assertion<F: FnMut(&str, String)>(
    base: &str,
    a: &Assertion,
    env_tz: Option<Tz>,
    push: &mut F,
) {
    let tz_ok = |name: &Option<String>, path: &str, push: &mut F| -> Option<Tz> {
        match name {
            Some(n) => match Tz::from_str(n) {
                Ok(tz) => Some(tz),
                Err(_) => {
                    push(path, format!("unknown IANA timezone `{n}`"));
                    None
                }
            },
            None => env_tz,
        }
    };
    match a {
        Assertion::LocalTimeValid { timezone, local } => {
            tz_ok(timezone, &format!("{base}/timezone"), push);
            if let Some(l) = local {
                if timefault_time_parse_local(l).is_none() {
                    push(
                        &format!("{base}/local"),
                        format!("invalid local datetime `{l}`"),
                    );
                }
            }
        }
        Assertion::LocalTime { expected } => {
            if timefault_time_parse_local(expected).is_none() {
                push(
                    &format!("{base}/expected"),
                    format!("invalid local datetime `{expected}`"),
                );
            }
        }
        Assertion::LocalTimeIs { timezone, expected } => {
            tz_ok(&Some(timezone.clone()), &format!("{base}/timezone"), push);
            if timefault_time_parse_local(expected).is_none() {
                push(
                    &format!("{base}/expected"),
                    format!("invalid local datetime `{expected}`"),
                );
            }
        }
        Assertion::TimezoneOffset { expected, timezone } => {
            tz_ok(timezone, &format!("{base}/timezone"), push);
            if !is_offset(expected) {
                push(
                    &format!("{base}/expected"),
                    format!("invalid UTC offset `{expected}` (want +HH:MM)"),
                );
            }
        }
        Assertion::UtcTime { expected }
        | Assertion::WallBefore { expected }
        | Assertion::WallAfter { expected } => {
            if DateTime::parse_from_rfc3339(expected).is_err() {
                push(
                    &format!("{base}/expected"),
                    format!("invalid RFC 3339 instant `{expected}`"),
                );
            }
        }
        Assertion::UnixTimestamp { .. }
        | Assertion::UnixTimestampFits32BitSigned
        | Assertion::UnixTimestampOverflows32BitSigned
        | Assertion::IsLeapYear { .. }
        | Assertion::DaysInMonth { .. }
        | Assertion::MonotonicNonDecreasing
        | Assertion::ClockFrozen { .. }
        | Assertion::RateEquals { .. }
        | Assertion::DriftEquals { .. } => {}
        Assertion::Weekday { expected } => {
            const DAYS: [&str; 7] = [
                "Monday",
                "Tuesday",
                "Wednesday",
                "Thursday",
                "Friday",
                "Saturday",
                "Sunday",
            ];
            if !DAYS.contains(&expected.as_str()) {
                push(
                    &format!("{base}/expected"),
                    format!("invalid weekday `{expected}`"),
                );
            }
        }
        Assertion::LocalResolution {
            local, timezone, ..
        } => {
            tz_ok(timezone, &format!("{base}/timezone"), push);
            if timefault_time_parse_local(local).is_none() {
                push(
                    &format!("{base}/local"),
                    format!("invalid local datetime `{local}`"),
                );
            }
        }
        Assertion::MonotonicEquals { expected } | Assertion::MonotonicAtLeast { expected } => {
            if let Err(e) = parse_non_negative_duration(expected) {
                push(&format!("{base}/expected"), e.message);
            }
        }
        Assertion::SchedulerExecutions { job, .. }
        | Assertion::SchedulerAttempts { job, .. }
        | Assertion::SchedulerMaxExecutions { job, .. } => {
            if job.trim().is_empty() {
                push(&format!("{base}/job"), "job must not be empty".into());
            }
        }
        Assertion::SchedulerNoDuplicates { .. } => {}
    }
}

fn is_offset(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 6 {
        return false;
    }
    if b[0] != b'+' && b[0] != b'-' {
        return false;
    }
    if b[3] != b':' {
        return false;
    }
    b[1].is_ascii_digit()
        && b[2].is_ascii_digit()
        && b[4].is_ascii_digit()
        && b[5].is_ascii_digit()
        && (b[1] - b'0') * 10 + (b[2] - b'0') <= 14
        && (b[4] - b'0') * 10 + (b[5] - b'0') < 60
}

fn timefault_time_parse_local(s: &str) -> Option<chrono::NaiveDateTime> {
    chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S")
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M"))
        .ok()
}

/// Convenience: UTC parse helper used across crates.
pub fn parse_utc(s: &str) -> Result<DateTime<Utc>, TimeFaultError> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Utc))
        .map_err(|e| {
            TimeFaultError::new(
                ErrorCode::Validation,
                format!("invalid RFC 3339 instant `{s}`: {e}"),
            )
        })
}
