# Back up and restore Pley

Pley saves a copy of its database every day, on the same disk as the database.
Copy the data folder to another disk yourself. You need access to the computer
that runs Pley.

## What Pley backs up by itself

Once a day, Pley writes a checked copy of its database to `backups` in its
[data folder](../reference/data-folder.md). The name has the date and time in
UTC, such as `pley-2026-01-31-0412.db`. The three newest are kept.

To make one yourself, choose **Back up now** beside **Settings → Dashboard →
Storage → Database backups**, which also lists the copies. It counts among the
three, so it pushes out the oldest. To keep a copy, copy its file elsewhere.

![Storage on the Dashboard, with the copies of the database and Back up now](../../images/guide/backups.webp)

| In the daily copy | Not in it |
|---|---|
| Accounts and profiles | `secret.key` and `server-id` |
| Watch history, lists and ratings | `pley.toml`, with the network settings |
| Libraries, collections and edits | Posters and profile pictures |
| Settings | Subtitles you added, and recordings |

Before an update changes the database, Pley also saves a copy whose name ends in
`-before-upgrade.db`, for
[going back to an older version](../install/updating.md#go-back-to-an-older-version).

## Stop, start or restart Pley

Stop Pley before you copy, restore or move anything: a copy made while it runs
may be broken.

| Pley runs on | How to stop it | Data folder |
|---|---|---|
| Docker | `docker stop pley` | The folder mounted at `/config`, such as `/srv/pley` |
| Unraid | **Docker** tab, Pley's icon, **Stop** | `/mnt/user/appdata/pley` |
| Synology, the package | **Package Center**, Pley, **Stop** | `/var/packages/pley/var` |
| Synology, Container Manager | **Container Manager → Project**, `pley`, **Stop** | `/volume1/docker/pley/config` |
| Windows, as a service | `Stop-Service pley` in PowerShell, as an administrator | `C:\ProgramData\pley` |
| Windows, in the notification area | **Quit Pley** there | `%LOCALAPPDATA%\pley` |
| Mac | **Quit Pley** in the menu bar, or `brew services stop pley` | `~/Library/Application Support/pley` |
| Linux, as a service | `sudo systemctl stop pley` | `/var/lib/pley` |
| Linux, started by hand | **Quit Pley** in the tray, or <kbd>Ctrl</kbd>+<kbd>C</kbd> in its terminal | `~/.local/share/pley` |

- **To start it**, use the same command with `start` in place of `stop`, choose
  **Start** (**Run** on Synology), or open Pley again.
- **To restart it**, stop it, then start it.
- **For PowerShell as an administrator**, right-click the Start button and choose
  **Terminal (Admin)** or **Windows PowerShell (Admin)**.

If your data folder is elsewhere, **Settings → Dashboard** shows it as **Data
directory**.

## Copy the data folder

Do this regularly, and before you move Pley. Stop Pley, copy the whole folder to
another disk, and start Pley.

You can leave out `cache`, `transcode`, `logs` and `media`, which Pley makes
again. On Linux and with Docker, this command puts the rest in one file (replace
`/srv/pley` with your data folder):

```sh
sudo tar -czf pley-backup.tar.gz --exclude=./cache --exclude=./transcode \
  --exclude=./logs --exclude=./media -C /srv/pley .
```

`recordings`, your Live TV recordings, can be large: add `--exclude=./recordings`
to leave them out. On Unraid, the Appdata Backup plugin can copy the folder on a
schedule.

> [!IMPORTANT]
> Check that the copy has `secret.key`, which the daily copies don't. Without it,
> everyone with two-step sign-in needs a recovery code, and apps ask people to
> sign in again. Keep the copy private, as it holds your server's keys.

## Restore a backup

A backup replaces the whole database, so what happened since then is lost. Use
the version of Pley that made it, or a newer one. If the whole data folder is
gone, put your own copy back as in
[Move Pley to another computer](move.md).

1. [Stop Pley](#stop-start-or-restart-pley).
2. Replace the database with the commands below. Change the folder to your data
   folder, and `pley-2026-01-31-0412.db` to the name of your backup.
3. Start Pley.

<!-- tabs -->

#### Linux, Docker, NAS or Mac

On Linux, Docker and Synology (over [SSH](../install/synology.md#use-ssh)), run
`sudo -i` first. On a Mac, type the folder as
`~/Library/Application\ Support/pley`.

```sh
cd /srv/pley
cp -p backups/pley-2026-01-31-0412.db restored.db &&
  mkdir database-before-restore &&
  mv pley.db* database-before-restore/ &&
  mv restored.db pley.db
```

#### Windows

For a service, open PowerShell as an administrator. If Pley runs in the
notification area, the folder is `$env:LOCALAPPDATA\pley`.

```powershell
cd C:\ProgramData\pley
$backup = "backups\pley-2026-01-31-0412.db"
if (Test-Path $backup) {
  mkdir database-before-restore -ErrorAction Stop
  Move-Item pley.db* database-before-restore
  Copy-Item $backup pley.db
} else { "There is no $backup" }
```

<!-- /tabs -->

Some apps may ask you to sign in again. Once everything works, delete
`database-before-restore`.

## If it doesn't work

| What you see | What to do |
|---|---|
| Pley doesn't start | The backup may come from a newer version. Install that version, or restore an older backup |
| Pley asks for a setup code | It found no database. Stop it, and check that `pley.db` is in the data folder it uses |
| "The database is damaged" | Restore the newest backup. Pley makes no daily copies until you do |
| An app says another device answers at the address | `secret.key` or `server-id` is missing. Copy it from the old data folder and restart Pley, or sign in again |
