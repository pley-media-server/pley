# What Pley contacts

Pley's developers receive nothing from your server or your apps. There is no Pley
account, no analytics, no crash reporting and no check for updates. Your server does
ask outside services about what is in your libraries. The tables below list all of
them, with what each is sent and where an administrator turns it off.

Each service sees the server's internet address, and most see that Pley is asking.
None is told which person watches what. A Live TV provider sees which channels are
watched.

## Services used from the start

The server asks these as soon as you have a library of that kind. They need no key
from you.

| Service | For | What it is sent | To stop it |
|---|---|---|---|
| TheTVDB | Details and pictures of TV shows, when there is no TMDB key | Show titles, years and ids | Choose another source in **Settings → Metadata → TV shows** |
| MusicBrainz and the Cover Art Archive | Genres, release dates and album covers | Artist and album names, years and ids | Turn off **Settings → Metadata → Music metadata** |
| Open Library, with covers from the Internet Archive | Summaries, years and covers of audiobooks | Book titles and writers | Turn off **Settings → Metadata → Audiobook metadata** |
| Audnexus, with covers from Amazon | Narrators, series, genres and covers of audiobooks | The book's Audible number (ASIN), when its file has one | The same setting |

You can change the source of TV shows, but not turn it off. Without a TMDB key, movies
are looked up nowhere.

## Services used once you set them up

All of these are off until an administrator adds a key, an address or an account, or
turns on the setting.

| Service | For | What it is sent | Setting |
|---|---|---|---|
| TMDB | Movies, TV shows, collections and Discover | Titles, years and ids. While Requests is on, also the words people search for | **Settings → Metadata → TMDB API key** |
| TVmaze | TV shows | Show titles and ids | **Settings → Metadata → TV shows** |
| fanart.tv | Pictures of artists | The artist's MusicBrainz id | **Settings → Metadata → fanart.tv API key** |
| OpenSubtitles | Finding subtitles | A fingerprint of the file, the title or its ids, and the languages. Your account, if you enter one | **Settings → Metadata → OpenSubtitles API key** |
| TheIntroDB | Times of intros and credits | The show's ids, the season and episode, and the file's length | **Settings → Metadata → Use TheIntroDB** |
| Radarr and Sonarr | Adding what people request | The requests that are approved | **Settings → Requests** |
| Your Live TV provider and guide, and the websites they name for pictures | Channels, the guide, logos and program pictures | Your account with the provider, the channel being watched, and requests for the pictures | **Settings → Live TV** |
| SiliconDust | The guide of an HDHomeRun tuner, unless you add another guide | A key that the tuner gives | **Settings → Live TV** |
| The addresses in `.strm` files | Playing videos from the web | A request for the video, and one after a scan if you turn on **Preload media info from .strm files** | **Settings → Server → .strm files** |
| Plex, and Gravatar for profile pictures | Importing from a Plex server | Your sign-in to Plex | **Settings → Libraries → Import from Plex** |
| The website of an app by another publisher | Reading the app's description when someone signs in with it | A request for that file | **Settings → Server → Apps → Apps by other publishers** |
| ThePosterDB, GitHub and the picture services above | Pictures that a connected tool, such as Kometa, sets by their address | A request for the picture | The tool's token, in **Account → Profile and Security → Tokens for other apps** |

Pley's apps don't contact these services themselves, except in an administrator's
browser. When you pick a match or a picture for a title there, the small pictures come
straight from TMDB, Open Library, the Internet Archive or Amazon. When you import from
Plex, Plex's own sign-in page opens.

A tool that you connect with a token reads whatever its token allows, and can send it
on. Tautulli and CrossWatch, for example, keep a copy of the watch history. See
[Connect other tools](../integrations.md).

## What stays on your home network

| What | From the start | Setting |
|---|---|---|
| The server answers Pley's apps when they look for it | On | **Settings → Network → Found by the Pley apps** |
| The server announces itself to Apple devices | Off, unless you turned it on in setup, which suggests it. Off on Docker's own network | **Settings → Network → Found by Apple's devices (Bonjour)** |
| The server looks for Google Cast and AirPlay devices, and plays on them | Off | **Settings → Network → Cast to Google Cast and AirPlay devices** |

When you play on a Google Cast device, that device loads its player from Google.

## What the apps send

An app talks only to the server you sign in to. It sends your sign-in, the name and
kind of the device, what the device can play, what you play and how far you get, and
your searches, lists and settings. Pictures from TMDB and the other services come to
the app through the server.

On some devices, Pley also gives information to the device itself:

- **Android TV and Google TV**: the Watch Next row on the home screen shows the
  profile's Continue Watching.
- **Android phones**: Android Auto and the Google app can browse your music,
  audiobooks and Live TV channels. The system's media controls show what plays.
- **Fire TV**: Alexa can play, pause and seek.

## What the server keeps

Accounts, watch history, the devices that signed in, and the log stay in the
[data folder](data-folder.md) on the server. Whoever runs the server can see them. The
report in **Settings → Troubleshooting** is sent nowhere: you copy it and choose who
gets it.

The [privacy policy](../../../PRIVACY.md) covers the server and every app.
