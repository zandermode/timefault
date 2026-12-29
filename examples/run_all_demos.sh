#!/usr/bin/env bash
# Run demos A-F. Build the CLI first: cargo build --release -p timefault-cli
set -u
cd "$(dirname "$0")/.."
ROOT="$(pwd)"
if [ -x "$ROOT/target/release/timefault" ] || [ -x "$ROOT/target/release/timefault.exe" ]; then
  TF="$ROOT/target/release/timefault"
else
  TF="$ROOT/target/debug/timefault"
fi
case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*)
    # Convert to Windows-style paths so native python.exe sees valid entries.
    ROOT="$(cygpath -m "$ROOT")"
    SEP=';'
    ;;
  *) SEP=':' ;;
esac
export PYTHONPATH="$ROOT/adapters/python/timefault-python${SEP}$ROOT/adapters/python/pytest-timefault${PYTHONPATH:+$SEP$PYTHONPATH}"
status=0

run_demo() {
  local name="$1"; shift
  echo "=== $name ==="
  "$@"
  local code=$?
  echo "[$name] exit code: $code"
  return 0
}

run_demo "A: Python leap-year bug detection (expected exit 1)" \
  "$TF" run --scenario scenarios/calendar/leap-year.yaml --no-store -- \
  python -m pytest examples/python/leap_year_demo/test_billing.py -p pytest_timefault -q

run_demo "B: Node.js DST scheduler (expected exit 0)" \
  "$TF" run --scenario scenarios/timezone/dst-spring-forward.yaml --no-store -- \
  node --test examples/node/dst_scheduler/scheduler.test.js

run_demo "C: Token expiry / rollback (expected exit 1)" \
  "$TF" run --scenario scenarios/security/token-expiration.yaml --no-store -- \
  python -m pytest examples/python/token_demo/test_token.py -p pytest_timefault -q

run_demo "D: 2038 boundary (expected exit 0)" \
  "$TF" run --scenario scenarios/system/unix-2038-boundary.yaml --no-store -- \
  python -m pytest examples/python/y2038_demo/test_y2038.py -p pytest_timefault -q

echo "=== E: Deterministic replay ==="
for i in 1 2 3; do
  "$TF" run --scenario scenarios/scheduler/scheduler-retry.yaml --no-store --json \
    | python -c "import sys,json; d=json.load(sys.stdin); print('run', d['status'], d['event_digest'])"
done
"$TF" run --scenario scenarios/scheduler/scheduler-retry.yaml --json >/dev/null
"$TF" replay latest || status=1

run_demo "F: Cluster skew and NTP resync (expected exit 0)" \
  "$TF" run --scenario scenarios/distributed/clock-skew-cluster.yaml --no-store

run_demo "F: NTP resync after jump and drift (expected exit 0)" \
  "$TF" run --scenario scenarios/distributed/ntp-resync-after-jump.yaml --no-store

exit $status
