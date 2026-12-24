"""Title logos: a movie's or a show's name drawn as a picture (the server's
logo_url), which pley's window shows in place of the name on Home's hero
and an item's page. How big one is drawn, the address it is asked at, and
which have loaded or failed.

Kodi can't tell the add-on that a picture failed to load, so a logo is
fetched through the service's proxy first; only one that came whole is
given to Kodi, and the name shows in place of the rest."""

from __future__ import annotations

import struct
import threading

from . import api

# Width ÷ height while a logo isn't measured yet, and the range a logo's
# is held to.
ASSUMED_ASPECT = 3.0
NARROWEST, WIDEST = 0.8, 8.0
# The box a logo is drawn in on a hero: the name's (928 × 164, its two
# lines), the logo's foot where the name's last line sat.
MAX_WIDTH, MAX_HEIGHT = 928, 164
# The server's picture sizes, by width.
BUCKETS = (160, 240, 320, 480, 640, 960, 1280, 1920)
# How long a hero's slot waits empty for its logo before the name shows.
WAIT = 0.4


def aspect_of(value):
    """A logo's width ÷ height as the server says it (logo_aspect), or None
    while it isn't measured."""
    if isinstance(value, bool) or not isinstance(value, (int, float)) or value <= 0:
        return None
    return float(value)


def size(aspect, max_width: int = MAX_WIDTH, max_height: int = MAX_HEIGHT) -> tuple:
    """(width, height) a logo is drawn at in its box. Its area grows with the
    square root of its aspect, so a square emblem and an 8:1 wordmark weigh
    about the same."""
    a = min(max(aspect_of(aspect) or ASSUMED_ASPECT, NARROWEST), WIDEST)
    width = min(max_width, max_height * a, (0.5 * max_width * max_height * a) ** 0.5)
    return int(round(width)), int(round(width / a))


def asked_width(width: int) -> int:
    """The width a logo drawn `width` pixels wide is asked at: twice that,
    for a 4K screen, in the server's smallest bucket that holds it."""
    return next((b for b in BUCKETS if b >= 2 * width), BUCKETS[-1])


def logo_path(item: dict, seasons: bool = True):
    """The logo of the title a hero names, "/api/…", or None: a movie's or
    a show's own; an episode's or (`seasons`) a season's is its show's,
    where the show's name is the one shown big."""
    url = (item or {}).get("logo_url")
    if not url:
        return None
    kind = item.get("kind")
    if kind in ("movie", "show"):
        return url
    if kind == "episode" and item.get("grandparent_title"):
        return url
    if kind == "season" and seasons and item.get("parent_title"):
        return url
    return None


def address(path, aspect, light: bool, max_width: int = MAX_WIDTH, max_height: int = MAX_HEIGHT):
    """The server's address of a logo at the size it is drawn (the whole
    box's while its aspect is unknown), for a light theme's page or a dark
    one's: the server turns around one that would vanish on it."""
    if not path:
        return None
    width = size(aspect, max_width, max_height)[0] if aspect_of(aspect) else max_width
    return "%s%sw=%d&on=%s" % (path, "&" if "?" in path else "?", asked_width(width), "light" if light else "dark")


def measure(data: bytes):
    """A PNG's or a JPEG's width ÷ height from its header, or None for
    anything else."""
    if data[:8] == b"\x89PNG\r\n\x1a\n" and len(data) >= 24 and data[12:16] == b"IHDR":
        width, height = struct.unpack(">II", data[16:24])
        return width / height if width and height else None
    if data[:2] != b"\xff\xd8":
        return None
    at = 2
    while at + 4 <= len(data):
        if data[at] != 0xFF:
            return None
        marker = data[at + 1]
        if marker == 0xFF:
            at += 1
            continue
        if marker in (0xD8, 0x01) or 0xD0 <= marker <= 0xD7:
            at += 2
            continue
        (length,) = struct.unpack(">H", data[at + 2 : at + 4])
        # A start of frame (not a Huffman, arithmetic or JPEG-LS table).
        if 0xC0 <= marker <= 0xCF and marker not in (0xC4, 0xC8, 0xCC):
            if at + 9 > len(data):
                return None
            height, width = struct.unpack(">HH", data[at + 5 : at + 9])
            return width / height if width and height else None
        at += 2 + length
    return None


class Logos:
    """The logos fetched while the window is open, by address: their
    aspect once one came whole, False once one failed (it isn't asked again
    until the window opens again)."""

    def __init__(self):
        self.lock = threading.Lock()
        self.found = {}

    def known(self, path):
        """Its aspect, False for one that failed, None until it is known."""
        with self.lock:
            return self.found.get(path)

    def fetch(self, client, path):
        """Fetches a logo through the proxy (`client`, the window's) unless
        it is known; returns what is known of it then."""
        found = self.known(path)
        if found is not None:
            return found
        try:
            response = client.request("GET", path, headers={"Accept": "image/png,image/jpeg"})
            found = measure(response.body) if response.status == 200 else None
        except api.ApiError:
            found = None
        found = found or False
        with self.lock:
            self.found[path] = found
        return found
