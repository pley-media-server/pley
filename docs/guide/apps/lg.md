# Pley on an LG TV

Install Pley on an LG TV with webOS 4.0 or newer and sign in with a code. LG's
app store doesn't have Pley, so you send it to the TV from a computer.

> [!IMPORTANT]
> The developer mode this needs lasts 1,000 hours, a little under six weeks. When
> it runs out, the TV deletes Pley. [Extend it](#keep-pley-from-expiring) before
> then.

## What you need

- An LG TV with webOS 4.0 or newer, which TVs from 2018 on have.
- A Windows, Mac or Linux computer on the same network as the TV.
- A free LG developer account, from
  [webostv.developer.lge.com](https://webostv.developer.lge.com).
- Pley's LG package, `pley-lg-….ipk`, from the
  [download page](https://pley.media/download).

## Install

### Turn on developer mode

1. On the TV, open **LG Apps** (**LG Content Store** on older TVs), search for
   **Developer Mode** and install it.
2. Open it and sign in with your LG developer account.
3. Turn on **Dev Mode Status**. The TV restarts.
4. Open **Developer Mode** again and turn on **Key Server**.
5. Note the TV's address and the passphrase the app shows.

### Put Pley on the TV

webOS Dev Manager is a free program, made by neither Pley nor LG. LG's own tools
need a terminal.

<!-- tabs -->

#### webOS Dev Manager

1. Install [webOS Dev Manager](https://github.com/webosbrew/dev-manager-desktop/releases)
   on the computer and open it.
2. Add your TV: keep **Use Developer Mode**, go through the steps, then type the
   TV's address and passphrase and choose **Finish**.
3. Under **Apps**, choose **Install** and pick Pley's package.
4. Open **Pley** from the TV's apps.

#### LG's tools

1. Install [Node.js](https://nodejs.org) 20 or newer on the computer.
2. Put Pley's package in your Downloads folder and rename it `pley.ipk`. If your
   computer hides the `.ipk` ending, type only `pley`.
3. Open a terminal (on Windows, Command Prompt) and install LG's tools. If macOS
   or Linux refuses, put `sudo` in front:

   ```sh
   npm install -g @webos-tools/cli
   ```

4. Add the TV, with its address in place of `192.168.1.30`:

   ```sh
   ares-setup-device --add tv -i "host=192.168.1.30" -i "port=9922" -i "username=prisoner"
   ```

5. Fetch the TV's key, and type the passphrase when it asks:

   ```sh
   ares-novacom --device tv --getkey
   ```

6. Install Pley:

   ```sh
   cd Downloads
   ares-install -d tv pley.ipk
   ```

7. Open **Pley** from the TV's apps.

<!-- /tabs -->

### Keep Pley from expiring

Every few weeks, open **Developer Mode** on the TV and choose **EXTEND**. In webOS
Dev Manager, choose **Info → Renew session**. Once the time is up, it can't be
extended.

Developer mode ends early if you restart the TV ten times without a network, or
sign in to **Developer Mode** on another TV with the same LG account.

### Update Pley

The TV doesn't update Pley by itself. Install the newer package over the old one.
With LG's tools, that is steps 2 and 6. You stay signed in.

## Sign in

1. Open Pley and pick your server. If it isn't listed, choose **Enter an
   address**, type it, such as `192.168.1.10` or `https://media.example.com`, and
   choose **Connect**. Add the port only if it isn't 7539, as in
   `192.168.1.10:8000`.
2. Scan the QR code with your phone, or open the address the TV shows in a browser
   and type the code.
3. Sign in there if it asks. Check that the code is the one on your TV, then
   choose **Continue** and **Allow**. The TV then shows Home.

![Pley's Home on an LG TV: the menu on the left, Continue Watching and My List](../../images/guide/lg-home.webp)

To use another server later, choose **Settings → Server → Switch server**. To sign
out, choose **Settings → Sign out**.

## Use the remote

The Magic Remote's pointer and wheel work everywhere in Pley. While a video plays:

| Button | What it does |
|---|---|
| OK | Shows the controls |
| Left, Right | 10 seconds back or forward, faster when held |
| ◀◀, ▶▶ | 30 seconds back or forward |

In Live TV, Up, Down and the channel buttons change channel, the number buttons go
to one, and OK opens the list of channels. On other pages, hold OK on a title to
mark it as watched, add it to a list and more.

While a USB drive is plugged in, **USB drive** in the menu plays its videos, even
when the server is away.

More: [Playback and quality](../watch/playback.md) and
[Subtitles and audio](../watch/subtitles-and-audio.md).

## Formats and limits

- Dolby Vision plays on TVs that have it. LG TVs don't show HDR10+: those movies
  play in HDR10.
- With webOS 23, 24 and 26, surround sound that the server converts reaches a
  soundbar or receiver in stereo. Files played as they are keep it.
- The app has no audiobooks or downloads. See [Compare the apps](../apps.md).
- A rooted TV with the Homebrew Channel has no 1,000-hour limit. In webOS Dev
  Manager, choose **Use SSH Server by Homebrew Channel** when you add the TV.

## If it doesn't work

- **Pley is gone from the TV.** Developer mode ran out. Turn it on again, then
  install Pley again with the new passphrase.
- **The computer can't get the TV's key.** Check on the TV that **Key Server** is
  on. Capitals in the passphrase matter.
- **Play says "Message status unknown.", or Pley stays on its opening picture.**
  Install the newest package.
- **You have to sign in after every restart.** Some older TVs don't let Pley
  store the sign-in.
- **The TV doesn't find your server, or the sign-in fails.** See
  [Connecting and signing in](../troubleshooting/connection.md).
