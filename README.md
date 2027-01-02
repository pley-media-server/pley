<p align="center"><img src="apps/web/public/favicon.svg" width="96" height="96" alt=""></p>

<h1 align="center">Pley</h1>

<p align="center">A self-hosted media server for movies, shows, music, audiobooks and live TV.</p>

<p align="center">
<a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0-F0B27A" alt="License: AGPL-3.0"></a>
<a href="https://discord.gg/wSsVdRRnT3"><img src="https://img.shields.io/badge/discord-join-5865F2?logo=discord&logoColor=white" alt="Pley's Discord"></a>
<a href="https://github.com/pley-media-server/pley/pkgs/container/pley"><img src="https://img.shields.io/badge/docker-ghcr.io-2496ED?logo=docker&logoColor=white" alt="Docker image"></a>
<a href="https://ca.unraid.net/apps/pley-0qqukvc0gs8hmc"><img src="https://img.shields.io/badge/unraid-community%20apps-F15A2C?logo=unraid&logoColor=white" alt="Pley in Unraid's Community Apps"></a>
<br>
<!-- latest releases: written by scripts/release.mjs when an app is released -->
<a href="https://github.com/pley-media-server/pley/releases/tag/release-2027-01-01"><img src="https://img.shields.io/badge/Media%20Server-0.2.2-0284C7" alt="Media Server 0.2.2"></a>
<a href="https://github.com/pley-media-server/pley/releases/tag/release-2026-12-29"><img src="https://img.shields.io/badge/Desktop-0.1.19-0284C7" alt="Desktop 0.1.19"></a>
<a href="https://github.com/pley-media-server/pley/releases/tag/release-2027-01-01"><img src="https://img.shields.io/badge/Android-0.1.36-0284C7" alt="Android 0.1.36"></a>
<a href="https://github.com/pley-media-server/pley/releases/tag/release-2027-01-01"><img src="https://img.shields.io/badge/Samsung%20(web)-0.1.30-0284C7" alt="Samsung (web) 0.1.30"></a>
<a href="https://github.com/pley-media-server/pley/releases/tag/release-2027-01-01"><img src="https://img.shields.io/badge/Samsung-0.1.28-0284C7" alt="Samsung 0.1.28"></a>
<a href="https://github.com/pley-media-server/pley/releases/tag/release-2027-01-01"><img src="https://img.shields.io/badge/LG-0.2.1-0284C7" alt="LG 0.2.1"></a>
<a href="https://github.com/pley-media-server/pley/releases/tag/release-2027-01-01"><img src="https://img.shields.io/badge/Kodi-0.1.25-0284C7" alt="Kodi 0.1.25"></a>
<a href="https://github.com/pley-media-server/pley/releases/tag/release-2027-01-01"><img src="https://img.shields.io/badge/Roku-0.1.28-0284C7" alt="Roku 0.1.28"></a>
<!-- /latest releases -->
</p>

![Pley TV and phone apps](docs/images/apps.webp)

## Features

- Movies, TV shows, music and audiobooks
- [Live TV](docs/guide/live-tv.md) from IPTV playlists, Xtream Codes and
  HDHomeRun tuners
- [Hardware transcoding](docs/guide/server/transcoding.md) on NVIDIA, Intel, AMD,
  Apple and Rockchip chips
- Quality that follows your connection
- HDR10, HLG and Dolby Vision, tone mapped for SDR screens
- Skip Intro and Skip Credits
- [Collections](docs/guide/libraries/collections.md) from TMDB, by hand or by
  rules, and playlists
- [Search](docs/guide/watch/home-and-search.md) by title, person, channel or
  summary
- [Casting](docs/guide/watch/casting-and-remote.md) to Google Cast and AirPlay,
  and a remote for your other devices
- [Downloads](docs/guide/watch/downloads.md) for when you're away
- Profiles with PINs, [age limits](docs/guide/server/age-limits.md) and two-step
  sign-in
- Nine themes and eleven languages
- [Requests](docs/guide/watch/requests.md) sent to Radarr and Sonarr
- [Import from Plex](docs/guide/moving-from-plex.md): libraries, users and watch
  history
- Works with [Home Assistant](docs/guide/integrations/home-assistant.md),
  [Kometa](docs/guide/integrations/kometa.md),
  [Tautulli](docs/guide/integrations/tautulli.md) and
  [apps made for Jellyfin](docs/guide/apps/jellyfin-apps.md)
- [Webhooks](docs/guide/integrations/webhooks.md) for Discord, Slack, Telegram,
  ntfy, Gotify and your own services
- No Pley account, no analytics, and it plays at home without the internet

## Apps

- TVs: [Android TV, Google TV and Fire TV](docs/guide/apps/android-tv.md),
  [Samsung](docs/guide/apps/samsung.md), [LG](docs/guide/apps/lg.md),
  [Roku](docs/guide/apps/roku.md) and [Kodi](docs/guide/apps/kodi.md)
- Phones and tablets: [Android](docs/guide/apps/android.md), with Android Auto
- Computers: [web](docs/guide/apps/web.md), and
  [desktop](docs/guide/apps/desktop.md) for Windows, macOS and Linux
- In development: [iPhone, iPad, Mac and Apple TV](docs/APPLE.md), and
  [Xbox](docs/XBOX.md)

[Get an app](docs/guide/apps.md) says where to download them and how to sign in on
a TV.

## Install

The [quick start](docs/guide/quick-start.md) goes from installing Pley to watching
on your TV. Each system also has a page of its own:

- [Windows](docs/guide/install/windows.md)
- [macOS](docs/guide/install/macos.md)
- [Linux](docs/guide/install/linux.md)
- [Docker](docs/guide/install/docker.md)
- [Unraid](docs/guide/install/unraid.md)
- [Synology](docs/guide/install/synology.md)
- [TrueNAS](docs/guide/install/truenas.md)

## Architecture

![Pley's architecture: the apps talk to the server, which runs the transcoder, casts to Chromecast and AirPlay devices, reads metadata sources, IPTV providers and HDHomeRun tuners, sends requests to Radarr and Sonarr, and scans your media folders](docs/images/architecture.svg)

## Docs

- [User guide](docs/guide/quick-start.md), also at
  [pley.media/docs](https://pley.media/docs)
- [Contributing](CONTRIBUTING.md)
- [Development](docs/DEVELOPMENT.md)
- [Packages](deploy/README.md)
- [Releasing](docs/RELEASING.md)
- [API](docs/API.md)
- [Compatibility APIs](docs/COMPATIBILITY.md)
- [Webhooks](docs/WEBHOOKS.md)
- [Transcoder](docs/TRANSCODER.md)
- [Quality](docs/QUALITY.md)
- [Storage](docs/STORAGE.md)
- [Themes](docs/THEMES.md)
- [Security](SECURITY.md)
- [Privacy](PRIVACY.md)

## Help

Look in [troubleshooting](docs/guide/troubleshooting.md), ask on
[Discord](https://discord.gg/wSsVdRRnT3) or open an
[issue](https://github.com/pley-media-server/pley/issues). Report a security
problem [privately](SECURITY.md#reporting-a-vulnerability).

## License

Pley is free software under the GNU Affero General Public License, version
3, with an additional permission for app stores ([LICENSE](LICENSE)). The
Kodi add-on is GPL-2.0-or-later. [LICENSING.md](LICENSING.md) explains both and
has the third-party notices, and [CLA.md](CLA.md) covers contributions.
