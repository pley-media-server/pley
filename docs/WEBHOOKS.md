# Webhooks

Pley can tell other services what happens on it: a message in Discord when
a film is added, the lights dimmed in Home Assistant when one starts, a
notification on a phone when someone asks for a show, a script run when a
request can't be sent. Administrators set webhooks up in the web app (and
the desktop app), in **Settings → Webhooks**. This page is for them, and for
anyone writing a service that takes Pley's webhooks.

## Contents

- [Adding a webhook](#adding-a-webhook)
- [Services](#services)
- [Events](#events)
- [Deliveries](#deliveries)
- [Pley's own format](#pleys-own-format)
  - [Checking the signature](#checking-the-signature)
  - [Home Assistant](#home-assistant)
- [Security](#security)

## Adding a webhook

**Settings → Webhooks → Add webhook** asks for:

- **Send to**: the service, which decides what each delivery looks like
  ([Services](#services)).
- **Address**: the service's webhook address. The service's own steps
  show under the field.
- **Name**: how the list names it, and test messages too.
- **Events**: what it's sent ([Events](#events)).
- **Only some libraries or people** (optional): titles of these libraries
  only, and these accounts' playback and requests only. Live TV and
  requests aren't in a library, and are sent whichever libraries are
  chosen; titles added aren't anyone's, and are sent whoever is chosen.
- **Headers** (optional): headers sent with each delivery, for a service
  that wants a key in one (an `Authorization` header for a protected ntfy
  topic). Pley sets `Content-Type`, `Host` and the `webhook-` headers
  itself.

**Send test** sends a test to the address in the form before it is saved,
and says how it went: delivered, or what the service answered. A test of
an address not saved yet is unsigned: the secret is made as the webhook is
added. Each webhook in the list has its own test button, an on/off switch,
and its deliveries.

A server keeps 50 webhooks at most.

## Services

| Service | Address | What it gets |
|---|---|---|
| Discord | The channel's **Integrations → Webhooks → New Webhook → Copy Webhook URL** | An embed: what happened, the details, links to TMDB and IMDb, a request's poster. Nobody is mentioned |
| Slack | An app's **Incoming Webhooks → Add New Webhook to Workspace** | A message. Mattermost's and Rocket.Chat's incoming webhooks take the same |
| Telegram | `https://api.telegram.org/bot<token>/sendMessage?chat_id=<chat id>`, with the token [@BotFather](https://t.me/BotFather) gave the bot | A plain-text message, without link previews |
| ntfy | The topic's address, `https://ntfy.sh/<topic>` or on your own server | A notification with a title, a tag, and a link to the title on TMDB. A protected topic takes an `Authorization` header |
| Gotify | `https://<server>/message?token=<application token>` | A notification with a title and a message |
| Your own | Any address: Home Assistant's, n8n's, Node-RED's, a script's | [Pley's own format](#pleys-own-format): JSON, signed |

The messages are in the server's language (**Settings → Server**). What
titles and names say is escaped for each service, so a title can't
mention `@everyone` on Discord, `<!channel>` on Slack or `@channel` on
Mattermost, nor hide a link.

## Events

| Event | When |
|---|---|
| `playback.started` | Someone starts a title or a Live TV channel, in any app or through the compatibility APIs |
| `playback.paused` | They pause it |
| `playback.resumed` | They play it again after a pause |
| `playback.stopped` | They stop it, or their player goes away: told 5 seconds after |
| `playback.watched` | A title is played to its end: a play counted in its viewer's history (an audiobook in parts, once every part is) |
| `library.added` | A scan added titles to a library: movies, episodes, albums and audiobooks, one event for the scan |
| `request.created` | Someone asks for a movie or a show. An account whose requests are approved as it asks makes them approved already (`status` is `approved`), and no `request.approved` follows |
| `request.approved` | A request is approved: one waiting for a decision, one declined, or one that couldn't be sent, approved again |
| `request.declined` | A request is declined |
| `request.available` | A request's title, or more of a show's seasons, can be watched |
| `request.failed` | A request couldn't be sent to Radarr or Sonarr |
| `webhook.test` | **Send test** |

A quality or audio switch ends a player's session and starts another: the
same title on the same device, taken up within those 5 seconds, plays on as
the same playback, with no `stopped` and `started` between. Another title or
channel on the same device (the next episode) tells the one before
`stopped` at once, then its own `started`.

Each account's playbacks send 30 playback events at once, and one more
every 2 seconds after: someone starting and stopping titles over and over
can't flood a chat. A playback that starts past that isn't told of, its
stop included; a pause or a resume past it isn't either.

## Deliveries

Each event is queued in the server's database for each webhook it is for,
so a restart loses nothing, and sent from there:

- A webhook gets one delivery at a time, in the order they happened.
  Several webhooks are sent to at once.
- What doesn't get through (a refused connection, no answer within 10
  seconds, a `5xx`, a `408`, `425` or `429`) is tried again after 5
  seconds, then 30 seconds, 2, 10 and 30 minutes, 1, 3 and 6 hours: nine
  attempts in about 11 hours. A `429 Too Many Requests` or `503` with
  `Retry-After` waits as long as it asks, up to an hour. The waits are the
  webhook's: the deliveries after one that waits wait too, so a service
  that is down is asked once at each step, not once for each event, and
  a restart keeps the wait. Changing the webhook, or a test that gets
  through, sends what waits at once.
- A service's error that another attempt won't change (most `4xx`, a
  redirect) isn't tried again.
- Playback events (`started`, `paused`, `resumed`, `stopped`) not sent
  within 5 minutes of happening are given up: lights dimmed for a film
  long over would be wrong. Others are given up after a day.
- At most 500 deliveries wait for one webhook; past that, playback events
  are dropped first, then the oldest.
- Turned off, a webhook's waiting deliveries aren't sent. Changed, those
  it no longer takes aren't: made for another format, or of events,
  libraries or people it isn't sent now.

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
  username), `device` (its `name`, its `kind`: `tv`, `phone`, `tablet`,
  `computer`, `browser` or `other`, and `player`: `pley`, `plex` or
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

### Home Assistant

Choose **Home Assistant** under **Add webhook**: it is Pley's own format,
with playback events chosen. In Home Assistant, make an automation with a
**Webhook** trigger; its address is
`http://<home assistant>:8123/api/webhook/<webhook id>`. The delivery's
JSON is `trigger.json`:

```yaml
triggers:
  - trigger: webhook
    webhook_id: pley-living-room
    allowed_methods: [POST]
    local_only: true
conditions:
  - condition: template
    value_template: "{{ trigger.json.data.device.name == 'Living room TV' }}"
actions:
  - choose:
      - conditions: "{{ trigger.json.type in ['playback.started', 'playback.resumed'] }}"
        sequence:
          - action: light.turn_on
            target: { entity_id: light.living_room }
            data: { brightness_pct: 10 }
      - conditions: "{{ trigger.json.type in ['playback.paused', 'playback.stopped'] }}"
        sequence:
          - action: light.turn_on
            target: { entity_id: light.living_room }
            data: { brightness_pct: 80 }
```

Home Assistant checks no signature: its webhook id is the key, so Pley
shows no secret for it, and the address is best kept to yourself.

## Security

- Only administrators see and change webhooks, in the web app and the
  desktop app. No app's token reaches them, `server` included.
- A webhook's address, signing secrets and headers' values are sealed in
  the database (ChaCha20-Poly1305) with a key derived from the data
  folder's `secret.key`, so a copy of the database or its backups doesn't
  hand them out: the whole address is sealed, as some services put their
  key in the host name. The list shows an address's scheme, host and port
  alone, since most put it in the rest; a header's value is never shown
  again. A database brought over without its `secret.key` keeps its
  webhooks, whose addresses are typed again; for Pley's own format, that
  makes a new signing secret, shown once.
- Saved header values go to the saved address only: a new address takes
  them again.
- Webhooks go to `http` and `https` addresses, the home network's and this
  computer's included, never to a link-local address (where clouds answer
  for the machine itself, 169.254.169.254), a cloud's other metadata
  addresses, or an address that isn't a host's. An address typed as a
  number is checked as it is saved and before each delivery; a name, on
  each address it resolves to, as it is connected to. Redirects aren't
  followed.
- Of what a service answers, only an error's is read, 64 KiB at most, and
  quoted only when it is the service's own message (a JSON `message`, a
  short word): never a page. What it quotes of the address or the headers
  is taken out (parts shorter than 4 characters, and the path's shorter
  than 8 but ntfy's topic, aside), then cut to 300 characters, on one line.
- A playback is named by a hash of its session's id, never the id, which
  on the compatibility APIs stands for the token that started it.
- The form warns before a plain `http` address beyond the home network:
  what a delivery says, who plays what, can be read on the way.
- Adding, changing, removing a webhook and a new secret are in the log,
  with the administrator's name and the address's host without its first
  part where it has three or more (`….m.pipedream.net`).
