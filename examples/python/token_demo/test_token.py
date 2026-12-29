"""Demo C tests: token expiry and clock rollback.

Run under TimeFault:

    timefault run --scenario scenarios/security/token-expiration.yaml -- pytest ...
"""

from datetime import datetime, timedelta

from timefault_python import Clock

from token_service import NaiveTokenService, SafeTokenService


def make_clock():
    return Clock.from_rfc3339("2027-01-01T00:00:00Z", timezone_name="UTC")


def test_safe_token_valid_before_expiry():
    clock = make_clock()
    svc = SafeTokenService(clock, timedelta(hours=1))
    token = svc.issue("alice")
    clock.advance(timedelta(minutes=59))
    assert svc.is_valid(token)


def test_safe_token_expires_after_one_hour():
    clock = make_clock()
    svc = SafeTokenService(clock, timedelta(hours=1))
    token = svc.issue("alice")
    clock.advance(timedelta(hours=1))
    assert not svc.is_valid(token)


def test_rollback_cannot_resurrect_expired_token():
    clock = make_clock()
    svc = SafeTokenService(clock, timedelta(hours=1))
    token = svc.issue("alice")
    clock.advance(timedelta(hours=1))
    assert not svc.is_valid(token)
    clock.rewind_wall(timedelta(minutes=30))
    # Wall clock says 00:30, but a full hour of monotonic time has elapsed.
    assert clock.now().strftime("%H:%M") == "00:30"
    assert clock.monotonic() == 3600.0
    assert not svc.is_valid(token)


def test_naive_service_bug_detected_on_rollback():
    clock = make_clock()
    svc = NaiveTokenService(clock, timedelta(hours=1))
    token = svc.issue("alice")
    clock.advance(timedelta(hours=1))
    assert not svc.is_valid(token)
    clock.rewind_wall(timedelta(minutes=30))
    # The naive service accepts the expired token again: this assertion
    # documents the bug (the test fails on purpose until fixed).
    assert not svc.is_valid(token)


def test_clock_advances_to_scenario_final_wall_time(timefault_clock):
    # Under the token-expiration scenario the runner sets the final virtual
    # wall time to 2027-01-01T00:30:00Z after the rollback.
    import os

    assert os.environ["TIMEFAULT_SCENARIO_ID"] == "token-expiration"
    assert timefault_clock.now().strftime("%Y-%m-%dT%H:%M:%S") == "2027-01-01T00:30:00"
    assert timefault_clock.monotonic() == 3600.0
