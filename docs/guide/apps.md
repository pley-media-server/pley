# Compare the Pley apps

Find the app for your phone, TV or computer, then see what each one can do.
Every app connects to a Pley server, yours or someone else's. To set one up, see
[Quick start](quick-start.md).

## Which app to get

| Your device | Get | How you install it |
|---|---|---|
| Any computer, phone or tablet | [Web browser](apps/web.md) | Nothing to install |
| Windows, Mac with Apple silicon, Linux | [Desktop app](apps/desktop.md) | An installer |
| Android phone or tablet, Android Auto | [Android app](apps/android.md) | An APK file, on the phone |
| Android TV, Google TV, Fire TV | [Android TV app](apps/android-tv.md) | An APK file, on the TV |
| Samsung TV, 2018 or newer | [Samsung app](apps/samsung.md) | From a computer, in developer mode |
| LG TV, webOS 4.0 or newer | [LG app](apps/lg.md) | From a computer, in developer mode |
| Roku with Roku OS 15 or newer | [Roku app](apps/roku.md) | From a computer, in developer mode |
| Kodi 20 or newer | [Kodi add-on](apps/kodi.md) | A zip file, in Kodi |

For any other TV, get a streaming stick or box from this list. A TV with Google
Cast or AirPlay can also
[play what you send it](watch/casting-and-remote.md#turn-on-google-cast-and-airplay)
once an administrator turns that on.

Apps for iPhone, iPad, Mac, Apple TV and Xbox are in development. Until then:

- **iPhone and iPad:** use the browser, or an
  [app made for Jellyfin](apps/jellyfin-apps.md), such as Infuse (not fully tested).
- **Apple TV:** use one of those Jellyfin apps.
- **Mac:** use the desktop app or the browser.

## Where to download them

No app store carries Pley's apps. The
[download page](https://pley.media/download) has the newest file for each.

The apps don't update themselves. Install the newer file over the old one, as
[Updating](install/updating.md#update-the-apps) shows.

## What each app can do

Every app plays movies, shows, [music](watch/music-and-audiobooks.md),
[Live TV](live-tv/channels-and-guide.md) and your server's recordings. Every app
also has
[Skip Intro and Skip Credits](watch/playback.md#skip-the-intro-and-the-credits),
[My List and playlists](watch/lists.md), [requests](watch/requests.md), nine
themes and ten languages.

The table shows what differs. In it, Android means phones and tablets, Android TV
includes Google TV and Fire TV, and Samsung means both of Pley's
[Samsung apps](apps/samsung.md), **Pley** and **Pley (native)**.

| Feature | Apps that have it | Apps that don't |
|---|---|---|
| [Audiobooks](watch/music-and-audiobooks.md) | Web, desktop, Android, Android TV, Kodi | Samsung, LG, Roku |
| [Downloads](watch/downloads.md) for offline | Desktop, Android | Web (saves the file only), Android TV, Samsung, LG, Roku, Kodi |
| [Dolby Vision](reference/formats.md) | Android, Android TV, LG, Roku, Kodi. On some computers, web and desktop | Samsung |
| [Playback speed](watch/playback.md) | Web, desktop, Android, Android TV, LG, Kodi | Samsung, Roku |
| [Find subtitles online](watch/subtitles-and-audio.md) | All but Pley (native) on Samsung | Pley (native) on Samsung |
| [Pictures while you seek](watch/playback.md) | All but Kodi | Kodi |
| [Live TV guide by time](live-tv/channels-and-guide.md) | All but Kodi | Kodi (a schedule for each channel) |
| [Record Live TV](live-tv/recordings.md) | Web, desktop | Android, Android TV, Samsung, LG, Roku, Kodi |
| [Control your other devices](watch/casting-and-remote.md) and send them videos | Web, desktop, Android | Android TV, Samsung, LG, Roku, Kodi |
| Play what they send | All but the web | Web |
| Play videos from a USB drive, without the server | Android TV, LG, Pley (native) on Samsung, Kodi (outside the add-on) | Web, desktop, Android, Roku, Pley on Samsung |
| [Manage the server](server/monitoring.md) | Web, desktop, Android in part | Android TV, Samsung, LG, Roku, Kodi |

- Dolby Vision also needs a screen that shows it. Everywhere else, Pley plays the
  video's HDR10 picture or converts it.
- A Roku plays what other devices send only when its app uses the server's home
  address, such as `192.168.1.10`.
- An Android phone manages libraries, people and invitations, and shows the
  dashboard. The server's settings are in the web and desktop apps.
