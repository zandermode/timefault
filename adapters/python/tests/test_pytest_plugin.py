"""Tests for the pytest-timefault plugin (fixtures + options)."""

import os
import subprocess
import sys
import textwrap
from pathlib import Path

from datetime import timedelta


def test_fixture_uses_environment_wall_time(timefault_clock):
    # Run with TIMEFAULT_WALL_TIME set via conftest below when executed through
    # the suite helper; here we only assert the fixture is a usable Clock.
    assert timefault_clock.now().tzinfo is not None
    before = timefault_clock.now()
    timefault_clock.advance(timedelta(minutes=5))
    assert timefault_clock.now() == before + timedelta(minutes=5)


def test_tf_clock_alias(tf_clock):
    assert tf_clock.monotonic_ns() == 0
    tf_clock.rewind_wall(timedelta(hours=1))
    assert tf_clock.monotonic_ns() == 0


def test_plugin_isolated_under_subprocess(tmp_path):
    """End-to-end: run pytest in a subprocess with TIMEFAULT_* env set."""
    test_file = tmp_path / "test_env.py"
    test_file.write_text(
        textwrap.dedent(
            """
            from datetime import timedelta

            def test_virtual_wall_from_env(timefault_clock):
                assert timefault_clock.now().isoformat().startswith("2027-01-01T00:30:00")
                assert timefault_clock.monotonic_ns() == 3600 * 10**9
                timefault_clock.advance(timedelta(seconds=1))
                assert timefault_clock.now().second == 1

            def test_rewind_keeps_monotonic(timefault_clock):
                mono = timefault_clock.monotonic_ns()
                timefault_clock.rewind_wall(timedelta(hours=5))
                assert timefault_clock.monotonic_ns() == mono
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
            "TIMEFAULT_MONOTONIC_NS": "3600000000000",
            "TIMEFAULT_TIMEZONE": "UTC",
            "TIMEFAULT_SCENARIO_ID": "token-expiration",
            "TIMEFAULT_SEED": "19",
        }
    )
    result = subprocess.run(
        [sys.executable, "-m", "pytest", "-p", "pytest_timefault", str(test_file)],
        capture_output=True,
        text=True,
        env=env,
        cwd=str(tmp_path),
    )
    assert result.returncode == 0, result.stdout + "\n" + result.stderr
    assert "2 passed" in result.stdout
    assert "timefault: virtual wall 2027-01-01T00:30:00+00:00" in result.stdout
