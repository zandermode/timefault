"""Demo A: a deliberately buggy billing date helper.

The bugs are realistic mistakes that only show up on temporal boundaries:

* ``days_in_month`` hardcodes 28 days for February.
* ``next_day`` assumes February 28 is always the last day of February.

Run under TimeFault with the ``leap-year`` scenario to watch the tests fail:

    timefault run --scenario scenarios/calendar/leap-year.yaml -- pytest ...
"""

from datetime import date, timedelta


def days_in_month(year: int, month: int) -> int:
    if month in (1, 3, 5, 7, 8, 10, 12):
        return 31
    if month in (4, 6, 9, 11):
        return 30
    # BUG: ignores leap years.
    return 28


def next_day(d: date) -> date:
    # BUG: skips February 29 in leap years.
    if d.month == 2 and d.day == 28:
        return date(d.year, 3, 1)
    return d + timedelta(days=1)


def is_month_end(d: date) -> bool:
    return d.day == days_in_month(d.year, d.month)
