# Pley on Roku

Install Pley on a Roku player or Roku TV and sign in with a code. Roku's
Streaming Store doesn't have Pley, so you send it to the Roku from a browser on
your computer.

## What you need

- A Roku with Roku OS 15 or newer. **Settings → System → About** on the Roku
  shows its version.
- A computer on the same network as the Roku.
- Pley's Roku package, `pley-roku-….zip`, from the
  [download page](https://pley.media/download).

## Install

### Turn on developer mode

1. On the Roku's remote, press Home three times, Up twice, then Right, Left,
   Right, Left, Right. A developer screen opens.
2. Note the address it shows, such as `192.168.1.30`.
3. Turn on the installer and accept Roku's terms.
4. Choose a password and write it down. The Roku restarts.

### Put Pley on the Roku

1. Download the package and don't unzip it.
2. In a browser on the computer, open `http://192.168.1.30`, with your Roku's
   address.
3. Sign in with the user name `rokudev` and the password you chose.
4. Choose **Upload**, pick the zip and install it. If the page asks for squashfs
   or zip, choose zip.

Pley opens. From then on, find it at the bottom of the Roku's Home screen. A Roku
holds one app installed this way, so another one replaces Pley.

### Update Pley

The Roku doesn't update Pley by itself. Install the newer zip the same way.

## Sign in

1. Open Pley and pick your server. If it isn't listed, choose **Enter an
   address**, type it, such as `192.168.1.10` or `https://media.example.com`, and
   choose **Connect**. Add the port only if it isn't 7539, as in
   `192.168.1.10:8000`.
2. Scan the QR code with your phone, or open the address the TV shows in a browser
   and type the code.

   ![Pley's sign-in on a Roku: the address to open, the code to type there, and a QR code to scan instead](../../images/guide/roku-sign-in.webp)

3. Sign in there if it asks. Check that the code is the one on your TV, then
   choose **Continue** and **Allow**. The TV then shows Home.

At home, type an address such as `192.168.1.10`. At an `https://` address,
[Pley's other apps](../watch/casting-and-remote.md) can't control the Roku or
play something on it.

To use another server later, choose **Settings → Server → Switch server**. To sign
out, choose **Settings → Sign out**.

## Use the remote

Press Left at the edge of a page to open Pley's menu.

| Button | On a title | While a video plays |
|---|---|---|
| OK | Opens it | Shows the controls |
| Play | Plays a movie or episode | Pauses or plays |
| <kbd>*</kbd> | Marks it as watched, adds it to a list | Opens the subtitles |
| Left, Right | Moves | 10 seconds back or forward, once you press OK or wait 5 seconds |
| Rewind, Fast forward | | 30 seconds back or forward |
| Replay | | 10 seconds back |

In Live TV, Up and Down change channel, Left opens the list of channels, OK shows
what is on, and <kbd>*</kbd> adds the channel to your favorites.

More: [Playback and quality](../watch/playback.md) and
[Subtitles and audio](../watch/subtitles-and-audio.md).

## Formats and limits

- Text subtitles use the Roku's own caption style. Change it in the Roku's
  **Settings → Accessibility**.
- Dolby Vision and HDR play when your TV and Roku have them.
- The app has no playback speed, audio delay, audiobooks or downloads, and Live TV
  can't be paused. See [Compare the apps](../apps.md).

## If it doesn't work

- **The browser can't open the Roku's address.** Use the same network, and type
  `http://` in front.
- **The Roku refuses the password.** Use the one you chose on the developer
  screen, which isn't your Roku account's. Capitals matter.
- **The page shows an error when you install.** The same version may be on the
  Roku already. Delete it on that page, then install again.
- **The code expired.** The TV shows a new one by itself for about an hour. After
  that, press OK for another.
- **Your phone can't control the Roku.** In Pley's **Settings → Server → Switch
  server** on the Roku, enter the server's home address, such as `192.168.1.10`.
- **The TV doesn't find your server, or the sign-in fails.** See
  [Connecting and signing in](../troubleshooting/connection.md).
