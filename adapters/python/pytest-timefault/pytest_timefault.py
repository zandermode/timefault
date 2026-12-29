"""pytest plugin for TimeFault.

Fixtures
--------
``timefault_clock`` / ``tf_clock``
    A fresh :class:`timefault_python.Clock` for each test.

Resolution order for the initial instant:

1. ``--timefault-now=<RFC 3339>`` command-line option
2. ``TIMEFAULT_WALL_TIME`` environment variable (set by ``timefault run -- pytest ...``)
3. the real UTC time (when pytest is run standalone)

Options
-------
``--timefault-now``     initial virtual wall time
``--timefault-tz``      IANA timezone used by ``clock.now_in()``
``--timefault-patch``   try to enable the optional ``time-machine`` backend
                        (fails the session loudly if time-machine is missing)

Known limitation: asyncio timers and C extensions that call the OS clock are
not intercepted. See ``timefault adapters inspect python``.
"""

from __future__ import annotations

import os
from datetime import datetime, timezone as dt_timezone
from typing import Optional

import pytest

from timefault_python import Clock, from_environment

__version__ = "0.1.0"


def pytest_addoption(parser):
    group = parser.getgroup("timefault")
    group.addoption(
        "--timefault-now",
        action="store",
        default=None,
        help="Initial virtual wall time (RFC 3339) for the timefault_clock fixture.",
    )
    group.addoption(
        "--timefault-tz",
        action="store",
        default=None,
        help="IANA timezone name used by the timefault_clock fixture.",
    )
    group.addoption(
        "--timefault-patch",
        action="store_true",
        default=False,
        help="Patch time/datetime transparently via the optional time-machine package.",
    )


def pytest_configure(config):
    config.addinivalue_line(
        "markers",
        "timefault: test uses TimeFault virtual time",
    )


def pytest_report_header(config):
    wall = os.environ.get("TIMEFAULT_WALL_TIME")
    if wall:
        return [
            f"timefault: virtual wall {wall} "
            f"(tz={os.environ.get('TIMEFAULT_TIMEZONE', 'UTC')}, "
            f"scenario={os.environ.get('TIMEFAULT_SCENARIO_ID', '?')}, "
            f"seed={os.environ.get('TIMEFAULT_SEED', '0')})"
        ]
    return ["timefault: no TIMEFAULT_WALL_TIME in environment; fixtures start at real UTC time"]


def _real_now() -> datetime:
    return datetime.now(dt_timezone.utc)


@pytest.fixture(scope="session")
def _timefault_patch_state(request):
    if not request.config.getoption("--timefault-patch"):
        yield None
        return
    clock = from_environment()
    if clock is None:
        now = request.config.getoption("--timefault-now")
        clock = Clock.from_rfc3339(now) if now else Clock(_real_now())
    try:
        import time_machine  # type: ignore  # noqa: F401
    except ImportError as exc:  # pragma: no cover - depends on environment
        pytest.fail(
            "--timefault-patch requires the optional `time-machine` package "
            "(pip install time-machine); nothing was patched",
            pytrace=False,
        )
        raise exc
    traveller = time_machine.travel(clock.now(), tick=False)
    traveller.start()
    yield traveller
    traveller.stop()


@pytest.fixture
def timefault_clock(request, _timefault_patch_state) -> Clock:
    """Return a fresh virtual clock for this test."""
    now = request.config.getoption("--timefault-now")
    tz = request.config.getoption("--timefault-tz")
    if now:
        clock = Clock.from_rfc3339(now, timezone_name=tz or "UTC")
    else:
        clock = from_environment()
        if clock is None:
            clock = Clock(_real_now(), timezone_name=tz or "UTC")
        elif tz:
            clock.timezone_name = tz
    return clock


@pytest.fixture
def tf_clock(timefault_clock) -> Clock:
    """Short alias for :func:`timefault_clock`."""
    return timefault_clock
