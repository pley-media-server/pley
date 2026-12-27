# Plex and Jellyfin APIs

Pley answers much of Plex's API and much of Jellyfin's. A tool made for either can
use a Pley server with its address and a token. This is for people who write or
adapt such a tool. To connect a tool you already use, see
[Connect other tools](../integrations.md). For something new, see
[Build on Pley's API](api.md).

## Reach the APIs

Both answer on Pley's own port, 7539, and are on from the start. An administrator
can move each to a port of its own, or turn it off, in **Settings → Network →
Plex-compatible API** and **Jellyfin-compatible API**. In Docker, publish that port
too.

| | Plex-compatible | Jellyfin-compatible |
|---|---|---|
| Usual port of its own | 32400 | 8096 |
| Calls itself | Version `1.41.0.0-pley.` and Pley's version | `Jellyfin Server` 12.4.0 |
| Answers in | XML, or JSON with `Accept: application/json` | JSON |
| Answers without a token | `GET /identity` | `GET /System/Info/Public` |

On port 7539, Pley's web app, Pley's own API and these two share one address. Pley
tells Plex requests apart by their `X-Plex-…` headers, so send the token as a
header or in the query with every request.

## Get a token

These APIs take only tokens for other apps, which start with `pley_ct_`. A token
from Pley's own API is refused, and these tokens open nothing under `/api`.

The person who runs your tool makes one in **Account → Profile and Security →
Tokens for other apps → New token**, chooses what it may do, and copies it. Pley
shows it once.

| In Pley | What it allows |
|---|---|
| **Watch** | Browse and play, and change the account's own watch state, ratings and playlists. Every token has it |
| **See everyone's activity** | Read every account's streams and history, and where files are |
| **Manage libraries** | Scan, edit details, artwork and collections, and stop anyone's stream |

Only administrators can give the last two. No token can change accounts or the
server's settings. A tool that manages libraries and also reads file paths needs
both.

Send the token like this:

| API | Where |
|---|---|
| Plex | `X-Plex-Token`, as a header or in the query |
| Jellyfin | `Authorization: MediaBrowser Token="…"`, `X-Emby-Token`, or `api_key` in the query |

A Jellyfin app can also sign in with a name and password, at
`POST /Users/AuthenticateByName`. It gets a token that can only watch. This doesn't
work for an account with two-step sign-in, or for any account on a server that
requires it. Use a token from Pley there.

A token stops working when it is revoked, when the account's password changes, or
after 90 days without use. The person can also limit it to certain addresses. The
answer is `401` when the token has stopped or comes from any other address, and `403`
when it may not do what you ask.

## Try the Plex-compatible API

```sh
curl "http://192.168.1.10:7539/library/sections" \
  -H "X-Plex-Token: TOKEN" \
  -H "Accept: application/json"
```

`TOKEN` is the token you made in Pley. With python-plexapi, which Pley is tested with:

```python
from plexapi.server import PlexServer

pley = PlexServer("http://192.168.1.10:7539", "TOKEN")
for movie in pley.library.section("Movies").all():
    print(movie.title, movie.year)
```

- **Ids**: a title's `ratingKey` is its id in Pley. For a collection it is the id
  plus 1,000,000,000, and for a playlist the id plus 2,000,000,000.
- **Paging**: `X-Plex-Container-Start` and `X-Plex-Container-Size`, as headers or in
  the query.
- **Filters**: one that Pley can't apply, such as `hdr`, audio language, subtitle
  language, country or network, answers `400`. Pley never ignores a filter, so a tool
  can't change a whole library by mistake.
- **Scans**: `GET /library/sections/{id}/refresh?path=…` scans the one folder a new
  file is in. It needs **Manage libraries**. A path that is in none of the library's
  folders scans the whole library.
- **Notifications**: the WebSocket `/:/websockets/notifications` reports playback,
  new titles and scans.
- **Artwork**: upload the file, up to 25 MB. Pley fetches a picture by its `https`
  address only from the services its own metadata comes from, ThePosterDB and
  `raw.githubusercontent.com`.

## Try the Jellyfin-compatible API

```sh
curl "http://192.168.1.10:7539/UserViews" \
  -H 'Authorization: MediaBrowser Token="TOKEN"'
```

- **Ids** are 32 hexadecimal digits. Take them from an answer; don't make them from
  Pley's own ids.
- **Playing**: `POST /Items/{id}/PlaybackInfo` with a `DeviceProfile` returns the
  file, or an HLS address in `TranscodingUrl` when the device can't play the file as
  it is.
- **Scans**: `POST /Library/Media/Updated` with the paths that changed, or
  `POST /Library/Refresh` for every library. Both need **Manage libraries**.
- **What's playing**: `GET /Sessions` lists everyone's streams with **See
  everyone's activity**, and none without it.

## What neither API has

- Audiobooks and Live TV.
- Sign-in through plex.tv or Quick Connect. A tool that finds its server only
  through plex.tv can't reach Pley.
- Finding the server on the network. Ask for its address.
- Making, changing or deleting accounts.
- Remote control of another player.
- Webhooks. Follow the notifications, or ask for the sessions every few seconds.

The Plex-compatible API also has no photos, theme music or collection modes. The
Jellyfin-compatible API has no SyncPlay, lyrics, instant mixes, shared playlists,
plugins or scheduled tasks.

[COMPATIBILITY.md](../../COMPATIBILITY.md) has every endpoint of both APIs, how
each filter works, and which apps have been tried.
