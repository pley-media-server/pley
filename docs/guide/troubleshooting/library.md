# Missing or wrong titles

Fix a library that stays empty, files that don't show up, movies matched to the
wrong title and deleted files that are still listed. The fixes are for
administrators, in the web app or the desktop app.

## The library is empty

Open **Settings → Troubleshooting** and choose **Check again**. Pley then looks
into each library folder and says under **Health** what is wrong:

| Health says | What to do |
|---|---|
| The folder **doesn't exist** | In Docker, use the folder's path in the container, such as `/media/movies`. Elsewhere, check the spelling |
| The folder **can't be read**, or the last scan **couldn't read some folders** in it | Let Pley's user read it, as shown below |
| The folder **is empty. Is its drive connected?** | Connect the drive, or fix the path mounted into the container |
| The folder **doesn't answer. Is its drive or NAS on?**, or the last scan **couldn't reach** it | Turn on the NAS, and check the network share |

**Folder … does not exist or is not accessible**, when you add a library, has the
same causes as the first two.

In Docker, Health says nothing about a folder that was empty from the start. Look
into it from the container:

```sh
docker exec pley ls /media/movies
```

If this lists nothing, the path on the left of `:/media` is wrong. Docker makes an
empty folder when that path doesn't exist. See
[Media folders](../install/docker.md#media-folders).

To let Pley read a folder:

| Pley runs on | What to do |
|---|---|
| Docker | Set `PUID` and `PGID` to a user and group who can read the files. `ls -ln /srv/media` shows the numbers |
| Unraid | Pley runs as user 99 and group 100. **Tools → New Permissions** sets a share's files to match |
| Synology | **Control Panel → Shared Folder → Edit → Permissions → System internal user**: give `pley` **Read only** |
| Windows | A service doesn't see mapped drives such as `Z:`. Use `\\nas\movies`, and give Pley [a user the NAS knows](../install/windows.md#let-pley-read-your-media) |
| Linux service | Let the `pley` user read the files and open each folder above them, as in [Linux](../install/linux.md#let-pley-read-your-media) |

Then choose **Scan** beside the library in **Settings → Libraries**.

## New files don't show up

1. In **Settings → Libraries**, choose **Scan** beside the library. If the files
   then appear, Pley isn't told of changes in that folder, which is common on
   network shares. It still scans every 6 hours. To scan more often, see
   [Keep libraries up to date](../libraries.md#keep-libraries-up-to-date).
2. Check the file's name and place against
   [Naming movies and shows](../libraries/naming.md). A show's folder has to sit
   directly in the library's folder.
3. Check that it isn't a file Pley leaves out:

| Left out | Examples |
|---|---|
| Disc images and DVD folders | `.iso`, `.vob` |
| Samples | A `sample` folder, or a sample file under 500 MB |
| Hidden files | Names that start with a dot |
| `.strm` files | Until you turn on **Settings → Server → .strm files** |

A file with several episodes in it is listed as the first one.

## Movies have no posters or summaries

Movies need a TMDB key, which is free. Shows don't. See
[Add a TMDB API key](../libraries/metadata.md#add-a-tmdb-api-key). If **Health**
says **TMDB refused the key**, copy the key again.

## A movie or show is matched to the wrong title

Open the title and choose **More actions → Fix match…**. The steps are in
[Fix a wrong match](../libraries/metadata.md#fix-a-wrong-match). If nothing fits,
search again without the year.

To keep the match right if you ever add the library again,
[put the id in the folder's name](../libraries/naming.md#add-an-id-to-get-the-right-match),
as in `Orbit (2025) {tmdb-12345}`.

## One movie shows twice, or two movies became one

Files with the same TMDB match in the same library become one movie with several
versions. Copies in two libraries always show twice.

- **It shows twice in one library:** use **Fix match…** on the copy with the
  wrong match.
- **Two movies became one:** use **Fix match…** on the wrong one.
- **A movie cut into `cd1` and `cd2`** can't be joined. The parts show as
  versions of the movie.

## Changes to an NFO file don't show

What you edited in Pley wins over the NFO file.

1. Choose **More actions → Edit details…** on the title. Open the lock beside each
   field the file should fill, then save.
2. In **Settings → Libraries**, choose **Scan** beside the library. **Refresh
   metadata** doesn't read the file again.
3. If nothing changes, check that **Settings → Metadata → NFO files** is on,
   that the file is under 1 MB, and that it has
   [the right name](../libraries/metadata.md#use-nfo-files).
4. If you chose the match by hand and the file names another title, choose **Fix
   match… → Undo Fix Match**.

## Deleted files still show

Pley removes a title at the next scan after its file is gone. It keeps the
titles when it can't reach the drive or share, so that nobody loses their place
in them.

If the drive is only off, connect it, and the titles play again. If it won't come
back, or you emptied a library folder on Windows, see
[When a drive goes offline](../libraries.md#when-a-drive-goes-offline).

## A title is missing for one person

If others see the title and you don't, ask an administrator to open your name in
**Settings → Users** and look at **Access**:

| Setting | What it hides |
|---|---|
| **Libraries** on **Only some** | Everything in the other libraries |
| **Age limit** | Titles above it, movies and shows without a rating, and all audiobooks |
| **Exceptions** with **Never show** | Titles with those labels |

While an import from Plex isn't finished, a library can be hidden from people with
**Never show** labels. **Settings → Libraries** says so, with **Show it now**.

If your app has no audiobooks for anyone, the app doesn't play them. See
[Compare the apps](../apps.md).
