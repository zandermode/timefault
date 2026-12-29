"""Demo A tests: TimeFault catches the leap-year bugs in billing.py."""

from datetime import date, timedelta

from billing import days_in_month, is_month_end, next_day


def test_clock_is_at_leap_day(timefault_clock):
    # TimeFault's leap-year scenario ends at 2028-03-01T12:00:00Z; the start
    # instant is provided via TIMEFAULT_START_WALL_TIME.
    import os
    from datetime import datetime

    start = datetime.fromisoformat(os.environ["TIMEFAULT_START_WALL_TIME"])
    timefault_clock.set_wall(start)
    assert timefault_clock.now().isoformat().startswith("2028-02-29T12:00:00")


def test_february_2028_has_29_days(timefault_clock):
    # Fails with the buggy implementation (returns 28).
    assert days_in_month(2028, 2) == 29


def test_february_29_is_a_valid_day():
    d = date(2028, 2, 29)
    assert is_month_end(d)
    assert next_day(date(2028, 2, 28)) == date(2028, 2, 29)


def test_day_after_feb_29_is_march_1():
    assert next_day(date(2028, 2, 29)) == date(2028, 3, 1)


def test_virtual_clock_advances_to_march(timefault_clock):
    timefault_clock.set_wall(timefault_clock.now().replace(month=2, day=28, hour=23, minute=59, second=50))
    timefault_clock.sleep(20)
    assert timefault_clock.now().strftime("%Y-%m-%dT%H:%M:%S") == "2028-02-29T00:00:10"
