# Playback problems

Find what you see below and try the fixes in order. Start with
[Playback details](../watch/playback.md#see-how-a-video-plays) in the player: it
says how the video plays and why. Administrators have the same for everyone's last
30 plays in **Settings → Troubleshooting → Recent plays**, with the ones that
didn't start.

Only administrators can change the settings on this page, except those in an app.

## It says Transcoding instead of Direct play

Playback details gives the reason. These are the usual ones:

| Reason | What to do |
|---|---|
| **HEVC video not supported.** (or another format) | This device can't play the format. An app often plays more than a browser: try the [app for your device](../apps.md) |
| **PGS subtitles burned in.** | Picture subtitles are drawn into the video. Choose text subtitles, or none |
| **Lower quality picked.** | Set **Quality** to **Original** |
| **File not analyzed yet.** | Wait for the library's scan to finish |

**Direct stream** isn't a problem. The picture is the original. The server only sends
it in another kind of file, or converts sound the device can't play (**DTS audio not
supported.**). To send that sound to a receiver, see
[Surround sound](../watch/subtitles-and-audio.md#surround-sound).

With **Quality** on **Automatic**, a slow connection leads to transcoding too.
When the original fails, the app switches to a converted video. On Android,
Samsung and LG, **Play original** in **Quality** tries the file again.

## Video stutters or keeps buffering

Look at Playback details while the video plays. It shows a **Speed** when the server
is converting.

- **Speed stays below 1.0×, or Recent plays says "It converts more slowly than it
  plays: expect pauses."** The server is too slow for this video. Choose a lower
  quality for now, and go to
  [Transcoding uses the processor](#transcoding-uses-the-processor-or-is-too-slow).
- **Speed is 1.0× or more, or there is none.** The connection is usually too slow for
  this file. Choose **Automatic** or a lower quality. The network port of many TVs
  stops at 100 Mbps, less than some 4K movies need. On these, 5 GHz Wi-Fi can be
  faster than the cable.
- **You turned on Tunneled playback on Android TV.** Turn it off again in the
  app's **Settings → Playback**. Some TVs play badly with it.
- **Motion is jerky, but the video never stops to load.** On Android TV, set
  **Settings → Playback → Match the refresh rate** to **Always**. In Kodi, a slow
  device may not keep up with 4K: play it in another app.

## Transcoding uses the processor, or is too slow

In **Settings → Troubleshooting → Health**, **Video conversion** says what
converts video. If you don't see it, open **Fine**.

- **It says "No graphics card found: the processor converts video."** Follow
  [Set up your graphics card](../server/transcoding.md#set-up-your-graphics-card)
  for your system.
- **It says "On the processor, as chosen."** In **Settings → Transcoder**, set
  **Hardware acceleration** to **Automatic**.
- **It names your graphics card, but the processor is still busy.**
  [Check that it's used](../server/transcoding.md#check-that-its-used), then see
  [what to do if it isn't](../server/transcoding.md#if-it-doesnt-work).
- **The server has no graphics card that can help.** Lower the number of videos it
  converts at once, or turn conversion off, as in
  [Limit how much Pley converts](../server/transcoding.md#limit-how-much-pley-converts).
  You can't turn it off for 4K alone.

## A video doesn't start

| Message | Cause and fix |
|---|---|
| **The server is already running its maximum of 4 transcodes** (or **4 video transcodes**) | Wait for someone to finish. If the server can take more, [raise both limits](../server/transcoding.md#limit-how-much-pley-converts) |
| **Video transcoding is off on this server…** | This device can't play the file as it is. Use another app, or turn on **Allow video transcoding** |
| **The transcoder isn't running: try again in a moment** | Wait a minute. If it stays, look at **Transcoder** in **Settings → Troubleshooting → Health** |
| **This video can't be played in your browser.** | Try an app, or a quality below **Original** |
| **This browser can't play Pley's streams.**, **Media Source Extensions are turned off.** | In Firefox, open `about:config` and turn on `media.mediasource.enabled` and `media.mediasource.mp4.enabled` |
| **GStreamer is missing.** (Linux desktop app) | [Install its plugins](../apps/desktop.md#if-it-doesnt-work), then start the app again |
| **Message status unknown.** (LG) | Install the newest Pley app for [LG](../apps/lg.md#update-pley) |

`response failed classification=Status code: 503 Service Unavailable` in the log
means Pley refused one request. For the reason, read the lines around it, or look at
**Recent plays**.

## Colors look washed out, green or purple

HDR video has to be converted for a screen or app that can't show it.

1. In **Settings → Transcoder**, set **HDR tone mapping** to **Automatic**.
2. If the page says **No tone mapper works here**, or only Dolby Vision looks wrong,
   the graphics driver or FFmpeg is missing a part. See
   [HDR to SDR](../server/transcoding.md#hdr-to-sdr).
3. If Playback details says **Direct play**, the server didn't touch the
   picture. Choose a quality below **Original**. If the colors are then right, the
   screen or the app can't show this file's HDR: keep that quality for it.

On Windows, Docker Desktop can't give Pley a graphics card for HDR. Use the
[Windows installer](../install/windows.md) instead.

## No sound

1. Choose another audio track. If that one plays, the device or receiver can't
   play the first one's format.
2. On a TV, open the Pley app's **Settings → Audio** and turn off the formats
   your TV or receiver doesn't take. Pley then converts them.

| App | What to change in Settings → Audio |
|---|---|
| Android TV, **Pley (native)** on Samsung | Set the format, such as **DTS**, to **Off** |
| LG, **Pley** on Samsung | Turn off **Pass through DTS** and **Pass through Dolby TrueHD** |
| **Pley** on Samsung | If only converted videos are silent, turn off **Surround sound in converted videos** |

For Roku and Kodi, use Roku's or Kodi's own audio settings.

## Subtitles are missing

**The file has subtitles, but the player only offers "Find subtitles…".** Pley
hasn't read the file's tracks.

1. Wait until the library's scan is past **Analyzing media**.
2. In **Settings → Libraries**, open the library's **More actions** and choose
   **Force full rescan**. It reads every file again, which takes a while.
3. If they are still missing, search for `could not probe` in **Settings →
   Troubleshooting → Log**. It names the files FFmpeg can't read.

**"Subtitle search isn't set up on this server."** An administrator adds an
**OpenSubtitles API key** in **Settings → Metadata**. Subtitles you already have
don't need it.

[Subtitles and audio](../watch/subtitles-and-audio.md) covers languages, timing and
adding a file of your own.

## Skip Credits comes before the end

With **Use TheIntroDB** on, Pley takes the times from a community list, which can
have the credits of short episodes too early.

1. In **Settings → Metadata**, turn off **Use TheIntroDB** and save.
2. In **Settings → Server**, leave **Detect intros and credits** on.
3. Open the show's **More actions** menu and choose **Find intro and credits**.
   Pley then looks for the times itself. Without this step, it keeps the old ones.

## The screen goes black when a video starts

On a TV, a second or two of black is the screen changing its refresh rate. To
stop it on Android TV, set **Settings → Playback → Match the refresh rate** to
**Off** in the app.

## Samsung TVs from before 2020 jump back after a skip

Update both the server and **Pley** on the TV. If it still happens, open Pley at
the server's own address, without your domain. If that works, the reverse proxy
writes header names in lowercase, which these TVs can't read. HAProxy and Envoy
do this. See
[What Pley needs from a proxy](../server/reverse-proxy.md#what-pley-needs-from-a-proxy).
