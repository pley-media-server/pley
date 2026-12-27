# Supported formats

Pley reads nearly every video and audio format. An app plays a file as it is when the
device can. Otherwise the server converts the part that the device can't play. To see
what happened to yours, open
[Playback details](../watch/playback.md#see-how-a-video-plays) in the player.

## Files a scan finds

| Kind | File names that end in |
|---|---|
| Video | `.mkv` `.mp4` `.m4v` `.mov` `.webm` `.avi` `.divx` `.ts` `.m2ts` `.mts` `.mpg` `.mpeg` `.wmv` `.asf` `.flv` `.f4v` `.rmvb` `.ogv` `.3gp` |
| Music and audiobooks | `.flac` `.mp3` `.m4a` `.m4b` `.aac` `.ogg` `.oga` `.opus` `.wav` `.aiff` `.aif` `.wma` `.ape` `.wv` `.mka` `.dsf` |
| Subtitles | `.srt` `.ass` `.ssa` `.vtt` `.sup` `.smi` `.sub` |
| Pictures | `.jpg` `.jpeg` `.png` `.webp` `.tbn` |
| Details | `.nfo` |
| Videos on the web | `.strm`, in movie and show libraries, once **Settings → Server → .strm files** is on |

Pley doesn't read disc images (`.iso`) or a DVD's `.vob` files. A `.sub` file is read
only as MicroDVD text, so VobSub subtitles need to be inside the video file.

For how to name these files, see [Naming movies and shows](../libraries/naming.md) and
[Naming music and audiobooks](../libraries/music-and-audiobooks.md).

You can also add files in the web app: subtitles as `.srt`, `.vtt`, `.ass` or `.ssa`, up
to 2 MB, and artwork as JPEG, PNG, WebP or GIF, up to 25 MB.

## Containers each app plays

| App | Plays without repackaging |
|---|---|
| Web browser | MP4, M4V, MOV and WebM. MKV in Chrome, Edge and other browsers built on Chromium |
| Desktop app | On Windows, the same as Edge. On macOS and Linux, what the system's web view plays |
| Android, Android TV and Fire TV | MKV, MP4, M4V, MOV, WebM, TS, AVI, FLV, MPG, 3GP |
| Samsung TV | MKV, MP4, M4V, MOV, WebM, TS, M2TS, AVI, MPG |
| LG TV | MKV, MP4, M4V, MOV, TS, M2TS, AVI, MPG |
| Roku | MKV, MP4, M4V, MOV, and WebM where the Roku plays VP9 or AV1 |
| Kodi | MKV, MP4, M4V, MOV, WebM, TS, M2TS, AVI, MPG, WMV, ASF, FLV, OGV |

A file in another container is repackaged as it plays, without converting the picture
if the device plays that. The first time, a file other than MKV, WebM, MP4, M4V or MOV
can be converted instead, until the server has read through it.

## Video each app plays

| App | H.264 | HEVC | VP9 | AV1 |
|---|---|---|---|---|
| Web and desktop | Yes | If the browser does | If the browser does | If the browser does |
| Android | Yes | If the device does | If the device does | If the device does |
| Samsung TV | To 4K | To 4K; 8K on 8K TVs from 2019 | To 4K | On TVs from 2020 |
| LG TV | To 4K | To 4K; 8K on 8K TVs | To 4K from webOS 5; 1080p on webOS 4 | From webOS 5 |
| Roku | Yes | If the Roku does | If the Roku does | If the Roku does |
| Kodi | Yes | Yes | Yes | Yes |

- 4K needs a TV or device that plays 4K. Others get a converted video of 1080p or less.
- **10-bit H.264**, common in anime, plays in Kodi. Most other devices get it converted.
- **MPEG-2** plays on Samsung and LG TVs, in Kodi, and on Android devices that decode
  it. **MPEG-4** (DivX and Xvid) plays on Samsung and LG TVs and in Kodi.
- **VC-1 and WMV** play in Kodi. For other apps, the server converts them.
- Kodi decodes in software what the device has no decoder for, so a slow device may not
  keep up with 4K.

## HDR each app shows

| App | HDR10 and HLG | HDR10+ | Dolby Vision |
|---|---|---|---|
| Web and desktop | If the browser plays 10-bit video, on an HDR screen. In Chrome and Edge on a computer, on any screen | Plays as HDR10 | If the browser does |
| Android | If the screen does | If the screen and device do | If the screen and device do |
| Samsung TV | On HDR TVs | On HDR TVs | No. Plays as HDR10 or converted |
| LG TV | On HDR TVs | Plays as HDR10 | Profiles 5 and 8, on Dolby Vision TVs |
| Roku | If the TV does | If the TV does | Profiles 5 and 8, if the TV does |
| Kodi | Yes | Yes | If the device and screen do |

Where a device can't show HDR, the server converts the video to standard colors, or to a
kind of HDR that the device shows.

Dolby Vision profile 7, from Blu-ray discs, plays as it is on NVIDIA SHIELD and in Kodi
on CoreELEC. For devices that play profile 8, the server turns it into profile 8.1
without its enhancement layer. LG TVs before webOS 25 don't show Dolby Vision from MKV
files, so the server repackages those.

## Sound each app plays

AAC, MP3, Opus, Vorbis, FLAC and PCM play on nearly every device. Roku plays AAC only in
stereo. For surround formats, it depends on the app:

| App | Dolby Digital, Dolby Digital Plus | Dolby TrueHD | DTS |
|---|---|---|---|
| Web and desktop | If the browser does | No | No |
| Android | If the device or receiver does | If the device or receiver does | If the device or receiver does |
| Samsung TV | Yes | No | No |
| LG TV | Yes | No | On webOS 4. On some TVs with webOS 23 or 24, if the receiver does |
| Roku | If the Roku or receiver does | No | If the receiver does |
| Kodi | Yes | Yes | Yes |

- The Samsung and LG apps can try to send TrueHD and DTS to a receiver: turn them on in
  the app's **Settings → Audio**. If you hear nothing, the TV doesn't pass them on, so
  turn them off again.
- Samsung and LG TVs send Dolby sound to a receiver only while the TV's own digital sound
  output isn't set to PCM.
- Samsung TVs play AC-4 too.
- APE, DSD and WMA music plays as it is only in Kodi.

When only the sound can't play, the server converts only the sound.

## Subtitles each app shows

| Subtitles | In the video or beside it | How apps show them |
|---|---|---|
| SRT, ASS, SSA, WebVTT | Both | Every app draws them |
| MicroDVD, SAMI | Beside it | Every app draws them |
| MP4 text | In the video | Every app draws them |
| PGS, from Blu-ray discs | Both | Every app draws them |
| VobSub and DVB, from DVDs and TV | In the video | Every app but Roku draws them, Kodi only when it plays the file as it is. Otherwise the server puts them in the picture, which converts the video |

The web, desktop, Samsung, LG and Roku apps show ASS and SSA subtitles in their own
style, without the fonts, colors and positions that the file asks for.

## What the server converts to

| Part | Result |
|---|---|
| Video | H.264 in standard colors, or HEVC when HDR is kept |
| Sound | Dolby Digital Plus 5.1, Dolby Digital 5.1 or AAC, whichever the device takes. Stereo AAC in a browser |

HDR is kept for a device with a 10-bit HEVC decoder and an HDR screen. The device gets
standard colors instead when the server's graphics card makes H.264 but not 10-bit HEVC,
or when the server puts subtitles in the picture. Browsers always get standard colors.
See [HDR to SDR](../server/transcoding.md#hdr-to-sdr).

## If it doesn't work

| What you see | What to do |
|---|---|
| A file is missing after a scan | Check its ending against the first table, then its name and folder |
| A video is converted, and you expected the original | Open **Playback details** in the player, in any app but Kodi. It names the format that the device doesn't play |
| Your browser converts most videos | Try Chrome or Edge, or the app for your TV |

For anything else, see [Playback](../troubleshooting/playback.md).
