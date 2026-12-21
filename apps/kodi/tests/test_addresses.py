import json
import os
import shutil
import socket
import tempfile
import unittest
import urllib.parse

import support
import xbmcaddon
from pley import addresses, api, auth, kodi, service

FIXTURES = os.path.join(support.HERE, "..", "..", "..", "packages", "tv", "test", "fixtures")
ID = "0123456789abcdef0123456789abcdef01234567"
KEY = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE"


def fixture(name):
    with open(os.path.join(FIXTURES, name), encoding="utf-8") as f:
        return json.load(f)


class RulesTest(unittest.TestCase):
    """The rules every app shares, as packages/tv/test/fixtures has them."""

    def test_what_is_on_a_tailnet(self):
        for case in fixture("other-addresses.json")["onTailnet"]:
            self.assertEqual(addresses.on_tailnet(case["in"]), case["out"], case["in"])

    def test_what_is_kept_of_the_servers_answer(self):
        for case in fixture("other-addresses.json")["keep"]:
            self.assertEqual(addresses.keep(case["saved"], case["answer"]), case["out"], case["answer"])

    def test_the_order_they_are_tried_in(self):
        for case in fixture("other-addresses.json")["tryOrder"]:
            self.assertEqual(addresses.try_order(case["failed"], case["kept"]), case["out"], case["failed"])

    def test_where_a_server_may_move(self):
        cases = fixture("other-addresses.json")["mayMove"]
        self.assertTrue(cases)
        for case in cases:
            self.assertEqual(addresses.may_move(case["to"]), case["out"], case["to"])
        # This computer, as the tests' servers are, is home too; what isn't
        # an address goes nowhere.
        self.assertTrue(addresses.may_move("http://127.0.0.1:7539"))
        self.assertFalse(addresses.may_move("ftp://192.168.1.20"))
        self.assertFalse(addresses.may_move(None))

    def test_a_tailnets_name_is_tried_at_its_https_address_first(self):
        cases = [c for c in fixture("addresses.json")["candidates"] if "ts.net" in c["in"].lower()]
        self.assertEqual(len(cases), 4)
        for case in cases:
            self.assertEqual(addresses.candidates(case["in"]), case["out"], case["in"])
        # Other addresses are tried as the add-on writes them, Pley's port
        # for plain http.
        self.assertEqual(addresses.candidates("nas"), ["http://nas:7539"])
        self.assertEqual(addresses.candidates("100.64.0.1"), ["http://100.64.0.1:7539"])
        self.assertEqual(addresses.candidates("https://pley.example.com"), ["https://pley.example.com"])
        self.assertEqual(addresses.candidates("http://nas/pley"), [])

    def test_origins(self):
        for case in fixture("addresses.json")["origin"]:
            self.assertEqual(addresses.origin(case["in"]), case["out"], case["in"])


class Server:
    """A stand-in for the server at one of its addresses: it proves it holds
    KEY there, unless `refuses` (another device), and answers its metadata,
    tokens and other addresses. One that `fails` answers 502 for now."""

    def __init__(self, refuses=False, fails=False):
        self.refuses = refuses
        self.fails = fails
        self.issuer = None
        self.addresses = None
        self.refreshes = 0
        self.server = support.FakeServer(self.handle)
        self.url = self.server.url

    def handle(self, request):
        parts = urllib.parse.urlsplit(request.path)
        if self.fails:
            return support.answer(502, {"code": "bad_gateway"})
        if parts.path == "/api/server":
            query = dict(urllib.parse.parse_qsl(parts.query))
            proof = "AAAA" if self.refuses else auth.proof(auth.key_of(KEY), ID, self.url, query["challenge"])
            return support.answer(200, {"id": ID, "proof": proof})
        if parts.path == "/.well-known/oauth-authorization-server":
            return support.answer(200, support.metadata(self.issuer or self.url))
        if parts.path == "/api/server/addresses":
            return self.addresses or support.answer(404, {"code": "not_found"})
        if parts.path == "/api/oauth/token":
            self.refreshes += 1
            return support.answer(200, {"access_token": "at-2", "refresh_token": "rt-2", "expires_in": 3600})
        return support.answer(404, {"code": "not_found"})

    def asked(self):
        return [(urllib.parse.urlsplit(r.path).path, r.headers.get("authorization")) for r in self.server.requests]

    def close(self):
        self.server.close()


def dead_address():
    """An address on this computer where nothing listens."""
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return "http://127.0.0.1:%d" % sock.getsockname()[1]


class MoveTest(unittest.TestCase):
    """The saved address stops answering: the sign-in moves to the first of
    the server's other addresses where it proves itself."""

    def setUp(self):
        self.dir = tempfile.mkdtemp()
        self.servers = []
        self.store = auth.Store(os.path.join(self.dir, "tokens.json"))
        self.now = 1_000_000.0
        self.moves = []
        self.tokens = auth.Tokens(
            self.store,
            "pleyKodi/test",
            clock=lambda: self.now,
            random=lambda n: bytes(range(n)),
            moved=lambda *move: self.moves.append(move),
        )

    def tearDown(self):
        for server in self.servers:
            server.close()
        shutil.rmtree(self.dir)

    def server(self, **kwargs):
        server = Server(**kwargs)
        self.servers.append(server)
        return server

    def sign_in(self, at, kept):
        self.store.save(
            {
                "server": at,
                "server_name": "Test",
                "server_id": "",
                "token_endpoint": at + "/api/oauth/token",
                "revocation_endpoint": at + "/api/oauth/revoke",
                "access_token": "at-1",
                "expires_at": self.now + 3600,
                "refresh_token": "rt-1",
                "scope": "library play",
                "sign_in": "a",
                "proof": {"server_id": ID, "proof_id": "17", "proof_key": KEY},
                "addresses": kept,
            }
        )

    def test_it_moves_to_the_first_address_that_proves_itself(self):
        dead = dead_address()
        another, home = self.server(refuses=True), self.server()
        self.sign_in(dead, [another.url, home.url])
        self.assertEqual(self.tokens.session(), (home.url, "at-1"))
        saved = self.store.load()
        self.assertEqual(saved["server"], home.url)
        self.assertEqual((saved["access_token"], saved["refresh_token"]), ("at-1", "rt-1"))
        self.assertEqual(saved["token_endpoint"], home.url + "/api/oauth/token")
        self.assertEqual(saved["revocation_endpoint"], home.url + "/api/oauth/revoke")
        self.assertEqual(saved["addresses"], [dead, another.url])
        self.assertEqual(saved["server_id"], ID)
        self.assertEqual(self.moves, [(dead, home.url, ID)])
        # Another device at a kept address is asked for a proof and gets
        # nothing else, no token.
        self.assertEqual(another.asked(), [("/api/server", None)])
        self.assertEqual(home.asked(), [("/api/server", None), ("/.well-known/oauth-authorization-server", None)])
        # The refresh token goes there too, once it proves itself again.
        self.assertEqual(self.tokens.refreshed("at-1", home.url), "at-2")
        self.assertEqual(home.refreshes, 1)
        self.assertEqual(self.tokens.server(), home.url)

    def test_with_no_address_that_proves_itself_the_server_is_out_of_reach(self):
        dead = dead_address()
        another = self.server(refuses=True)
        self.sign_in(dead, [another.url])
        with self.assertRaises(auth.Unanswered) as refused:
            self.tokens.session()
        self.assertEqual((refused.exception.status, refused.exception.code), (0, "unreachable"))
        self.assertEqual(self.store.load()["server"], dead)
        self.assertEqual(self.moves, [])
        # Not searched again at once, by each request waiting on the sign-in.
        with self.assertRaises(auth.Unanswered):
            self.tokens.session()
        self.assertEqual(len(another.asked()), 1)
        self.now += auth.SEARCH_AGAIN
        with self.assertRaises(auth.Unanswered):
            self.tokens.session()
        self.assertEqual(len(another.asked()), 2)
        self.assertEqual({path for path, _ in another.asked()}, {"/api/server"})

    def test_plain_http_beyond_home_is_never_asked(self):
        # Not even for a proof: the challenge would go in the clear.
        dead = dead_address()
        home = self.server()
        asked = []
        real = auth.prove
        self.addCleanup(setattr, auth, "prove", real)
        auth.prove = lambda address, *args, **kwargs: (asked.append(address), real(address, *args, **kwargs))[1]
        self.sign_in(dead, ["http://203.0.113.7:7539", "http://pley.example.com", home.url])
        self.assertEqual(self.tokens.session(), (home.url, "at-1"))
        self.assertEqual(asked, [dead, home.url])

    def test_an_address_whose_metadata_names_another_server_is_passed_over(self):
        dead = dead_address()
        proxied, home = self.server(), self.server()
        proxied.issuer = "https://pley.example.com"
        self.sign_in(dead, [proxied.url, home.url])
        self.assertEqual(self.tokens.session(), (home.url, "at-1"))

    def test_an_address_that_answers_isnt_left(self):
        # Another device there, or the server failing for now: any answer
        # is the address answering.
        home = self.server()
        for saved in (self.server(refuses=True), self.server(fails=True)):
            with self.subTest(refuses=saved.refuses):
                self.sign_in(saved.url, [home.url])
                with self.assertRaises(api.ApiError) as refused:
                    self.tokens.session()
                self.assertNotIsInstance(refused.exception, auth.Unanswered)
                self.assertEqual(self.store.load()["server"], saved.url)
        self.assertEqual(home.asked(), [])

    def test_the_other_addresses_are_learned_and_kept_with_the_sign_in(self):
        home = self.server()
        self.sign_in(home.url, [])
        answer = {
            "server_id": ID,
            "addresses": [
                {"url": home.url, "network": "local"},
                {"url": "https://NAS.tail1234.ts.net/", "network": "tailscale"},
                {"url": "http://100.101.102.103:7539", "network": "tailscale"},
            ],
        }
        home.addresses = support.answer(200, answer)
        self.tokens.learn()
        self.assertEqual(self.store.load()["addresses"], ["https://nas.tail1234.ts.net", "http://100.101.102.103:7539"])
        self.assertEqual(home.asked()[-1], ("/api/server/addresses", "Bearer at-1"))
        # A server error keeps them; a server from before them has none.
        home.addresses = support.answer(500, {"code": "internal"})
        self.tokens.learn()
        self.assertEqual(len(self.store.load()["addresses"]), 2)
        home.addresses = None
        self.tokens.learn()
        self.assertEqual(self.store.load()["addresses"], [])


class MovedTest(unittest.TestCase):
    """The add-on's server follows the service's move, and what Kodi keeps
    for it with it."""

    def setUp(self):
        self.dir = tempfile.mkdtemp()
        self.was = dict(xbmcaddon.settings)
        self.addCleanup(lambda: (xbmcaddon.settings.clear(), xbmcaddon.settings.update(self.was)))
        self.addCleanup(shutil.rmtree, self.dir)

    def test_a_server_typed_in_is_kept_by_its_id_from_then_on(self):
        old, new = "http://192.168.1.20:7539", "https://nas.tail1234.ts.net"
        xbmcaddon.settings.update(_profile=self.dir, server_url=old, server_name="192.168.1.20:7539", server_id="")
        kodi.begin()
        kodi.remember("library_tab/%s/1/4" % old, "collections")
        kodi.remember("pick/elsewhere/1", "light blue")
        service.moved(old, new, ID)
        self.assertEqual(
            {name: xbmcaddon.settings[name] for name in ("server_url", "server_name", "server_id")},
            {"server_url": new, "server_name": "nas.tail1234.ts.net", "server_id": ID},
        )
        self.assertEqual(kodi.remembered("library_tab/%s/1/4" % ID), "collections")
        self.assertEqual(kodi.remembered("pick/elsewhere/1"), "light blue")

    def test_a_server_found_on_the_network_keeps_its_id_and_name(self):
        old, new = "http://192.168.1.20:7539", "http://nas"
        xbmcaddon.settings.update(_profile=self.dir, server_url=old, server_name="Living room", server_id=ID)
        service.moved(old, new, ID)
        self.assertEqual(xbmcaddon.settings["server_name"], "Living room")
        # Plain http without a port would read as Pley's port.
        self.assertEqual(xbmcaddon.settings["server_url"], "http://nas:80")
        self.assertEqual(api.normalize(xbmcaddon.settings["server_url"]), new)

    def test_another_server_chosen_meanwhile_stays(self):
        xbmcaddon.settings.update(_profile=self.dir, server_url="http://10.0.0.9:7539", server_name="", server_id="")
        service.moved("http://192.168.1.20:7539", "http://100.101.102.103:7539", ID)
        self.assertEqual((xbmcaddon.settings["server_url"], xbmcaddon.settings["server_id"]), ("http://10.0.0.9:7539", ""))


if __name__ == "__main__":
    unittest.main()
