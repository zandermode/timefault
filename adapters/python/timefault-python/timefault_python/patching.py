"""Pure-Python transparent patching for :class:`timefault_python.Clock`.

``patch(clock)`` replaces process-local standard-library time functions with
the virtual clock:

* ``time.time`` / ``time.time_ns`` -> virtual wall clock
* ``time.monotonic`` / ``time.monotonic_ns`` -> virtual monotonic clock
* ``time.sleep`` -> virtual sleep (``clock.tick``, honours freeze/rate/drift;
  never blocks the real thread)
* ``datetime.datetime`` -> subclass whose ``now()`` / ``utcnow()`` / ``today()``
  read the virtual wall clock
* ``datetime.date.today`` -> virtual local date
* ``asyncio`` event loops created *after* patching use the virtual monotonic
  clock for ``loop.time()``; for existing loops use :func:`patch_loop`.

Honest limitations
------------------
* Names bound before patching (``from datetime import datetime``) keep the
  original class.
* C extensions, native libraries, threads created by other runtimes and
  subprocesses calling the OS clock directly are not affected.
* ``time.localtime()`` / ``time.gmtime()`` with no argument, ``time.ctime()``
  and ``time.strftime()`` without an explicit tuple still use the host clock.
* Patching is process-global; it is not thread-isolated.
"""

from __future__ import annotations

import asyncio
import datetime as _dt
import time as _time
from typing import Any, Dict, Optional

from . import Clock

_real_datetime = _dt.datetime
_real_date = _dt.date


class PatchHandle:
    """Handle returned by :func:`patch`; call :meth:`uninstall` to restore."""

    def __init__(self, clock: Clock, restore: Any) -> None:
        self.clock = clock
        self._restore = restore
        self._active = True

    @property
    def active(self) -> bool:
        return self._active

    def uninstall(self) -> None:
        if self._active:
            self._active = False
            self._restore()

    restore = uninstall

    def __enter__(self) -> "PatchHandle":
        return self

    def __exit__(self, *exc: Any) -> None:
        self.uninstall()


def _make_fake_datetime(clock: Clock, real_datetime: type) -> type:
    class FakeDatetime(real_datetime):  # type: ignore[misc, valid-type]
        @classmethod
        def now(cls, tz=None):
            cur = clock.now()
            if tz is None:
                local = cur.astimezone()
                return cls(
                    local.year,
                    local.month,
                    local.day,
                    local.hour,
                    local.minute,
                    local.second,
                    local.microsecond,
                    fold=local.fold,
                )
            local = cur.astimezone(tz)
            return cls(
                local.year,
                local.month,
                local.day,
                local.hour,
                local.minute,
                local.second,
                local.microsecond,
                tzinfo=tz,
                fold=local.fold,
            )

        @classmethod
        def utcnow(cls):
            cur = clock.now()
            return cls(cur.year, cur.month, cur.day, cur.hour, cur.minute, cur.second, cur.microsecond)

        @classmethod
        def today(cls):
            return cls.now()

    FakeDatetime.__name__ = "datetime"
    FakeDatetime.__qualname__ = "datetime"
    return FakeDatetime


def _make_fake_date(clock: Clock, real_date: type) -> type:
    class FakeDate(real_date):  # type: ignore[misc, valid-type]
        @classmethod
        def today(cls):
            local = clock.now_in().date()
            return cls(local.year, local.month, local.day)

    FakeDate.__name__ = "date"
    FakeDate.__qualname__ = "date"
    return FakeDate


def patch(clock: Clock) -> PatchHandle:
    """Patch process-local ``time`` and ``datetime`` to use ``clock``.

    Returns a :class:`PatchHandle`; call ``uninstall()`` (or use it as a
    context manager) to restore the original functions.
    """
    saved_time: Dict[str, Any] = {
        name: getattr(_time, name)
        for name in ("time", "time_ns", "monotonic", "monotonic_ns", "sleep")
    }
    saved_datetime = _dt.datetime
    saved_date = _dt.date
    saved_loop_time = asyncio.BaseEventLoop.time
    fake_datetime = _make_fake_datetime(clock, _real_datetime)
    fake_date = _make_fake_date(clock, _real_date)

    def virtual_sleep(seconds: float) -> None:
        if seconds < 0:
            raise ValueError("sleep length must be non-negative")
        clock.tick(float(seconds))

    def loop_time(self) -> float:  # noqa: ANN001
        return clock.monotonic()

    _time.time = lambda: clock.time()  # type: ignore[assignment]
    _time.time_ns = lambda: clock.now_unix_ns()  # type: ignore[assignment]
    _time.monotonic = lambda: clock.monotonic()  # type: ignore[assignment]
    _time.monotonic_ns = lambda: clock.monotonic_ns()  # type: ignore[assignment]
    _time.sleep = virtual_sleep  # type: ignore[assignment]
    _dt.datetime = fake_datetime  # type: ignore[misc]
    _dt.date = fake_date  # type: ignore[misc]
    asyncio.BaseEventLoop.time = loop_time  # type: ignore[method-assign]

    def restore() -> None:
        for name, value in saved_time.items():
            setattr(_time, name, value)
        _dt.datetime = saved_datetime  # type: ignore[misc]
        _dt.date = saved_date  # type: ignore[misc]
        asyncio.BaseEventLoop.time = saved_loop_time  # type: ignore[method-assign]

    return PatchHandle(clock, restore)


def patch_loop(clock: Clock, loop: Optional[asyncio.AbstractEventLoop] = None):
    """Make an existing asyncio event loop read monotonic time from ``clock``.

    Returns a zero-argument ``restore`` function. ``asyncio.sleep`` and
    ``loop.call_later`` schedule against ``loop.time()``, so timers fire once
    the virtual clock advances past their deadline and the loop is run again.
    """
    if loop is None:
        loop = asyncio.get_event_loop()
    previous = loop.time

    def loop_time() -> float:
        return clock.monotonic()

    loop.time = loop_time  # type: ignore[method-assign]

    def restore() -> None:
        loop.time = previous  # type: ignore[method-assign]

    return restore
