# Naming music and audiobooks

Pley reads the tags inside music and audiobook files first, and folder names for
what the tags leave out. Copy the patterns below, and check the tags that matter
when an album or a book comes out wrong.

[Supported formats](../reference/formats.md) lists the file types. To listen, see
[Music and audiobooks](../watch/music-and-audiobooks.md).

## Music

Make a folder for each artist, with a folder for each album:

```text
music/
└── The Lowlights/
    ├── artist.jpg
    ├── Night Ferry (2020)/
    │   ├── 01 - Lantern Song.flac
    │   ├── 02 - Low Water.flac
    │   └── cover.jpg
    └── Harbor Songs (2023)/
        ├── 1-01 Breakwater.flac
        └── 2-01 Undertow.flac
```

`1-01` is disc 1, track 1.

### Tags that matter

| Tag | What Pley does with it |
|---|---|
| Album artist | Groups albums under one artist. Without it, the name of the artist's folder counts |
| Album | Groups tracks into an album |
| Artist | Shown on the track when it differs from the album artist |
| Title, track, disc | The track's name and place |
| Date, genre | The album's year and genre |

For a compilation, set the album artist of every track to `Various Artists`.

### Albums on several discs

Keep all the discs in one folder and name the files `1-01`, `2-01`, as above.

If each disc has a folder of its own, give every track the same album and album
artist, and its disc number. Without those tags, each folder becomes an album.
Put `cover.jpg` in each disc's folder: Pley doesn't look for it above them.

### Details and pictures

Pley gets genres, release dates and missing covers from MusicBrainz and the Cover
Art Archive, unless you turn off **Settings → Metadata → Music metadata**. Files
tagged with MusicBrainz Picard are matched exactly. The first look-up takes about a
second for each album, so a large library's genres and covers can take an hour or
more. You can play everything meanwhile. Artists' pictures need
[a fanart.tv key](metadata.md#get-artists-pictures).

Your own pictures (`.jpg`, `.png` or `.webp`) come before the cover inside the
files and downloaded ones:

| For | Name | Where |
|---|---|---|
| Album cover | `cover`, `folder`, `front`, `album` or `poster` | The album's folder |
| Artist's picture | `artist`, `folder`, `poster` or `cover` | The artist's folder |
| Artist's background | `fanart`, `backdrop`, `background` or `art` | The artist's folder |

## Audiobooks

Audiobooks need a library of their own, of the type **Audiobooks**, which you add
in the web or desktop app. They play there, on Android and in Kodi. Profiles with
an age limit don't see them.

Put an author's books in one folder, and a series in a folder inside it:

```text
audiobooks/
└── Ada Marsh/
    ├── Low Water.m4b
    ├── The Glass Pier/
    │   ├── 01 - The Harbor.mp3
    │   ├── 02 - The Storm.mp3
    │   └── cover.jpg
    └── Harbor Lights/
        ├── Book 1 - The Salt Road (2016) {Jo Reed}/
        │   ├── 01 - Chapter 1.mp3
        │   └── 02 - Chapter 2.mp3
        └── Book 2 - The Tide Clock (2018) {Jo Reed}/
            ├── CD 1/
            │   └── 01.mp3
            └── CD 2/
                └── 01.mp3
```

- **An `.m4b` file is a book**, with the chapters inside it. Several with the same
  album tag in one folder are parts of one book.
- **Other audio files in a folder are parts of one book.** Keep each book's files
  in a folder of their own.
- **Folders such as `CD 1`, `Disc 2` or `Part 3`** belong to the book above them.

The second folder, `Harbor Lights` here, is the series. In the name of a book's
folder, `Book 1 -`, `Vol. 1 -` or `1 -` is its place in the series, `(2016)` its
year and `{Jo Reed}` its narrator. For an `.m4b` without an album tag, write them
in the file's name too, and give the file a folder of its own.

### Audiobook tags

Pley reads the tags of a book's first file.

| For | Tags, the first one found |
|---|---|
| Title | `album` |
| Authors | `album_artist`, `author`, `artist` |
| Narrators | `narrator`, `narrated_by`, `composer` |
| Series | `series`, `movementname`, or `grouping` written as `Harbor Lights #2` |
| Place in the series | `series-part`, `movement`, `part` |
| Year, genre | `date`, `genre` |
| Summary | `description`, `synopsis`, `comment` |
| Audible id | `asin`, `audible_asin` |

Separate several authors or narrators with `;`, `&` or `/`.

### Details and covers

Open Library fills in a missing summary, year and cover. For a book with an
Audible id (ASIN), Audnexus adds narrators, series and genres. Tags in the files
win. To use neither service, turn off **Settings → Metadata → Audiobook
metadata**.

For your own cover, put `cover.jpg` or `folder.jpg` in the book's folder. Beside
an `.m4b` that shares its folder with other books, name it after the file:
`Low Water.jpg`.

## If it doesn't work

- **An album is split in two.** Its tracks have different album artists or album
  names. Give them all the same tags.
- **An album is called CD 1, or its artist has the album's name.** The files in
  its disc folders lack the album or album artist tag.
- **Several books became one.** Their files share a folder. Give each book its
  own folder.
- **A book has the wrong cover or summary.** Open it, choose
  **More actions → Fix match…** and search by title or Audible ASIN.
- **You changed tags, and nothing happens.** Scan the library. If fields stay as
  they were, they were [edited in Pley](metadata.md#edit-details).
