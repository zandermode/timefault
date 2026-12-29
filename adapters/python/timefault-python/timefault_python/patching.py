"""Pure-Python transparent patching for :class:`timefault_python.Clock`.

``patch(clock)`` replaces process-local standard-library time functions with
the virtual clock:

* ``time.time`` / ``time.time_ns`` -> virtual wall clock
* ``time.monotonic`` / ``time.monotonic_ns`` -> virtual monotonic clock
* ``time.sleep`` -> virtual sleep (``clock.tick``, honours freeze/rate/drift;
  never blocks the real thread)
* ``time.localtime()`` / ``time.gmtime()`` / ``time.ctime()`` /
  ``time.asctime()`` / ``time.strftime(fmt)`` **without** an explicit time
  argument -> derived from the virtual wall clock
* ``time.clock_gettime`` / ``time.clock_gettime_ns`` (POSIX) -> virtual wall or
  monotonic clock depending on the clock id
* ``datetime.datetime`` -> subclass whose ``now()`` / ``utcnow()`` / ``today()``
  read the virtual wall clock
* ``datetime.date.today`` -> virtual local date
* ``asyncio`` event loops created *after* patching use the virtual monotonic
  clock for ``loop.time()``; for existing loops use :func:`patch_loop`.

Thread isolation
----------------
``patch(clock)`` installs a process-wide default clock. Any thread can call
:func:`use_clock` (a context manager) to bind a different clock for that
thread only; all patched functions then read the thread-local clock. This
makes it possible to run independent virtual clocks in parallel threads
without cross-talk.

Honest limitations
------------------
* Names bound before patching (``from datetime import datetime``,
  ``from time import time``) keep the original object. Import the module and
  call ``datetime.datetime.now()`` / ``time.time()`` after patching instead.
* C extensions, native libraries, threads created by other runtimes and
  subprocesses calling the OS clock directly are not affected.
* ``time.mktime``, ``time.process_time``, ``time.perf_counter`` and
  ``time.thread_time`` still use the host clock.
"""

from __future__ import annotations

import asyncio
import contextlib
import datetime as _dt
import threading
import time as _time
from typing import Any, Dict, Iterator, Optional

from . import Clock

_real_datetime = _dt.datetime
_real_date = _dt.date

_default_clock: Optional[Clock] = None
_thread_state = threading.local()


def current_clock() -> Clock:
    """Return the clock currently active for this thread.

    A thread-local clock set with :func:`use_clock` wins over the process-wide
    default installed by :func:`patch`. Raises ``RuntimeError`` when no clock
    is active.
    """
    local = getattr(_thread_state, "clock", None)
    if local is not None:
        return local
    if _default_clock is not None:
        return _default_clock
    raise RuntimeError(
        "no virtual clock is active; call timefault_python.patching.patch(clock) first"
    )


@contextlib.contextmanager
def use_clock(clock: Clock) -> Iterator[Clock]:
    """Bind ``clock`` to the current thread for the duration of the block.

    All patched ``time`` / ``datetime`` functions called from this thread read
    ``clock`` instead of the process-wide default. Other threads are unaffected.
    """
    previous = getattr(_thread_state, "clock", None)
    _thread_state.clock = clock
    try:
        yield clock
    finally:
        if previous is None:
            try:
                del _thread_state.clock
            except AttributeError:
                pass
        else:
            _thread_state.clock = previous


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


def _make_fake_datetime(real_datetime: type) -> type:
    class FakeDatetime(real_datetime):  # type: ignore[misc, valid-type]
        @classmethod
        def now(cls, tz=None):
            cur = current_clock().now()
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
            cur = current_clock().now()
            return cls(
                cur.year, cur.month, cur.day, cur.hour, cur.minute, cur.second, cur.microsecond
            )

        @classmethod
        def today(cls):
            return cls.now()

    FakeDatetime.__name__ = "datetime"
    FakeDatetime.__qualname__ = "datetime"
    return FakeDatetime


def _make_fake_date(real_date: type) -> type:
    class FakeDate(real_date):  # type: ignore[misc, valid-type]
        @classmethod
        def today(cls):
            local = current_clock().now_in().date()
            return cls(local.year, local.month, local.day)

    FakeDate.__name__ = "date"
    FakeDate.__qualname__ = "date"
    return FakeDate


def patch(clock: Clock) -> PatchHandle:
    """Patch process-local ``time`` and ``datetime`` to use ``clock``.

    Returns a :class:`PatchHandle`; call ``uninstall()`` (or use it as a
    context manager) to restore the original functions. Threads may override
    the clock locally with :func:`use_clock`.
    """
    global _default_clock
    patched_time_names = (
        "time",
        "time_ns",
        "monotonic",
        "monotonic_ns",
        "sleep",
        "localtime",
        "gmtime",
        "ctime",
        "asctime",
        "strftime",
    )
    optional_time_names = ("clock_gettime", "clock_gettime_ns")
    saved_time: Dict[str, Any] = {
        name: getattr(_time, name) for name in patched_time_names
    }
    for name in optional_time_names:
        if hasattr(_time, name):
            saved_time[name] = getattr(_time, name)
    saved_datetime = _dt.datetime
    saved_date = _dt.date
    saved_loop_time = asyncio.BaseEventLoop.time
    fake_datetime = _make_fake_datetime(_real_datetime)
    fake_date = _make_fake_date(_real_date)

    real_localtime = saved_time["localtime"]
    real_gmtime = saved_time["gmtime"]
    real_ctime = saved_time["ctime"]
    real_asctime = saved_time["asctime"]
    real_strftime = saved_time["strftime"]

    def virtual_sleep(seconds: float) -> None:
        if seconds < 0:
            raise ValueError("sleep length must be non-negative")
        current_clock().tick(float(seconds))

    def virtual_localtime(secs: Optional[float] = None):
        if secs is None:
            secs = current_clock().time()
        return real_localtime(secs)

    def virtual_gmtime(secs: Optional[float] = None):
        if secs is None:
            secs = current_clock().time()
        return real_gmtime(secs)

    def virtual_ctime(secs: Optional[float] = None):
        if secs is None:
            secs = current_clock().time()
        return real_ctime(secs)

    def virtual_asctime(t: Optional[Any] = None):
        if t is None:
            t = real_localtime(current_clock().time())
        return real_asctime(t)

    def virtual_strftime(fmt: str, t: Optional[Any] = None):
        if t is None:
            t = real_localtime(current_clock().time())
        return real_strftime(fmt, t)

    def loop_time(self) -> float:  # noqa: ANN001
        return current_clock().monotonic()

    _default_clock = clock
    _time.time = lambda: current_clock().time()  # type: ignore[assignment]
    _time.time_ns = lambda: current_clock().now_unix_ns()  # type: ignore[assignment]
    _time.monotonic = lambda: current_clock().monotonic()  # type: ignore[assignment]
    _time.monotonic_ns = lambda: current_clock().monotonic_ns()  # type: ignore[assignment]
    _time.sleep = virtual_sleep  # type: ignore[assignment]
    _time.localtime = virtual_localtime  # type: ignore[assignment]
    _time.gmtime = virtual_gmtime  # type: ignore[assignment]
    _time.ctime = virtual_ctime  # type: ignore[assignment]
    _time.asctime = virtual_asctime  # type: ignore[assignment]
    _time.strftime = virtual_strftime  # type: ignore[assignment]
    if hasattr(_time, "clock_gettime"):
        real_clock_gettime = saved_time["clock_gettime"]

        def virtual_clock_gettime(clk_id: int) -> float:
            if clk_id in _wall_clock_ids():
                return current_clock().time()
            if clk_id in _monotonic_clock_ids():
                return current_clock().monotonic()
            return real_clock_gettime(clk_id)

        _time.clock_gettime = virtual_clock_gettime  # type: ignore[assignment]
    if hasattr(_time, "clock_gettime_ns"):
        real_clock_gettime_ns = saved_time["clock_gettime_ns"]

        def virtual_clock_gettime_ns(clk_id: int) -> int:
            if clk_id in _wall_clock_ids():
                return current_clock().now_unix_ns()
            if clk_id in _monotonic_clock_ids():
                return current_clock().monotonic_ns()
            return real_clock_gettime_ns(clk_id)

        _time.clock_gettime_ns = virtual_clock_gettime_ns  # type: ignore[assignment]
    _dt.datetime = fake_datetime  # type: ignore[misc]
    _dt.date = fake_date  # type: ignore[misc]
    asyncio.BaseEventLoop.time = loop_time  # type: ignore[method-assign]

    def restore() -> None:
        global _default_clock
        for name, value in saved_time.items():
            setattr(_time, name, value)
        _dt.datetime = saved_datetime  # type: ignore[misc]
        _dt.date = saved_date  # type: ignore[misc]
        asyncio.BaseEventLoop.time = saved_loop_time  # type: ignore[method-assign]
        if _default_clock is clock:
            _default_clock = None

    return PatchHandle(clock, restore)


def _wall_clock_ids():
    ids = set()
    for name in ("CLOCK_REALTIME", "CLOCK_REALTIME_COARSE"):
        value = getattr(_time, name, None)
        if value is not None:
            ids.add(value)
    return ids


def _monotonic_clock_ids():
    ids = set()
    for name in (
        "CLOCK_MONOTONIC",
        "CLOCK_MONOTONIC_RAW",
        "CLOCK_MONOTONIC_COARSE",
        "CLOCK_BOOTTIME",
    ):
        value = getattr(_time, name, None)
        if value is not None:
            ids.add(value)
    return ids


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
