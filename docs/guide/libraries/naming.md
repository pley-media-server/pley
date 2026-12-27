# Naming movies and shows

Pley reads the title, year, season and episode from the names of your files and
folders, then looks up the poster and details. Copy the patterns below. The names
that Radarr and Sonarr give work too, except for [daily shows](#daily-shows).

For albums and books, see [Naming music and audiobooks](music-and-audiobooks.md).

## Movies

Put the title and the year in the name of the folder and the file:

```text
movies/
├── Orbit (2025)/
│   └── Orbit (2025).mkv
├── Drama/
│   └── Saltwater (2022)/
│       └── Saltwater (2022).mkv
└── The.Night.Train.2019.2160p.WEB-DL.mkv
```

- A folder for each movie is best, as extras and artwork go in it. A file on its
  own works too, and so do folders within folders, such as `Drama` above.
- A file with a name like `movie.mkv` or `title_t00.mkv` takes its folder's name.

Pley doesn't read disc images (`.iso`) or folders copied from a DVD or Blu-ray.
Convert the disc to an `.mkv` file first.

## Versions and editions

Files with the same title and year are one movie. Its page starts on the file
with the highest resolution and has a **Version** menu for the others. Two files
of one episode work the same way. Put what tells those apart in brackets, as in
`Paper Lanterns - S01E01 [1080p].mkv`: after a hyphen, Pley can take the number for
another episode's.

![A movie's page with its Version menu](../../images/guide/versions.webp)

```text
Saltwater (2022)/
├── Saltwater (2022) - 1080p.mkv
├── Saltwater (2022) - 2160p.mkv
└── Saltwater (2022) {edition-Director's Cut}.mkv
```

Put any name you like in `{edition-…}`. The usual ones work without it when they
come after the year, as in `Saltwater (2022) Extended Edition.mkv`:

- Director's Cut, Final Cut, Ultimate Cut
- Extended, Theatrical or Unrated, alone or with Cut, Edition or Version
- Special Edition, Collector's Edition, Ultimate Edition
- Anniversary Edition, 25th Anniversary
- Uncut, Remastered, IMAX

In a name without a year, set the edition apart, as in
`Saltwater - Director's Cut.mkv` or `Saltwater (Uncut).mkv`.

A movie split into `cd1` and `cd2` shows as two versions. Join the files into
one to play it through.

## Shows

Each show has a folder, directly in the library's folder, with a folder for each
season:

```text
tv/
└── Paper Lanterns (2022)/
    ├── Season 01/
    │   ├── Paper Lanterns - S01E01.mkv
    │   ├── Paper Lanterns - S01E02 - The Ferry.mkv
    │   └── Paper Lanterns - S01E03-E04.mkv
    ├── Season 02/
    │   └── Paper Lanterns - S02E01.mkv
    └── Specials/
        └── Paper Lanterns - S00E01.mkv
```

> [!IMPORTANT]
> In `tv/Anime/Paper Lanterns`, Pley takes `Anime` for the show. If your shows are
> sorted that way, add `tv/Anime` and the folders beside it to the library instead
> of `tv`.

A show can be spread over several of the library's folders. Pley joins the parts
when the show's folder has the same name in each. Two different shows with the
same name need the year or an [id](#add-an-id-to-get-the-right-match) in the
folder's name, or an id in `tvshow.nfo`, or they become one.

### Episode names

| In the name | Example |
|---|---|
| Season and episode | `Paper Lanterns - S01E02.mkv` or `Paper Lanterns 1x02.mkv` |
| Two episodes in one file | `Paper Lanterns - S01E03-E04.mkv` |
| Episode only, in a season's folder | `Season 02/04 - The Ferry.mkv` |
| Date | `Paper Lanterns - 2024-05-01.mkv` |

A file with two episodes is listed as the first of them. Without a season in the
name or the folder, an episode goes in season 1. Number episodes in the order
they aired: DVD order gives them the wrong details.

Season folders can be called `Season 1`, `S01`, `Series`, `Staffel`, `Saison`,
`Temporada`, `Stagione`, `Seizoen` or `Sezon`, with the number.

### Specials

Put specials in `Specials` or `Season 00`, numbered `S00E01`, `S00E02` and so on.
Use the numbers that TMDB or TheTVDB gives them, or they get another special's
details.

### Daily shows

Write the date with the year first. Pley lists the episodes by date, with the year
as the season. The show gets its poster and summary, but its episodes often get no
title or picture. To get those, name the files by season and episode.

### Anime

Give each season its own folder and number its episodes from 1:
`Season 02/Paper Lanterns - 03.mkv`. Numbers that run on over all seasons, such as
`Paper Lanterns - 104.mkv`, get no episode details unless TMDB or TheTVDB counts
them that way too.

## Add an id to get the right match

When two titles share a name, put an id in the name. TMDB and IMDb have it in the
address of the title's page, and TheTVDB lists it on the page.

| Library | Where | Ids that work |
|---|---|---|
| Movies | The file or its folder | `{tmdb-12345}`, `{imdb-tt1234567}` |
| Shows | The show's folder | `{tmdb-12345}`, `{tvdb-12345}`, `{imdb-tt1234567}` |

For example: `Paper Lanterns (2022) {tvdb-12345}/Season 01/…`. You can also
[fix a wrong match](metadata.md#fix-a-wrong-match) without renaming anything.

## Trailers and extras

Put extras in a folder inside the movie's or show's folder. They appear under
**Extras** on its page, titled after their files. An extra beside the movie takes
the name of its kind, such as Trailer.

```text
Orbit (2025)/
├── Orbit (2025).mkv
├── Orbit (2025)-trailer.mkv
└── Behind The Scenes/
    └── Building the station.mkv
```

| Kind | Folder | Or at the end of the movie's file name |
|---|---|---|
| Trailer | `Trailers` | `-trailer` |
| Behind the scenes | `Behind The Scenes` | `-behindthescenes` |
| Deleted scene | `Deleted Scenes` | `-deleted` |
| Featurette | `Featurettes` | `-featurette` |
| Interview | `Interviews` | `-interview` |
| Scene | `Scenes` | `-scene` |
| Short | `Shorts` | `-short` |
| Anything else | `Extras`, `Bonus`, `Special Features` or `Other` | `-other` |

The movie needs a folder of its own for these folders to work. Don't use their
names to sort movies: a movie in a folder called `Shorts` counts as an extra.

## Subtitles

Give a subtitle file the video's name, then the language:

```text
Orbit (2025)/
├── Orbit (2025).mkv
├── Orbit (2025).en.srt
├── Orbit (2025).en.forced.srt
├── Orbit (2025).en.sdh.srt
└── Subs/
    └── French.srt
```

- The language is a two- or three-letter code or the English name.
- `forced` marks subtitles for foreign parts only, and `default` the ones to
  prefer. You can write `sdh` or `cc` for those made for people who are hard of
  hearing, but the **Subtitles** menu doesn't show it.
- Files in a `Subs` or `Subtitles` folder go with every video beside that folder.
  If there are several videos, make a folder for each:
  `Subs/<video's name>/English.srt`.
- Pley reads `.srt`, `.ass`, `.ssa`, `.vtt`, `.smi`, `.sup` and text `.sub`
  files, but not `.idx` with `.sub`.

> [!TIP]
> For Hindi, write `.hin` or `.hindi`. In a file name, `.hi` means hearing
> impaired.

## Posters and other artwork

Your own pictures (`.jpg`, `.png`, `.webp` or `.tbn`) are used before downloaded
ones.

| For | Name | Where |
|---|---|---|
| Movie poster | `poster`, `folder` or `cover` | The movie's own folder |
| Movie poster, several movies in a folder | `<file name>-poster` | Beside the file |
| Show poster | `poster`, `folder` or `cover` | The show's folder |
| Season poster | `poster`, or `season01-poster` | The season's folder, or the show's |
| Specials poster | `season-specials-poster` | The show's folder |
| Background | `fanart`, `backdrop` or `background` | The movie's or show's folder |
| Episode picture | `<file name>-thumb` | Beside the file |

An episode without any picture gets a frame from the video. A movie without a
poster shows a plain card, and gets a frame only in rows such as **Continue
Watching**.

## If it doesn't work

- **A title has the wrong name or poster.** Check the year in its name, then
  [fix the match](metadata.md#fix-a-wrong-match).
- **Seasons show up as separate shows.** Folders such as
  `Paper.Lanterns.S02.1080p` are directly in the library. Move them into one
  folder with the show's name.
- **One movie shows up twice.** Give both files the same title and year, or use
  **Fix match…** on the wrong one.
- **Several movies have the same poster.** A `poster.jpg` in a shared folder goes
  to every movie in it. Name it after the movie's file.
- **An episode is listed by its file name.** Pley found no number in it. Rename it
  with `S01E02`.
