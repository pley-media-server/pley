"""Subtitle style (docs/KODI.md): how Kodi draws text subtitles, chosen on a
page of Pley's with a preview, as on Pley's other apps: Size, Background,
Position and Brightness.

Kodi draws subtitles itself, with its own settings (Settings → Player →
Subtitles, at its Expert level), for everything it plays: the page shows
those settings as Pley's choices and writes them, so a choice holds for
every later video and shows in Kodi's settings, and a change there shows
here. It reads them each time it opens and writes one only when the person
picks another choice: a size or color of their own that matches none of
Pley's stays theirs until they do. Picture subtitles (PGS, VobSub) are
pictures, which these settings don't change.

Kodi has no font of Pley's, so Font isn't offered: Kodi's own setting
chooses it.
"""

from __future__ import annotations

import xbmc
import xbmcgui

from . import kodi
from . import layout as L
from .window import text_width

# Kodi's settings (Kodi 20 and newer), as JSON-RPC's Settings names them:
# a row whose setting this Kodi doesn't have isn't offered.
SIZE = "subtitles.fontsize"
FONT_STYLE = "subtitles.style"
COLOR = "subtitles.colorpick"
OPACITY = "subtitles.opacity"
BORDER = "subtitles.bordersize"
BORDER_COLOR = "subtitles.bordercolorpick"
BACKGROUND = "subtitles.backgroundtype"
BOX_COLOR = "subtitles.bgcolorpick"
BOX_OPACITY = "subtitles.bgopacity"
SHADOW_COLOR = "subtitles.shadowcolor"
SHADOW_OPACITY = "subtitles.shadowopacity"
MARGIN = "subtitles.marginvertical"
ALIGN = "subtitles.align"
OVERRIDE = "subtitles.overridestyles"
READ = (SIZE, FONT_STYLE, COLOR, OPACITY, BORDER, BORDER_COLOR, BACKGROUND, BOX_COLOR, BOX_OPACITY, SHADOW_COLOR, SHADOW_OPACITY, MARGIN, ALIGN, OVERRIDE)

# Kodi's size is a line of its font (the ascent and the descent, as libass
# reads them) in 720ths of the picture's height: its 42 draws an em of
# Kodi's own font, DejaVu Sans (1.164 em to a line), 54 px tall on a
# 1080-line screen. Pley's sizes are ems of 3.8, 4.8, 6 and 7.6 % of the
# height (the Android app's), so these, in Kodi's steps of 2: Kodi's 42
# is Normal.
SIZES = (32, 40, 50, 64)
LINE_TO_EM = 1.164
# The page draws the line in Estuary's Noto Sans, which DejaVu Sans is 13 %
# wider than at the same size: the line is widened by that, so it covers
# as much of the picture as Kodi's does.
WIDER = 1.13
SIZE_WORDS = ("size_small", "size_normal", "size_large", "size_huge")

# Kodi's backgrounds: an outline (0), a shadow (1), a box (2) and a square
# box (3). Pley's None is either of the first two, its Dark box the others.
NO_BOX, BOX, SQUARE_BOX = 0, 2, 3
BACKGROUNDS = (NO_BOX, BOX)
BACKGROUND_WORDS = ("background_none", "background_box")

# Kodi's vertical margin: a point of it raises the line by 1.5 % of the
# picture's height. Bottom is Kodi's own 4.95; Raised, Higher and Highest
# are 5, 10 and 15 % of the height above it, in Kodi's steps of 0.05.
MARGINS = (4.95, 8.3, 11.6, 14.95)
MARGIN_PIXELS = 1.5 / 100 * 1080
POSITION_WORDS = ("position_bottom", "position_raised", "position_higher", "position_highest")
# Kodi's alignments that keep the line at the foot, where the margin raises
# it (inside or outside the picture), and the one it starts with.
BOTTOM_ALIGNS = (1, 2)
BOTTOM_ALIGN = 2
# Kodi places WebVTT, which Pley's text subtitles reach it as, by WebVTT's
# own rules, at the foot whatever the margin, unless its Override styles
# covers positions: Disabled and Styles become Positions and Styles and
# positions with a position chosen. Kodi takes it as it opens subtitles.
WITH_POSITIONS = {0: 1, 2: 3}

# The words' brightness: white times the level (85 % is D9D9D9). Brighter
# words glare on HDR screens and in dark rooms.
LEVELS = (1.0, 0.85, 0.7, 0.55)

ROWS = L.STYLE_ROWS
SETTINGS = {"size": (SIZE,), "background": (BACKGROUND,), "position": (MARGIN,), "brightness": (COLOR,)}


# ------------------------------------------------------------ the rules


def number(value):
    """A setting's value as a number, None when it isn't one."""
    if isinstance(value, bool):
        return None
    if isinstance(value, (int, float)):
        return value
    try:
        return float(value)
    except (TypeError, ValueError):
        return None


def nearest(choices, value, default: int = 0) -> int:
    """The choice nearest `value`; `default` when it isn't a number."""
    value = number(value)
    if value is None:
        return default
    return min(range(len(choices)), key=lambda i: abs(choices[i] - value))


def argb(value, default: str = "FFFFFFFF") -> str:
    """One of Kodi's colors (AARRGGBB), `default` when it isn't one."""
    text = str(value or "").strip().lstrip("#").upper()
    if len(text) == 6:
        text = "FF" + text
    try:
        int(text, 16)
    except ValueError:
        return default
    return text if len(text) == 8 else default


def channels(color: str) -> tuple:
    color = argb(color)
    return tuple(int(color[i : i + 2], 16) for i in (0, 2, 4, 6))


def level_of(color) -> float:
    """How bright a color's words are: its brightest channel, 0 to 1."""
    _, r, g, b = channels(color)
    return max(r, g, b) / 255.0


def dimmed(color, level: float) -> str:
    """`color` at `level` of full brightness, its hue and alpha kept: white
    at 0.85 is D9D9D9. Black, which has no hue to keep, becomes gray."""
    a, r, g, b = channels(color)
    top = max(r, g, b)
    if not top:
        r = g = b = top = 255

    def scaled(c: int) -> int:
        return min(255, int(c * 255 * level / top + 0.5))

    return "%02X%02X%02X%02X" % (a, scaled(r), scaled(g), scaled(b))


def gray(level: float) -> str:
    """White at `level` (a chip's swatch)."""
    return dimmed("FFFFFFFF", level)


def with_opacity(color, percent) -> str:
    """`color` with its alpha at `percent` (Kodi keeps opacity apart)."""
    percent = number(percent)
    if percent is None:
        percent = 100
    alpha = int(max(0, min(100, percent)) * 255 / 100.0 + 0.5)
    return "%02X%s" % (alpha, argb(color)[2:])


def margin_used(values: dict):
    """The vertical margin Pley's subtitles get: Kodi's, or Bottom's while
    Kodi places them by WebVTT's rules (WITH_POSITIONS)."""
    if number(values.get(OVERRIDE)) in WITH_POSITIONS:
        return MARGINS[0]
    return values.get(MARGIN)


def offered(values: dict) -> list:
    """The rows this Kodi has the settings for, in order."""
    return [row for row in ROWS if all(values.get(name) is not None for name in SETTINGS[row])]


def chosen(values: dict, row: str):
    """The choice in use in `row`: the nearest to what Kodi has, or None
    when Kodi's setting means something else (a line kept at the top)."""
    if row == "size":
        return nearest(SIZES, values.get(SIZE), 1)
    if row == "background":
        kind = number(values.get(BACKGROUND))
        return 1 if kind in (BOX, SQUARE_BOX) else 0
    if row == "position":
        align = number(values.get(ALIGN))
        if align is not None and align not in BOTTOM_ALIGNS:
            return None
        return nearest(MARGINS, margin_used(values))
    if row == "brightness":
        return nearest(LEVELS, level_of(values.get(COLOR)))
    raise ValueError(row)


def changes(values: dict, row: str, i: int) -> dict:
    """Kodi's settings to write for choice `i` of `row`: none when it is the
    choice in use already, so a value of the person's own that it stands
    for is kept."""
    if chosen(values, row) == i:
        return {}
    if row == "size":
        return {SIZE: SIZES[i]}
    if row == "background":
        return {BACKGROUND: BACKGROUNDS[i]}
    if row == "position":
        found = {MARGIN: MARGINS[i]}
        align = number(values.get(ALIGN))
        if align is not None and align not in BOTTOM_ALIGNS:
            # A line kept at the top, or where Kodi's calibration puts it:
            # a position raises it from the foot again.
            found[ALIGN] = BOTTOM_ALIGN
        override = number(values.get(OVERRIDE))
        if i and override in WITH_POSITIONS:
            found[OVERRIDE] = WITH_POSITIONS[override]
        return found
    if row == "brightness":
        return {COLOR: dimmed(values.get(COLOR), LEVELS[i])}
    raise ValueError(row)


def choice_words(row: str, text, percent) -> list:
    """The chips' words in `row`: `text(name)` gives a word, `percent(n)` a
    whole percentage as the language writes it."""
    if row == "size":
        return [text(w) for w in SIZE_WORDS]
    if row == "background":
        return [text(w) for w in BACKGROUND_WORDS]
    if row == "position":
        return [text(w) for w in POSITION_WORDS]
    if row == "brightness":
        return [percent(int(round(level * 100))) for level in LEVELS]
    raise ValueError(row)


def preview(values: dict, sample: str) -> dict:
    """How the sample line is drawn on the stage, as Kodi draws subtitles
    on a 1080-line screen: in L.STYLE_LINE_FONT (bold for Kodi's bold
    styles), zoomed by `zoom` (and `widen` across) about the line's foot,
    which sits `raise` above the stage's; the box's width and the
    outline's step are in the font's pixels. Colors are AARRGGBB; `box` is
    "" for none, `outline` 0 for none, `shadow` "" for none."""
    size = number(values.get(SIZE)) or SIZES[1]
    base = L.STYLE_LINE_EM
    zoom = size * 1.5 / LINE_TO_EM / base
    kind = number(values.get(BACKGROUND))
    kind = NO_BOX if kind is None else kind
    border = number(values.get(BORDER))
    border = 25 if border is None else max(0, border)
    bold = number(values.get(FONT_STYLE)) in (1, 3)
    margin = number(margin_used(values))
    margin = MARGINS[0] if margin is None else margin
    # Kodi's line (its box's foot) sits 71 px above the screen's foot at
    # 4.95: 9 px below where the margin alone puts it.
    lift = max(0, int(round(margin * MARGIN_PIXELS - 9)))
    lift = min(lift, int(L.STYLE_STAGE - L.STYLE_LINE_HEIGHT * zoom))
    box = ""
    if kind in (BOX, SQUARE_BOX):
        # Kodi draws the box's shadow, as large as the box, under it: the
        # two together are as opaque as that, black at 80 % on black.
        box_color = with_opacity(argb(values.get(BOX_COLOR), "FF000000"), values.get(BOX_OPACITY))
        shadow = channels(with_opacity("FF000000", values.get(SHADOW_OPACITY)))[0] / 255.0
        alpha = 1 - (1 - channels(box_color)[0] / 255.0) * (1 - shadow)
        box = "%02X%s" % (int(alpha * 255 + 0.5), box_color[2:])
    return {
        "zoom": zoom,
        "widen": WIDER,
        "raise": lift,
        "fill": with_opacity(argb(values.get(COLOR)), values.get(OPACITY)),
        # Kodi's outline at 25 % is about 3 px around a 54 px em; its box
        # takes the outline's place.
        "outline": 0 if kind == BOX else int(round(base * border / 100 * 0.22)),
        "outline_color": argb(values.get(BORDER_COLOR), "FF000000"),
        "shadow": argb(values.get(SHADOW_COLOR), "FF000000") if kind == 1 else "",
        "box": box,
        "box_width": int(round(text_width(sample, base, bold) + 0.4 * base)),
        "bold": bold,
    }


# ------------------------------------------------------------ Kodi's side


def read() -> dict:
    """Kodi's subtitle settings as they are: None for one it doesn't have."""
    return {name: kodi.setting_value(name) for name in READ}


def write(found: dict) -> bool:
    """Writes Kodi's settings: whether Kodi took each."""
    ok = True
    for name, value in found.items():
        if kodi.rpc("Settings.SetSettingValue", {"setting": name, "value": value}) is not True:
            kodi.log("Kodi didn't take %s = %r" % (name, value))
            ok = False
    return ok


def reopen_subtitles() -> None:
    """The subtitles showing in a video playing, opened again so that Kodi
    takes its Override styles: off, then on once Kodi has them off (it
    switches a moment after it is asked), too soon for the service to take
    it for a change of track (tracks.SETTLE)."""

    def showing():
        found = kodi.rpc("Player.GetProperties", {"playerid": 1, "properties": ["currentsubtitle", "subtitleenabled"]}) or {}
        return (found.get("currentsubtitle") or {}).get("index") if found.get("subtitleenabled") else None

    index = showing()
    if index is None:
        return
    kodi.rpc("Player.SetSubtitle", {"playerid": 1, "subtitle": "off"})
    for _ in range(20):
        if showing() is None:
            break
        xbmc.sleep(50)
    kodi.rpc("Player.SetSubtitle", {"playerid": 1, "subtitle": index, "enable": True})


def percent(n: int) -> str:
    """A whole percentage as the language shown writes it: "85%", "85 %"."""
    return kodi.text("percent") % kodi.number(n)


# Kodi's actions: up and down, and those that close a dialog.
UP, DOWN = 3, 4
DISMISS = (9, 10, 92)
# The outline's eight copies, a step of it from the words each way.
AROUND = ((-1, 0), (1, 0), (0, -1), (0, 1), (-0.7, -0.7), (0.7, -0.7), (-0.7, 0.7), (0.7, 0.7))


class Page(xbmcgui.WindowXMLDialog):
    """The page: the stage with the sample line, then a row of chips per
    setting this Kodi has. A pick is written to Kodi at once and the page
    reads Kodi again, so it shows what Kodi kept; it stays open, and a
    video playing behind it changes too. Up and Down land on the chip in
    use in the row above or below."""

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.values = {}
        self.rows = []
        self.chips = {}

    def onInit(self) -> None:
        self.getControl(L.STYLE_TITLE).setLabel(kodi.text("subtitle_style"))
        self.getControl(L.STYLE_HINT).setLabel(kodi.text("style_hint"))
        self.getControl(L.STYLE_NOTE).setLabel(kodi.text("style_note"))
        self.values = read()
        self.rows = offered(self.values)
        for r, row in enumerate(ROWS):
            box, name, _ = L.style_row(r)
            shown = row in self.rows
            self.getControl(box).setVisible(shown)
            if shown:
                self.getControl(box).setPosition(0, L.STYLE_ROWS_TOP + self.rows.index(row) * L.STYLE_ROW_PITCH)
                self.getControl(name).setLabel(kodi.text(row))
        self.draw()
        if self.rows:
            self.setFocusId(self.chip_in_use(self.rows[0]))

    def chip_in_use(self, row: str) -> int:
        at = chosen(self.values, row)
        return L.style_chip(ROWS.index(row), at or 0)[1]

    def draw(self) -> None:
        for row in self.rows:
            r = ROWS.index(row)
            words = choice_words(row, kodi.text, percent)
            at = chosen(self.values, row)
            swatch = row == "brightness"
            for i in range(L.STYLE_CHOICES):
                box, name, fill, edge, ring, plain, on, dot, _ = L.style_chip(r, i)
                if i >= len(words):
                    self.getControl(box).setVisible(False)
                    continue
                self.chips[name] = (row, i)
                width = L.style_chip_width(text_width(words[i], 30), swatch)
                for control in (box, name, fill, edge):
                    self.getControl(control).setWidth(width)
                self.getControl(ring).setWidth(width + 24)
                # The one in use: filled with the accent, its words on it.
                picked = i == at
                self.getControl(fill).setVisible(picked)
                for words_, shown in ((plain, not picked), (on, picked)):
                    self.getControl(words_).setWidth(width - L.style_words_x(swatch))
                    self.getControl(words_).setLabel(words[i])
                    self.getControl(words_).setVisible(shown)
                if swatch:
                    self.getControl(dot).setColorDiffuse(gray(LEVELS[i]))
        self.draw_line()

    def draw_line(self) -> None:
        sample = kodi.text("subtitle_sample")
        look = preview(self.values, sample)
        for name in ("fill", "outline_color", "shadow", "box"):
            kodi.set_property(L.STYLE_COLORS % name.replace("_color", ""), look[name] or "00000000")
        kodi.set_property(L.STYLE_COLORS % "bold", "1" if look["bold"] else "")
        # Zoomed about the line's foot, in the middle, then raised: Kodi
        # zooms the slide too, so it is in the font's pixels.
        zoom = "%d,%d" % (round(look["zoom"] * look["widen"] * 100), round(look["zoom"] * 100))
        lift = -int(round(look["raise"] / look["zoom"]))
        self.getControl(L.STYLE_LINE).setAnimations(
            [
                ("conditional", "effect=zoom start=%s end=%s center=%d,%d time=0 condition=true" % (zoom, zoom, L.WIDTH // 2, L.STYLE_STAGE)),
                ("conditional", "effect=slide start=0,%d end=0,%d time=0 condition=true" % (lift, lift)),
            ]
        )
        top = L.STYLE_STAGE - L.STYLE_LINE_HEIGHT
        box = self.getControl(L.STYLE_BOX)
        box.setVisible(bool(look["box"]))
        box.setWidth(look["box_width"])
        box.setPosition((L.WIDTH - look["box_width"]) // 2, top)
        step = look["outline"]
        for outline, fill in ((L.STYLE_OUTLINE, L.STYLE_FILL), (L.STYLE_OUTLINE_BOLD, L.STYLE_FILL_BOLD)):
            for (dx, dy), id_ in zip(AROUND, outline):
                copy = self.getControl(id_)
                copy.setVisible(bool(step))
                copy.setPosition(int(round(dx * step)), int(round(top + dy * step)))
                copy.setLabel(sample)
            self.getControl(fill).setLabel(sample)

    def onClick(self, control_id: int) -> None:
        found = self.chips.get(control_id)
        if found is None:
            return
        wanted = changes(self.values, *found)
        if wanted:
            write(wanted)
            if OVERRIDE in wanted:
                reopen_subtitles()
            self.values = read()
            self.draw()

    def onAction(self, action) -> None:
        code = action.getId()
        if code in DISMISS:
            return self.close()
        found = self.chips.get(self.getFocusId())
        if code not in (UP, DOWN) or found is None:
            return
        at = self.rows.index(found[0]) + (1 if code == DOWN else -1)
        if 0 <= at < len(self.rows):
            self.setFocusId(self.chip_in_use(self.rows[at]))


def open_page() -> None:
    """Subtitle style, over whatever is on screen, until it is closed."""
    page = Page(L.STYLE_WINDOW, kodi.addon_dir(), "default", "1080i")
    page.doModal()
    del page
