"""TimeFault Python adapter.

Provides a deterministic, process-local virtual clock with independent wall
and monotonic domains.

Honest scope
------------
* ``Clock`` is an explicit virtual clock. Application code can read time from
  it directly (dependency injection), which is the most predictable mode.
* ``install(clock)`` patches process-local ``time`` / ``datetime`` /
  ``asyncio`` calls transparently with a pure-Python patcher (no third-party
  dependency) and returns a handle with ``uninstall()``. ``backend="time-machine"``
  optionally uses the third-party ``time-machine`` package when installed.
* C extensions, native libraries, pre-bound ``from datetime import datetime``
  names, and subprocesses calling the OS clock directly are **not**
  intercepted. See ``timefault_python.patching`` for the full list.

Environment protocol (set by ``timefault run -- <cmd>``)::

    TIMEFAULT_WALL_TIME       RFC 3339 instant of the final scenario wall time
    TIMEFAULT_START_WALL_TIME RFC 3339 instant of the scenario start
    TIMEFAULT_TIMEZONE        IANA timezone name
    TIMEFAULT_MONOTONIC_NS    final virtual monotonic clock in nanoseconds
    TIMEFAULT_SEED            deterministic seed
    TIMEFAULT_SCENARIO_ID     scenario id
    TIMEFAULT_PROTOCOL_FILE   path to the full protocol JSON (events, etc.)
"""

from __future__ import annotations

import json
import os
from dataclasses import dataclass
from datetime import datetime, timedelta, timezone as dt_timezone
from typing import Dict, List, Optional
from zoneinfo import ZoneInfo

__version__ = "0.2.0"
__all__ = ["Clock", "ClockEvent", "from_environment", "install", "protocol", "to_unix_nanos"]

NS_PER_SECOND = 1_000_000_000
INT32_MAX = 2**31 - 1
INT32_MIN = -(2**31)


def to_unix_nanos(dt: datetime) -> int:
    """Convert an aware datetime to integer nanoseconds since the Unix epoch."""
    if dt.tzinfo is None:
        raise ValueError("datetime must be timezone-aware")
    utc = dt.astimezone(dt_timezone.utc)
    delta = utc - datetime(1970, 1, 1, tzinfo=dt_timezone.utc)
    return (delta.days * 86_400 + delta.seconds) * NS_PER_SECOND + delta.microseconds * 1000


def _from_unix_nanos(nanos: int) -> datetime:
    secs, rem = divmod(nanos, NS_PER_SECOND)
    return datetime(1970, 1, 1, tzinfo=dt_timezone.utc) + timedelta(seconds=secs, microseconds=rem / 1000)


def _parse_rfc3339(value: str) -> datetime:
    text = value.strip()
    if text.endswith("Z"):
        text = text[:-1] + "+00:00"
    dt = datetime.fromisoformat(text)
    if dt.tzinfo is None:
        raise ValueError(f"instant `{value}` has no UTC offset")
    return dt.astimezone(dt_timezone.utc)


@dataclass
class ClockEvent:
    seq: int
    kind: str
    wall_before: datetime
    wall_after: datetime
    monotonic_before_ns: int
    monotonic_after_ns: int
    note: Optional[str] = None


class Clock:
    """Deterministic virtual clock with independent wall and monotonic domains.

    Wall-clock rollback actions (``rewind_wall``, ``set_wall``, negative
    ``jump_wall``) never move the monotonic clock backwards.
    """

    def __init__(
        self,
        start: datetime,
        monotonic_start_ns: int = 0,
        timezone_name: str = "UTC",
        seed: int = 0,
    ) -> None:
        if start.tzinfo is None:
            raise ValueError("start must be timezone-aware")
        self._wall_ns = to_unix_nanos(start)
        self._mono_ns = max(0, int(monotonic_start_ns))
        self._rate = 1.0
        self._drift_ppm = 0
        self._frozen = False
        self._seq = 0
        self.history: List[ClockEvent] = []
        self.timezone_name = timezone_name
        self.seed = seed

    # -- construction helpers -------------------------------------------------

    @classmethod
    def from_rfc3339(cls, value: str, timezone_name: str = "UTC", seed: int = 0) -> "Clock":
        return cls(_parse_rfc3339(value), timezone_name=timezone_name, seed=seed)

    # -- readers --------------------------------------------------------------

    def now(self) -> datetime:
        """Current wall time as an aware UTC datetime."""
        return _from_unix_nanos(self._wall_ns)

    def now_in(self, tz=None) -> datetime:
        """Current wall time in an IANA timezone name, tzinfo, or the clock's zone."""
        if tz is None:
            zone = ZoneInfo(self.timezone_name)
        elif isinstance(tz, str):
            zone = ZoneInfo(tz)
        else:
            zone = tz
        return self.now().astimezone(zone)

    def local_now(self) -> datetime:
        return self.now_in()

    def time(self) -> float:
        return self._wall_ns / NS_PER_SECOND

    def now_unix_ns(self) -> int:
        """Current wall time as integer nanoseconds since the Unix epoch."""
        return self._wall_ns

    def monotonic(self) -> float:
        return self._mono_ns / NS_PER_SECOND

    def monotonic_ns(self) -> int:
        return self._mono_ns

    @property
    def frozen(self) -> bool:
        return self._frozen

    @property
    def rate(self) -> float:
        return self._rate

    @property
    def drift_ppm(self) -> int:
        return self._drift_ppm

    def snapshot(self) -> Dict[str, object]:
        return {
            "wall": self.now().isoformat(),
            "wall_unix_ns": self._wall_ns,
            "monotonic_ns": self._mono_ns,
            "rate": self._rate,
            "drift_ppm": self._drift_ppm,
            "frozen": self._frozen,
        }

    # -- mutations ------------------------------------------------------------

    def _record(self, kind: str, wall_before: int, mono_before: int, note: Optional[str] = None) -> None:
        self._seq += 1
        self.history.append(
            ClockEvent(
                seq=self._seq,
                kind=kind,
                wall_before=_from_unix_nanos(wall_before),
                wall_after=self.now(),
                monotonic_before_ns=mono_before,
                monotonic_after_ns=self._mono_ns,
                note=note,
            )
        )

    def advance(self, duration) -> None:
        """Advance real time: wall and monotonic move together."""
        delta = self._to_ns(duration)
        if delta < 0:
            raise ValueError("advance duration must not be negative; use rewind_wall")
        wb, mb = self._wall_ns, self._mono_ns
        self._wall_ns += delta
        self._mono_ns += delta
        self._record("advance", wb, mb)

    def rewind_wall(self, duration) -> None:
        """Move wall time backwards. Monotonic time is untouched."""
        delta = self._to_ns(duration)
        if delta < 0:
            raise ValueError("rewind duration must not be negative")
        wb, mb = self._wall_ns, self._mono_ns
        self._wall_ns -= delta
        self._record("rewind", wb, mb)

    def set_wall(self, instant: datetime) -> None:
        """Set wall time to an absolute instant. Monotonic time is untouched."""
        if instant.tzinfo is None:
            raise ValueError("instant must be timezone-aware")
        wb, mb = self._wall_ns, self._mono_ns
        self._wall_ns = to_unix_nanos(instant)
        self._record("set", wb, mb)

    def jump_wall(self, duration) -> None:
        """Instantaneous signed jump of wall time. Monotonic time is untouched."""
        delta = self._to_ns(duration)
        wb, mb = self._wall_ns, self._mono_ns
        self._wall_ns += delta
        self._record("jump", wb, mb)

    def advance_monotonic(self, duration) -> None:
        delta = self._to_ns(duration)
        if delta < 0:
            raise ValueError("monotonic advance must not be negative")
        wb, mb = self._wall_ns, self._mono_ns
        self._mono_ns += delta
        self._record("advance_monotonic", wb, mb)

    def freeze(self) -> None:
        wb, mb = self._wall_ns, self._mono_ns
        self._frozen = True
        self._record("freeze", wb, mb)

    def unfreeze(self) -> None:
        wb, mb = self._wall_ns, self._mono_ns
        self._frozen = False
        self._record("unfreeze", wb, mb)

    def set_rate(self, rate: float) -> None:
        if rate < 0 or rate != rate:  # NaN check
            raise ValueError("rate must be a non-negative number")
        wb, mb = self._wall_ns, self._mono_ns
        self._rate = float(rate)
        self._record("rate", wb, mb, f"rate={rate}")

    def set_drift_ppm(self, ppm: int) -> None:
        if not -999_999 <= ppm <= 1_000_000:
            raise ValueError("drift_ppm must be within -999999..=1000000")
        wb, mb = self._wall_ns, self._mono_ns
        self._drift_ppm = int(ppm)
        self._record("drift", wb, mb, f"drift_ppm={ppm}")

    def tick(self, real_seconds: float) -> None:
        """Let `real_seconds` of host time elapse, scaled by rate + drift."""
        if real_seconds < 0:
            raise ValueError("real_seconds must not be negative")
        wb, mb = self._wall_ns, self._mono_ns
        if self._frozen:
            return
        effective = self._rate + self._drift_ppm / 1_000_000.0
        delta = round(real_seconds * NS_PER_SECOND * max(effective, 0.0))
        self._wall_ns += delta
        self._mono_ns += delta
        self._record("tick", wb, mb, f"real_ns={int(real_seconds * NS_PER_SECOND)}")

    def sleep(self, seconds: float) -> None:
        """Virtual sleep: advances the clock instead of blocking the thread."""
        if seconds < 0:
            raise ValueError("sleep length must be non-negative")
        self.advance(timedelta(seconds=seconds))

    # -- 2038 helpers ---------------------------------------------------------

    def unix_timestamp(self) -> int:
        return self._wall_ns // NS_PER_SECOND

    def fits_int32(self) -> bool:
        ts = self.unix_timestamp()
        return INT32_MIN <= ts <= INT32_MAX

    def overflows_int32(self) -> bool:
        return not self.fits_int32()

    # -- internals ------------------------------------------------------------

    @staticmethod
    def _to_ns(duration) -> int:
        if isinstance(duration, timedelta):
            return (duration.days * 86_400 + duration.seconds) * NS_PER_SECOND + duration.microseconds * 1000
        if isinstance(duration, (int, float)):
            return round(duration * NS_PER_SECOND)
        raise TypeError(f"unsupported duration type: {type(duration)!r}")


# ---------------------------------------------------------------------------
# Protocol helpers
# ---------------------------------------------------------------------------


def protocol() -> Dict[str, object]:
    """Load the protocol file written by the TimeFault runner, if present."""
    path = os.environ.get("TIMEFAULT_PROTOCOL_FILE")
    if not path:
        return {}
    with open(path, "r", encoding="utf-8") as fh:
        return json.load(fh)


def from_environment(env: Optional[Dict[str, str]] = None) -> Optional[Clock]:
    """Build a Clock from the ``TIMEFAULT_*`` environment set by the runner."""
    env = dict(os.environ if env is None else env)
    wall = env.get("TIMEFAULT_WALL_TIME")
    if not wall:
        return None
    return Clock(
        _parse_rfc3339(wall),
        monotonic_start_ns=int(env.get("TIMEFAULT_MONOTONIC_NS", "0")),
        timezone_name=env.get("TIMEFAULT_TIMEZONE", "UTC"),
        seed=int(env.get("TIMEFAULT_SEED", "0")),
    )


def install(clock: Optional[Clock] = None, *, backend: str = "patch"):
    """Install transparent process-local patching for the virtual clock.

    ``backend``:

    * ``"patch"`` (default) — pure-Python patching of ``time`` / ``datetime`` /
      asyncio loop time via :mod:`timefault_python.patching`. Returns a
      ``PatchHandle`` with ``uninstall()`` (also usable as a context manager).
    * ``"time-machine"`` — use the optional third-party ``time-machine``
      package. Returns the traveller on success or ``None`` when the package
      is not installed (nothing is patched in that case).
    * ``"auto"`` — use ``time-machine`` when importable, otherwise the
      pure-Python patcher.
    """
    clock = clock or from_environment()
    if clock is None:
        raise RuntimeError(
            "no TIMEFAULT_WALL_TIME in the environment and no clock given; "
            "run inside `timefault run -- <cmd>` or pass Clock(...)"
        )
    if backend not in ("patch", "time-machine", "auto"):
        raise ValueError(f"unknown patch backend `{backend}`; use patch, time-machine or auto")
    if backend in ("time-machine", "auto"):
        try:
            import time_machine  # type: ignore
        except ImportError:
            if backend == "time-machine":
                return None
        else:
            traveller = time_machine.travel(clock.now(), tick=False)
            traveller.start()
            return traveller
    from .patching import patch as _patch

    return _patch(clock)


def use_clock(clock: Clock):
    """Context manager binding ``clock`` to the current thread for patched functions.

    Only meaningful while :func:`install` / ``patching.patch`` is active. Lets
    parallel threads run independent virtual clocks without cross-talk.
    """
    from .patching import use_clock as _use_clock

    return _use_clock(clock)
