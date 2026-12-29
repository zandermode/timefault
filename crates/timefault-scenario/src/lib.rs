//! Temporal scenario engine: model, parser, validator, cron evaluator and the
//! built-in scenario library.

pub mod builtin;
pub mod cron;
pub mod duration;
pub mod model;
pub mod validate;

pub use builtin::{builtin_scenarios, find_builtin, BuiltinScenario};
pub use cron::CronExpr;
pub use duration::{
    format_nanos, parse_duration, parse_non_negative_duration, parse_positive_duration,
};
pub use model::*;
pub use validate::{load_scenario, parse_scenario, parse_utc};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_library_has_at_least_20_valid_scenarios() {
        let all = builtin_scenarios();
        assert!(
            all.len() >= 20,
            "expected >= 20 built-in scenarios, got {}",
            all.len()
        );
        for s in all {
            let doc = parse_scenario(s.yaml)
                .unwrap_or_else(|e| panic!("built-in scenario `{}` failed to parse: {e}", s.id));
            if let Err(e) = doc.validate() {
                panic!("built-in scenario `{}` failed validation: {e}", s.id);
            }
            assert_eq!(doc.scenario.id, s.id, "built-in id mismatch");
            assert_eq!(
                doc.scenario.category, s.category,
                "category mismatch for {}",
                s.id
            );
        }
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let yaml = r#"
schema_version: "1.0"
scenario:
  id: x
  name: X
  category: clock
environment:
  timezone: UTC
  start: "2027-01-01T00:00:00Z"
steps:
  - assertions: []
  - bogus: 1
"#;
        let err = parse_scenario(yaml).unwrap_err();
        assert_eq!(err.code, timefault_core::ErrorCode::Validation);
    }

    #[test]
    fn invalid_timezone_is_reported_with_path() {
        let yaml = r#"
schema_version: "1.0"
scenario:
  id: bad-tz
  name: Bad TZ
  category: timezone
environment:
  timezone: Not/AZone
  start: "2027-01-01T00:00:00Z"
steps:
  - assertions:
      - type: local_time_valid
"#;
        let doc = parse_scenario(yaml).unwrap();
        let err = doc.validate().unwrap_err();
        assert_eq!(err.path.as_deref(), Some("/environment/timezone"));
    }

    #[test]
    fn bad_offset_and_duration_are_reported() {
        let yaml = r#"
schema_version: "1.0"
scenario:
  id: bad-fields
  name: Bad fields
  category: timezone
environment:
  timezone: UTC
  start: "2027-01-01T00:00:00Z"
steps:
  - after: "-5m"
    wall_clock:
      action: advance
      duration: "10x"
    assertions:
      - type: timezone_offset
        expected: "+9"
"#;
        let doc = parse_scenario(yaml).unwrap();
        let errs = doc.validate_all();
        assert!(errs.len() >= 3, "expected multiple errors, got {errs:?}");
        assert!(errs
            .iter()
            .any(|e| e.path.as_deref() == Some("/steps/0/after")));
        assert!(errs
            .iter()
            .any(|e| e.path.as_deref() == Some("/steps/0/wall_clock/duration")));
        assert!(errs
            .iter()
            .any(|e| e.path.as_deref() == Some("/steps/0/assertions/0/expected")));
    }

    #[test]
    fn duplicate_step_ids_are_rejected() {
        let yaml = r#"
schema_version: "1.0"
scenario:
  id: dup
  name: Dup
  category: clock
environment:
  timezone: UTC
  start: "2027-01-01T00:00:00Z"
steps:
  - id: a
    assertions: []
  - id: a
    assertions: []
"#;
        let doc = parse_scenario(yaml).unwrap();
        let err = doc.validate().unwrap_err();
        assert!(err.message.contains("duplicate step id"));
    }

    #[test]
    fn partition_and_send_actions_are_validated() {
        let yaml = r#"
schema_version: "1.0"
scenario:
  id: bad-partition
  name: Bad partition
  category: distributed
environment:
  timezone: UTC
  start: "2027-01-01T00:00:00Z"
cluster:
  nodes:
    - id: a
    - id: b
    - id: c
steps:
  - cluster:
      action: partition
      groups:
        - [a, b]
        - [a]
    assertions:
      - type: messages_delivered
        expected: 0
  - cluster:
      action: send
      from: a
      to: a
      delay: "-1s"
  - cluster:
      action: partition
      groups:
        - [a, b, c]
  - cluster:
      action: heal
    assertions:
      - type: messages_pending
        expected: 1
"#;
        let doc = parse_scenario(yaml).unwrap();
        let errs = doc.validate_all();
        let paths: Vec<_> = errs.iter().filter_map(|e| e.path.clone()).collect();
        assert!(
            errs.iter()
                .any(|e| e.path.as_deref() == Some("/steps/0/cluster/groups")
                    && e.message.contains("missing")),
            "{errs:?}"
        );
        assert!(
            errs.iter()
                .any(|e| e.path.as_deref() == Some("/steps/0/cluster/groups/1")),
            "{errs:?}"
        );
        assert!(
            errs.iter()
                .any(|e| e.path.as_deref() == Some("/steps/1/cluster")),
            "{errs:?}"
        );
        assert!(
            errs.iter()
                .any(|e| e.path.as_deref() == Some("/steps/1/cluster/delay")),
            "{errs:?}"
        );
        assert!(
            errs.iter()
                .any(|e| e.path.as_deref() == Some("/steps/2/cluster/groups")),
            "{errs:?}"
        );
        // heal and the message assertions in the last step are valid
        assert!(!paths.iter().any(|p| p.starts_with("/steps/3")));
    }

    #[test]
    fn message_assertions_require_a_cluster() {
        let yaml = r#"
schema_version: "1.0"
scenario:
  id: no-cluster
  name: No cluster
  category: clock
environment:
  timezone: UTC
  start: "2027-01-01T00:00:00Z"
steps:
  - assertions:
      - type: messages_delivered
        expected: 1
      - type: messages_dropped
        expected: 0
      - type: messages_pending
        expected: 0
"#;
        let doc = parse_scenario(yaml).unwrap();
        let errs = doc.validate_all();
        assert_eq!(errs.len(), 3, "{errs:?}");
        for (i, e) in errs.iter().enumerate() {
            let expected = format!("/steps/0/assertions/{i}");
            assert_eq!(e.path.as_deref(), Some(expected.as_str()));
        }
    }

    #[test]
    fn unsupported_schema_version_rejected() {
        let yaml = r#"
schema_version: "2.0"
scenario:
  id: future
  name: Future
  category: clock
environment:
  timezone: UTC
  start: "2027-01-01T00:00:00Z"
steps:
  - assertions: []
"#;
        let doc = parse_scenario(yaml).unwrap();
        assert!(doc.validate().is_err());
    }
}
