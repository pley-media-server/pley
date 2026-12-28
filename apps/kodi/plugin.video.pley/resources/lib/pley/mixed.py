"""Mixed libraries, of movies and shows together: what one is called and
drawn as, and its folders, for Pley's window and Kodi's lists."""

from __future__ import annotations

from typing import NamedTuple


def kind(library: dict):
    """What a library's words and icon go by: "mixed", else its kind. A mixed
    library's own kind says nothing of what is in it, and an older server's
    libraries are never mixed."""
    return "mixed" if library.get("mixed") else library.get("kind")


def page(server, library_id, key: str = "", offset: int = 0) -> dict:
    """What the folder `key` of a library holds ("": the library's top), from
    its `offset`th entry: {"entries": its folders ({"kind": "folder", "name",
    "key"}), then its titles, "more": whether there is more after them}."""
    query = {"folder": key} if key else {}
    found = server.get("/api/libraries/%s/folders" % library_id, offset=offset, **query)
    entries = [{"kind": "folder", "name": f["name"], "key": f["key"]} for f in found.get("folders") or []] + (found.get("items") or [])
    return {"entries": entries, "more": bool(found.get("more")) and bool(entries)}


class Level(NamedTuple):
    """A folder as the window has read it: its key, its entries so far,
    whether it has more, and Window.changes as the first of them came."""

    key: str = ""
    entries: list = []
    more: bool = False
    changes: int = 0

    def then(self, page: dict) -> Level:
        """With its next page. The server's list may have shifted between the
        two: what is here already isn't added again, and a page with nothing
        new is the last, whatever it says."""
        here = {which(entry) for entry in self.entries}
        new = [entry for entry in page["entries"] if which(entry) not in here]
        return self._replace(entries=self.entries + new, more=page["more"] and bool(new))


def which(entry: dict):
    """What tells an entry from the others: a folder's key, a title's id."""
    return entry["key"] if entry["kind"] == "folder" else entry["id"]


def find(entries: list, wanted):
    """Where the entry that `which` calls `wanted` is (None: it isn't)."""
    return next((i for i, entry in enumerate(entries) if which(entry) == wanted), None)


def path(key: str, name: str = "") -> list:
    """The names of the folders down to `key`; `name`: the folder's own, for
    one of a library's several folders, whose key has none."""
    return key.split("/")[1:] or [name]
