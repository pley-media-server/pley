import struct
import unittest

import support  # noqa: F401
from test_window import BASE, FakeWindow
from pley import api, listing, titlelogos, window
from pley import layout as L


def png(width, height):
    return b"\x89PNG\r\n\x1a\n" + struct.pack(">I", 13) + b"IHDR" + struct.pack(">II", width, height) + b"\x08\x06\x00\x00\x00"


def jpeg(width, height):
    # Start of image, an APP0 segment, then a baseline start of frame.
    app0 = b"\xff\xe0" + struct.pack(">H", 16) + b"JFIF\x00" + b"\x00" * 9
    sof = b"\xff\xc0" + struct.pack(">HBHH", 17, 8, height, width) + b"\x03" + b"\x00" * 9
    return b"\xff\xd8" + app0 + sof


class Answer:
    def __init__(self, status, body):
        self.status, self.body = status, body


class Client:
    """The proxy, as far as logos go: each path's answer, and what was asked."""

    def __init__(self, answers):
        self.answers = answers
        self.asked = []

    def request(self, method, path, headers=None):
        self.asked.append(path)
        found = self.answers.get(path)
        if isinstance(found, Exception):
            raise found
        return found or Answer(404, b"")


class SizeTest(unittest.TestCase):
    def test_logos_weigh_about_the_same_whatever_their_shape(self):
        self.assertEqual(titlelogos.size(3), (478, 159))
        self.assertEqual(titlelogos.size(8), (780, 98))
        self.assertEqual(titlelogos.size(1), (164, 164))
        self.assertEqual(titlelogos.size(20), titlelogos.size(8), "held to 8:1")
        self.assertEqual(titlelogos.size(0.5), (131, 164), "held to 0.8:1")
        for aspect in (0.8, 1, 2, 3, 5, 8):
            width, height = titlelogos.size(aspect)
            self.assertLessEqual(width, titlelogos.MAX_WIDTH)
            self.assertLessEqual(height, titlelogos.MAX_HEIGHT)

    def test_three_to_one_until_measured(self):
        self.assertEqual(titlelogos.size(None), titlelogos.size(3))
        self.assertEqual(titlelogos.size(0), titlelogos.size(3))
        self.assertIsNone(titlelogos.aspect_of(True))
        self.assertIsNone(titlelogos.aspect_of("3.2"))

    def test_asked_at_twice_their_size_for_the_theme(self):
        path = "/api/items/1/images/logo?v=50"
        self.assertEqual(titlelogos.address(path, 3, False), path + "&w=960&on=dark")
        self.assertEqual(titlelogos.address(path, 8, True), path + "&w=1920&on=light")
        self.assertEqual(titlelogos.address(path, None, False), path + "&w=1920&on=dark", "the whole box until measured")
        self.assertEqual(titlelogos.address("/api/items/1/images/logo", 1, False), "/api/items/1/images/logo?w=480&on=dark")
        self.assertIsNone(titlelogos.address(None, 3, False))

    def test_the_title_a_hero_names(self):
        logo = "/api/items/9/images/logo?v=1"
        self.assertEqual(titlelogos.logo_path({"kind": "movie", "logo_url": logo}), logo)
        self.assertEqual(titlelogos.logo_path({"kind": "show", "logo_url": logo}), logo)
        self.assertEqual(titlelogos.logo_path({"kind": "episode", "grandparent_title": "Driftline", "logo_url": logo}), logo)
        self.assertIsNone(titlelogos.logo_path({"kind": "episode", "logo_url": logo}), "an episode's own title stays text")
        self.assertEqual(titlelogos.logo_path({"kind": "season", "parent_title": "Driftline", "logo_url": logo}), logo)
        self.assertIsNone(titlelogos.logo_path({"kind": "season", "parent_title": "Driftline", "logo_url": logo}, seasons=False))
        self.assertIsNone(titlelogos.logo_path({"kind": "movie"}))
        self.assertIsNone(titlelogos.logo_path(None))

    def test_measured_from_the_picture(self):
        self.assertAlmostEqual(titlelogos.measure(png(800, 250)), 3.2)
        self.assertAlmostEqual(titlelogos.measure(jpeg(600, 300)), 2.0)
        self.assertIsNone(titlelogos.measure(b"<svg/>"))
        self.assertIsNone(titlelogos.measure(png(0, 0)))
        self.assertIsNone(titlelogos.measure(b"\xff\xd8\xff"))


class LogosTest(unittest.TestCase):
    def test_a_logo_that_came_whole_is_kept_and_one_that_failed_is_not_asked_again(self):
        logos = titlelogos.Logos()
        client = Client({"/a": Answer(200, png(640, 160)), "/b": Answer(200, b"not a picture"), "/c": api.ApiError(0, "service_off", "off")})
        self.assertIsNone(logos.known("/a"))
        self.assertAlmostEqual(logos.fetch(client, "/a"), 4.0)
        self.assertAlmostEqual(logos.known("/a"), 4.0)
        self.assertFalse(logos.fetch(client, "/b"))
        self.assertFalse(logos.fetch(client, "/c"))
        self.assertFalse(logos.fetch(client, "/d"), "404: none")
        logos.fetch(client, "/a")
        logos.fetch(client, "/d")
        self.assertEqual(client.asked, ["/a", "/b", "/c", "/d"])


class Window(FakeWindow):
    def __init__(self):
        super().__init__()
        self.props = {}
        self.background = []
        self.posted_work = []

    def setProperty(self, name, value):
        self.props[name] = value

    def later(self, work, then, failed=None):
        self.background.append((work, then))

    def post(self, work):
        self.posted_work.append(work)


class Screen:
    def __init__(self, win):
        self.win = win
        self.session = win.session


class Timers:
    """threading.Timer, started by hand."""

    def __enter__(self):
        self.real = window.threading.Timer
        self.made = []
        outer = self

        class Timer:
            def __init__(self, seconds, work):
                self.seconds, self.work, self.daemon = seconds, work, False
                outer.made.append(self)

            def start(self):
                pass

        window.threading.Timer = Timer
        return self

    def __exit__(self, *exc):
        window.threading.Timer = self.real


MOVIE = {"id": 9, "kind": "movie", "title": "Harbor Lights", "logo_url": "/api/items/9/images/logo?v=1", "logo_aspect": 4.0}
ASKED = "/api/items/9/images/logo?v=1&w=1280&on=dark"


class HeroLogoTest(unittest.TestCase):
    def setUp(self):
        self.win = Window()
        self.win.session.client = Client({ASKED: Answer(200, png(800, 200))})
        self.redrawn = []
        self.logo = window.HeroLogo(Screen(self.win), "pley.home.logo", lambda: self.redrawn.append(1))

    def test_the_slot_waits_then_the_logo_takes_it(self):
        with Timers() as timers:
            self.assertEqual(self.logo.slot(MOVIE), titlelogos.size(4.0), "kept from the aspect while it loads")
        self.assertEqual(self.win.props["pley.home.logo"], "", "nothing drawn until it came whole")
        self.assertEqual(timers.made[0].seconds, titlelogos.WAIT)
        work, then = self.win.background[0]
        then(work())
        self.assertEqual(self.redrawn, [1])
        self.assertEqual(self.logo.slot(MOVIE), titlelogos.size(4.0))
        self.assertEqual(self.win.props["pley.home.logo"], BASE + ASKED)
        # Its time up after it came: nothing changes.
        timers.made[0].work()
        self.win.posted_work[0]()
        self.assertEqual(self.redrawn, [1])

    def test_the_name_shows_in_the_slot_until_a_slow_logo_comes(self):
        with Timers() as timers:
            self.logo.slot(MOVIE)
        self.assertEqual(self.win.props["pley.home.logo.late"], "")
        timers.made[0].work()
        self.win.posted_work[0]()
        self.assertEqual(self.redrawn, [1])
        self.assertEqual(self.logo.slot(MOVIE), titlelogos.size(4.0), "the slot kept: nothing moves")
        self.assertTrue(self.logo.late, "the name in it")
        self.assertEqual(self.win.props["pley.home.logo.late"], "1", "the skin cross-fades")
        work, then = self.win.background[0]
        then(work())
        self.assertEqual(self.logo.slot(MOVIE), titlelogos.size(4.0), "then the logo")
        self.assertEqual(self.win.props["pley.home.logo"], BASE + ASKED)
        # The next title starts over.
        self.logo.slot({"id": 10, "kind": "movie", "title": "Low Tide"})
        self.assertFalse(self.logo.late)
        self.assertEqual(self.win.props["pley.home.logo.late"], "")

    def test_a_late_logo_that_fails_gives_the_slot_up_to_the_name(self):
        self.win.session.client = Client({})
        with Timers() as timers:
            self.logo.slot(MOVIE)
        timers.made[0].work()
        self.win.posted_work[0]()
        self.assertIsNotNone(self.logo.slot(MOVIE))
        work, then = self.win.background[0]
        then(work())
        self.assertIsNone(self.logo.slot(MOVIE))

    def test_a_failed_logo_shows_the_name(self):
        self.win.session.client = Client({})
        with Timers():
            self.logo.slot(MOVIE)
        work, then = self.win.background[0]
        then(work())
        self.assertIsNone(self.logo.slot(MOVIE))
        self.assertEqual(self.win.props["pley.home.logo"], "")
        # Shown again later, it isn't asked for again.
        other = window.HeroLogo(Screen(self.win), "pley.item.logo", lambda: None)
        self.assertIsNone(other.slot(MOVIE))
        self.assertEqual(len(self.win.background), 1)

    def test_the_next_title_never_shows_the_last_ones_logo(self):
        self.win.logos.found[ASKED] = 4.0
        self.assertEqual(self.logo.slot(MOVIE), titlelogos.size(4.0), "known: at once")
        self.assertEqual(self.win.props["pley.home.logo"], BASE + ASKED)
        self.assertEqual(self.win.background, [], "nothing to ask")
        self.assertIsNone(self.logo.slot({"id": 10, "kind": "movie", "title": "No Logo"}))
        self.assertEqual(self.win.props["pley.home.logo"], "")

    def test_banner_titles_are_fetched_ahead(self):
        self.logo.prefetch([MOVIE, {"id": 10, "kind": "movie"}])
        work, then = self.win.background[0]
        work()
        self.assertAlmostEqual(self.win.logos.known(ASKED), 4.0)

    def test_the_hero_draws_the_logo_on_the_foot_of_the_names_box(self):
        ids = {"title": L.HOME_TITLE, "logo": L.HOME_LOGO, "context": L.HOME_CONTEXT, "meta": L.HOME_META, "left": L.HOME_LEFT, "summary": L.HOME_SUMMARY}
        gaps = {"context": 20, "meta": 16, "left": 20, "summary": 20, "buttons": 40}
        info = dict(window.about(MOVIE), logo=(478, 159))
        window.hero_lines(self.win, ids, info, gaps)
        logo = self.win.made[L.HOME_LOGO]
        self.assertEqual((logo.position, logo.width, logo.height), ((L.GUTTER, 89), 478, 159))
        self.assertEqual(self.win.made[L.HOME_TITLE].label, "")
        window.hero_lines(self.win, ids, info, gaps, title_top=L.HOME_FEATURED_TITLE_Y, buttons_at=L.HOME_FEATURED_BUTTONS_Y)
        self.assertEqual(logo.position, (L.GUTTER, L.HOME_FEATURED_TITLE_Y), "under the banner's label")
        info["logo"] = None
        window.hero_lines(self.win, ids, info, gaps)
        self.assertEqual(self.win.made[L.HOME_TITLE].label, "Harbor Lights")


class ArtTest(unittest.TestCase):
    def test_every_skin_gets_the_clearlogo(self):
        art = listing.art(BASE, {"id": 9, "kind": "movie", "title": "Harbor Lights", "logo_url": "/api/items/9/images/logo?v=1"})
        self.assertEqual(art["clearlogo"], BASE + "/api/items/9/images/logo?v=1&on=dark&w=800")
        season = listing.art(BASE, {"id": 12, "kind": "season", "title": "Season 1", "logo_url": "/api/items/11/images/logo?v=2"})
        self.assertEqual(season["tvshow.clearlogo"], BASE + "/api/items/11/images/logo?v=2&on=dark&w=800", "a season's is its show's")
        self.assertNotIn("clearlogo", season)
        episode = listing.art(BASE, {"id": 13, "kind": "episode", "title": "Pilot", "logo_url": "/api/items/11/images/logo?v=2"})
        self.assertEqual(episode["tvshow.clearlogo"], BASE + "/api/items/11/images/logo?v=2&on=dark&w=800")
        self.assertNotIn("clearlogo", listing.art(BASE, {"id": 9, "kind": "movie", "title": "No Logo"}))
        self.assertNotIn("clearlogo", listing.art(BASE, {"id": 5, "kind": "album", "title": "An Album"}))


class HeroLinesTest(unittest.TestCase):
    IDS = {"title": L.ITEM_TITLE, "logo": L.ITEM_LOGO, "context": L.ITEM_CONTEXT}
    GAPS = {"context": 20, "buttons": 40}

    def lines(self, **info):
        win = FakeWindow()
        bottom = window.hero_lines(win, self.IDS, dict(info, title="Harbor Lights", context="2024"), self.GAPS)
        return win, bottom

    def test_the_name_stays_out_of_the_slot_while_the_logo_loads(self):
        win, _ = self.lines(logo=(640, 160))
        self.assertEqual(win.c(L.ITEM_LOGO).position, (L.GUTTER, 88))
        self.assertEqual(win.c(L.ITEM_TITLE).label, "")
        self.assertEqual(win.c(L.ITEM_CONTEXT).position, (L.GUTTER, 268))

    def test_a_late_logos_slot_holds_the_name_on_its_foot(self):
        win, bottom = self.lines(logo=(640, 160), logo_late=True)
        self.assertEqual(win.c(L.ITEM_TITLE).label, "Harbor Lights")
        self.assertEqual(win.c(L.ITEM_TITLE).position, (L.GUTTER, 248 - 82), "its line on the slot's foot")
        self.assertEqual(win.c(L.ITEM_CONTEXT).position, (L.GUTTER, 268), "nothing under it moves")
        self.assertEqual(bottom, self.lines(logo=(640, 160))[1])

    def test_a_logo_over_a_tagline_rises_as_far_as_the_screen_shows(self):
        for height, top in ((100, 248 - 52 - 100), (160, L.SAFE_Y)):
            for late in (False, True):
                win = FakeWindow()
                info = {"title": "Harbor Lights", "context": "2024", "logo": (640, height), "logo_late": late}
                window.hero_lines(win, self.IDS, info, self.GAPS, up=52)
                self.assertEqual(win.c(L.ITEM_LOGO).position, (L.GUTTER, top))
                self.assertEqual(win.c(L.ITEM_CONTEXT).position, (L.GUTTER, top + height + 20))


if __name__ == "__main__":
    unittest.main()
