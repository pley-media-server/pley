# Playback and quality

Choose a quality, skip intros, change the speed, and see how a video plays.
Tracks and languages are in [Subtitles and audio](subtitles-and-audio.md).

## Choose the quality

| Quality | When to use it |
|---|---|
| **Automatic** | The default. Plays the original, and lowers it when playback can't keep up |
| **Original** | Never lowered for the connection. May buffer on a slow one |
| 30 or 15 Mbps 4K | 4K away from home, on a fast connection |
| 20, 12 or 8 Mbps 1080p | Full HD |
| 4 Mbps 720p | A slow connection |
| 2 Mbps 480p | Mobile data, or a very slow connection |

The menu lists only the qualities below the file's own. If an administrator stopped
the server from converting video, **Original** is the only choice.

![The Quality menu over a 1080p episode on Android TV: Original, Automatic, 4 Mbps 720p and 2 Mbps 480p](../../images/guide/tv-quality.webp)

| App | While you watch | The default |
|---|---|---|
| Web, desktop | **Playback settings** (the sliders) **→ Quality** | Your last choice |
| Android phone | **Playback settings → Quality** | **Me → Settings → Playback**, one for Wi-Fi and one for mobile data |
| Android TV, Samsung, LG, Roku | **Quality** in the player | **Settings → Playback → Quality** |
| Kodi | Not in Kodi itself. Use the [remote](casting-and-remote.md#use-your-phone-as-a-remote) in another Pley app | **Settings → Playback → Quality** in the add-on |

Your choice in the player also applies to the next titles.

### What Automatic does

Automatic lowers the quality when the video stops to buffer or the device can't
play it smoothly, and says so: **Quality lowered to 8 Mbps 1080p**. After some
minutes without trouble, it goes back up a step at a time. The next title on the
same connection starts where this one ended up. To go back at once, choose
**Original**.

## See how a video plays

**Playback details** shows the method, the reason for it, and the video, audio
and bitrate before and after converting.

| App | Where to find it |
|---|---|
| Web, desktop, Android phone | **Playback settings → Playback details** |
| Android TV, Samsung, LG, Roku | **Info** in the player |
| Kodi | Kodi's own codec information |

While the server converts, **Speed** compares it with real time. Below `1.0×`
the server can't keep up, and the video buffers. Choose a lower quality, or ask
the administrator about [hardware transcoding](../server/transcoding.md).

![Playback details in the web player: Transcoding, the reason for it, the video and bitrate before and after, and the speed](../../images/guide/playback-details.webp)

### Direct play, direct stream and transcoding

Pley sends the original file when the device can play it. Otherwise the server
converts as little as it can.

| Method | What happens | Picture |
|---|---|---|
| **Direct play** | The file is sent as it is | The original |
| **Direct stream** (**Remux** on the server's Dashboard) | The same video is sent in another kind of file. The sound is converted if the device can't play it | The original |
| **Transcoding** | The server converts the video while you watch | Converted, often smaller |

Three things lead to transcoding: a format the device can't play, a lower
quality, and subtitles that have to be drawn into the picture. In the web and
desktop apps, a converted video is SDR. Phones and TVs can keep HDR when the
screen and the server's graphics card allow it. See
[Supported formats](../reference/formats.md) for what each app plays.

## Skip the intro and the credits

Choose **Skip Intro** or **Skip Credits** when it appears. It shows for eight
seconds, then comes back with the controls (not in Kodi). In a browser,
<kbd>S</kbd> does the same. Pley never skips by itself.

![An episode on an LG TV with the Skip Intro button in the corner](../../images/guide/tv-skip-intro.webp)

The server looks for intros and credits in the background, so a new episode may
not have the buttons right away. A movie has them only when its file has
chapters named for them.

## Play the next episode

**Up next** appears when the credits begin, or when the episode ends, and
starts the next episode after 10 seconds. Choose **Play now**, or **Cancel**
(**Cancel autoplay** in a browser) to stay.

To stop this for good on Android, Samsung, LG and Roku, turn off **Settings →
Playback → Play the next episode by itself**. In the web and desktop apps and
Kodi, cancel each time.

## Change the speed

| App | Speeds | Where to find it |
|---|---|---|
| Web, desktop, Android phone | 0.5× to 2× | **Playback settings → Speed**. In a browser, also the keys <kbd>&lt;</kbd> and <kbd>&gt;</kbd> |
| Android TV, LG | 0.5× to 2× | **Speed** in the player |
| Kodi | 0.8× to 1.5× | Kodi's own player, once Kodi's **Settings → Player → Videos → Sync playback to display** is on |
| Samsung, Roku | Not available | |

The next title starts at normal speed again.

## Move around with chapters and pictures

**Chapters** lists a file's chapters with a picture of each, when it has at
least two. Moving along the seek bar shows pictures of the scenes, once the
server has made them. Kodi has its own chapter list, and no seek pictures.

## Pick up where you stopped

Pley saves your place from 15 seconds in and offers **Resume** on any device
with the same profile.

## Choose a version

A title with several files, such as 4K and 1080p, starts with the highest
resolution. To play another, choose it under **Version** on the title's page.
Pley doesn't remember this choice, and has no setting for a default.

## If it doesn't work

- **The video keeps buffering.** Choose **Automatic** or a lower quality.
- **The picture looks soft.** Open **Quality** and choose **Original**.
- **It says Transcoding and you expected Direct play.** Playback details gives
  the reason. See
  [Playback problems](../troubleshooting/playback.md#it-says-transcoding-instead-of-direct-play).
- **The original didn't play smoothly, and the app converts it.** On Android,
  Samsung and LG, **Play original** in **Quality** tries the file again.
- **Skip Intro is missing.** The server may still be looking, or its
  administrator turned off **Detect intros and credits**.
