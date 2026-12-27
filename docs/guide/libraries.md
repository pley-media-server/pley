# Add and scan libraries

A library is one or more folders with the same kind of media: movies, TV shows,
music or audiobooks. A [mixed library](#mix-movies-and-tv-shows) holds both movies
and shows. Administrators add and change them in the web and desktop
apps. On an Android phone or tablet, you can add any library except audiobooks under
**Me → Manage server**. Pley never changes, moves or deletes your media files.

If you're coming from Plex, you can [import your libraries](moving-from-plex.md)
with everything you've watched.

## Add a library

1. Open **Settings → Libraries** and choose **Add library**.
2. Choose the **Type**. You can't change it later, except to turn a movie or TV
   library into a mixed one.
3. Type a **Name**, such as `Kids movies`.
4. Under **Folders**, choose **Browse…**, open the folder and choose **Select this
   folder**. In Docker and on Unraid, open the path inside the container, such as
   `/media/movies`. If it isn't there, [give the container your
   media](install/docker.md#media-folders) first.
5. Add another folder if the library is spread over several drives.

   ![The Add library window, with the type Movies, a name and a folder filled in](../images/guide/add-library.webp)

6. Choose **Add library**.

The scan starts at once. Titles appear while it runs, and their posters and
summaries follow. Movies need
[a TMDB key](libraries/metadata.md#add-a-tmdb-api-key) for those.

| Type | Recommended layout |
|---|---|
| **Movies** | `Orbit (2025)/Orbit (2025).mkv` |
| **TV Shows** | `Paper Lanterns/Season 01/Paper Lanterns - S01E01.mkv` |
| **Music** | `Artist/Album/01 - Track.flac` |
| **Audiobooks** | `Author/Book Title/01 - Chapter.mp3` |
| **Mixed library** | Movies and shows as above, in one folder or several |

More examples: [Naming movies and shows](libraries/naming.md) and
[Naming music and audiobooks](libraries/music-and-audiobooks.md).

## Mix movies and TV shows

Use a mixed library for folders that hold both, such as documentaries:

```text
Documentaries/
├── Deep Water (2020)/
│   └── Deep Water (2020).mkv
└── Coastlines/
    └── Season 01/
        └── Coastlines - S01E01.mkv
```

1. Open **Settings → Libraries** and choose **Add library → Mixed library**. For a
   movie or TV library you already have, choose **More actions → Edit** and tick
   **Mixed library**. You can't turn it off again once you've saved.
2. Beside each folder, choose what it holds:

   | Choice | What Pley does |
   |---|---|
   | **Automatic** | Tells movies and shows apart by their names |
   | **Movies** or **TV Shows** | Takes everything in the folder for that kind |

3. Choose **Add library** or **Save changes**. Pley scans the folders.

With **Automatic**, a video is an episode if its name has a number such as `S01E01`
or `1x02`, or if it's in a season folder inside a show's folder. A show's
`tvshow.nfo` counts too, unless you turned off [NFO files](libraries/metadata.md#use-nfo-files). Any
other video is a movie. If Pley takes one for the wrong kind, add the season and
episode to its name, or put it in a folder of its own kind.

In the web and desktop apps, the library's page has two more tabs. **Folders**
follows the folders on your drive, and **Playlists** has your playlists with a title
from this library.

## Keep libraries up to date

Pley looks for new, changed and deleted files by itself. The first two rows are
settings in **Settings → Server → Library scanning**, which has
[a few more](reference/settings.md#library-scanning).

| How | When Pley scans | Default |
|---|---|---|
| **Watch folders for changes** | About ten seconds after the last change | On |
| **Periodic scan interval** | At a set interval, in minutes, up to 10,080 (a week). 0 turns it off | 360 (6 hours) |
| [Radarr and Sonarr](integrations/radarr-sonarr.md) | When they tell Pley about a file | Off until you connect them |

A network share often doesn't report changes, so new files on a NAS can wait for
the periodic scan. Shorten the interval if that takes too long.

Pley leaves out hidden files and folders, recycle bins, and in movie and TV
libraries `sample` folders and small sample files.

## Scan now

- To scan one library, choose **Scan** on its card in **Settings → Libraries**.
- To scan them all, choose **Scan all**.

A scan reads only new and changed files. To read every file again and fetch all
details again, choose **More actions** (the **…** button) **→ Force full rescan**
on the library's card. That takes much longer.

## Change, sort or delete a library

These are in **Settings → Libraries**.

| To | Do this |
|---|---|
| Rename it, or add or remove folders | **More actions → Edit**. Titles in a folder you remove leave Pley, and their files stay |
| Change the order everyone sees | Drag the cards, or use their arrows |
| Change the picture that Jellyfin apps show for it | **More actions → Cover…** |
| Delete it | **More actions → Delete**. Its watch history goes too, and your files stay |

## Rename or move files

You can rename files and move them between the folders of a library. Pley
recognizes them by their content and keeps progress, watch history, ratings, My
List, playlists, collections, added subtitles and edits. A file you move to
another library starts over there.

If a whole folder gets another path, as on a new drive, choose **More actions →
Edit**. Add the new path and remove the old one before you save, so that Pley
sees both changes in one scan.

## Remove a movie or episode

Pley has no button for this. Delete the file, or move it out of the library's
folder, and the title leaves Pley at the next scan. If it comes back to the same
library within 180 days, it gets its progress, watched mark and rating back. This
needs [a match](libraries/metadata.md): a title Pley never matched starts over.

To hide a title from some people instead, use
[a label](server/age-limits.md#always-show-or-hide-a-title).

## When a drive goes offline

Titles stay in Pley while their drive or NAS is away, and play again once it's
back. If it won't come back, take its titles out:

| What is gone | Do this |
|---|---|
| A drive with one of the library's folders | In **Settings → Libraries**, choose **More actions → Edit**, remove the folder and save. If the library has no other folder, delete the library |
| A drive inside one of those folders | In **Settings → Troubleshooting → Health**, choose **Check again**, then **Remove titles** beside the folder |
| The files, because you emptied a library folder on Windows | Put a video in it and scan, or remove the folder from the library |

The titles leave everyone's lists too.

> [!WARNING]
> A pool of disks such as mergerfs hides a missing disk. Its files look deleted,
> so the next scan removes their titles. Before you take a disk out of the pool, turn
> off **Watch folders for changes** and set **Periodic scan interval** to 0.

## Play videos from web addresses (.strm)

A `.strm` file is a text file that holds the address of a video, for a movie or TV
library.

1. In **Settings → Server → Library scanning**, turn on **.strm files** and save.
2. Name each file like a movie or an episode, and put the address in it:

   ```text title="Orbit (2025).strm"
   https://media.example.com/orbit.mkv
   ```

The address must be `http://` or `https://` and lead to a media file. The full
path of a video on the server works too. Playlists (`.m3u8`), network paths such
as `\\nas\movies` and paths relative to the file don't.

Pley skips lines that start with `#`. If the site needs headers, put them after
the address:
`https://media.example.com/orbit.mkv|User-Agent=VLC&Referer=https://example.com/`.

Pley finds a video's length, audio and subtitles when someone first opens it, or
after each scan if you turn on **Preload media info from .strm files**. These
videos have no seek previews or intro detection. If you turn **.strm files** off,
their titles leave Pley.

## If it doesn't work

- **The library stays empty.** Pley can't open the folder, or it's another path
  in the container. See
  [Missing or wrong titles](troubleshooting/library.md#the-library-is-empty).
- **A title is there, but its subtitles or audio tracks aren't listed.** Wait
  until the scan is past **Analyzing media**. If they're still missing, choose
  **Force full rescan**.
- **New files don't appear.** Scan the library, then check the file's name and
  type: see
  [Missing or wrong titles](troubleshooting/library.md#new-files-dont-show-up).
