"""Tests for the pure-Python transparent patcher and asyncio loop support."""

import asyncio
import datetime as dt
import os
import subprocess
import sys
import textwrap
import time
from pathlib import Path

from timefault_python import Clock, install
from timefault_python.patching import patch, patch_loop


def _clock():
    return Clock.from_rfc3339("2027-03-14T01:30:00-05:00", timezone_name="America/New_York")


def test_patch_time_module_reads_virtual_clock():
    clock = _clock()
    real_before = time.time()
    with patch(clock):
        assert abs(time.time() - clock.time()) < 1e-6
        assert time.time_ns() == clock.now_unix_ns()
        assert time.monotonic() == 0.0
        clock.advance(90)
        assert time.monotonic() == 90.0
        assert time.monotonic_ns() == 90 * 10**9
        clock.rewind_wall(3600)
        # wall went back, monotonic did not
        assert time.time() == clock.time()
        assert time.monotonic() == 90.0
    # restored after context exit
    assert abs(time.time() - real_before) < 5.0


def test_patched_sleep_is_virtual_and_honours_freeze():
    clock = _clock()
    with patch(clock):
        time.sleep(30)
        assert clock.monotonic() == 30.0
        clock.freeze()
        time.sleep(30)
        assert clock.monotonic() == 30.0
        clock.unfreeze()
        clock.set_rate(2.0)
        time.sleep(10)
        assert clock.monotonic() == 50.0


def test_patched_datetime_now_and_today():
    clock = _clock()
    with patch(clock):
        now = dt.datetime.now(dt.timezone.utc)
        assert now.isoformat() == "2027-03-14T06:30:00+00:00"
        local = dt.datetime.now(dt.timezone(dt.timedelta(hours=-5)))
        assert local.isoformat() == "2027-03-14T01:30:00-05:00"
        host_local = clock.now().astimezone()
        naive = dt.datetime.now()
        assert (naive.year, naive.month, naive.day, naive.hour, naive.minute) == (
            host_local.year,
            host_local.month,
            host_local.day,
            host_local.hour,
            host_local.minute,
        )
        assert dt.datetime.utcnow() == dt.datetime(2027, 3, 14, 6, 30, 0)
        assert dt.date.today() == clock.now_in().date()
        clock.advance(86400)
        assert dt.date.today() == clock.now_in().date()
    assert dt.datetime.now().year >= 2026


def test_install_returns_handle_and_uninstalls():
    clock = _clock()
    handle = install(clock, backend="patch")
    try:
        assert handle.active
        assert abs(time.time() - clock.time()) < 1e-6
    finally:
        handle.uninstall()
    assert not handle.active
    assert abs(time.time() - clock.time()) > 1.0


def test_patch_loop_controls_asyncio_timers():
    clock = _clock()
    loop = asyncio.new_event_loop()
    restore = patch_loop(clock, loop)
    try:
        fired = []

        async def worker():
            await asyncio.sleep(3600)
            fired.append(loop.time())
            return "done"

        task = loop.create_task(worker())
        loop.run_until_complete(asyncio.sleep(0))
        assert not task.done()
        assert fired == []
        clock.advance(3599)
        loop.run_until_complete(asyncio.sleep(0))
        assert not task.done()
        clock.advance(1)
        result = loop.run_until_complete(task)
        assert result == "done"
        assert fired == [3600.0]
    finally:
        restore()
        loop.close()


def test_patch_affects_new_event_loop_time():
    clock = _clock()
    with patch(clock):
        loop = asyncio.new_event_loop()
        try:
            assert loop.time() == 0.0
            clock.advance(42)
            assert loop.time() == 42.0
        finally:
            loop.close()


def test_pytest_plugin_pure_python_patch_subprocess(tmp_path):
    test_file = tmp_path / "test_patched.py"
    test_file.write_text(
        textwrap.dedent(
            """
            import datetime as dt
            import time

            def test_patched_time_and_datetime():
                assert time.strftime("%Y-%m-%d", time.gmtime(time.time())) == "2027-01-01"
                now = dt.datetime.now(dt.timezone.utc)
                assert now.isoformat() == "2027-01-01T00:30:00+00:00"
                assert dt.date.today() == dt.date(2027, 1, 1)

            def test_patched_sleep_advances(timefault_clock):
                before = time.monotonic()
                time.sleep(5)
                assert time.monotonic() == before + 5
            """
        ),
        encoding="utf-8",
    )
    repo = Path(__file__).resolve().parents[3]
    py_path = os.pathsep.join(
        [
            str(repo / "adapters" / "python" / "timefault-python"),
            str(repo / "adapters" / "python" / "pytest-timefault"),
        ]
    )
    env = dict(os.environ)
    env.update(
        {
            "PYTHONPATH": py_path + os.pathsep + env.get("PYTHONPATH", ""),
            "TIMEFAULT_WALL_TIME": "2027-01-01T00:30:00+00:00",
            "TIMEFAULT_MONOTONIC_NS": "0",
            "TIMEFAULT_TIMEZONE": "UTC",
            "TIMEFAULT_SCENARIO_ID": "patched-demo",
            "TIMEFAULT_SEED": "7",
        }
    )
    result = subprocess.run(
        [sys.executable, "-m", "pytest", "-p", "pytest_timefault", "--timefault-patch", str(test_file)],
        # `--timefault-patch` is a boolean flag, so the test path is not consumed.
        capture_output=True,
        text=True,
        env=env,
        cwd=str(tmp_path),
    )
    assert result.returncode == 0, result.stdout + "\n" + result.stderr
    assert "2 passed" in result.stdout


def test_patched_localtime_gmtime_ctime_strftime_without_args():
    clock = Clock.from_rfc3339("2027-03-14T06:30:15Z", timezone_name="UTC")
    with patch(clock):
        assert time.gmtime()[:6] == (2027, 3, 14, 6, 30, 15)
        assert time.localtime(clock.time())[:6] == time.localtime()[:6]
        assert time.strftime("%Y-%m-%dT%H:%M:%S", time.gmtime()) == "2027-03-14T06:30:15"
        assert time.strftime("%Y-%m-%d") == time.strftime("%Y-%m-%d", time.localtime())
        assert "2027" in time.ctime()
        assert time.asctime() == time.asctime(time.localtime())
        clock.advance(3600)
        assert time.gmtime()[:6] == (2027, 3, 14, 7, 30, 15)
        assert time.strftime("%H:%M", time.gmtime()) == "07:30"


def test_patched_clock_gettime_when_available():
    clock = Clock.from_rfc3339("2027-01-01T00:00:10Z")
    with patch(clock):
        if hasattr(time, "clock_gettime") and hasattr(time, "CLOCK_REALTIME"):
            assert abs(time.clock_gettime(time.CLOCK_REALTIME) - clock.time()) < 1e-6
        if hasattr(time, "clock_gettime_ns") and hasattr(time, "CLOCK_MONOTONIC"):
            clock.advance(2)
            assert time.clock_gettime_ns(time.CLOCK_MONOTONIC) == 2 * 10**9


def test_thread_local_clocks_are_isolated():
    import threading

    from timefault_python import use_clock

    base = Clock.from_rfc3339("2027-01-01T00:00:00Z")
    other = Clock.from_rfc3339("2030-06-15T12:00:00Z")
    results = {}
    barrier = threading.Barrier(2)

    def worker(name, clock):
        with use_clock(clock):
            barrier.wait()
            before = time.time()
            clock.advance(60)
            results[name] = (before, time.time(), dt.datetime.now(dt.timezone.utc).year)

    with patch(base):
        t1 = threading.Thread(target=worker, args=("base", base))
        t2 = threading.Thread(target=worker, args=("other", other))
        t1.start()
        t2.start()
        t1.join()
        t2.join()
        # Main thread still sees the process-wide default clock.
        assert dt.datetime.now(dt.timezone.utc).year == 2027

    base_before, base_after, base_year = results["base"]
    other_before, other_after, other_year = results["other"]
    assert base_after - base_before == 60
    assert other_after - other_before == 60
    assert base_year == 2027
    assert other_year == 2030
    assert abs(other_before - other.time()) <= 60
