# Install Pley on a Mac

The Pley server for the Mac is PleyServer, an app in the menu bar. You can also
install Pley with Homebrew. Both convert video on the Mac's own graphics. To watch
from a server that already runs, get the [desktop app](../apps/desktop.md)
instead.

## What you need

- A Mac with Apple silicon (M1 or newer). On an Intel Mac, run Pley in
  [Docker](docker.md)
- macOS 12 or newer
- A Mac that stays awake: while it sleeps, nobody can watch

[Requirements](../requirements.md) covers the processor, memory and disk space.

## Install

Choose PleyServer for an icon that opens and quits Pley, or Homebrew to install
and update from the terminal. Only one of them can run at a time.

<!-- tabs -->

#### PleyServer

1. Download `pley-server-<version>-macos-arm64.dmg` from the
   [download page](https://pley.media/download), open it, and drag PleyServer to
   Applications.
2. Open PleyServer from Applications. It isn't signed, so macOS refuses to open
   it. Click **Done**, not **Move to Trash**. On macOS 14 or older, Control-click
   PleyServer in Finder instead, choose **Open**, then **Open** again, and skip
   step 3.
3. Open **System Settings → Privacy & Security** and scroll down to **Security**.
   Click **Open Anyway** beside PleyServer's name, then confirm with your
   password. The button is there for about an hour after step 2.
4. If macOS asks to let PleyServer find devices on your local network, click
   **Allow**. The Pley apps find the server that way, and Pley finds the devices
   it casts to.
5. Click Pley's icon in the menu bar and choose **Start Pley at Login**.

#### Homebrew

```sh
brew install pley-media-server/tap/pley
brew services start pley
```

Don't use `sudo`: Pley would run as root, with another data folder. Pley starts
again each time you log in, and has no icon in the menu bar. If macOS asks to
let it find devices on your local network, click **Allow**.

<!-- /tabs -->

## Open Pley

PleyServer opens the browser on Pley's setup, with the setup code filled in. With
Homebrew, open the link that this prints:

```sh
grep -o 'http://.*/setup?code=[^ ]*' ~/Library/Application\ Support/pley/logs/pley.log | tail -1
```

Create the administrator account, then add your libraries as in the
[quick start](../quick-start.md#2-create-your-account). If your media is on a NAS,
connect to it in Finder first, with **Go → Connect to Server…**. Its folders are
then under `/Volumes`. Connect to it again each time the Mac restarts.

- **On this Mac:** choose **Open Pley** in the menu bar icon's menu, or go to
  `http://localhost:7539`.
- **On other devices:** go to `http://192.168.1.10:7539`, with the Mac's address
  in place of `192.168.1.10`. It's in **System Settings → Network**, under your
  connection's details.

In [Pley's apps](../apps.md), type the server's address, such as `192.168.1.10`. Add the port
only if you changed it, as in `192.168.1.10:8000`.

## Update

<!-- tabs -->

#### PleyServer

1. Click Pley's icon in the menu bar and choose **Quit Pley**.
2. Download the new version, drag it to Applications and choose **Replace**.
3. Open it. macOS refuses it again: allow it as you did the first time.

#### Homebrew

```sh
brew update && brew upgrade pley
brew services restart pley
```

A new version reaches Homebrew within about half a day.

<!-- /tabs -->

Your data stays. [Updating](updating.md) covers the apps, and going back to an
older version.

## Where the data is

In `~/Library/Application Support/pley`, for PleyServer and Homebrew alike: you
can go from one to the other and keep your data. To open the folder, choose **Go
→ Go to Folder…** in Finder and paste the path. **Show Logs** in the menu bar
icon's menu opens the logs. To save a copy, see
[Back up and restore Pley](../server/backups.md).

## Uninstall

<!-- tabs -->

#### PleyServer

1. In the menu bar icon's menu, turn off **Start Pley at Login**, then choose
   **Quit Pley**.
2. Move PleyServer from Applications to the Trash.

#### Homebrew

```sh
brew services stop pley
brew uninstall pley
```

<!-- /tabs -->

To delete your accounts, libraries and watch history too, move the data folder to
the Trash. Your media files stay.

## If it doesn't work

- **There is no Open Anyway.** Open PleyServer once more, then look again within
  the hour.
- **Start Pley at Login is grayed out.** PleyServer runs from the disk image or
  the Downloads folder. Quit it, drag it to Applications, and open it there.
- **PleyServer opens the browser but shows no icon.** Another Pley runs already,
  such as Homebrew's. Stop it with `brew services stop pley`, then open
  PleyServer.
- **A library stays empty.** In **System Settings → Privacy & Security → Files &
  Folders**, let Pley open the folder or the drive. macOS can ask again after an
  update.
- **Other devices can't connect.** If the Mac's firewall is on, allow Pley in
  **System Settings → Network → Firewall → Options**.

For a lost password, see
[You forgot your password](../troubleshooting/connection.md#you-forgot-your-password).
For anything else, see [Find your problem](../troubleshooting.md).
