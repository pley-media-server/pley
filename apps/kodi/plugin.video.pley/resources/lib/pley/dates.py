"""Dates and times as Kodi's Regional settings have them (Settings →
Interface → Regional), written the way every Pley app writes the same
styles (packages/tv/test/fixtures/date-format.json).

The add-on keeps no Date format or Time format of its own: Kodi's region is
where its users already set them. Times follow Kodi's time format, 12 or 24
hours, in every language. Dates keep the month's name: English takes its
order (5 Dec 2026 or Dec 5, 2026) from Kodi's long date format, the other
languages write a date their own way (strings.po). Kodi offers none of the
numeric styles (05.12.2026, 2026-12-05): its short date format is numeric
in every region, and following it would turn every date into numbers.
Month and weekday names are always Pley's, in the language shown: the
caller gives them, from the strings.po files, never strftime's, which are
the C library's.

No Kodi here: words.py and livetv.py read Kodi's region and the names."""

from __future__ import annotations

import re

# A field of Kodi's formats, in strftime's terms as getRegion gives them:
# "%d", or "%-d" and "%#d" without the zero.
_FIELD = re.compile(r"%[-#_0^]?([A-Za-z])")
_STRFTIME = {"d": "d", "e": "d", "m": "m", "b": "M", "B": "M", "h": "M", "Y": "y", "y": "y", "A": "w", "a": "w"}


def _fields(pattern) -> list:
    """The fields of `pattern`, in order, as (kind, letter): a day (d), a
    month (m), a month's name (M), a year (y), a weekday (w), or another
    field (?), with its strftime letter."""
    text = pattern if isinstance(pattern, str) else ""
    return [(_STRFTIME.get(letter, "?"), letter) for letter in _FIELD.findall(text)]


def order_of(datelong) -> str:
    """Day or month first, as Kodi's long date format writes it ("%A, %d %B
    %Y" → "dmy", "%A, %B %d, %Y" → "mdy"); month first when it doesn't say,
    as English writes a date with no region."""
    kinds = [kind for kind, _ in _fields(datelong) if kind in ("d", "m", "M")]
    return "dmy" if "d" in kinds and len(kinds) > 1 and kinds[0] == "d" else "mdy"


def hours24(time_format) -> bool:
    """Whether Kodi's time format ("%H:%M:%S", "%I:%M:%S %p") is a 24-hour
    clock: not when it has a 12-hour hour or a morning and afternoon. A
    24-hour clock when Kodi doesn't say."""
    return not any(letter in "IlpP" for _, letter in _fields(time_format))


def meridiem_of(text) -> tuple:
    """Kodi's words for morning and afternoon ("AM/PM", as getRegion gives
    them); AM and PM when it has none."""
    found = [part.strip() for part in (text or "").split("/")]
    return (found[0], found[1]) if len(found) == 2 and all(found) else ("AM", "PM")


def write_time(hour: int, minute: int, hours_24: bool, meridiem=("AM", "PM")) -> str:
    """A time of day: "21:05", "09:05" on a 24-hour clock; "9:05 PM",
    "12:30 AM" on a 12-hour one."""
    if hours_24:
        return "%02d:%02d" % (hour, minute)
    return "%d:%02d %s" % (hour % 12 or 12, minute, meridiem[0 if hour < 12 else 1])


def write_date(order: str, year: int, month: int, day: int, weekday: int, form: str, month_name, weekday_name) -> str:
    """A date with the month's name, day first ("dmy") or month first
    ("mdy"), in a form: "full" with the year ("5 Dec 2026", "Dec 5, 2026"),
    "short" without it ("5 Dec", "Dec 5"), "weekday" with the day of the
    week ("Sat 5 Dec", "Sat, Dec 5"). `weekday` counts from Monday, 0, as
    Python's dates do; `month_name(month)` and `weekday_name(weekday)` give
    the language shown's short names."""
    name = month_name(month)
    if order == "dmy":
        if form == "full":
            return "%d %s %d" % (day, name, year)
        return "%s %d %s" % (weekday_name(weekday), day, name) if form == "weekday" else "%d %s" % (day, name)
    if form == "full":
        return "%s %d, %d" % (name, day, year)
    return "%s, %s %d" % (weekday_name(weekday), name, day) if form == "weekday" else "%s %d" % (name, day)
