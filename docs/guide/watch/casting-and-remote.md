# Cast to a TV and control it from your phone

Send a movie, an episode, music or a channel to a TV from the web, desktop or
Android app. Your phone or computer is then its remote.

There are two kinds of device to play on:

- **A TV or computer with the Pley app open.** This needs no setup, and it plays
  as if you had started it there. Use it wherever [Pley has an app](../apps.md)
  for your TV.
- **A Google Cast or AirPlay device without the app.** An administrator
  [turns it on](#turn-on-google-cast-and-airplay) first.

## Play on another device

1. On the TV, open Pley and choose your profile. Leave it open.
2. On your phone or computer, open what you want to play.
3. Choose **Play on…**, then the TV. For music there is also **Shuffle on…**,
   and for a channel, **Watch on…**.

   ![The Play on… menu on a movie's page, listing the devices that can play it](../../images/guide/play-on.webp)

The TV starts playing. On the web and desktop the remote opens. On an Android
phone, tap the **Playing on** bar to open it. Music that was playing on your phone
or computer pauses there.

**Play on…** shows only while a device is ready. In the middle of a video, go
back to the title's page to find it.

| App | Can send | Can play |
|---|---|---|
| Web | Yes | No |
| Desktop | Yes | Yes |
| Android phone | Yes | Yes |
| Android TV, Samsung, LG, Roku, Kodi | No | Yes |

Audiobooks and collections can't be sent.

You see the devices signed in to your account. If you're a
[member of the home](../server/people.md#profile-or-account), you also see those
on the other home profiles. The TV then switches to your profile first. If your
profile has a PIN, type it on the phone or computer you send from.

## Use your phone as a remote

The remote button shows while Pley is open on another of your devices: at the top
of **Home** on an Android phone, in the top bar of the web and desktop apps. The
remote works for whatever plays there, even if you started it on the TV.

![Two screens of the Android phone app: Home with the remote button at the top, and the remote with a movie that plays on the TV](../../images/guide/phones-remote.webp)

From the remote, pause, seek, skip an intro or credits, go to the next episode
or channel, stop, and change **Audio**, **Subtitles** and **Quality**.

![The remote, with the movie that plays on the TV, the buttons to pause and skip, and Audio, Subtitles and Quality](../../images/guide/remote.webp)

[Home Assistant](../integrations/home-assistant.md) can control these devices
too.

## Turn on Google Cast and AirPlay

The Pley server finds these devices and plays to them itself, so the video
continues when you close the app on your phone.

1. Check that the server is on the same local network as the TV.
2. If Pley runs in Docker, put the container on the
   [host network](../install/docker.md#network), and remove `PLEY_NO_DISCOVERY`
   from `compose.yaml` if it's there. On [Unraid](../install/unraid.md), set
   **Network Type** to **Host** or **br0**.
3. In Pley, open **Settings → Network** and check that **Found by the Pley
   apps** is on.
4. Turn on **Cast to Google Cast and AirPlay devices**.
5. If the server has a firewall, let in TCP port 7539 and every UDP port, from
   your home network only. Pley picks a UDP port for each AirPlay cast.

The devices show in **Play on…** for members of the home. Friends you invited
don't see them.

The first time you play on an AirPlay device, it may show a code. Type it in
Pley. Once is enough for the whole home.

### What plays on them

Movies, episodes and Live TV channels. Shows, seasons, music and playlists
can't be sent, and speakers aren't listed.

| Device | Picture, up to | Sound |
|---|---|---|
| Chromecast Ultra, Chromecast with Google TV (4K), Google TV Streamer | 4K HDR10 | Stereo |
| TVs with Google TV or Android TV | 4K without HDR | Stereo |
| Other Google Cast devices | 1080p | Stereo |
| Apple TV 4K | 4K HDR10 | 5.1 |
| Apple TV HD | 1080p | 5.1 |
| Other TVs with AirPlay, and Macs | 1080p | Stereo |

Pley converts what a device can't play. Choose the audio and subtitles on the
title's page before you cast, because the remote can't change them on these
devices. The remote sets the volume on Google Cast devices only.

## If it doesn't work

- **Play on… isn't there.** Open Pley on the TV and choose a profile. A TV that
  shows "Who's watching?" can't take anything yet.
- **A Roku isn't listed.** It can't take part at an `https://` address. In
  **Settings → Server → Switch server** on the Roku, enter the server's home
  address, such as `192.168.1.10`.
- **No Google Cast or AirPlay device is listed, or one "can't reach this
  server".** Go through the [steps above](#turn-on-google-cast-and-airplay). In
  **Settings → Network**, **Listen on** must not be **Only this computer**.
- **"… didn't play it".** A firewall on the server may block the device: see
  step 5. If you cast through a
  [reverse proxy](../server/reverse-proxy.md#what-pley-needs-from-a-proxy), raise
  its read timeout to 240 seconds.
- **"… didn't answer".** The TV is off, asleep or left Pley. Open Pley on it
  again.
