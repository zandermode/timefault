"""Demo D tests: 2038 boundary under a virtual clock.

Run under TimeFault:

    timefault run --scenario scenarios/system/unix-2038-boundary.yaml -- pytest ...
"""

import struct
from datetime import datetime, timedelta, timezone

import pytest

from timefault_python import Clock

from y2038 import is_expired_i32, pack_i32, pack_i64


def boundary_clock():
    return Clock.from_rfc3339("2038-01-19T03:14:07Z")


def test_max_int32_timestamp():
    c = boundary_clock()
    assert c.unix_timestamp() == 2147483647
    assert c.fits_int32()
    assert len(pack_i32(c.unix_timestamp())) == 4


def test_one_second_later_overflows_i32():
    c = boundary_clock()
    c.advance(timedelta(seconds=1))
    assert c.unix_timestamp() == 2147483648
    assert c.overflows_int32()
    # Python 3.12+ raises struct.error (older versions raised OverflowError).
    with pytest.raises((struct.error, OverflowError)):
        pack_i32(c.unix_timestamp())


def test_i64_keeps_working_after_2038():
    c = boundary_clock()
    c.advance(timedelta(seconds=1))
    raw = pack_i64(c.unix_timestamp())
    assert len(raw) == 8
    assert int.from_bytes(raw, "little", signed=True) == 2147483648


def test_scenario_env_clock_is_at_boundary(timefault_clock):
    # unix-2038-boundary ends at 2038-01-19T03:14:08Z (monotonic 1s).
    assert timefault_clock.now().strftime("%Y-%m-%dT%H:%M:%S") == "2038-01-19T03:14:08"
    assert timefault_clock.unix_timestamp() == 2147483648
    assert timefault_clock.monotonic_ns() == 1_000_000_000
