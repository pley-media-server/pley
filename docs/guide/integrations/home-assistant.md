# Control Pley from Home Assistant

Pley for Home Assistant adds a media player for each TV and app that plays from
your server. Dashboards and automations can follow it, control it and start titles
on it. It needs Home Assistant 2026.9 or newer and any Pley account.

## What works

- Playing, paused, idle or off for each device, with artwork and progress
- Play, pause, seek, next, previous and stop on your own devices
- Libraries, playlists, Live TV channels and search in the media browser
- Starting a title, playlist or channel on a TV whose Pley app is open

**What doesn't:**

- Turning a TV on, or opening its Pley app
- Changing quality, audio or subtitles while something plays
- Sending something to a browser
- Seeking in Live TV

On an administrator's account, Home Assistant also sees what everyone else
plays, and can stop it. It doesn't show other people's Live TV.

## Install it

The integration comes from its own repository, through HACS or by hand.

<!-- tabs -->

#### HACS

1. In HACS, open the menu and choose **Custom repositories**.
2. Add `https://github.com/pley-media-server/pley-homeassistant` with the type
   **Integration**.
3. Open **Pley** in HACS and download it.
4. Restart Home Assistant.

#### By hand

1. Download `pley.zip` from the [latest
   release](https://github.com/pley-media-server/pley-homeassistant/releases/latest).
2. Unzip it into `custom_components/pley` in Home Assistant's configuration
   folder.
3. Restart Home Assistant.

<!-- /tabs -->

## Add your server

1. In Home Assistant, open **Settings → Devices & services → Add integration**
   and choose **Pley**.
2. Type the address you open Pley at, such as `192.168.1.10` or
   `https://media.example.com`. Without a port, a plain address uses 7539.
   Outside your network, the address has to start with `https://`.
3. Home Assistant shows a code and an address. Open that address on a phone or
   computer and sign in to Pley as the person whose devices you want to control.
4. Enter the code and allow **Pley for Home Assistant**.

Your server and its devices appear in Home Assistant. To disconnect it later,
delete the entry in Home Assistant, which also signs it out of Pley.

Home Assistant can also find the server by itself. In Pley, turn on **Settings →
Network → Found by Apple's devices (Bonjour)**. In Docker, that needs the [host
network](../install/docker.md#network).

## Choose the devices

Only TVs start enabled. Phones, tablets, computers and browsers are added too,
but disabled: enable the ones you want on their device pages. To have other
kinds start enabled, open **Configure** on the integration and pick them under
**Devices shown by default**. Devices already there stay as they are.

A device that Pley hasn't seen for 30 days is removed, and comes back when it
plays again.

## Dim the lights when a movie starts

Paste this into the automation editor with **Edit in YAML**, and put in your own
entities:

```yaml
alias: Dim the lights for a movie
triggers:
  - trigger: state
    entity_id: media_player.living_room_tv
    to: playing
conditions:
  - condition: state
    entity_id: media_player.living_room_tv
    attribute: media_content_type
    state: movie
actions:
  - action: light.turn_on
    target:
      entity_id: light.living_room
    data:
      brightness_pct: 20
```

## Start something on a TV

The TV's Pley app has to be open. Pick a title in Home Assistant's media
browser, or use the `media_player.play_media` action:

```yaml
action: media_player.play_media
target:
  entity_id: media_player.living_room_tv
data:
  media_content_type: movie
  media_content_id: pley://item/42
```

| Id | Plays | Its page in Pley's web app |
|---|---|---|
| `pley://item/42` | A movie, episode, track, album or artist, or the next episode of a show or season | `/item/42` |
| `pley://playlist/5` | A playlist, in order | `/playlists/5` |
| `pley://channel/7` | A Live TV channel | `/live/…/7`, the last number |

Under `data`, you can add `extra` with any of these:

| Key | Value |
|---|---|
| `start_ms` | Where a title starts, in milliseconds |
| `shuffle` | `true` shuffles a playlist, an album or an artist |
| `audio_index` | The audio track, by its stream index in the file |
| `subtitle_index` | The subtitles, by stream index, or `-1` for none |

## If it doesn't work

- **A device doesn't show up.** It may be disabled: look for it in **Settings →
  Devices & services → Pley**. A TV appears once its Pley app has been opened.
- **Home Assistant asks you to sign in again.** Someone signed it out in Pley, or
  the password changed. Sign in with a new code, as the same person.
- **"The server answers as a different address."** A reverse proxy changes the
  address Pley sees. Have it pass on the original `Host` header, as in
  [Reverse proxies and HTTPS](../server/reverse-proxy.md#what-pley-needs-from-a-proxy).
- **The server has a new address.** Choose **Reconfigure** from the
  integration's menu.
- **Home Assistant says the server is too old.** [Update
  Pley](../install/updating.md).
