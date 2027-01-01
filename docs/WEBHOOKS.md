# Webhooks

Pley tells other services what happens on it: playback, titles added and
requests. Administrators set webhooks up in **Settings → Webhooks**
([step by step](guide/integrations/webhooks.md)). This page is the reference:
what is sent, when and in which form. [SECURITY.md](../SECURITY.md#webhooks)
says how addresses and secrets are kept and where webhooks may go.

## Contents

- [Services](#services)
- [Events](#events)
- [Deliveries](#deliveries)
- [Pley's own format](#pleys-own-format)
  - [Checking the signature](#checking-the-signature)

## Services

| Service | What it gets |
|---|---|
| Discord | An embed: what happened, the details, links to TMDB and IMDb, a request's poster. Nobody is mentioned |
| Slack or Mattermost | A message, which Rocket.Chat's incoming webhooks take too |
| Telegram | A plain-text message, without link previews |
| ntfy | A notification with a title, a tag, and a link to the title on TMDB |
| Gotify | A notification with a title and a message |
| Home Assistant, Custom | [Pley's own format](#pleys-own-format): JSON |

The messages are in the server's language (**Settings → Server**). What
titles and names say is escaped for each service, so a title can't
mention `@everyone` on Discord, `<!channel>` on Slack or `@channel` on
Mattermost, nor hide a link. An address in one isn't made a link either
(on Slack, Mattermost, Telegram, ntfy and Gotify, by a zero-width space in
it): people choose their own names and their devices'.

A webhook can be limited to some libraries, which leaves Live TV and requests
as they are, and to some accounts, which leaves titles added as they are. It
can send up to 8 headers of its own, but not `Content-Type`, `Host` or the
`webhook-` headers, which Pley sets. A server keeps 50 webhooks at most.

## Events

| Event | When |
|---|---|
| `playback.started` | Someone starts a title or a Live TV channel, in any app or through the compatibility APIs |
| `playback.paused` | They pause it |
| `playback.resumed` | They play it again after a pause |
| `playback.stopped` | They stop it, or their player goes away: told 5 seconds after |
| `playback.watched` | Pley counts a title as watched: a movie or an episode just before its credits, an audiobook in parts once every part is, and heard again, once its last part is. Marking a title watched by hand isn't told, unless it was left near its end |
| `library.added` | A scan added titles to a library: movies, episodes, albums and audiobooks, one event for the scan. Those of a scan that the server's end cut short come with the next. A file renamed or moved isn't one added |
| `request.created` | Someone asks for a movie or a show. An account whose requests are approved as it asks makes them approved already (`status` is `approved`), and no `request.approved` follows |
| `request.approved` | A request is approved: one waiting for a decision, one declined, or one that couldn't be sent, approved again |
| `request.declined` | A request is declined |
| `request.available` | A request's title, or more of a show's seasons, can be watched |
| `request.failed` | A request couldn't be sent to Radarr or Sonarr |
| `webhook.test` | **Send test** |

A quality or audio switch starts a session and ends the one before it: the
same title on the same device, started before the other ends or within
those 5 seconds, plays on as the same playback, with no `stopped` and
`started` between. Another title or channel on the same device (the next
episode) tells the one before `stopped` at once, then its own `started`.

When the server stops, what plays is told `stopped`. A player that goes on
once it runs again is a new playback.

Each account's playbacks send 30 playback events at once, and one more
every 2 seconds after, a playback's stop not counted: someone starting and
stopping titles over and over can't flood a chat. A playback that starts past that isn't told of, its
stop included; a pause or a resume past it isn't either. As many requests
made are told of; past that, neither they nor what is decided of them is,
only that they can be watched.

## Deliveries

Each event is queued in the server's database for each webhook it is for,
so a restart loses nothing, and sent from there:

- A webhook gets one delivery at a time, in the order they happened.
  Several webhooks are sent to at once.
- What doesn't get through (a refused connection, no answer within 10
  seconds, a `5xx`, a `408`, `425` or `429`) is tried again after 5
  seconds, then 30 seconds, 2, 10 and 30 minutes, 1, 3 and 6 hours: nine
  attempts in about 11 hours. A `429 Too Many Requests` or `503` with
  `Retry-After` waits as long as it asks where that is longer, up to an
  hour. The waits are the webhook's: the deliveries after one that waits wait too, so a service
  that is down is asked once at each step, not once for each event, and
  a restart keeps the wait. Changing the webhook, or a test that gets
  through, sends what waits at once, with its attempts ahead of it again.
- A service's error that another attempt won't change (most `4xx`, a
  redirect) isn't tried again.
- Playback events (`started`, `paused`, `resumed`, `stopped`) not sent
  within 5 minutes of happening are given up: lights dimmed for a movie
  long over would be wrong. Others are given up after a day.
- At most 500 deliveries wait for one webhook; past that, playback events
  are dropped first, then those of the account with the most, the oldest
  first.
- Turned off, a webhook's waiting deliveries aren't sent. Changed, those
  it no longer takes aren't: made for another format, or of events,
  libraries or users it isn't sent now. An account deleted takes its
  deliveries with it.

Each webhook keeps its last 50 deliveries, besides those waiting:
**Deliveries** lists them, and of those waiting the one being tried and
the newest 50, with what was sent (ntfy's topic
aside, which is the address's), how each attempt went, and **Send again**
for one that failed (under the same `webhook-id`), made for the format the
webhook has. The list says when a webhook's deliveries fail, and why; the
server's log says it once, when a webhook starts failing.

## Pley's own format

Each delivery is a `POST` of JSON:

```json
{
  "type": "playback.started",
  "timestamp": "2026-12-10T21:04:05Z",
  "server": { "id": "4f1c…", "name": "Home" },
  "data": {
    "playback_id": "8c2d…",
    "user": { "id": 2, "name": "Ana" },
    "device": { "name": "Living room TV", "kind": "tv", "player": "pley" },
    "item": {
      "id": 812,
      "kind": "episode",
      "title": "Pilot",
      "year": 2021,
      "library": { "id": 2, "name": "TV Shows", "kind": "shows", "mixed": false },
      "show": { "id": 790, "title": "Harbor Lights" },
      "season": 1,
      "episode": 1,
      "duration_ms": 3480000,
      "ids": { "tmdb": 1396, "tvdb": 81189 }
    },
    "position_ms": 0,
    "progress": 0.0
  }
}
```

`data` holds, by event:

- **Playback** (`playback.*`): `user` (their id, and their display name or
  username, which they choose: a receiver goes by the id), `device` (its
  `name`, its `kind`: `tv`, `phone`, `tablet`, `computer`, `browser` or `other`, and `player`: `pley`, `plex` or
  `jellyfin` for the API it plays through, `cast` (Google Cast) or `airplay` for a
  device Pley casts to), `playback_id` (the same for each event of one
  playback, and through a quality or audio switch; it says nothing else),
  and what plays: an `item`, or a Live TV `channel` (`id`,
  `name`, `number`). For a title, `position_ms`, and `progress` from 0 to 1
  where its length is known. `playback.watched` has `progress` 1.
- **Titles added** (`library.added`): `library`, `count`, and `items`: the
  first 25 titles, oldest first.
- **Requests** (`request.*`): `request` (`id`; `kind`, `movie` or `show`;
  `title`, `year`; the `seasons` asked for, none for all of them; `status`;
  `requested_by`; `reason`, why it was declined or couldn't be sent, the
  latter in Pley's words rather than Radarr's or Sonarr's, which can name
  the server's folders;
  `poster_url` on TMDB; `ids`), and `item_id` once it is in a library.
  `request.available` adds `seasons_ready` and `complete`.
- **Test** (`webhook.test`): `webhook`, its `id` and `name`.

An `item` names its `library` (`mixed` for one that holds movies and shows,
whichever `kind` it was made with), and by kind: an episode its `show`,
`season` and `episode`; a season its `show`; a track its `album`, `artist`
and `track`; an album its `artist`; an audiobook's file (`part`) its
`book`. `ids` has the `tmdb`, `imdb` and `tvdb` ids Pley knows (an
episode's are its show's). No delivery carries a file's path, a network
address or a key.

New fields may be added to any object; a receiver ignores those it
doesn't know.

### Checking the signature

A delivery of Pley's own format is signed as
[Standard Webhooks](https://www.standardwebhooks.com) sign theirs, so their
libraries check it. Its headers:

| Header | What |
|---|---|
| `webhook-id` | The delivery's id (`msg_…`): the same when it is sent again. Keep the ids seen to skip a repeat |
| `webhook-timestamp` | When this attempt was signed (Unix seconds). Refuse one too far from now (5 minutes) |
| `webhook-signature` | `v1,` and the base64 HMAC-SHA256 of `{webhook-id}.{webhook-timestamp}.{body}`, keyed with the secret's bytes (the base64 after `whsec_`). Space-separated when two secrets sign |

The secret (`whsec_…`) is shown once, as the webhook is added or given
Pley's own format. **New
secret** in the webhook's settings makes another, shown once too; the old
one goes on signing beside it for 24 hours, so a receiver can be moved
over without missing a delivery. Services that check a key in their
address (Discord, Slack, Telegram, ntfy, Gotify) get no signature.

With the Standard Webhooks library, in JavaScript:

```js
import { Webhook } from "standardwebhooks";

// `body` is the request's body as it came, before any JSON parsing.
const event = new Webhook(process.env.PLEY_WEBHOOK_SECRET).verify(body, headers);
```

Or in Python, with nothing else:

```python
import base64, hashlib, hmac, time

def verify(secret: str, headers: dict, body: bytes) -> bool:
    msg_id, stamp = headers["webhook-id"], headers["webhook-timestamp"]
    if abs(time.time() - int(stamp)) > 300:
        return False
    key = base64.b64decode(secret.removeprefix("whsec_"))
    signed = f"{msg_id}.{stamp}.".encode() + body
    expected = base64.b64encode(hmac.new(key, signed, hashlib.sha256).digest()).decode()
    return any(
        hmac.compare_digest(f"v1,{expected}", given)
        for given in headers["webhook-signature"].split()
    )
```

Home Assistant checks no signature: its webhook id is the key, so Pley
shows no secret as one is added. Edited, it is a **Custom** webhook.
