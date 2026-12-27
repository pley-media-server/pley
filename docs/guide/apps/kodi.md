# Pley in Kodi

Install the Pley add-on in Kodi and sign in with a code. The add-on has Pley's own
screens and plays with Kodi's player. Kodi's repository doesn't have it, so you
install it from a zip file.

## What you need

- Kodi 20 (Nexus) or newer, on any system Kodi runs on.
- Pley's add-on, `plugin.video.pley-….zip`, from the
  [download page](https://pley.media/download).

## Install

1. Download the zip and don't unpack it. If Kodi runs on another device, copy the
   zip to a USB drive, or to a shared folder that Kodi can open.
2. In Kodi, open **Settings → System → Add-ons**, turn on **Unknown sources** and
   accept Kodi's warning.
3. Go back to **Settings**, open **Add-ons → Install from zip file** and pick the
   zip. Kodi says when the add-on is installed.
4. Open **Pley** from Kodi's video add-ons.

### Update Pley

Kodi doesn't update the add-on by itself. Install the newer zip the same way.

## Sign in

1. Open Pley and pick your server. If it isn't listed, choose **Enter an address**
   and type it, such as `192.168.1.10`. For a domain, type `https://` too, as in
   `https://media.example.com`. Add the port only if it isn't 7539, as in
   `192.168.1.10:8000`.
2. Scan the QR code with your phone, or open the address Kodi shows in a browser
   and type the code.
3. Sign in there if it asks. Check that the code is the one Kodi shows, then
   choose **Continue** and **Allow**. Kodi then shows Pley's Home.

To use another server later, choose your picture at the top of Pley's menu, then
**Choose a server**. **Sign out** is in the same menu.

![Pley's menu in Kodi, open over Home: your picture at the top, the libraries, and Settings at the foot](../../images/guide/kodi-menu.webp)

## Use the remote

On Pley's screens:

| Button | What it does |
|---|---|
| Select | Opens or plays |
| Menu | Marks as watched, adds to My List or a playlist, and more |
| Number buttons, in Live TV | Goes to that channel |
| Back | Goes back a step, then to Pley's menu |

While a video plays, every button is Kodi's own. In Live TV, Next and Previous
change channel.

In this table, **Settings** is the one at the foot of Pley's menu:

| To | Go to |
|---|---|
| Choose audio and subtitle languages | Your picture at the top of Pley's menu, then **Audio and subtitles**. Also in **Settings → Playback** |
| Change the quality | **Settings → Playback → Quality** |
| Browse in folders with your skin's look | **Settings → Screens → Screens → Kodi's lists, in this skin's views** |

To find subtitles online, open **Subtitles → Download → pley** in Kodi's player.
An administrator [sets up the search](../watch/subtitles-and-audio.md#find-missing-subtitles)
first.

More: [Playback and quality](../watch/playback.md) and
[Subtitles and audio](../watch/subtitles-and-audio.md).

## Formats and limits

- Kodi plays nearly every file as it is, HDR included. Dolby Vision plays where
  Kodi supports it on your device.
- Surround sound goes to a receiver as Kodi's own audio settings allow.
- Kodi's player has no menu for Pley's quality. Choose it before you play, or
  change it with the
  [remote](../watch/casting-and-remote.md#use-your-phone-as-a-remote) in another
  Pley app.
- Audiobooks play at normal speed only.
- Live TV can't be paused, and has a schedule for each channel in place of a full
  guide.
- There are no downloads, and no preview pictures when you seek. See
  [Compare the apps](../apps.md).

## If it doesn't work

- **Kodi won't install the zip.** Turn on **Unknown sources**, and check that your
  browser didn't unpack the file.
- **The code expired.** Kodi doesn't replace it. Sign in again for a new one.
- **An offset makes the subtitles worse.** Kodi counts the other way from Pley's
  apps: +0.3 s shows subtitles earlier.
- **Chinese, Japanese or Korean text is missing.** In Kodi's default skin, set
  **Settings → Interface → Skin → Fonts** to **Arial based**.
- **You can't change the playback speed.** Turn on Kodi's **Settings → Player →
  Videos → Sync playback to display**. **Play speed** is then in the player's
  settings.
- **Kodi doesn't find your server, or the sign-in fails.** See
  [Connecting and signing in](../troubleshooting/connection.md).
