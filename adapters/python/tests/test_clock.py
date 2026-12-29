"""Unit tests for timefault_python.Clock."""

from datetime import datetime, timedelta, timezone
from zoneinfo import ZoneInfo

import pytest

from timefault_python import Clock, from_environment, protocol, to_unix_nanos


def utc(y, mo, d, h=0, mi=0, s=0):
    return datetime(y, mo, d, h, mi, s, tzinfo=timezone.utc)


def test_advance_moves_wall_and_monotonic():
    c = Clock(utc(2027, 1, 1))
    c.advance(timedelta(minutes=5))
    assert c.now() == utc(2027, 1, 1, 0, 5)
    assert c.monotonic() == 300.0


def test_rewind_never_moves_monotonic_backwards():
    c = Clock(utc(2027, 1, 1))
    c.advance(timedelta(hours=1))
    mono = c.monotonic_ns()
    c.rewind_wall(timedelta(hours=2))
    assert c.now() < utc(2027, 1, 1)
    assert c.monotonic_ns() == mono
    assert c.history[-1].monotonic_after_ns == mono
    assert c.history[-1].wall_after < c.history[-1].wall_before


def test_set_wall_keeps_monotonic():
    c = Clock(utc(2030, 1, 1))
    c.advance(timedelta(seconds=10))
    mono = c.monotonic_ns()
    c.set_wall(utc(2020, 1, 1))
    assert c.now() == utc(2020, 1, 1)
    assert c.monotonic_ns() == mono


def test_monotonic_rejects_negative_advance():
    c = Clock(utc(2027, 1, 1))
    with pytest.raises(ValueError):
        c.advance_monotonic(timedelta(seconds=-1))


def test_freeze_blocks_tick():
    c = Clock(utc(2027, 6, 15, 12))
    c.freeze()
    c.tick(600)
    assert c.now() == utc(2027, 6, 15, 12)
    assert c.monotonic_ns() == 0
    c.unfreeze()
    c.tick(5)
    assert c.now() == utc(2027, 6, 15, 12, 0, 5)


def test_drift_and_rate():
    c = Clock(utc(2027, 6, 15, 12))
    c.set_drift_ppm(-100_000)
    c.tick(10)
    assert c.monotonic() == 9.0
    c.set_rate(60.0)
    c.tick(1)
    # 59.9 virtual seconds in one real second
    assert c.monotonic_ns() == 9 * 1_000_000_000 + 59_900_000_000


def test_sleep_is_virtual():
    c = Clock(utc(2027, 1, 1))
    c.sleep(90)
    assert c.now() == utc(2027, 1, 1, 0, 1, 30)
    assert c.monotonic() == 90.0


def test_dst_gap_and_fold_with_zoneinfo():
    ny = ZoneInfo("America/New_York")
    c = Clock.from_rfc3339("2027-03-14T01:55:00-05:00", timezone_name="America/New_York")
    assert c.now_in().strftime("%H:%M %z") == "01:55 -0500"
    c.advance(timedelta(minutes=5))
    assert c.now_in(ny).strftime("%H:%M %z") == "03:00 -0400"
    # 02:30 local did not exist on that day
    gap = datetime(2027, 3, 14, 2, 30, tzinfo=ZoneInfo("America/New_York"), fold=0)
    assert gap.astimezone(timezone.utc) == utc(2027, 3, 14, 7, 30)
    # 01:30 on fall-back day is ambiguous
    early = datetime(2027, 11, 7, 1, 30, tzinfo=ZoneInfo("America/New_York"), fold=0)
    late = datetime(2027, 11, 7, 1, 30, tzinfo=ZoneInfo("America/New_York"), fold=1)
    assert early.utcoffset() == timedelta(hours=-4)
    assert late.utcoffset() == timedelta(hours=-5)
    # Same tzinfo + same wall time compare equal in Python; convert to UTC to
    # see the two distinct instants.
    assert early.astimezone(timezone.utc) != late.astimezone(timezone.utc)
    assert early.astimezone(timezone.utc) == utc(2027, 11, 7, 5, 30)
    assert late.astimezone(timezone.utc) == utc(2027, 11, 7, 6, 30)


def test_2038_helpers():
    c = Clock(utc(2038, 1, 19, 3, 14, 7))
    assert c.unix_timestamp() == 2147483647
    assert c.fits_int32()
    assert not c.overflows_int32()
    c.advance(timedelta(seconds=1))
    assert c.unix_timestamp() == 2147483648
    assert c.overflows_int32()


def test_from_environment_and_protocol(tmp_path, monkeypatch):
    c = from_environment({})
    assert c is None
    env = {
        "TIMEFAULT_WALL_TIME": "2027-01-01T00:30:00+00:00",
        "TIMEFAULT_MONOTONIC_NS": "3600000000000",
        "TIMEFAULT_TIMEZONE": "UTC",
        "TIMEFAULT_SEED": "19",
    }
    c = from_environment(env)
    assert c is not None
    assert c.now() == utc(2027, 1, 1, 0, 30)
    assert c.monotonic_ns() == 3_600_000_000_000
    assert c.seed == 19

    p = tmp_path / "protocol.json"
    p.write_text('{"run_id": "r1", "events": []}', encoding="utf-8")
    monkeypatch.setenv("TIMEFAULT_PROTOCOL_FILE", str(p))
    assert protocol()["run_id"] == "r1"


def test_to_unix_nanos_negative_epoch():
    assert to_unix_nanos(utc(1969, 12, 31, 23, 59, 59)) == -1_000_000_000


def test_naive_datetime_rejected():
    with pytest.raises(ValueError):
        Clock(datetime(2027, 1, 1))
