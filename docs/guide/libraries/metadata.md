# Metadata and artwork

Pley looks up posters, summaries, ratings and cast for what's in your libraries.
Administrators choose where they come from, and can correct any title by hand in
the web and desktop apps.

## Where details come from

| Source | What it gives | Needs a key |
|---|---|---|
| TMDB | Movies, collections and TV shows | Yes, free |
| TheTVDB | TV shows | No |
| TVmaze | TV shows, in English and without age ratings | No |
| MusicBrainz, Cover Art Archive | Albums: genres, release dates and missing covers | No |
| fanart.tv | Artists' pictures and backgrounds | Yes, free |
| Open Library | Audiobooks: missing summaries, years and covers | No |
| Audnexus | Audiobooks with an Audible id: narrators, series and genres | No |

Pley uses the first of these that has the detail:

1. What you changed in Pley.
2. NFO files beside movies and shows, and tags in music and audiobooks.
3. The sources in the table above.
4. The names of the files and folders.

## Add a TMDB API key

Movies need a key to get posters and summaries. So do collections from TMDB,
**Fix match…** for movies and shows, a choice of posters, and
[requests](../watch/requests.md).

1. On a computer, make a free account at
   [themoviedb.org](https://www.themoviedb.org) and sign in.
2. Open [themoviedb.org/settings/api](https://www.themoviedb.org/settings/api),
   ask for a key and accept TMDB's terms. The form asks about an application:
   describe your Pley server, and give `http://localhost:7539` as its address.
3. Copy the API key. The longer read access token works too.
4. In Pley, open **Settings → Metadata**, paste it into **TMDB API key** and choose
   **Test**, then **Save**. During setup, paste it under **Movie details** and
   choose **Continue** instead.

Pley scans your libraries and fills in what's missing.

## Choose where TV shows come from

Shows need no key. In **Settings → Metadata**, set **TV shows** to:

- **Automatic**: TMDB if you added a key, and TheTVDB otherwise.
- **TMDB**, **TheTVDB** or **TVmaze**: always that one.

Changing the source fetches every show again. **Titles and summaries** sets the
language for TMDB and TheTVDB. **TheTVDB PIN** is only for people who subscribe
to TheTVDB. Age ratings follow the country in **Settings → Server → Country**.

## Get artists' pictures

1. Get a free personal key at
   [fanart.tv/get-an-api-key](https://fanart.tv/get-an-api-key/).
2. Paste it into **Settings → Metadata → fanart.tv API key**.
3. Choose **Test**, then **Save**.

Keep **Music metadata** on: Pley needs MusicBrainz to know which artist it is.

## Subtitles and intro times from the web

**Settings → Metadata** has two more services, both off at first:

- **OpenSubtitles API key** lets people
  [find missing subtitles](../watch/subtitles-and-audio.md#find-missing-subtitles)
  from the player. Create the key at
  [opensubtitles.com/consumers](https://www.opensubtitles.com/consumers).
- **Use TheIntroDB** takes the times of episodes' intros and credits from a
  community list, for **Skip Intro** and **Skip Credits**. It needs **Settings →
  Server → Detect intros and credits**, which is on unless you turned it off.

## Use NFO files

Pley reads the `.nfo` files that Kodi, Jellyfin, Emby, Radarr, Sonarr and similar
programs write beside movies and shows. It never changes them.

| For | File |
|---|---|
| Movie | `<file name>.nfo`, or `movie.nfo` in the movie's own folder |
| Show | `tvshow.nfo` in the show's folder |
| Season | `season.nfo` in the season's folder |
| Episode | `<file name>.nfo` |

An id in the file decides the match, and its other details replace the ones from
the source. A short file is enough to settle a match:

```xml title="Orbit (2025).nfo"
<movie>
  <title>Orbit</title>
  <year>2025</year>
  <uniqueid type="tmdb">12345</uniqueid>
</movie>
```

Pley takes the title, original title, sort title, year, release date, summary,
tagline, content rating, genres, studio and rating. It leaves out cast, sets, tags,
watched marks and picture addresses. With `<lockdata>true</lockdata>`, it doesn't
look the title up online at all.

To ignore these files, turn off **Settings → Metadata → NFO files**.

## Fix a wrong match

This works for movies, shows and audiobooks. Movies and shows need
[a TMDB key](#add-a-tmdb-api-key) for it.

1. Open the title's page and choose **More actions** (the **…** button) **→ Fix
   match…**.
2. Change the **Title** or the **Year** and choose **Search**. For an audiobook,
   type its title or Audible ASIN, and its **Author**.
3. Click the right one.

   ![The Fix match window, with a title and a year typed in and the movies found](../../images/guide/fix-match.webp)

To go back, open **Fix match…** again and choose **Undo Fix Match**. Artists and
albums can't be matched by hand: correct the
[tags in their files](music-and-audiobooks.md#tags-that-matter).

## Edit details

1. On the title's page, choose **More actions → Edit details…**.
2. Change what you like. Separate genres with commas.
3. Choose **Save**.

Pley locks the fields you change, so looking the title up again doesn't replace
them. To have Pley fill in a field again, click its lock, then **Save**.

![The Edit details window, with a closed lock beside the field that was changed and a label](../../images/guide/edit-details.webp)

## Change a poster or background

1. On the title's page, open **More actions** and pick **Choose poster…**,
   **Choose background…**, **Choose thumbnail…** (episodes) or **Choose cover…**
   (audiobooks).
2. Click a picture, or **Upload a picture…** of your own, up to 25 MB.

**Use automatic artwork** in the same window goes back to Pley's choice. For
artists and albums, and for movies and shows without a TMDB key, you can only
upload. You can also keep pictures
[beside your files](naming.md#posters-and-other-artwork).

## Label titles

A label is a word only administrators see. It lets a profile see a title above
its age limit, or hides one from it: see
[Kids and age limits](../server/age-limits.md).

Add labels under **More actions → Edit details… → Labels**. Movies, shows,
seasons, episodes, artists and albums can have them.

## If it doesn't work

- **Movies have no posters or summaries.** There's no TMDB key, or TMDB refuses
  it. **Settings → Troubleshooting → Health** says which.
- **One title has no details.** Pley tries again after a day, then less often.
  **More actions → Refresh metadata** tries at once. If nothing comes, use **Fix
  match…**, or [put its id in its name](naming.md#add-an-id-to-get-the-right-match).
  **Refresh metadata** also updates a summary that is out of date.
- **An NFO file you changed does nothing.** See
  [Changes to an NFO file don't show](../troubleshooting/library.md#changes-to-an-nfo-file-dont-show).

For anything else, see [Missing or wrong titles](../troubleshooting/library.md).

## Credits

This product uses the TMDB API but is not endorsed or certified by TMDB. TV
data from TVmaze is licensed
[CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). TV metadata
from TheTVDB; please consider adding missing information or subscribing.
Music data from MusicBrainz is public domain (CC0); covers from the Cover Art
Archive and artists' pictures from fanart.tv belong to their owners. Open
Library's data is public domain (CC0); audiobook data and covers from Audnexus
belong to their owners.
