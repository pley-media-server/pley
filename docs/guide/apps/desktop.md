# Pley for Windows, macOS and Linux

Install the desktop app to have Pley in its own window, with all your servers in
one list and downloads you can watch offline. It plays the same formats as Edge on
Windows and Safari on a Mac. The app needs a Pley server: to install that, see
[Quick start](../quick-start.md).

## What you need

- Windows on a 64-bit Intel or AMD processor, a Mac with Apple silicon, or Linux
  on a 64-bit Intel or AMD processor. On other computers, use
  [the browser](web.md).
- An account on a Pley server. If you were sent an invitation, start with
  [Join someone's server](../join-a-server.md).
- The file for your system, from the [download page](https://pley.media/download).

## Install

<!-- tabs -->

#### Windows

1. Download the file that ends in `setup.exe`, and run it.
2. If Windows warns about it, choose **More info → Run anyway**. The installer
   isn't signed.
3. Open **Pley** from the Start menu.

#### macOS

1. Download the `.dmg` file, open it and drag Pley to Applications.
2. Open Pley. macOS refuses the first time: click **Done**.
3. In **System Settings → Privacy & Security**, click **Open Anyway**. On macOS 14
   and older, Control-click Pley and choose **Open** instead.

#### Linux

Download the file for your distribution, then open a terminal in your downloads
folder.

- Debian, Ubuntu and similar:

  ```sh
  sudo apt install ./pley-desktop-*.deb
  ```

- Fedora and similar:

  ```sh
  sudo dnf install ./pley-desktop-*.rpm
  ```

- Others, with the AppImage:

  ```sh
  chmod +x pley-desktop-*.AppImage
  ./pley-desktop-*.AppImage
  ```

Video needs GStreamer's plugins. The `.deb` brings them. If videos don't play with
the `.rpm` or the AppImage, install them from your distribution.

<!-- /tabs -->

### Update Pley

The app doesn't update itself. Download the newer file and install it over the old
one.

## Sign in

1. Under **Choose a server**, pick yours. One the app found on your network is
   marked **New** the first time.
2. If it isn't listed, type its address under **Or enter its address**, such as
   `192.168.1.10` or `https://media.example.com`, and choose **Connect**. Add the
   port only if it isn't 7539, as in `192.168.1.10:8000`.
3. Sign in with your username and password.

Pley opens on the same server next time. To use another one, open the account menu
and choose **Servers and downloads**. **Sign out** is in the same menu.

## Use the app

Everything in [Pley's web app](web.md) is here, including its
[keyboard shortcuts](web.md#keyboard-shortcuts) and the server's settings.

To watch without a connection,
[download a movie or an episode](../watch/downloads.md#download-with-the-desktop-app).

## Good to know

- While the app is open,
  [your phone can play videos and music on it](../watch/casting-and-remote.md).
- When the window isn't in front, the app sends you a notification about your
  [requests](../watch/requests.md).

## If it doesn't work

- **Your server isn't listed.** Type its address. A server in Docker is often not
  found by itself.
- **The address "isn't encrypted".** Over the internet, the app opens only
  `https://` addresses. Use the server's, or a
  [VPN](../server/remote-access.md).
- **"It proves itself as …" when you connect.** The reverse proxy in front of the
  server changes the address. See
  [Reverse proxies and HTTPS](../server/reverse-proxy.md#what-pley-needs-from-a-proxy).
- **GStreamer is missing** (Linux). Install its plugins. On Debian and Ubuntu:

  ```sh
  sudo apt install gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav gstreamer1.0-gl
  ```

- **A video is converted or won't play.** See
  [Playback problems](../troubleshooting/playback.md).
