"""A library of movies and shows together: its words and icon, its page's
Folders and Playlists tabs, and its folders in Kodi's lists."""

import copy
import json
import os
import shutil
import tempfile
import threading
import unittest
from unittest import mock

import support  # noqa: F401
import xbmcplugin
from pley import api, kodi, mixed, plugin, window
from pley import layout as L
from test_window import Dialogs, FakeWindow, at_once

# Of the server of this library: older ones have no `mixed`.
MIXED = {"id": 4, "kind": "shows", "mixed": True, "name": "Documentaries", "item_count": 12}
OLDER = {"id": 4, "kind": "shows", "name": "Documentaries", "item_count": 12}
SHOWS = dict(OLDER, mixed=False)
GRID = L.grid_list(L.LIBRARY_GRID, "grid")
WIDE = L.grid_list(L.LIBRARY_GRID, "wide")
FOLDERS, PLAYLISTS = L.LIBRARY_MIXED["folders"], L.LIBRARY_MIXED["playlists"]


def movie(id_, title):
    return {"id": id_, "kind": "movie", "title": title, "year": 2014}


LOOSE = movie(46, "Loose Kite")
SHOW = {"id": 23, "kind": "show", "title": "Glasshouse Year", "year": 2019}
EPISODE = {"id": 62, "kind": "episode", "title": "Bench", "index": 1, "parent_index": 1, "grandparent_title": "Workshop Notes"}
REELS = [movie(300 + n, "Reel %03d" % n) for n in range(1, 71)]


class Server:
    """A mixed library's folders, by key, `size` entries a page; what else is
    asked comes from `answers`, by path."""

    def __init__(self, size=60):
        self.size = size
        self.asked = []
        self.folders = {
            "": [("0/Nature", "Nature"), ("0/Reels", "Reels"), LOOSE, EPISODE],
            "0/Nature": [("0/Nature/Mountains", "Mountains"), ("0/Nature/Oceans", "Oceans")],
            "0/Nature/Oceans": [movie(47, "Salt Lines"), SHOW],
            "0/Nature/Mountains": [movie(45, "Above the Larches")],
            "0/Reels": list(REELS),
        }
        self.playlists = [{"id": 1, "title": "Rainy Sunday", "kind": "video", "item_count": 3}]
        self.answers = {
            "/api/libraries/4/items": {"items": [SHOW, LOOSE], "total": 12},
            "/api/libraries/4/collections": {"collections": []},
        }

    def get(self, path, **query):
        self.asked.append((path, query))
        if path == "/api/playlists":
            return {"playlists": self.playlists}
        if path != "/api/libraries/4/folders":
            return copy.deepcopy(self.answers[path])
        key, offset = query.get("folder", ""), query["offset"]
        if key not in self.folders:
            raise api.ApiError(400, "bad_request", "there is no such folder")
        held = self.folders[key][offset : offset + self.size]
        return {
            "parent": None if not key else key.rpartition("/")[0] if key.count("/") > 1 else "",
            "folders": [{"key": e[0], "name": e[1]} for e in held if isinstance(e, tuple)],
            "items": [e for e in held if isinstance(e, dict)],
            "more": offset + self.size < len(self.folders[key]),
        }


class RulesTest(unittest.TestCase):
    """mixed.py: what the window and Kodi's lists share."""

    def test_an_older_servers_library_is_its_kind(self):
        self.assertEqual([mixed.kind(library) for library in (MIXED, SHOWS, OLDER, {"kind": "movies"})], ["mixed", "shows", "shows", "movies"])

    def test_what_a_mixed_library_is_drawn_as(self):
        self.assertEqual(window.LIBRARY_ICONS[mixed.kind(MIXED)], "icon-library-big.png")
        self.assertEqual((window.library_count(MIXED), window.library_count(dict(MIXED, item_count=1))), ("12 titles", "1 title"))
        self.assertEqual(window.library_count(OLDER), "12 shows")
        # The rail is drawn again once a library becomes mixed.
        self.assertNotEqual(window.rail_view(MIXED), window.rail_view(SHOWS))
        card = window.library_card(MIXED)
        self.assertEqual((card.label2, card.properties["icon"]), ("12 titles", "icon-library-big.png"))

    def test_a_folders_page(self):
        server = Server()
        found = mixed.page(server, 4)
        self.assertEqual([entry["kind"] for entry in found["entries"]], ["folder", "folder", "movie", "episode"])
        self.assertEqual((found["entries"][0], found["more"]), ({"kind": "folder", "name": "Nature", "key": "0/Nature"}, False))
        # The library's top is asked for without a folder.
        self.assertEqual(server.asked[-1][1], {"offset": 0})
        found = mixed.page(server, 4, "0/Reels", 60)
        self.assertEqual((len(found["entries"]), found["more"]), (10, False))
        self.assertEqual(server.asked[-1][1], {"offset": 60, "folder": "0/Reels"})
        # An empty page is the last, whatever it says.
        self.assertFalse(mixed.page(mock.Mock(get=lambda path, **query: {"more": True}), 4)["more"])

    def test_a_folders_pages_together(self):
        folder, film, other = {"kind": "folder", "name": "46", "key": "46"}, movie(46, "Loose Kite"), movie(47, "Salt Lines")
        level = mixed.Level().then({"entries": [folder], "more": True})
        # A folder and a title of the same name aren't the same.
        level = level.then({"entries": [folder, film], "more": True})
        self.assertEqual((level.entries, level.more), ([folder, film], True))
        level = level.then({"entries": [film, other], "more": True})
        self.assertEqual((level.entries, level.more), ([folder, film, other], True))
        level = level.then({"entries": [other], "more": True})
        self.assertEqual((level.entries, level.more), ([folder, film, other], False))

    def test_where_an_entry_is(self):
        entries = mixed.page(Server(), 4)["entries"]
        self.assertEqual([mixed.find(entries, which) for which in ("0/Reels", 46, "0/Gone", 1)], [1, 2, None, None])

    def test_the_folders_down_to_one(self):
        self.assertEqual(mixed.path("0/Nature/Oceans"), ["Nature", "Oceans"])
        # One of a library's several folders: its key is only a number.
        self.assertEqual(mixed.path("1", "Family Shows"), ["Family Shows"])


class PageTest(unittest.TestCase):
    """The library's page."""

    def setUp(self):
        settings = window.kodi.xbmcaddon.settings
        self.profile = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.profile, True)
        before = dict(settings)
        self.addCleanup(lambda: (settings.clear(), settings.update(before)))
        settings.update({"_profile": self.profile, "server_id": "srv-1"})
        self.server = Server()

    def page(self, library=MIXED, tab="all"):
        win = FakeWindow()
        win.libraries, win.me = [library], {"id": 7}
        win.session.get, win.session.client = self.server.get, None
        win.session.details, win.session.lock = {}, threading.Lock()
        win.later = at_once
        page = window.Library(win, library, "lib0")
        page.tab = tab
        page.load()
        # As Window.show: the grids are this page's until another library's opens.
        win.owner[page.name] = page
        page.show(False)
        win.screen = page
        return win, page

    def labels(self, win, grid=GRID):
        return [li.label for li in win.made[grid].items]

    def changed(self, win):
        """The server says that something changed."""
        self.server.answers["/api/libraries"] = win.libraries
        with mock.patch.object(window.livetv, "summary", return_value={}), mock.patch.object(win, "take_libraries"):
            win.changed()

    def pick(self, win, page, at):
        win.made[page.grid()].selected = at
        page.click(page.grid())

    def test_the_tabs(self):
        win, page = self.page()
        self.assertEqual(list(page.tabs()), ["folders", "recommended", "all", "collections", "playlists"])
        shown = [id_ for id_ in [*window.TAB_BUTTONS.values(), *L.LIBRARY_MIXED.values()] if win.made[id_].visible or win.made[id_ + 100].visible]
        self.assertEqual(shown, list(L.LIBRARY_MIXED.values()))
        # Movies and shows the first time, its count of both.
        self.assertTrue(win.made[L.LIBRARY_MIXED["all"] + 100].visible)
        self.assertEqual(win.made[L.LIBRARY_COUNT].label, "12 titles")
        page.watched, page.total = "unwatched", 3
        page.draw()
        self.assertEqual(win.made[L.LIBRARY_COUNT].label, "3 of 12 titles")

    def test_other_libraries_have_the_tabs_they_had(self):
        # An older server says nothing of `mixed`, and is asked for nothing new.
        for library in (OLDER, SHOWS):
            win, page = self.page(library)
            self.assertEqual(list(page.tabs()), ["recommended", "all", "collections"])
            shown = [id_ for id_ in [*window.TAB_BUTTONS.values(), *L.LIBRARY_MIXED.values()] if win.made[id_].visible or win.made[id_ + 100].visible]
            self.assertEqual(shown, [L.LIBRARY_RECOMMENDED, L.LIBRARY_ALL, L.LIBRARY_COLLECTIONS])
            self.assertEqual(win.made[L.LIBRARY_COUNT].label, "12 shows")
            self.assertEqual((win.made[L.LIBRARY_TITLE].width, win.made[L.LIBRARY_UP].visible), (L.LIBRARY_TITLE_WIDTH, False))
        self.assertEqual({path for path, _ in self.server.asked}, {"/api/libraries/4/items"})

    def test_the_tab_is_remembered_once_it_opened(self):
        win, page = self.page()
        page.click(PLAYLISTS)
        self.assertEqual(window.Library(win, MIXED, None).tab, "playlists")
        page.click(FOLDERS)
        self.assertEqual(window.Library(win, MIXED, None).tab, "folders")
        # The same library, no longer mixed.
        self.assertEqual(window.Library(win, SHOWS, None).tab, "all")
        # One that can't be read leaves the page as it is, to be tried again.
        folders, self.server.folders = self.server.folders, {}
        page.click(L.LIBRARY_MIXED["all"])
        page.click(FOLDERS)
        self.assertEqual((page.tab, len(win.toasts)), ("all", 1))
        self.assertTrue(win.made[L.LIBRARY_MIXED["all"] + 100].visible)
        self.assertEqual(window.Library(win, MIXED, None).tab, "all")
        self.server.folders = folders
        page.click(FOLDERS)
        self.assertEqual((page.tab, win.focused), ("folders", GRID))
        with open(os.path.join(self.profile, window.kodi.REMEMBERED), encoding="utf-8") as f:
            self.assertEqual(json.load(f), {"library_tab/srv-1/7/4": "folders"})

    def test_folders_open_and_back_goes_up(self):
        win, page = self.page(tab="folders")
        self.assertEqual(self.labels(win)[:3], ["Nature", "Reels", "Loose Kite"])
        self.assertEqual([li.properties.get("folder") for li in win.made[GRID].items], ["1", "1", None, None])
        self.assertEqual((win.made[L.LIBRARY_COUNT].label, win.made[L.LIBRARY_UP].visible), ("12 titles", False))
        # The Library tab's chips aren't this one's.
        for chip in (L.LIBRARY_SORT, L.LIBRARY_SORT_DOWN, L.LIBRARY_FILTER, L.LIBRARY_UNWATCHED, L.LIBRARY_GENRE, L.LIBRARY_YEAR, L.LIBRARY_CATEGORY):
            self.assertFalse(win.made[chip].visible, chip)
        self.pick(win, page, 0)
        self.assertEqual((self.labels(win), win.made[L.LIBRARY_COUNT].label), (["Mountains", "Oceans"], "Nature"))
        self.assertTrue(win.made[L.LIBRARY_UP].visible)
        self.pick(win, page, 1)
        self.assertEqual((self.labels(win), win.made[L.LIBRARY_COUNT].label), (["Salt Lines", "Glasshouse Year"], "Nature / Oceans"))
        # A title opens its page, by its own kind.
        self.pick(win, page, 1)
        self.assertEqual((type(win.opened[-1]).__name__, win.opened[-1].item_id), ("Item", 23))
        # Up, by the key and by the chip, onto the folder left.
        self.assertTrue(page.back())
        self.assertEqual((page.level.key, win.focused, win.made[GRID].selected), ("0/Nature", GRID, 1))
        page.click(L.LIBRARY_UP)
        self.assertEqual((page.level.key, win.focused, win.made[GRID].selected), ("", GRID, 0))
        # At the top, Back is the window's.
        self.assertFalse(page.back())
        # The tab again, from inside a folder: its top.
        self.pick(win, page, 1)
        page.click(FOLDERS + 100)
        self.assertEqual((page.level.key, self.labels(win)[0]), ("", "Nature"))

    def test_back_in_the_rail_leaves_the_folder_open(self):
        win, page = self.page(tab="folders")
        self.pick(win, page, 0)
        win.focused = L.RAIL_HOME
        self.assertFalse(page.back())
        self.assertEqual(page.level.key, "0/Nature")

    def test_a_library_of_several_folders_names_the_one_open(self):
        self.server.folders[""] = [("0", "Family Films"), ("1", "Family Shows")]
        self.server.folders["1"] = [("1/Abroad", "Abroad"), SHOW]
        self.server.folders["1/Abroad"] = [LOOSE]
        win, page = self.page(tab="folders")
        self.pick(win, page, 1)
        self.assertEqual(win.made[L.LIBRARY_COUNT].label, "Family Shows")
        self.pick(win, page, 0)
        self.assertEqual(win.made[L.LIBRARY_COUNT].label, "Abroad")

    def test_a_long_path_keeps_its_end(self):
        win, page = self.page(tab="folders")
        page.levels.append(mixed.Level("0/" + "/".join("A folder with quite a long name %d" % n for n in range(6))))
        said = page.where()
        self.assertTrue(said.startswith("… / ") and said.endswith("long name 5"), said)
        self.assertLessEqual(window.text_width(said, 27), L.LIBRARY_PATH_WIDTH)

    def test_a_folders_next_entries_come_as_focus_nears_the_end(self):
        win, page = self.page(tab="folders")
        self.pick(win, page, 1)
        self.assertEqual((len(page.level.entries), page.level.more), (60, True))
        grid = win.made[GRID]
        grid.selected = 10
        page.moved(GRID, 0)
        self.assertEqual(len(grid.items), 60)
        # Kodi goes back to the first tile as it takes more of them.
        real = grid.addItems

        def taken(items):
            real(items)
            grid.selected = 0

        grid.addItems = taken
        grid.selected = 41
        page.moved(GRID, 0)
        self.assertEqual((len(grid.items), grid.selected, page.level.more), (70, 41, False))
        asked = len(self.server.asked)
        page.moved(GRID, 0)
        self.assertEqual(len(self.server.asked), asked)

    def test_a_title_added_before_the_next_page_moves_the_list(self):
        win, page = self.page(tab="folders")
        self.pick(win, page, 1)
        self.server.folders["0/Reels"].insert(0, movie(299, "Reel 000"))
        page.more_of_folder()
        # The page starts with the last title here, which shows once.
        self.assertEqual(self.labels(win), ["Reel %03d" % n for n in range(1, 71)])
        self.assertFalse(page.level.more)

    def test_the_next_entries_of_a_folder_left_since(self):
        win, page = self.page(tab="folders")
        self.pick(win, page, 1)
        waiting = []
        win.later = lambda work, then, failed=None: waiting.append((work, then))
        win.made[GRID].selected = 59
        page.moved(GRID, 0)
        # Asked for once, however focus moves meanwhile.
        page.moved(GRID, 0)
        self.assertEqual(len(waiting), 1)
        page.back()
        work, then = waiting[0]
        then(work())
        self.assertEqual((len(page.level.entries), page.loading), (4, False))

    def test_the_next_entries_of_a_library_left_since(self):
        films = [movie(1000 + n, "Film %03d" % n) for n in range(250)]
        other = {"id": 5, "kind": "movies", "name": "Films", "item_count": 250}
        self.server.answers["/api/libraries/5/items"] = {"items": films[:120], "total": 250}
        self.server.answers["/api/libraries/4/items"] = {"items": films[120:], "total": 250}
        for tab, asks in (("folders", lambda page: page.more_of_folder()), ("all", lambda page: page.more())):
            win, page = self.page(tab=tab)
            if tab == "folders":
                self.pick(win, page, 1)
            waiting = []
            win.later = lambda work, then, failed=None: waiting.append((work, then))
            asks(page)
            opened = window.Library(win, other, None)
            win.open = lambda screen: window.Window.open(win, screen)
            win.go(opened)
            work, then = waiting[0]
            then(work())
            # The library open now shows its own titles alone, and OK opens the one under focus.
            self.assertEqual(self.labels(win), [film["title"] for film in opened.items], tab)
            # Asked for again, should the first come back.
            self.assertFalse(page.loading)

    def test_up_shows_the_folder_as_it_was_left(self):
        self.server.folders[""] = [("0/%03d" % n, "%03d" % n) for n in range(150)]
        self.server.folders["0/130"] = [("0/130/Kites", "Kites"), LOOSE]
        self.server.folders["0/130/Kites"] = [EPISODE]
        win, page = self.page(tab="folders")
        page.more_of_folder()
        page.more_of_folder()
        self.pick(win, page, 130)
        self.pick(win, page, 0)
        asked = len(self.server.asked)
        self.assertTrue(page.back())
        self.assertEqual((self.labels(win), win.made[GRID].selected), (["Kites", "Loose Kite"], 0))
        self.assertTrue(page.back())
        # As far as it was read, on the folder left, and nothing is asked again.
        self.assertEqual((len(page.level.entries), win.made[GRID].selected, win.focused), (150, 130, GRID))
        self.assertEqual(len(self.server.asked), asked)

    def test_up_shows_the_folder_then_reads_it_when_something_changed(self):
        win, page = self.page(tab="folders")
        self.pick(win, page, 0)
        self.pick(win, page, 1)
        # A folder added beside this one, and one at the top.
        self.server.folders["0/Nature"].insert(0, ("0/Nature/Coasts", "Coasts"))
        self.server.folders[""].insert(0, ("0/Atlas", "Atlas"))
        self.changed(win)
        shown = []
        read = win.session.get
        win.session.get = lambda path, **query: (shown.append((self.labels(win), win.made[GRID].selected)), read(path, **query))[1]
        page.back()
        # What was kept shows before the server is asked; then as it is now, on the folder left.
        self.assertEqual(shown, [(["Mountains", "Oceans"], 1)])
        self.assertEqual((self.labels(win), win.made[GRID].selected), (["Coasts", "Mountains", "Oceans"], 2))
        page.back()
        self.assertEqual((self.labels(win)[:3], win.made[GRID].selected), (["Atlas", "Nature", "Reels"], 1))
        # Read since: opened and left again, it isn't asked for.
        self.pick(win, page, 1)
        asked = len(self.server.asked)
        page.back()
        self.assertEqual(len(self.server.asked), asked)

    def test_coming_back_from_playing_is_a_change_too(self):
        win, page = self.page(tab="folders")
        self.pick(win, page, 0)
        win.ready, win.wait_for_kodi = True, lambda: None
        with mock.patch.object(window.xbmcgui, "getCurrentWindowId", return_value=1, create=True):
            win.onInit()
        self.server.folders[""].insert(0, ("0/Atlas", "Atlas"))
        page.back()
        self.assertEqual((self.labels(win)[0], win.made[GRID].selected), ("Atlas", 1))

    def test_a_folder_that_cant_be_read_stays_unopened(self):
        win, page = self.page(tab="folders")
        with mock.patch.object(win.session, "get", side_effect=api.ApiError(503, "unavailable", "busy")):
            self.pick(win, page, 0)
        self.assertEqual((page.level.key, self.labels(win)[0], len(win.toasts)), ("", "Nature", 1))

    def test_up_with_the_server_away(self):
        win, page = self.page(tab="folders")
        self.pick(win, page, 0)
        self.pick(win, page, 0)
        self.changed(win)
        self.server.folders["0/Nature"].insert(0, ("0/Nature/Coasts", "Coasts"))
        with mock.patch.object(win.session, "get", side_effect=api.ApiError(503, "unavailable", "busy")):
            # By the chip and by the key, as they were left.
            page.click(L.LIBRARY_UP)
            self.assertEqual((page.level.key, self.labels(win)), ("0/Nature", ["Mountains", "Oceans"]))
            window.Window.back(win)
            self.assertEqual((page.level.key, self.labels(win)[0], win.focused, win.toasts), ("", "Nature", GRID, []))
            window.Window.back(win)
            self.assertTrue(win.focus_in_rail())

    def test_a_folder_gone_since(self):
        win, page = self.page(tab="folders")
        del self.server.folders["0/Nature"]
        self.pick(win, page, 0)
        # The library's top, as it is now, with nothing above it.
        self.assertEqual((page.level.key, len(page.levels), win.toasts), ("", 1, []))

    def test_a_refresh_keeps_the_entry(self):
        win, page = self.page(tab="folders")
        self.pick(win, page, 1)
        grid = win.made[GRID]
        page.more_of_folder()
        grid.selected = 65
        reels = self.server.folders["0/Reels"]
        reels.insert(0, movie(299, "Reel 000"))
        page.refresh()
        # As far as it was read, on the same reel.
        self.assertEqual((grid.items[grid.selected].label, len(page.level.entries)), ("Reel 066", 71))
        # That reel gone: its neighbor.
        del reels[66]
        page.refresh()
        self.assertEqual((page.level.key, grid.items[grid.selected].label), ("0/Reels", "Reel 067"))
        # From elsewhere on the page, focus stays there.
        win.focused = L.LIBRARY_UP
        page.refresh()
        self.assertEqual(win.focused, L.LIBRARY_UP)
        # Nothing left of the folder: the one it was in, off the chip that went.
        self.server.folders["0/Reels"] = []
        page.refresh()
        self.assertEqual((page.level.key, win.focused, win.made[L.LIBRARY_UP].visible), ("", GRID, False))

    def test_a_refresh_of_an_unchanged_folder_draws_nothing(self):
        win, page = self.page(tab="folders")
        self.pick(win, page, 1)
        page.more_of_folder()
        grid = win.made[GRID]
        grid.selected, drawn = 65, list(grid.items)
        page.refresh()
        self.assertTrue(len(grid.items) == len(drawn) == 70 and all(now is was for now, was in zip(grid.items, drawn)))
        self.assertEqual(grid.selected, 65)
        # One title watched, on this device or another: its mark is drawn.
        self.server.folders["0/Reels"][65] = dict(REELS[65], user_state={"watched": True})
        page.refresh()
        self.assertIsNot(grid.items[65], drawn[65])
        # The library counts one more, with its first level as it was.
        page.back()
        win.libraries = [dict(MIXED, item_count=13)]
        page.refresh()
        self.assertEqual(win.made[L.LIBRARY_COUNT].label, "13 titles")

    def test_a_refresh_in_another_language_draws_the_folder_in_it(self):
        win, page = self.page(tab="folders")
        self.addCleanup(kodi.forget_language)
        kodi.xbmcaddon.settings["language"] = "fr"
        kodi.forget_language()
        page.refresh()
        self.assertEqual(win.made[L.LIBRARY_COUNT].label, "12 titres")

    def test_a_menu_is_a_titles_not_a_folders(self):
        win, page = self.page(tab="folders")
        menus = []
        win.tile_menu = menus.append
        for at in (0, 3):
            win.made[GRID].selected = at
            page.menu(GRID)
        self.assertEqual(menus, [EPISODE])

    def test_an_empty_library(self):
        self.server.folders[""] = []
        win, page = self.page(tab="folders")
        self.assertEqual((win.made[L.LIBRARY_EMPTY].label, win.focused), (window.T("library_empty"), FOLDERS + 100))

    def test_playlists(self):
        win, page = self.page()
        page.click(PLAYLISTS)
        self.assertEqual(self.server.asked[-1], ("/api/playlists", {"library_id": 4}))
        self.assertEqual((self.labels(win, WIDE), win.focused, win.made[L.LIBRARY_EMPTY].label), (["Rainy Sunday"], WIDE, ""))
        self.assertEqual(win.made[WIDE].items[0].label2, "3 items")
        self.assertFalse(win.made[GRID].visible)
        self.pick(win, page, 0)
        self.assertEqual((type(win.opened[-1]).__name__, win.opened[-1].playlist["id"]), ("Playlist", 1))
        # A playlist's menu, as on the Playlists page.
        with Dialogs(picks=[-1]) as asked:
            page.menu(WIDE)
        self.assertEqual(asked.shown[0][0], [window.T("rename_playlist"), window.T("delete_playlist")])
        # The last of them gone: the sentence, and focus on the tab.
        self.server.playlists = []
        page.refresh()
        self.assertEqual((win.made[L.LIBRARY_EMPTY].label, win.focused), (window.T("no_playlists_here"), PLAYLISTS + 100))
        self.assertFalse(win.made[WIDE].visible)

    def test_a_library_no_longer_mixed_leaves_its_own_tabs(self):
        win, page = self.page(tab="folders")
        self.pick(win, page, 0)
        win.libraries = [SHOWS]
        page.refresh()
        self.assertEqual((page.tab, win.made[L.LIBRARY_COUNT].label), ("all", "12 shows"))
        self.assertTrue(win.made[L.LIBRARY_ALL + 100].visible)
        self.assertFalse(win.made[L.LIBRARY_UP].visible)

    def test_more_titles_keep_focus(self):
        self.server.answers["/api/libraries/4/items"] = {"items": [dict(LOOSE, id=n) for n in range(100)], "total": 240}
        win, page = self.page()
        page.total = 240
        grid = win.made[GRID]
        real = grid.addItems
        grid.addItems = lambda items: (real(items), grid.selectItem(0))
        grid.selected = 95
        page.moved(GRID, 0)
        self.assertEqual((len(grid.items), grid.selected), (200, 95))


class ListsTest(unittest.TestCase):
    """The library in Kodi's own lists (plugin.py)."""

    def setUp(self):
        kodi.set_property(kodi.PROXY, "http://127.0.0.1:5000/s3cret")
        self.addCleanup(kodi.clear_property, kodi.PROXY)
        self.server = Server()
        patch = mock.patch.object(plugin.Plugin, "client", return_value=self.server)
        patch.start()
        self.addCleanup(patch.stop)

    def listed(self, query):
        """What a list holds: (label, its address past the add-on's, whether it is a folder)."""
        xbmcplugin.calls.clear()
        listing = plugin.Plugin(["plugin://plugin.video.pley/", "1", "?" + query])
        listing.proxy_base = "http://127.0.0.1:5000/s3cret"
        listing.run()
        return [(call[2].label, call[1].partition("?")[2], call[3]) for call in xbmcplugin.calls if call[0] == "item"]

    def category(self):
        return next((call[1] for call in xbmcplugin.calls if call[0] == "category"), None)

    def test_the_libraries(self):
        self.server.answers.update({"/api/hubs/home": {"hubs": []}, "/api/libraries": [MIXED, dict(OLDER, id=5)]})
        with mock.patch.object(plugin, "server_setting", return_value="http://den"), mock.patch.object(
            plugin.Plugin, "status", return_value={"signed_in": True, "server": "http://den"}
        ), mock.patch.object(plugin.livetv, "summary", return_value={}), mock.patch.object(
            plugin.Plugin, "requests_summary", return_value={}
        ), mock.patch.object(plugin.Plugin, "opened", return_value=False):
            found = self.listed("")
        self.assertEqual([url for _, url, _ in found[:2]], ["route=library&id=4&kind=mixed", "route=library&id=5&kind=shows"])
        icons = [call[2].art["icon"] for call in xbmcplugin.calls if call[0] == "item"]
        self.assertEqual(icons[:2], ["DefaultAddonVideo.png", "DefaultTVShows.png"])

    def test_the_library(self):
        found = self.listed("route=library&id=4&kind=mixed")
        self.assertEqual(
            found[:2],
            [(kodi.text("folders"), "route=folders&id=4", True), (kodi.text("playlists"), "route=playlists&library=4", True)],
        )
        # A show opens as a folder and a movie plays.
        self.assertEqual([(url.partition("&")[0], folder) for _, url, folder in found[2:]], [("route=item", True), ("route=play", False)])
        self.assertIn(("content", "movies"), xbmcplugin.calls)
        self.server.playlists = []
        self.server.answers["/api/libraries/4/collections"] = {"collections": [{"id": 1}]}
        self.assertEqual([url for _, url, _ in self.listed("route=library&id=4&kind=mixed")[:2]], ["route=folders&id=4", "route=collections&id=4"])

    def test_an_ordinary_library_asks_for_no_folders_or_playlists(self):
        found = self.listed("route=library&id=4&kind=shows")
        self.assertEqual([url.partition("&")[0] for _, url, _ in found], ["route=item", "route=play"])
        self.assertNotIn("/api/playlists", [path for path, _ in self.server.asked])

    def test_a_folder(self):
        found = self.listed("route=folders&id=4")
        self.assertEqual(found[0], ("Nature", "route=folders&id=4&folder=0%2FNature&name=Nature", True))
        self.assertEqual([folder for _, _, folder in found], [True, True, False, False])
        self.assertIsNone(self.category())
        found = self.listed(found[0][1])
        self.assertEqual(([label for label, _, _ in found], self.category()), (["Mountains", "Oceans"], "Nature"))
        self.listed(found[1][1])
        self.assertEqual(self.category(), "Nature / Oceans")

    def test_a_long_folder_has_a_next_page(self):
        found = self.listed("route=folders&id=4&folder=0%2FReels&name=Reels")
        self.assertEqual((len(found), found[-1][0]), (61, kodi.text("next_page")))
        found = self.listed(found[-1][1])
        self.assertEqual(([label for label, _, _ in found][0], len(found), self.category()), ("Reel 061", 10, "Reels"))

    def test_playlists(self):
        self.listed("route=playlists&library=4")
        self.assertEqual(self.server.asked[-1], ("/api/playlists", {"library_id": "4"}))
        self.listed("route=playlists")
        self.assertEqual(self.server.asked[-1], ("/api/playlists", {}))


if __name__ == "__main__":
    unittest.main()
