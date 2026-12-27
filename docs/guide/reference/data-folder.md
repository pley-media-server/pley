# Pley's data folder

Pley keeps its database, pictures, settings and logs in one folder. Your media is
somewhere else, and Pley only reads it. To copy or restore the folder, see
[Back up and restore Pley](../server/backups.md).

## Where it is

| Pley runs on | Data folder |
|---|---|
| Docker | `/config` in the container, which is the folder you mounted there, such as `/srv/pley` |
| Unraid | `/mnt/user/appdata/pley` |
| Synology, the package | `/var/packages/pley/var` |
| Synology, Container Manager | `/volume1/docker/pley/config` |
| Windows, as a service | `C:\ProgramData\pley` |
| Windows, in the notification area | `%LOCALAPPDATA%\pley` |
| Mac | `~/Library/Application Support/pley` |
| Linux, as a service | `/var/lib/pley` |
| Linux, started by hand | `~/.local/share/pley` |

**Settings → Dashboard** shows yours under **System**, as **Data directory**.

Keep it on a disk inside the computer, a fast one if you can. A database on a
network share can break.

## What's in it

| File or folder | What it holds | Can you delete it? |
|---|---|---|
| `pley.db`, `pley.db-wal`, `pley.db-shm` | The database: accounts, libraries, watch history, settings | No |
| `secret.key` | The key behind two-step sign-in and apps' sign-ins | No |
| `server-id` | How apps recognize the server | No |
| `pley.toml` | The [configuration file](configuration.md), if there is one | No |
| `metadata` | Posters, backgrounds, covers and photos | No |
| `avatars` | Profile pictures | No |
| `subtitles` | Subtitles people added | No |
| `recordings` | [Live TV recordings](../live-tv/recordings.md) | Only in Pley, under **Live TV → Recordings** |
| `backups` | Copies of the database | Yes, but keep the newest |
| `media` | Seek previews and chapter pictures | Yes. Pley makes them again, which can take days |
| `cache` | Resized pictures and other copies | Yes |
| `transcode` | Converted video and downloads being prepared | Yes |
| `logs` | The log, `pley.log`, and three older ones | Yes |
| `tmp` | Temporary files, on Windows only | Yes |
| `pley.lock` | Shows that Pley is running | Leave it |

> [!WARNING]
> [Stop Pley](../server/backups.md#stop-start-or-restart-pley) before you delete,
> copy or move anything here. A copy of `pley.db` made while Pley runs may be
> broken.

If `secret.key` is lost, people with two-step sign-in need a recovery code, apps ask
everyone to sign in again, and AirPlay devices have to be paired again.

## How big it gets

| Folder | Size |
|---|---|
| `recordings` | About 8 GB for an hour of HD |
| `media` | Grows with every movie and episode. Often the largest part without recordings |
| `metadata` | Grows with the number of titles. Each picture is stored once |
| `transcode` | The videos being watched, and up to 64 GB of converted downloads for 7 days after their last use |
| `backups` | Three daily copies of the database, and the last one made before an update |
| `logs` | 40 MB at most |

**Settings → Dashboard → Storage** shows the size of the pictures (`metadata`),
the generated files (`media`) and the cache. **Settings → Troubleshooting** warns
you when less than 5 GB of the disk is free, or less than a tenth of a small one.

## Free some space

- Choose **Clean up** in **Settings → Dashboard → Storage**. It deletes pictures and
  previews that nothing uses, and old cache files. Pley also does this each day and
  after a scan that removed titles.
- Turn off **Settings → Server → Previews for whole libraries**. Pley then makes
  seek previews only for titles people open. To remove those already made, stop
  Pley and delete `media`.
- Move the large folders to another disk, as below.

Pley deletes cached files by itself after 30 days, and those that take long to make
again, such as extracted subtitles, after 90.

## Move a part to another disk

| What | How |
|---|---|
| Converted video | **Settings → Transcoder → Transcode folder → Change…**. Pley uses it from its next start |
| Recordings | **Settings → Live TV → Recording → Recordings folder** |

Pley must be able to write in the new folder. A container and a service can't at
first: [Record to another disk](../live-tv/recordings.md#record-to-another-disk) shows
how to allow it on each system.

## Move the whole folder

On Windows, run Pley's Setup again and choose the new place on its **Data folder**
page. Setup offers to copy the data there.

Elsewhere, stop Pley, copy the folder, and tell Pley where it is before you start it:

| Pley runs on | How |
|---|---|
| Docker, Unraid | Change the computer's side of the `/config` folder, which is **Config** in Unraid's template |
| Linux, as a service | Run `sudo systemctl edit pley` and add the lines below. The folder must belong to the user `pley` |
| Mac | In the old folder, keep or make `pley.toml` and add `data_dir = "/Volumes/Media/pley"` |

```ini title="override.conf"
[Service]
Environment=PLEY_DATA_DIR=/srv/pley
ReadWritePaths=/srv/pley
```

Only one Pley can use a data folder at a time. A second one stops, and says that
"another Pley" uses the data directory.
