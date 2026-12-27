# Watch Pley in a web browser

Open your server's address in a browser and watch, with no app to install. On a
TV, or to watch offline, use [one of Pley's apps](../apps.md) instead.

## What you need

- An up-to-date browser, such as Chrome, Edge, Firefox or Safari, on a computer,
  phone or tablet.
- Your server's address. At home it looks like `http://192.168.1.10:7539`.
- An account on that server. If you were sent an invitation, start with
  [Join someone's server](../join-a-server.md).

## Sign in

1. Open your server's address.
2. Type your **Username** and **Password** and choose **Sign in**.
3. If you use two-step sign-in, type the 6-digit code from your authenticator
   app, or choose **Use a recovery code**.
4. If **Who's watching?** appears, choose your profile.

To sign in a TV with the code it shows, open **Account → Profile and Security →
Apps → Sign in on a TV**. [Sign in on a TV](../join-a-server.md#sign-in-on-a-tv)
has the steps.

## Open Pley from its own icon

Add Pley to your computer or home screen from the browser's menu:

| Browser | What to choose |
|---|---|
| Chrome on a computer | The **⋮** menu, then **Cast, save, and share → Install page as app** |
| Safari on a Mac | **File → Add to Dock**, with macOS 14 or newer |
| Safari on an iPhone or iPad | **Share → Add to Home Screen** |

Pley still needs the server when you open it this way.

## Use the app

In a video, click the picture to pause and double-click it for full screen. The
button with two sliders, **Playback settings**, has **Quality**, **Audio** (when
there is more than one track), **Subtitles**, **Speed** and **Playback details**.

![Playback settings open in the web player, listing Quality, Audio, Subtitles, Speed and Playback details](../../images/guide/player-menu.webp)

### Keyboard shortcuts

| Key | In a video | In Live TV |
|---|---|---|
| <kbd>Space</kbd> or <kbd>K</kbd> | Play or pause | |
| <kbd>←</kbd> <kbd>→</kbd> or <kbd>J</kbd> <kbd>L</kbd> | Back or forward 10 seconds | |
| <kbd>↑</kbd> <kbd>↓</kbd> | Volume | Change channel |
| <kbd>0</kbd> to <kbd>9</kbd> | | Go to that channel number |
| <kbd>M</kbd> | Mute | Mute |
| <kbd>F</kbd> | Full screen | Full screen |
| <kbd>C</kbd> | Next subtitles, then off | |
| <kbd>G</kbd> or <kbd>C</kbd> | | List of channels |
| <kbd>I</kbd> | | What's on |
| <kbd>S</kbd> | Skip the intro or credits | |
| <kbd>&lt;</kbd> <kbd>&gt;</kbd> | Slower, faster | |
| <kbd>Esc</kbd> | Leave full screen, then the video | Close the list, or leave |

Outside the player, <kbd>/</kbd> moves to the search box.

More: [Playback and quality](../watch/playback.md) and
[Subtitles and audio](../watch/subtitles-and-audio.md).

## Formats and limits

- A browser plays fewer formats than Pley's phone and TV apps, so the server
  converts more often. Chrome and Edge play MKV files as they are. For a browser
  that can't, the server puts the same video in another kind of file.
- Video that the server converts for a browser is SDR, and converted sound is
  stereo.
- **More actions → Download** on a movie or an episode saves the original file.
  You then play it in another program.
- A browser can [play videos on your TV and control it](../watch/casting-and-remote.md).
  Other devices can't send anything to a browser.
- Each browser keeps its own quality, volume, subtitle style and theme.
- On an iPhone, full screen uses the phone's own player. It isn't offered while
  picture subtitles, such as those from a Blu-ray, are on.

## If it doesn't work

- **The page doesn't open.** Check that the server is on. A home address needs
  `http://` and the port, as in `http://192.168.1.10:7539`. See
  [Connecting and signing in](../troubleshooting/connection.md).
- **Pley is offline** shows at the top. The server stopped answering. Pley
  reconnects by itself once it is back.
- **Media Source Extensions are turned off.** In Firefox, open `about:config` and
  turn on `media.mediasource.enabled`.
- **This browser can't play Pley's streams.** In Firefox, open `about:config` and
  turn on `media.mediasource.mp4.enabled`. In another browser, install its
  updates.
- **The video stutters or looks worse than the file.** Open **Playback settings →
  Playback details** to see what is converted and why, then see
  [Playback problems](../troubleshooting/playback.md).
