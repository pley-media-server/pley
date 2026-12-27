# Pley on Android TV, Google TV and Fire TV

Install Pley on a TV, stick or box, sign in with your phone, and set up surround
sound. For a phone or tablet, see [Pley on an Android phone](android.md).

## What you need

- Android TV or Google TV with Android 8.0 or newer, or a Fire TV with Fire OS 7
  or newer.
- An account on a Pley server, and a phone or computer to approve the sign-in. If
  you were sent an invitation, start with
  [Join someone's server](../join-a-server.md).

> [!IMPORTANT]
> Some newer Fire TV Sticks, such as the 4K Select, run Vega OS, which can't run
> Android apps like Pley. The version under **Settings → My Fire TV → About** must
> say Fire OS.

## Install

Google Play and Amazon's Appstore don't have Pley, so you install its APK file
yourself, with a free app called **Downloader**.

<!-- tabs -->

#### Fire TV

1. Install **Downloader** from Amazon's Appstore.
2. Open **Settings → My Fire TV → About** (**My Fire TV** is **Device** on some)
   and select your device's name seven times. Go back, and **Developer options**
   is in the list.
3. In **Developer options → Install unknown apps**, turn on **Downloader**.
4. In Downloader, open `pley.media/download` and choose **APK** beside **Android TV
   and Fire TV**.
5. Choose **Install** when it asks.

#### Android TV and Google TV

1. Install **Downloader** from Google Play.
2. In Downloader, open `pley.media/download` and choose **APK** beside **Android TV
   and Fire TV**.
3. When the TV asks, allow Downloader to install unknown apps, then go back.
4. Choose **Install**.

<!-- /tabs -->

From a computer with `adb`, run `adb connect 192.168.1.30:5555` with your TV's
address, then `adb install -r` and the file's name.

### Update Pley

The TV doesn't update Pley by itself. Install the newer file the same way, over
the old one. You stay signed in.

## Sign in

1. Open Pley and pick your server. If it isn't listed, choose **Enter an
   address**, type it, such as `192.168.1.10` or `https://media.example.com`, and
   choose **Connect**. Add the port only if it isn't 7539, as in
   `192.168.1.10:8000`.
2. Scan the QR code with your phone, or open the address the TV shows in a browser
   and type the code.

   ![Pley's sign-in on Android TV: a QR code to scan, the address to open and the code to type there](../../images/guide/tv-sign-in.webp)

3. Sign in there if it asks. Check that the code is the one on your TV, then
   choose **Continue** and **Allow**. The TV then shows Home.

To use another server later, choose **Settings → Server → Switch server**. To sign
out, choose **Settings → Sign out**.

## Use the remote

Press Left at the edge of a page to open Pley's menu, with **Settings** at its
foot. Hold OK on a title to mark it as watched, add it to a list and more.

| Button | While a video plays | In Live TV |
|---|---|---|
| OK | Shows the controls | List of channels, or the controls when held |
| Left, Right | 10 seconds back or forward, faster when held | |
| Up, Down | Shows the controls | Changes channel |
| Rewind, Fast forward | 30 seconds back or forward | |

After Left or Right, press OK to go there, or wait 5 seconds.

More: [Playback and quality](../watch/playback.md) and
[Subtitles and audio](../watch/subtitles-and-audio.md).

### Set up surround sound

**Settings → Audio** has a line for each format, such as Dolby Digital Plus,
Dolby TrueHD and DTS:

| Choice | When to use it |
|---|---|
| **Auto** | The default. Follows what the TV or receiver says it plays |
| **On** | Your receiver plays the format, but Pley converts it |
| **Off** | You hear nothing in this format |

![Settings → Audio on Android TV, with Auto, On and Off to choose from for Dolby Digital Plus](../../images/guide/tv-audio-formats.webp)

Google TV Streamer, Chromecast and onn. 4K Pro don't pass on Dolby TrueHD, DTS-HD
or DTS:X.

## Formats and limits

- HDR10 and Dolby Vision need no setting. They play as they are when the TV and
  the device can show them.
- **Settings → Playback → Match the refresh rate** makes motion smoother in
  videos of 10 minutes or more.
- While a USB drive is plugged in, **USB drive** in the menu plays its videos,
  even when the server is away.
- The TV app has no downloads and can't manage the server. See
  [Compare the apps](../apps.md).

## If it doesn't work

- **The TV doesn't find your server.** Choose **Search this network**, or type the
  address. See [Connecting and signing in](../troubleshooting/connection.md).
- **The address "isn't encrypted".** Away from home, use the server's `https://`
  address.
- **Some videos have no sound.** **Info** in the player names their sound format
  (AC3 is Dolby Digital, E-AC3 is Dolby Digital Plus). Set it to **Off** in
  **Settings → Audio**.
- **Video breaks up or stays black.** Turn off **Settings → Playback → Tunneled
  playback** if you turned it on.
- **A video is converted.** **Info** in the player gives the reason. See
  [Playback problems](../troubleshooting/playback.md).
