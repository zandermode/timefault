# Contributing to TimeFault

Thanks for helping make time-related bugs easier to catch. Please follow the
Code of Conduct ([CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md)).

## Development setup

Requirements: Rust 1.80+ (stable), Python 3.10+, Node.js 18+ (for adapter and
demo tests). No C compiler is needed.

```bash
cargo build --workspace
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
```

Python adapter tests:

```bash
PYTHONPATH="adapters/python/timefault-python:adapters/python/pytest-timefault" \
  python -m pytest adapters/python/tests -p pytest_timefault -q
```

Node adapter tests:

```bash
(cd adapters/node && npm test)
```

Demos: `bash examples/run_all_demos.sh` (Git Bash / Linux / macOS).

## Principles

1. **Never touch the host clock.** All faults are virtual.
2. **Be honest about capabilities.** A capability is "supported" only with
   code and tests; partial support must state its exact gaps.
3. **Never silently skip.** Unsupported requirements produce exit code 3 and an
   `unsupported` run record.
4. **Scenarios are data.** Do not add fields that execute code.
5. **Determinism.** Same scenario → same event stream digest. Avoid host-time,
   randomness or hash-map iteration order in engine output.
6. **No fabricated metrics.** Performance or coverage claims need measurements.

## Adding a scenario

Add a YAML file under `scenarios/<category>/`, register it in
`crates/timefault-scenario/src/builtin.rs` (macro `include_str!`), add it to
`docs/SCENARIOS.md`, and make sure `cargo test -p timefault-runner` passes
(it executes every built-in twice and compares digests).

## Adding an adapter

See [docs/ADAPTER_DEVELOPMENT.md](docs/ADAPTER_DEVELOPMENT.md).

## Pull requests

- Keep commits focused; explain the "why" in the commit message.
- Update docs and `CHANGELOG.md` under `Unreleased`.
- Ensure CI is green on Linux, Windows and macOS.
