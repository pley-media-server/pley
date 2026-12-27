# Move Pley to another computer

Move Pley to a new computer or NAS with its accounts, watch history, lists and
settings. You copy one folder, Pley's [data folder](../reference/data-folder.md),
and tell Pley where your media is. Pley is off for as long as the copy takes.

To find the data folder on your system and to stop and start Pley, see
[Stop, start or restart Pley](backups.md#stop-start-or-restart-pley).

## Move the data and your libraries

1. Put your media on the new computer, or connect the drive or share it's on. In
   Docker, mount it at the paths the old Pley used. You can then skip step 8,
   unless the old Pley ran on Windows.
2. **From Windows to another system only:** on the old computer, open **Settings →
   Server → Library scanning**. Note the **Periodic scan interval**, set it to 0
   and choose **Save**. Otherwise the new Pley scans before you can correct the
   folders in step 8, and can remove every title.
3. On the old computer, stop Pley and
   [copy its data folder](backups.md#copy-the-data-folder). Leave this Pley
   stopped: apps can't tell the two apart.
4. [Install Pley](../quick-start.md) on the new computer with your copy:
   - **Windows:** on Setup's **Data folder** page, tick **Copy the data of the
     Pley I used until now, from this folder:** and choose your copy.
   - **Anything else:** stop Pley before you create an account. Empty its data
     folder and put your copy there, such as with
     `sudo tar -xzf pley-backup.tar.gz -C /srv/pley`.
5. Give the files to the user that Pley runs as:
   - Linux: `sudo chown -R pley: /var/lib/pley`
   - Docker: `sudo chown -R 1000:1000 /srv/pley`, with your own `PUID` and
     `PGID` (`99:100` on Unraid)
   - Synology, the package: `sudo chown -R pley /var/packages/pley/var/`
   - Synology, Container Manager: `sudo chown -R 1026:100
     /volume1/docker/pley/config`, with the `PUID` and `PGID` of your Compose file
6. If the copy has a `pley.toml`, correct any path or address in it that belongs
   to the old computer.
7. Start Pley and sign in as before.
8. If your media is at another path, open **Settings → Libraries**. For each
   library, choose **More actions → Edit**, remove the old folders, add the new
   ones, and only then choose **Save changes**. Don't delete the library: that
   deletes its watch history.
9. If you did step 2, set the interval back once every library has its new
   folders.

Pley recognizes moved files by their content, so watch history, lists and edits
stay. If the server's address changed, connect each app to the new one.

## If it doesn't work

| What you see | What to do |
|---|---|
| Pley asks for a setup code | It found no database. Stop it, and check that `pley.db` is directly in the data folder it uses |
| Titles are missing after a move | Pley can't open the folders. See [Missing or wrong titles](../troubleshooting/library.md) |
| An app says another device answers at the address | `secret.key` or `server-id` is missing. Copy it from the old data folder and restart Pley, or sign in again |
