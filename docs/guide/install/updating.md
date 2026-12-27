# Update Pley, or go back to an older version

Pley doesn't tell you when a new version is out, and doesn't update by itself.
You install the new version over the old one, and your accounts, libraries and
watch history stay.

## Check for a new version

The [download page](https://pley.media/download) has the newest version of the
server and of each app. To see which one your server has, open **Settings →
Dashboard** as an administrator and look for **Version** under **System**.

![System on Pley's Dashboard, with the versions of the server, the web app and the transcoder](../../images/guide/version.webp)

To hear of new versions, open
[Pley on GitHub](https://github.com/pley-media-server/pley), sign in, and choose
**Watch → Custom → Releases**. GitHub then sends you each release, with what
changed. A feed reader can follow
`https://github.com/pley-media-server/pley/releases.atom`.

## Update the server

Pley restarts during an update, so choose a moment when nobody is watching.

| Where Pley runs | How to update |
|---|---|
| [Docker Compose](docker.md#update) | `docker compose pull && docker compose up -d` in the folder with the compose file |
| [Docker, with `docker run`](docker.md#update) | Pull the new image, then replace the container |
| [Docker, set up with `setup.sh`](../../../deploy/docker/README.md) | `git pull && ./setup.sh` in `deploy/docker` |
| [Unraid](unraid.md#update) | **Docker** tab → **Check for Updates**, then **apply update** beside Pley |
| [Synology](synology.md#update) | **Package Center → Manual Install** with the new `.spk`, or a command with Container Manager |
| [Windows](windows.md#update) | Run the new installer, and check its **Network** page |
| [Mac, PleyServer](macos.md#update) | Choose **Quit Pley** in the menu bar, then drag the new PleyServer to Applications |
| [Mac, Homebrew](macos.md#update) | `brew update && brew upgrade pley`, then `brew services restart pley` |
| [Linux](linux.md#update) | Replace the programs, then restart the service |

## Update the apps

Update the server first: a new app can need a newer server. Then install the new
version of the app over the old one. If you remove the old one first, you have to
sign in again.

| App | How to update |
|---|---|
| [Web browser](../apps/web.md) | Reload the page. The web app comes with the server |
| [Android phone or tablet](../apps/android.md) | Open the new `.apk` on the device |
| [Samsung TV](../apps/samsung.md) | Sign the new package with the same certificate, then install it |
| [Computer](../apps/desktop.md), [Android TV or Fire TV](../apps/android-tv.md), [LG TV](../apps/lg.md), [Roku](../apps/roku.md), [Kodi](../apps/kodi.md) | Install the new file the way you did the first one |

## The copy made before a database change

Some updates change Pley's database. Before one does, Pley writes a checked copy
to `backups` in the [data folder](../reference/data-folder.md). Its name has the
date and time in UTC and ends in `-before-upgrade.db`. If Pley can't write the
copy, it doesn't start, and the database stays as it was.

Pley keeps only the newest of these copies. It holds accounts, libraries, settings
and watch history. For the rest, such as posters, see
[Back up and restore Pley](../server/backups.md).

## Go back to an older version

An older version can't open a database that a newer one has changed, so you put
the copy back first. You lose what happened since the update, such as plays and
new accounts. The copy takes you back to the version you had before that update,
and no further.

1. Look for the `-before-upgrade.db` file in `backups`. If there is none, or it is
   older than your update, the database hasn't changed:
   [stop Pley](../server/backups.md#stop-start-or-restart-pley) and go to step 3.
2. Put the copy back as in
   [Restore a backup](../server/backups.md#restore-a-backup), but leave out the
   last step, which starts Pley. The newer version would change the database
   again.
3. Install the older version:

   | Where Pley runs | How to install the older version |
   |---|---|
   | Docker | Change the image to `ghcr.io/pley-media-server/pley:<version>`. Then run `docker compose up -d`, or `docker rm pley` and your `docker run` command |
   | Unraid | Edit the container, change **Repository** to `ghcr.io/pley-media-server/pley:<version>` and click **Apply** |
   | Docker, set up with `setup.sh` | In `.env`, set `PLEY_IMAGE` to the image above and `PLEY_PULL_POLICY=missing`, then run `docker compose up -d` |
   | Synology, the package | Uninstall Pley and choose **Keep it**, then use **Manual Install** with the older `.spk` |
   | Windows, Linux | Install the older file as you would a new one |
   | Mac | Drag the older PleyServer to Applications and open it. Homebrew has only the newest version, but PleyServer uses the same data |

The [releases page](https://github.com/pley-media-server/pley/releases) has the
older files. A release holds only what changed in it, so look for one with
`pley-server` files: `<version>` is the number in their names.

In Docker and on Unraid, Pley stays on that version until you change the image back
to `latest`.

## If it doesn't work

When Pley doesn't start, its log says why. For where that is, see
[Read the log](../server/monitoring.md#read-the-log).

- **`could not back up the database before upgrading it`.** The disk is full, or
  Pley can't write to `backups`. Make room, then start Pley again.
- **`was previously applied but is missing`.** This version is older than the
  database. Install the newer version again, or put the copy back as above.
- **Phones and TVs can't connect after an update on Windows.** The installer went
  back to the networks chosen in it the time before. Set **Settings → Network →
  Listen on** to **Every network**.

For anything else, see [Find your problem](../troubleshooting.md).
