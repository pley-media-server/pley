# Connect other tools to Pley

Many tools made for Plex or Jellyfin work with Pley, because it understands the same
requests (their APIs). Give the tool your server's address and a token you make in
Pley.

To watch in an app made for Jellyfin, see [Jellyfin apps](apps/jellyfin-apps.md).
To write your own tool, see [Build on Pley's API](develop/api.md).

## What each tool needs

| Tool | Connects as | Tick on its token |
|---|---|---|
| [Kometa](integrations/kometa.md) | Plex | **See everyone's activity**, **Manage libraries** |
| [Tautulli](integrations/tautulli.md) | Plex | **See everyone's activity** |
| [Autoscan](#autoscan) | Plex | **See everyone's activity**, **Manage libraries** |
| [python-plexapi](#python-plexapi) | Plex | **Manage libraries**, only to edit or scan |
| [Radarr and Sonarr](integrations/radarr-sonarr.md) | Jellyfin | **Manage libraries** |
| [Tracearr](#tracearr) | Jellyfin | **See everyone's activity** |
| LatestArr (new titles by email) | Plex or Jellyfin | **See everyone's activity** |
| [CrossWatch](integrations/crosswatch.md) | Jellyfin | No token: a Pley username and password |
| [Home Assistant](integrations/home-assistant.md) | Pley | No token: a code |

Tools that sign in at plex.tv can't connect, because Pley has no account there.
Overseerr, Ombi, PlexTraktSync, Plex Auto Languages and Plex's own apps are among
them. Jellyseerr and Seerr can't either: they need a sign-in with administrator
rights, which Pley doesn't give to other tools. For requests, use
[Pley's own](watch/requests.md).

## Make a token

Anyone can make a token that watches. Only administrators can make one that sees
everyone's activity or manages libraries. Make one for each tool, so that you can
revoke it and leave the others working.

1. In the web app, open **Account → Profile and Security → Tokens for other
   apps** and choose **New token**.
2. In **Name**, type the tool's name.
3. Under **What it may do**, tick what the table above says. **Watch** is always
   on.
4. Under **Only from**, tick **This computer and home network** if the tool runs
   at home, also in Docker. For one elsewhere, type its public address. With both
   empty, the token works from anywhere.

   ![The New token form, with a name typed in, all three permissions ticked and the token limited to the home network](../images/guide/token.webp)

5. Choose **Make token**, then **Copy**, and paste the token into the tool. Pley
   shows it only once.

| Permission | What the tool can do |
|---|---|
| **Watch** | Browse and play what you can open, and change your own progress, ratings and playlists |
| **See everyone's activity** | See who plays what, everyone's history, and where files are on the disk |
| **Manage libraries** | Scan, edit details, artwork and collections, stop playback, delete history |

No token can change accounts, passwords or the server's settings. A token ends
when you choose **Revoke**, when nothing uses it for 90 days, and when its
account's password changes.

## Which address to use

Give the tool the address you open Pley at, such as `http://192.168.1.10:7539`
or `https://media.example.com`. In a Docker container, `localhost` means the
container itself, so use the server's address there too.

## Give an API its own port

Both APIs answer on Pley's port, 7539. Change that only for a tool that insists
on Plex's port, 32400, or Jellyfin's, 8096. Only administrators can change it.

<!-- tabs -->

#### In Pley's settings

For Pley installed on the computer, or in a container on the host network:

1. Open **Settings → Network**.
2. Under **Plex-compatible API** or **Jellyfin-compatible API**, choose **On a
   port of its own**.
3. Check the number in **Plex port** or **Jellyfin port**, then choose **Save**.
4. If the server has a firewall, let the port in. On Windows, Pley's Setup has
   already done that.

#### In Docker

In `compose.yaml`, add one line to `environment` and one to `ports`, then run
`docker compose up -d`. For Jellyfin's API, use `PLEY_JELLYFIN_BIND` and 8096.

```yaml
    environment:
      PLEY_PLEX_BIND: 0.0.0.0:32400
    ports:
      - "7539:7539"
      - "32400:32400"
```

With `docker run`, remove the container and add
`-e PLEY_PLEX_BIND=0.0.0.0:32400 -p 32400:32400` to your command. On Unraid, add
the same variable and port to the container's template.

<!-- /tabs -->

The API then answers on that port alone, so change the address in every tool
that uses it. The port has no HTTPS: keep it inside your network.

To turn an API off, use the switch beside its name in **Settings → Network**.

## Smaller tools

### Autoscan

Autoscan, which is no longer maintained, tells Pley which folder to scan when
files arrive. Add Pley as a Plex target:

```yaml title="config.yml"
targets:
  plex:
    - url: http://192.168.1.10:7539
      token: YOUR_TOKEN
```

If Autoscan sees your media under other paths than Pley does, add its `rewrite`
rules.

### python-plexapi

Scripts connect with `PlexServer(url, token)`. See
[an example](develop/compatibility.md#try-the-plex-compatible-api).

### Tracearr

Add Pley as a Jellyfin server, with the token as the API key. Tracearr shows who
plays what, on which device, and whether it's converted. It can't stop a stream
or show where someone watches from, and its history starts when you connect it.

## If it doesn't work

- **The token is refused as invalid.** It was revoked, it ended, or the tool
  runs at an address that **Only from** leaves out. Make a new one with **Only
  from** empty to find out which.
- **The tool connects but can't change or scan anything.** Its token lacks a
  permission in the table above. A token can't be edited: make another and
  revoke the first.
- **The tool can't reach the API's own port.** In **Settings → Network**,
  **Listening now** says why, such as a Plex server on the same computer that
  still has the port.
