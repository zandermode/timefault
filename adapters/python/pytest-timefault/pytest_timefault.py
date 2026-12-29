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
``--timefault-patch``   patch ``time`` / ``datetime`` / asyncio loop time for the
                        session. Bare flag uses the built-in pure-Python patcher;
                        values: ``patch`` (default), ``time-machine`` (optional
                        third-party package; fails loudly if missing), ``auto``.

Known limitation: C extensions that call the OS clock are not intercepted.
See ``timefault adapters inspect python``.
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
        help=(
            "Patch time/datetime/asyncio loop time for the session using the "
            "built-in pure-Python patcher."
        ),
    )
    group.addoption(
        "--timefault-patch-backend",
        action="store",
        default=None,
        choices=["patch", "time-machine", "auto"],
        help=(
            "Backend for transparent patching (implies --timefault-patch): "
            "`patch` (pure Python), `time-machine` (optional third-party package; "
            "fails loudly if missing) or `auto` (prefer time-machine when installed)."
        ),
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


@pytest.fixture(scope="session", autouse=True)
def _timefault_patch_state(request):
    enabled = request.config.getoption("--timefault-patch")
    backend = request.config.getoption("--timefault-patch-backend")
    if not enabled and not backend:
        yield None
        return
    backend = backend or "patch"
    clock = from_environment()
    if clock is None:
        now = request.config.getoption("--timefault-now")
        clock = Clock.from_rfc3339(now) if now else Clock(_real_now())
    from timefault_python import install

    handle = install(clock, backend=backend)
    if handle is None:
        pytest.fail(
            "--timefault-patch=time-machine requires the optional `time-machine` package "
            "(pip install time-machine) or use --timefault-patch (pure Python); nothing was patched",
            pytrace=False,
        )
    yield handle
    if hasattr(handle, "uninstall"):
        handle.uninstall()
    else:
        handle.stop()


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
