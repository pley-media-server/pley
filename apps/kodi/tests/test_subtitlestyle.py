"""Subtitle style: Kodi's own subtitle settings as Pley's choices, the page
that writes them, and where it opens from."""

import os
import shutil
import tempfile
import unittest
import xml.etree.ElementTree as ET

import support  # noqa: F401
import xbmc
import xbmcaddon
from pley import kodi, plugin, subtitlestyle as style
from pley import layout as L

HERE = os.path.dirname(os.path.abspath(__file__))
ADDON = os.path.join(HERE, "..", "plugin.video.pley")

# Kodi 21's own values, as a Kodi nobody has changed answers them.
KODI_DEFAULTS = {
    style.SIZE: 42,
    style.FONT_STYLE: 0,
    style.COLOR: "FFFFFFFF",
    style.OPACITY: 100,
    style.BORDER: 25,
    style.BORDER_COLOR: "FF000000",
    style.BACKGROUND: 0,
    style.BOX_COLOR: "FF000000",
    style.BOX_OPACITY: 80,
    style.SHADOW_COLOR: "FF000000",
    style.SHADOW_OPACITY: 100,
    style.MARGIN: 4.95,
    style.ALIGN: 2,
    style.OVERRIDE: 0,
}


def kodi_with(**changed):
    values = dict(KODI_DEFAULTS)
    for name, value in changed.items():
        values["subtitles." + name] = value
    return values


class ChoicesTest(unittest.TestCase):
    def test_an_untouched_kodi_reads_as_pleys_defaults(self):
        values = kodi_with()
        self.assertEqual(style.offered(values), ["size", "background", "position", "brightness"])
        # Kodi's 42 is Normal; no box, at the bottom, at full brightness.
        self.assertEqual([style.chosen(values, row) for row in style.ROWS], [1, 0, 0, 0])

    def test_sizes_are_pleys_ems_in_kodis_units(self):
        # Kodi's size is a line of DejaVu Sans (1.164 em) in 720ths of the
        # height: the ems are Android's 3.8, 4.8, 6 and 7.6 %.
        for size, share in zip(style.SIZES, (0.038, 0.048, 0.06, 0.076)):
            self.assertAlmostEqual(size / 720 / style.LINE_TO_EM, share, delta=0.0015)
            self.assertEqual(size % 2, 0, "Kodi's step is 2")
            self.assertTrue(12 <= size <= 74, "Kodi's range")
        self.assertEqual(style.chosen(kodi_with(fontsize=28), "size"), 0)
        self.assertEqual(style.chosen(kodi_with(fontsize=74), "size"), 3)
        # Something Kodi never stores reads as Normal.
        self.assertEqual(style.chosen(kodi_with(fontsize="big"), "size"), 1)

    def test_a_choice_writes_only_what_it_changes(self):
        values = kodi_with()
        self.assertEqual(style.changes(values, "size", 2), {style.SIZE: 50})
        # Normal already stands for Kodi's 42, which is kept.
        self.assertEqual(style.changes(values, "size", 1), {})
        self.assertEqual(style.changes(kodi_with(fontsize=46), "size", 1), {style.SIZE: 40})

    def test_backgrounds(self):
        # Kodi's shadow is Pley's None, its square box a Dark box: kept as they are.
        self.assertEqual(style.chosen(kodi_with(backgroundtype=1), "background"), 0)
        self.assertEqual(style.chosen(kodi_with(backgroundtype=3), "background"), 1)
        self.assertEqual(style.changes(kodi_with(backgroundtype=1), "background", 0), {})
        self.assertEqual(style.changes(kodi_with(backgroundtype=3), "background", 1), {})
        self.assertEqual(style.changes(kodi_with(backgroundtype=1), "background", 1), {style.BACKGROUND: 2})
        self.assertEqual(style.changes(kodi_with(backgroundtype=3), "background", 0), {style.BACKGROUND: 0})

    def test_positions_raise_the_line_by_five_percent_of_the_height(self):
        for i, margin in enumerate(style.MARGINS):
            self.assertAlmostEqual((margin - style.MARGINS[0]) * style.MARGIN_PIXELS, i * 0.05 * 1080, delta=1.5)
            self.assertAlmostEqual(margin * 20, round(margin * 20), msg="Kodi's step is 0.05")
            self.assertEqual(style.chosen(kodi_with(marginvertical=margin, overridestyles=1), "position"), i)
        # A line Kodi keeps at the top is at none of them; a pick brings it
        # back to the foot.
        top = kodi_with(align=3, overridestyles=1)
        self.assertIsNone(style.chosen(top, "position"))
        self.assertEqual(style.changes(top, "position", 0), {style.MARGIN: 4.95, style.ALIGN: 2})
        self.assertEqual(style.chosen(kodi_with(align=1, marginvertical=12, overridestyles=3), "position"), 2)

    def test_a_position_has_kodi_place_webvtt_by_the_margin(self):
        # Pley's text subtitles reach Kodi as WebVTT, which Kodi keeps at the
        # foot unless it overrides their positions: they are at Bottom.
        raised = kodi_with(marginvertical=14.95)
        self.assertEqual(style.chosen(raised, "position"), 0)
        self.assertEqual(style.changes(kodi_with(), "position", 3), {style.MARGIN: 14.95, style.OVERRIDE: 1})
        self.assertEqual(style.changes(kodi_with(overridestyles=2), "position", 1), {style.MARGIN: 8.3, style.OVERRIDE: 3})
        self.assertEqual(style.changes(kodi_with(overridestyles=1), "position", 2), {style.MARGIN: 11.6})
        # Bottom needs no override, and leaves one as it is.
        self.assertEqual(style.changes(kodi_with(overridestyles=1, marginvertical=8.3), "position", 0), {style.MARGIN: 4.95})
        self.assertEqual(style.changes(kodi_with(), "position", 0), {})


class BrightnessTest(unittest.TestCase):
    def test_the_words_are_white_times_the_level(self):
        self.assertEqual([style.gray(level) for level in style.LEVELS], ["FFFFFFFF", "FFD9D9D9", "FFB3B3B3", "FF8C8C8C"])

    def test_it_round_trips_through_kodis_color(self):
        values = kodi_with()
        for i, level in enumerate(style.LEVELS):
            written = style.changes(values, "brightness", i)
            values.update(written)
            self.assertEqual(style.chosen(values, "brightness"), i)
            self.assertEqual(style.level_of(values[style.COLOR]), int(level * 255 + 0.5) / 255.0)
        # Back to 100 %: white again.
        values.update(style.changes(values, "brightness", 0))
        self.assertEqual(values[style.COLOR], "FFFFFFFF")

    def test_a_color_of_ones_own_keeps_its_hue_and_alpha(self):
        # Kodi's yellow at 85 %, and a see-through white dimmed.
        self.assertEqual(style.changes(kodi_with(colorpick="FFFFFF00"), "brightness", 1), {style.COLOR: "FFD9D900"})
        self.assertEqual(style.dimmed("80FFFFFF", 0.55), "808C8C8C")
        # Black words have no hue: dimmed, they are gray.
        self.assertEqual(style.dimmed("FF000000", 0.7), "FFB3B3B3")

    def test_unknown_values_fall_back(self):
        # The nearest level, and white for what isn't a color.
        self.assertEqual(style.chosen(kodi_with(colorpick="FFC0C0C0"), "brightness"), 2)
        self.assertEqual(style.chosen(kodi_with(colorpick="FF999999"), "brightness"), 3)
        self.assertEqual(style.chosen(kodi_with(colorpick="nonsense"), "brightness"), 0)
        self.assertEqual(style.argb("#ffffff"), "FFFFFFFF")
        self.assertEqual(style.argb(None), "FFFFFFFF")

    def test_the_line_is_drawn_in_it(self):
        look = style.preview(kodi_with(colorpick="FF8C8C8C"), "Subtitles will look like this.")
        self.assertEqual(look["fill"], "FF8C8C8C")
        # The outline stays black; with Kodi's opacity the words see through.
        self.assertEqual(look["outline_color"], "FF000000")
        self.assertEqual(style.preview(kodi_with(opacity=50), "x")["fill"], "80FFFFFF")

    def test_its_words_in_each_language(self):
        profile = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, profile)
        xbmcaddon.settings["_profile"] = profile
        self.addCleanup(xbmcaddon.settings.pop, "_profile", None)
        self.addCleanup(xbmcaddon.settings.pop, "language", None)
        self.addCleanup(kodi.begin)
        kodi.begin()
        found = {}
        for language in ("en", "fr", "de", "pl", "zh-CN"):
            xbmcaddon.settings["language"] = language
            kodi.forget_language()
            found[language] = style.choice_words("brightness", kodi.text, style.percent)
        self.assertEqual(found["en"], ["100%", "85%", "70%", "55%"])
        self.assertEqual(found["fr"][1], "85 %")
        self.assertEqual(found["de"][1], "85 %")
        self.assertEqual(found["pl"][1], "85%")
        self.assertEqual(found["zh-CN"][3], "55%")


class PreviewTest(unittest.TestCase):
    def test_the_line_is_as_big_and_as_high_as_kodi_draws_it(self):
        # Kodi's 42 draws a 54 px em on 1080 lines, its box's foot 71 px up.
        look = style.preview(kodi_with(), "Subtitles will look like this.")
        self.assertAlmostEqual(look["zoom"] * L.STYLE_LINE_EM, 54, delta=0.5)
        self.assertEqual(look["raise"], 71)
        self.assertEqual(style.preview(kodi_with(marginvertical=14.95, overridestyles=1), "x")["raise"], 233)
        self.assertEqual(style.preview(kodi_with(marginvertical=14.95), "x")["raise"], 71)
        # Never off the stage.
        huge = style.preview(kodi_with(fontsize=74, marginvertical=50, overridestyles=1), "x")
        self.assertLessEqual(huge["raise"] + L.STYLE_LINE_HEIGHT * huge["zoom"], L.STYLE_STAGE)

    def test_a_box_takes_the_outlines_place(self):
        plain = style.preview(kodi_with(), "x")
        self.assertEqual((plain["box"], plain["shadow"]), ("", ""))
        self.assertGreater(plain["outline"], 0)
        boxed = style.preview(kodi_with(backgroundtype=2), "x")
        self.assertEqual(boxed["outline"], 0)
        # Kodi's box at 80 % over its shadow, as large as it: opaque.
        self.assertEqual(boxed["box"], "FF000000")
        self.assertEqual(style.preview(kodi_with(backgroundtype=2, shadowopacity=0), "x")["box"], "CC000000")
        self.assertEqual(style.preview(kodi_with(backgroundtype=1), "x")["shadow"], "FF000000")
        self.assertTrue(style.preview(kodi_with(style=1), "x")["bold"])


class Control:
    def __init__(self):
        self.label = ""
        self.visible = True
        self.position = None
        self.width = None
        self.diffuse = None
        self.animations = []

    def setLabel(self, label):
        self.label = label

    def setVisible(self, visible):
        self.visible = visible

    def setPosition(self, x, y):
        self.position = (x, y)

    def setWidth(self, width):
        self.width = width

    def setColorDiffuse(self, color):
        self.diffuse = color

    def setAnimations(self, animations):
        self.animations = animations


class Action:
    def __init__(self, code):
        self.code = code

    def getId(self):
        return self.code


class FakePage(style.Page):
    def __init__(self):
        super().__init__()
        self.made = {}
        self.focus = None
        self.closed = False

    def getControl(self, id_):
        return self.made.setdefault(id_, Control())

    def setFocusId(self, id_):
        self.focus = id_

    def getFocusId(self):
        return self.focus

    def close(self):
        self.closed = True


def chip(row, i):
    return L.style_chip(L.STYLE_ROWS.index(row), i)


class PageTest(unittest.TestCase):
    def setUp(self):
        self.addCleanup(xbmc.setting_values.clear)
        self.addCleanup(xbmc.settings_set.clear)
        self.addCleanup(kodi.clear_property, L.STYLE_COLORS % "fill")
        xbmc.setting_values.update(KODI_DEFAULTS)

    def opened(self):
        page = FakePage()
        page.onInit()
        return page

    def test_it_opens_on_what_kodi_has(self):
        page = self.opened()
        # Focus on the size in use, Normal; each row's in use filled.
        self.assertEqual(page.focus, chip("size", 1)[1])
        for row, at in (("size", 1), ("background", 0), ("position", 0), ("brightness", 0)):
            words = page.made[chip(row, at)[5]]
            self.assertTrue(page.made[chip(row, at)[2]].visible, row)
            self.assertFalse(words.visible, "the words on the accent show instead")
            self.assertTrue(page.made[chip(row, at)[6]].visible)
        self.assertEqual(page.made[chip("brightness", 1)[5]].label, "85%")
        self.assertEqual(page.made[chip("brightness", 3)[7]].diffuse, "FF8C8C8C")
        # Background has two choices.
        self.assertFalse(page.made[chip("background", 2)[0]].visible)
        self.assertEqual(page.made[L.STYLE_FILL].label, kodi.text("subtitle_sample"))
        self.assertEqual(kodi.get_property(L.STYLE_COLORS % "fill"), "FFFFFFFF")
        self.assertEqual(xbmc.settings_set, [], "opening changes nothing")

    def test_a_pick_is_saved_in_kodi_and_the_page_stays(self):
        page = self.opened()
        for row, i in (("size", 2), ("background", 1), ("brightness", 3)):
            page.setFocusId(chip(row, i)[1])
            page.onClick(chip(row, i)[1])
        self.assertEqual(xbmc.settings_set, [(style.SIZE, 50), (style.BACKGROUND, 2), (style.COLOR, "FF8C8C8C")])
        self.assertFalse(page.closed)
        # The page shows what Kodi kept, the line too.
        self.assertTrue(page.made[chip("brightness", 3)[2]].visible)
        self.assertFalse(page.made[chip("brightness", 0)[2]].visible)
        self.assertEqual(kodi.get_property(L.STYLE_COLORS % "fill"), "FF8C8C8C")
        self.assertTrue(page.made[L.STYLE_BOX].visible)
        self.assertFalse(page.made[L.STYLE_OUTLINE[0]].visible)
        # The one in use again changes nothing.
        page.onClick(chip("size", 2)[1])
        self.assertEqual(len(xbmc.settings_set), 3)

    def test_up_and_down_land_on_what_is_in_use(self):
        xbmc.setting_values.update({style.MARGIN: 11.6, style.OVERRIDE: 1})
        page = self.opened()
        page.setFocusId(chip("size", 3)[1])
        page.onAction(Action(style.DOWN))
        self.assertEqual(page.focus, chip("background", 0)[1])
        page.onAction(Action(style.DOWN))
        self.assertEqual(page.focus, chip("position", 2)[1])
        page.onAction(Action(style.UP))
        page.onAction(Action(style.UP))
        page.onAction(Action(style.UP))
        self.assertEqual(page.focus, chip("size", 1)[1])
        page.onAction(Action(92))
        self.assertTrue(page.closed)

    def test_a_first_position_opens_the_subtitles_playing_again(self):
        asked = []
        real = kodi.rpc

        shown = [True]

        def rpc(method, params):
            asked.append((method, params.get("subtitle")))
            if method == "Player.SetSubtitle":
                shown[0] = params["subtitle"] != "off"
            if method == "Player.GetProperties":
                return {"currentsubtitle": {"index": 2}, "subtitleenabled": shown[0]}
            return real(method, params)

        kodi.rpc = rpc
        self.addCleanup(setattr, kodi, "rpc", real)
        page = self.opened()
        page.onClick(chip("position", 1)[1])
        self.assertEqual(xbmc.settings_set, [(style.MARGIN, 8.3), (style.OVERRIDE, 1)])
        # Off and on again, at once: Kodi takes its Override styles.
        self.assertEqual([a for a in asked if a[0].startswith("Player.")], [
            ("Player.GetProperties", None), ("Player.SetSubtitle", "off"), ("Player.GetProperties", None), ("Player.SetSubtitle", 2),
        ])
        self.assertTrue(page.made[chip("position", 1)[2]].visible)
        # Another position needs nothing more.
        del asked[:]
        page.onClick(chip("position", 3)[1])
        self.assertEqual([a for a in asked if a[0].startswith("Player.")], [])

    def test_a_row_shows_only_where_kodi_has_its_setting(self):
        del xbmc.setting_values[style.COLOR]
        page = self.opened()
        self.assertEqual(page.rows, ["size", "background", "position"])
        self.assertFalse(page.made[L.style_row(3)[0]].visible)
        page.setFocusId(chip("position", 0)[1])
        page.onAction(Action(style.DOWN))
        self.assertEqual(page.focus, chip("position", 0)[1])


class EntriesTest(unittest.TestCase):
    def test_it_opens_from_the_add_ons_settings(self):
        root = ET.parse(os.path.join(ADDON, "resources", "settings.xml")).getroot()
        playback = root.find(".//category[@id='playback']")
        entries = [s.get("id") for s in playback.iter("setting")]
        # Under Audio and subtitles.
        self.assertEqual(entries[entries.index("tracks") + 1], "subtitle_style")
        found = playback.find(".//setting[@id='subtitle_style']")
        self.assertEqual(found.findtext("data"), "RunPlugin(plugin://plugin.video.pley/?route=subtitle_style)")
        self.assertIn("subtitle_style", plugin.ACTIONS)

    def test_the_route_opens_the_page(self):
        opened = []
        real = style.open_page
        style.open_page = lambda: opened.append(True)
        self.addCleanup(setattr, style, "open_page", real)
        plugin.Plugin.route_subtitle_style(object.__new__(plugin.Plugin))
        self.assertEqual(opened, [True])


if __name__ == "__main__":
    unittest.main()
