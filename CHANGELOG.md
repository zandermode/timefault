# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and this project
adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.1.0] - 2026-12-29

### Added

- Rust workspace: `timefault-core`, `timefault-clock`, `timefault-timezone`,
  `timefault-scenario`, `timefault-scheduler`, `timefault-runtime`,
  `timefault-runner`, `timefault-report`, `timefault-replay`, `timefault-sdk`,
  `timefault-cli`, and a benchmark binary.
- `VirtualClock` with independent wall and monotonic domains, rollback, jump,
  set, freeze, rate, drift, tick, NTP offset/sync delay simulation and audit
  history.
- IANA timezone engine via `chrono-tz`: unique/ambiguous/nonexistent local
  resolution, offsets, calendar helpers (leap years, ISO week, quarter and
  month ends).
- Scenario DSL 1.0 with strict parsing (`deny_unknown_fields`), semantic
  validation with JSON-pointer paths, duration parser, 5-field cron evaluator
  with DST gap/fold policy.
- 20 built-in scenarios embedded in the CLI.
- `TimerQueue` (O(log n)) and deterministic `SchedulerSim` with retry,
  timeout, expiry and duplicate detection.
- Runner with capability checks, event log, SHA-256 event digest, supervised
  command execution (timeout, environment isolation, output capture).
- Reports: JSON, Markdown, JUnit XML, self-contained HTML; file-based run
  store under `.timefault/`.
- Deterministic replay with event windowing (`--step`, `--from`, `--to`).
- CLI: `init`, `scenarios list/show`, `validate`, `run`, `report`, `replay`,
  `adapters list/inspect`, `capabilities`, `runs`.
- Python adapter `timefault-python` and pytest plugin `pytest-timefault`
  (15 tests).
- Node.js adapter `timefault-node` (14 tests).
- Rust SDK `timefault-sdk`.
- Demos A–E (Python leap-year bug, Node DST scheduler, token expiry/rollback,
  2038 boundary, deterministic replay).
- JSON Schemas for scenario, result, event and capability documents.
- Documentation set (English and Simplified Chinese) and GitHub Actions CI.

[Unreleased]: https://github.com/zandermode/timefault/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/zandermode/timefault/releases/tag/v0.1.0
