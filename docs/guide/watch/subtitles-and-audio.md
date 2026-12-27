# Subtitles and audio

Set your languages once and Pley picks the tracks for you. You can also find
missing subtitles, fix their timing and change how they look.

## Set your languages

These choices are saved with your profile and apply on every device.

| App | Where to find it |
|---|---|
| Web, desktop | **Account → Language → Audio and subtitles** |
| Android phone | **Me → Audio and subtitles** |
| Android TV, Samsung, LG, Roku | **Settings → Profile** |
| Kodi | Your picture at the top of Pley's menu **→ Audio and subtitles** |

**Audio language** picks the track to play when a file has several.
**Subtitles** decides when they come on:

| Choice | What you get |
|---|---|
| **Off** | None, until you turn them on |
| **Only for foreign dialogue** (default) | Forced subtitles only, for signs and foreign dialogue |
| **When the audio is in another language** | Full subtitles when the audio isn't in your subtitle language |
| **Always** | Subtitles in your language whenever there are some |

For the last two, also choose a **Subtitle language**. Until you do, Pley uses
your audio language. With neither chosen, only forced subtitles come on.

## Change tracks while you watch

| App | Where to find it |
|---|---|
| Web, desktop, Android phone | **Playback settings** (the sliders) **→ Subtitles** or **Audio** |
| Android TV, Samsung, LG, Roku | **Subtitles** or **Audio** in the player |
| Kodi | Kodi's own player menu |

Pley remembers your pick for that movie, or for the whole show. In a browser,
<kbd>C</kbd> goes to the next subtitle track. On Roku, <kbd>*</kbd> opens
**Subtitles**. Some apps leave out **Audio** when the file has only one track.

## Find missing subtitles

Pley can look on OpenSubtitles while you watch. An administrator first adds an
API key from [opensubtitles.com](https://www.opensubtitles.com/consumers) in
**Settings → Metadata → Subtitles → OpenSubtitles API key**.

1. Open **Subtitles** in the player and choose **Find subtitles…**.

   ![The Subtitles menu in the web player, with the tracks, Find subtitles…, Add subtitle file… and Timing](../../images/guide/subtitles-menu.webp)

2. Change the language if yours isn't the one shown. The Android and LG apps look
   only in your subtitle language.
3. Choose a result. Those marked **Made for this file** fit its timing.

The subtitles come on, and everyone who can open the title can use them.

In Kodi, open **Subtitles → Download** in the player and choose **pley**. **Pley
(native)** on Samsung can't search, but shows subtitles found in another app.

## Add a subtitle file

In the web or desktop app, while the video plays:

1. Open **Playback settings → Subtitles → Add subtitle file…**.
2. Choose an `.srt`, `.vtt`, `.ass` or `.ssa` file of up to 2 MB.
3. Choose its language, then **Add**.

Everyone who can open the title can use it. Whoever added it can delete it from
the same menu, and so can an administrator. If you run the server, you can also
put subtitle files [beside the video](../libraries/naming.md#subtitles).

## Fix subtitles that are early or late

Move them by up to 10 seconds either way, a tenth of a second at a time. The
device remembers the change for that file.

| App | Where to find it |
|---|---|
| Web, desktop | **Playback settings → Subtitles → Timing** |
| Android, Samsung, LG | **Subtitles → Sync** |
| Roku | **Subtitles → Subtitle sync** |
| Kodi | Kodi's own subtitle offset. There, `+` shows them earlier |

## Change how subtitles look

Text subtitles have a size, background, font and position to choose. Subtitles
made of pictures, as on Blu-ray discs (PGS) and DVDs (VobSub), keep their own
look.

| App | Where to find it |
|---|---|
| Web, desktop | **Playback settings → Subtitle style**, while text subtitles are on |
| Android phone | **Me → Settings → Subtitle style** |
| Android TV, Samsung, LG | **Settings → Subtitles and display** |
| Roku | The Roku's own **Settings → Accessibility → Captions style** |
| Kodi | Kodi's own subtitle settings |

## Fix audio that is out of sync

On Android phones and Android TV, **Audio delay** in the player's **Audio** panel
moves the sound by up to 5 seconds either way, for the title that is playing. In
Kodi, use Kodi's own audio offset. The other apps have no such setting.

## Surround sound

The web and desktop apps play converted sound in stereo. For surround sound,
use a TV app or Kodi, connected to a soundbar or receiver.

| App | What to set |
|---|---|
| Android TV, **Pley (native)** on Samsung | **Settings → Audio**: **Auto**, **On** or **Off** for each Dolby and DTS format. **Auto** follows what the TV or receiver says it plays |
| LG, **Pley** on Samsung | Nothing for Dolby Digital and Atmos. Leave **Pass through Dolby TrueHD** and **Pass through DTS** off: [few of these TVs](../reference/formats.md#sound-each-app-plays) send those to a receiver |
| Roku, Kodi | The device's or Kodi's own audio settings |

On a Samsung or LG TV, don't set the TV's own digital sound output to PCM. On LG TVs
with webOS 23, 24 and 26, sound that the server converts reaches a soundbar in stereo.

## If it doesn't work

- **The file has subtitles, but Pley only offers Find subtitles….** Pley hasn't
  read the file yet. Wait for the library's scan to end. If nothing changes,
  see [Subtitles are missing](../troubleshooting/playback.md#subtitles-are-missing).
- **Find subtitles… is missing, or isn't set up.** The server has no
  OpenSubtitles key. Ask its administrator.
- **You can't move or restyle the subtitles.** They are pictures, or the server
  draws them into the video. Choose a text track.
- **There is no sound on a TV or receiver.** **Info** in the player names the
  sound's format. Turn that format off in **Settings → Audio**, and Pley converts
  it. On a Samsung TV from 2019, also turn off **Surround sound in converted
  videos**.
- **The video starts
  [transcoding](playback.md#direct-play-direct-stream-and-transcoding) when you turn
  subtitles on.** The server has to draw them into the picture. Choose a text track.
