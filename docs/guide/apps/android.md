# Pley on an Android phone or tablet

Install Pley on an Android phone or tablet and sign in with your browser. For a
TV, stick or box, see
[Pley on Android TV, Google TV and Fire TV](android-tv.md).

## What you need

- A phone or tablet with Android 8.0 or newer.
- An account on a Pley server. If you were sent an invitation, start with
  [Join someone's server](../join-a-server.md).
- The server's address, such as `192.168.1.10`, in case the app doesn't find it.

## Install

Google Play doesn't have Pley, so you install its APK file yourself.

1. On the phone, open [pley.media/download](https://pley.media/download) and
   choose **APK** beside **Android phones and tablets**.
2. Open the file from the browser's downloads.
3. When Android asks, allow the browser to install apps, then go back.
4. Tap **Install**, then open Pley.

### Update Pley

The app doesn't update itself or tell you about a newer version. Download the
newer file and open it. You stay signed in and keep your downloads.

## Sign in

1. Open Pley. If Android asks, allow it to find devices on your network.
2. Tap your server under **On this network**. If it isn't there, tap **Enter an
   address**, type it and tap **Connect**. Add the port only if it isn't 7539, as
   in `192.168.1.10:8000`.
3. Tap **Continue in browser** and sign in with your username and password.
4. If you're an administrator, tick **Manage the server** to manage it from the
   phone too.
5. Tap **Allow**. Pley opens on Home.

To use another server later, tap **Me → Switch server**. To sign out, tap **Me →
Sign out**.

## Use the app

**Me** has your downloads and your settings. To sign in a TV with the code it
shows, open **Me → Link a TV**.
[Sign in on a TV](../join-a-server.md#sign-in-on-a-tv) has the steps.

In the video player:

| Gesture | What it does |
|---|---|
| Tap | Shows or hides the controls |
| Double-tap the left or right side | Goes 10 seconds back or forward |
| Drag up or down on the right half | Volume |
| Drag up or down on the left half | Brightness |
| Pinch | Zooms |
| Swipe up or down, in Live TV | Changes channel |

![The player on an Android phone: a picture of the scene above the seek bar, and below it Subtitles, Quality, Fill, Chapters and Lock](../../images/guide/phone-player.webp)

**Lock** stops touches from doing anything. If you leave Pley while a video plays,
it continues in a small window.

To watch without a connection,
[download a movie, an episode or a season](../watch/downloads.md#download-on-an-android-phone-or-tablet).

More: [Playback and quality](../watch/playback.md) and
[Subtitles and audio](../watch/subtitles-and-audio.md).

### In the car with Android Auto

Android Auto plays your music, playlists, audiobooks and the sound of Live TV, but
not your downloads. To see Pley there, let it show apps from outside Google Play:

1. On the phone, open Android Auto's settings and tap **Version** ten times.
2. Open the **⋮** menu, then **Developer settings**.
3. Turn on **Unknown sources**.

With Android 15 or newer, cars that allow video apps also show Pley's videos while
parked.

## Good to know

- **Me → Settings** has one quality for Wi-Fi and one for mobile data. Both start
  on **Automatic**.
- **Play on…** sends a title to a TV, and the phone is then
  [its remote](../watch/casting-and-remote.md).
- Administrators find the dashboard, libraries, users and invitations in **Me →
  Manage server**. Everything else about the server, audiobook libraries included,
  is in the [web app](web.md).

## If it doesn't work

- **Your server isn't listed.** Put the phone on the same Wi-Fi as the server,
  allow Pley to find devices on the network, or type the address.
- **The address "isn't encrypted".** Away from home, use the server's `https://`
  address or a [VPN](../server/remote-access.md).
- **An `https://` address is refused.** Android doesn't trust a certificate you
  made yourself. Get one from a public authority, as in
  [Reverse proxies and HTTPS](../server/reverse-proxy.md).
- **"Sign in again to manage the server".** Tap **Sign in again**, and tick
  **Manage the server** in the browser.
- **A video stutters or is converted.** Tap the badge at the top of the player to
  see why, then see [Playback problems](../troubleshooting/playback.md).
