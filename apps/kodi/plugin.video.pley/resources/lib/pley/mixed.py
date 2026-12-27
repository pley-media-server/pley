"""Mixed libraries, of movies and shows together: what one is called and
drawn as, and its folders, for Pley's window and Kodi's lists."""

from __future__ import annotations


def kind(library: dict):
    """What a library's words and icon go by: "mixed", else its kind. A mixed
    library's own kind says nothing of what is in it, and an older server's
    libraries are never mixed."""
    return "mixed" if library.get("mixed") else library.get("kind")


def page(server, library_id, key: str = "", offset: int = 0) -> dict:
    """What the folder `key` of a library holds ("": the library's top), from
    its `offset`th entry: {"entries": its folders ({"kind": "folder", "name",
    "key"}), then its titles, "parent": the key of the folder it is in (None
    at the top), "more": whether there is more after them}."""
    query = {"folder": key} if key else {}
    found = server.get("/api/libraries/%s/folders" % library_id, offset=offset, **query)
    entries = [{"kind": "folder", "name": f["name"], "key": f["key"]} for f in found.get("folders") or []] + (found.get("items") or [])
    return {"entries": entries, "parent": found.get("parent"), "more": bool(found.get("more")) and bool(entries)}


def find(entries: list, which):
    """Where the folder of key `which`, or the title of that id, is among
    `entries` (None: it isn't)."""
    return next((i for i, entry in enumerate(entries) if which == (entry["key"] if entry["kind"] == "folder" else entry["id"])), None)


def path(key: str, name: str = "") -> list:
    """The names of the folders down to `key`; `name`: the folder's own, for
    one of a library's several folders, whose key has none."""
    return key.split("/")[1:] or [name]
