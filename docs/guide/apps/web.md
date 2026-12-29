# Watch Pley in a web browser

Open your server's address in a browser and watch, with nothing to install.

You need an account. If someone sent you an invitation,
[accept it first](../join-a-server.md).

## On an iPhone or iPad

1. In Safari, open the address you were given, like `https://media.example.com`.
2. Sign in with your username and password.
3. Open Safari's share menu and choose **Add to Home Screen**.

Pley then has its own icon and opens like an app. If you'd rather install one, try
[an app made for Jellyfin](jellyfin-apps.md).

## On a computer

1. Open your server's address. At home it looks like `http://192.168.1.10:7539`.
2. Sign in with your username and password.

To give Pley its own icon:

- **Chrome:** open the **⋮** menu and choose **Cast, save, and share → Install page
  as app**.
- **Safari on a Mac:** choose **File → Add to Dock**.

## Use the player

Click the picture to pause, and double-click it for full screen. The button with
two sliders, **Playback settings**, has the quality, subtitles and speed.

![Playback settings in the web player](../../images/guide/player-menu.webp)

## Limits

- When the server has to convert a video for your browser, you get it without HDR
  and in stereo. Chrome and Edge play the most files as they are.
- You can [play videos on your TV](../watch/casting-and-remote.md) from a browser,
  but you can't send them to one. The [desktop app](desktop.md) does both.

## If it doesn't work

- **The page doesn't open.** At home, type `http://` in front of the address and
  `:7539` after it. Then check that the server is on.
- **Full screen is missing on an iPhone.** Choose another subtitle track. Subtitles
  made of pictures, as on Blu-ray discs, don't work there in full screen.
- **The video keeps stopping.** Choose a lower quality in **Playback settings**.

## Keyboard shortcuts

| Key | In a video | In Live TV |
|---|---|---|
| <kbd>Space</kbd> or <kbd>K</kbd> | Play or pause | |
| <kbd>←</kbd> <kbd>→</kbd> or <kbd>J</kbd> <kbd>L</kbd> | Back or forward 10 seconds | |
| <kbd>↑</kbd> <kbd>↓</kbd> | Volume | Change channel |
| <kbd>0</kbd> to <kbd>9</kbd> | | Go to that channel |
| <kbd>M</kbd> | Mute | Mute |
| <kbd>F</kbd> | Full screen | Full screen |
| <kbd>C</kbd> | Next subtitles, then off | List of channels |
| <kbd>I</kbd> | | What's on |
| <kbd>S</kbd> | Skip the intro or credits | |
| <kbd>&lt;</kbd> <kbd>&gt;</kbd> | Slower, faster | |
| <kbd>Esc</kbd> | Leave full screen, then the video | Close the list, or leave |

On any other page, <kbd>/</kbd> moves to the search box.
