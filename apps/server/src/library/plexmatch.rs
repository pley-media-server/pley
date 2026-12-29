//! `.plexmatch` files: hints that say which show a folder is, and which
//! season and episode its files are, when their names don't. Plex reads
//! them, Sonarr writes them, and people write them by hand.
//!
//! ```text
//! # A comment.
//! title: Harbour Lights
//! year: 2015
//! tmdbid: 4242
//! season: 1
//! ep: 01: Landfall.mkv
//! ep: S01E02-E03: Extras/Storm.mkv
//! pattern: Part {se} - {ep} - *
//! ```
//!
//! A file speaks for its folder and those below it. The show's id, title and
//! year belong in the show's folder; a season folder's file may give them
//! too, and one that names another show than its show's folder is left out
//! ([`PlexMatches::show`]), as a folder is one show here.
//!
//! They come from wherever a library's files came from, so what is read is
//! bounded and checked, and a line that can't be read is skipped.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::ops::Bound;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, LazyLock};

use parking_lot::Mutex;
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

use super::LibraryKind;
use super::nfo::{self, NfoIds};
use super::parse::{parse_episode, parse_hinted_episode, season_from_dir, show_dir};
use super::scanner::ItemIds;
use super::walk::FoundFile;
use crate::util::normalize_key;

/// The most of a file read.
const MAX_BYTES: u64 = 1 << 20;
const MAX_EPISODES: usize = 20_000;
const MAX_PATTERNS: usize = 100;
/// The longest pattern read, in bytes.
const MAX_PATTERN: usize = 500;

/// Which show the files say a folder is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct ShowHint {
    pub title: Option<String>,
    pub year: Option<i32>,
    pub ids: NfoIds,
}

impl ShowHint {
    pub fn ids(&self) -> ItemIds {
        ItemIds::of_nfo("show", &self.ids)
    }

    fn has_ids(&self) -> bool {
        self.ids != NfoIds::default()
    }
}

/// The number an episode hint gives a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Number {
    /// `None`: the season of the file's folder.
    pub season: Option<i32>,
    pub episode: i32,
    /// The last episode of a file that holds several.
    pub end: Option<i32>,
}

/// What the `.plexmatch` files around an episode's file say of it.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct FileHint {
    pub title: Option<String>,
    pub year: Option<i32>,
    /// The season of the files in a folder, and that folder.
    pub season: Option<(i32, PathBuf)>,
    pub number: Option<Number>,
}

/// What one file says.
#[derive(Debug, Default)]
pub(super) struct PlexMatch {
    show: ShowHint,
    season: Option<i32>,
    /// By the path from the file's folder ([`path_key`]).
    episodes: HashMap<String, Number>,
    patterns: Vec<Pattern>,
}

/// `ep`'s numbers: `4`, `E04`, `SP04`, `S03E04`, `S01E01-E02-E03`,
/// `S03E12-S03E13`.
static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:s([0-9]{1,4})\s*e|(sp)|e)?([0-9]{1,5})((?:\s*-\s*(?:s[0-9]{1,4}\s*e|sp|e)?[0-9]{1,5})*)$")
        .unwrap()
});

fn number(text: &str) -> Option<Number> {
    let read = |text: &str| {
        let m = NUMBER.captures(text.trim())?;
        let season = if m.get(2).is_some() { Some(0) } else { m.get(1).and_then(|s| s.as_str().parse().ok()) };
        let episode: i32 = m[3].parse().ok()?;
        Some((season, episode, m[4].rsplit('-').next().map(str::to_owned).filter(|last| !last.trim().is_empty())))
    };
    let (season, episode, last) = read(text)?;
    // A file that runs into the next season is the first season's.
    let end = last
        .and_then(|last| read(&last))
        .filter(|(last, end, _)| (last.is_none() || *last == season) && *end > episode)
        .map(|(_, end, _)| end);
    Some(Number { season, episode, end })
}

/// How a path is looked up: from the file's folder down, in any case.
/// `None` for one that leads out of the folder.
fn path_key(path: &str) -> Option<String> {
    let path = if cfg!(windows) { path.replace('\\', "/") } else { path.to_owned() };
    let names: Vec<&str> = path.split('/').filter(|name| !matches!(*name, "" | ".")).collect();
    (!names.is_empty() && !names.contains(&"..")).then(|| names.join("/").to_lowercase())
}

/// `file` from `folder` down, with `/` between its names.
fn path_from(folder: &Path, file: &Path) -> Option<String> {
    let names: Option<Vec<&str>> = file
        .strip_prefix(folder)
        .ok()?
        .components()
        .map(|c| match c {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect();
    Some(names?.join("/"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokenKind {
    Season,
    Episode,
    Special,
    /// `214`: season 2, episode 14.
    SeasonAndEpisode,
}

/// A number in a pattern: `{ep}`, `{sp,1-3,+4}` (of 1 to 3, with 4 added),
/// `{ep,l2}` (of two digits at most).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Token {
    kind: TokenKind,
    range: Option<(i32, i32)>,
    offset: i32,
    digits: Option<usize>,
}

impl Token {
    fn read(text: &str) -> Option<Self> {
        let mut parts = text.split(',').map(str::trim);
        let kind = match parts.next()?.to_ascii_lowercase().as_str() {
            "s" | "se" | "season" => TokenKind::Season,
            "e" | "ep" | "episode" => TokenKind::Episode,
            "sp" | "special" => TokenKind::Special,
            "see" => TokenKind::SeasonAndEpisode,
            _ => return None,
        };
        let mut token = Token { kind, range: None, offset: 0, digits: None };
        for part in parts {
            if let Some(digits) = part.strip_prefix(['l', 'L']) {
                token.digits = Some(digits.parse().ok().filter(|digits| (1..=5).contains(digits))?);
            } else if part.starts_with(['+', '-']) {
                token.offset = part.parse().ok()?;
            } else {
                let (from, to) = part.split_once('-')?;
                let range: (i32, i32) = (from.trim().parse().ok()?, to.trim().parse().ok()?);
                token.range = Some(range).filter(|(from, to)| from <= to);
                token.range?;
            }
        }
        // A season and an episode take three digits.
        (kind != TokenKind::SeasonAndEpisode || token.digits.is_none_or(|digits| digits >= 3)).then_some(token)
    }

    fn regex(&self) -> String {
        match self.kind {
            TokenKind::SeasonAndEpisode => format!("([0-9]{{3,{}}})", self.digits.unwrap_or(4)),
            _ => format!("([0-9]{{1,{}}})", self.digits.unwrap_or(5)),
        }
    }
}

/// A hint for every file whose path it matches, from the file's folder
/// down: `*` stands for any part of a name, a backslash takes the next
/// character as it is, and the extension may be left out.
#[derive(Debug)]
struct Pattern {
    regex: Regex,
    tokens: Vec<Token>,
}

impl Pattern {
    fn read(text: &str) -> Option<Self> {
        if text.len() > MAX_PATTERN {
            return None;
        }
        let mut regex = String::from("^");
        let mut tokens = Vec::new();
        let mut chars = text.chars();
        while let Some(c) = chars.next() {
            match c {
                // As little as fits: a number after it is taken whole.
                '*' => regex.push_str("[^/]*?"),
                '{' => {
                    let rest = chars.as_str();
                    let end = rest.find('}')?;
                    let token = Token::read(&rest[..end])?;
                    regex.push_str(&token.regex());
                    tokens.push(token);
                    chars = rest[end + 1..].chars();
                }
                '\\' => regex.push_str(&regex::escape(chars.next()?.encode_utf8(&mut [0; 4]))),
                c => regex.push_str(&regex::escape(c.encode_utf8(&mut [0; 4]))),
            }
        }
        regex.push_str(r"(?:\.[^./]+)?$");
        // One without an episode's number says nothing.
        if tokens.iter().all(|token| token.kind == TokenKind::Season) {
            return None;
        }
        let regex = RegexBuilder::new(&regex).case_insensitive(true).size_limit(1 << 18).build().ok()?;
        Some(Pattern { regex, tokens })
    }

    fn number(&self, path: &str) -> Option<Number> {
        let found = self.regex.captures(path)?;
        let (mut season, mut episode) = (None, None);
        for (i, token) in self.tokens.iter().enumerate() {
            let number: i32 = found[i + 1].parse().ok()?;
            if token.range.is_some_and(|(from, to)| number < from || number > to) {
                return None;
            }
            let number = number.checked_add(token.offset).filter(|number| *number >= 0)?;
            match token.kind {
                TokenKind::Season => season = season.or(Some(number)),
                TokenKind::Episode => episode = episode.or(Some(number)),
                TokenKind::Special => (season, episode) = (Some(0), Some(number)),
                TokenKind::SeasonAndEpisode => (season, episode) = (Some(number / 100), Some(number % 100)),
            }
        }
        Some(Number { season, episode: episode?, end: None })
    }
}

/// The id in `tmdb://4242`, `tvdb://…` or `imdb://…`. Plex's own
/// (`plex://…`) name nothing that other sources know.
fn guid(ids: &mut NfoIds, text: &str) {
    let Some((source, id)) = text.split_once("://") else { return };
    match source.trim().to_ascii_lowercase().as_str() {
        "tmdb" => ids.tmdb = ids.tmdb.or_else(|| nfo::positive(id)),
        "tvdb" => ids.tvdb = ids.tvdb.or_else(|| nfo::positive(id)),
        "imdb" => ids.imdb = ids.imdb.take().or_else(|| imdb(id)),
        _ => {}
    }
}

/// An IMDb id, which may come without its `tt`.
fn imdb(text: &str) -> Option<String> {
    let text = text.trim();
    match nfo::positive(text) {
        Some(digits) => nfo::imdb(&format!("tt{digits:07}")),
        None => nfo::imdb(text),
    }
}

impl PlexMatch {
    /// Of a hint given more than once, the first counts.
    fn parse(bytes: &[u8]) -> Self {
        let mut out = Self::default();
        let Some(text) = nfo::decode(bytes) else { return out };
        for line in text.lines().map(str::trim).filter(|line| !line.starts_with('#')) {
            let Some((name, value)) = line.split_once(':') else { continue };
            let value = value.trim();
            let show = &mut out.show;
            match name.trim().to_ascii_lowercase().as_str() {
                "title" | "show" => show.title = show.title.take().or_else(|| nfo::short(value)),
                "year" => show.year = show.year.or_else(|| nfo::year_of(value)?.try_into().ok()),
                "tmdbid" => show.ids.tmdb = show.ids.tmdb.or_else(|| nfo::positive(value)),
                "tvdbid" => show.ids.tvdb = show.ids.tvdb.or_else(|| nfo::positive(value)),
                "imdbid" => show.ids.imdb = show.ids.imdb.take().or_else(|| imdb(value)),
                "guid" => guid(&mut show.ids, value),
                "season" => {
                    out.season = out.season.or_else(|| value.parse().ok().filter(|n| (0..=9999).contains(n)));
                }
                "ep" | "episode" if out.episodes.len() < MAX_EPISODES => {
                    if let Some((given, path)) = value.split_once(':')
                        && let (Some(number), Some(path)) = (number(given), path_key(path.trim()))
                    {
                        out.episodes.entry(path).or_insert(number);
                    }
                }
                "pattern" | "pt" if out.patterns.len() < MAX_PATTERNS => out.patterns.extend(Pattern::read(value)),
                _ => {}
            }
        }
        out
    }

    /// Reads the file at `path`, as [`nfo::read`] does; one that is too big
    /// says nothing. `None` when it can't be read.
    fn read(path: &Path) -> Option<Self> {
        let (file, _) = super::walk::open_of_its_kind(path)?;
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 > MAX_BYTES {
            tracing::warn!("{} skipped: it is bigger than {MAX_BYTES} bytes", path.display());
            return Some(Self::default());
        }
        Some(Self::parse(&bytes))
    }

    /// The number it gives the file at `path`, from its folder down: a line
    /// for that file, else the first pattern that takes it.
    fn number(&self, path: &str) -> Option<Number> {
        self.episodes
            .get(&path.to_lowercase())
            .copied()
            .or_else(|| self.patterns.iter().find_map(|pattern| pattern.number(path)))
    }
}

/// The files a library's last scans read, by path, with their size and
/// modification time: only those that changed are read again.
pub(super) type Cache = HashMap<PathBuf, (i64, i64, Arc<PlexMatch>)>;

/// Which show the files say a show folder is, and the folders in it whose
/// files name another.
#[derive(Debug, Default)]
struct Show {
    hint: ShowHint,
    others: HashSet<PathBuf>,
}

/// The `.plexmatch` files a scan found, by folder.
#[derive(Debug, Default)]
pub(super) struct PlexMatches {
    files: BTreeMap<PathBuf, Arc<PlexMatch>>,
    /// The folders whose file came or changed since it was last read.
    changed: BTreeSet<PathBuf>,
    /// Worked out once a show folder.
    shows: Mutex<HashMap<PathBuf, Arc<Show>>>,
}

impl PlexMatches {
    /// Reads the files a walk `listed`, those that changed since `cache`,
    /// which it leaves up to date: `whole` when the walk was of all of the
    /// library.
    pub fn read(listed: &HashMap<PathBuf, (i64, i64)>, cache: &mut Cache, whole: bool) -> Self {
        if whole {
            cache.retain(|path, _| listed.contains_key(path));
        }
        let mut out = Self::default();
        for (path, &(size, mtime)) in listed {
            let Some(folder) = path.parent().map(Path::to_path_buf) else { continue };
            if cache.get(path).is_none_or(|(s, m, _)| (*s, *m) != (size, mtime)) {
                match PlexMatch::read(path) {
                    Some(file) => {
                        out.changed.insert(folder.clone());
                        cache.insert(path.clone(), (size, mtime, Arc::new(file)));
                    }
                    // What it said before stands, and it is read again the
                    // next time.
                    None => tracing::warn!("cannot read {}", path.display()),
                }
            }
            if let Some((_, _, file)) = cache.get(path) {
                out.files.insert(folder, file.clone());
            }
        }
        out
    }

    /// The folders in `folder`, itself included, that have a file.
    fn within<'a>(&'a self, folder: &'a Path) -> impl Iterator<Item = (&'a Path, &'a PlexMatch)> {
        self.files
            .range::<Path, _>((Bound::Included(folder), Bound::Unbounded))
            .take_while(move |(dir, _)| dir.starts_with(folder))
            .map(|(dir, file)| (dir.as_path(), &**file))
    }

    /// Whether a file in the show folder `folder` came or changed.
    pub fn changed_in(&self, folder: &Path) -> bool {
        self.changed
            .range::<Path, _>((Bound::Included(folder), Bound::Unbounded))
            .next()
            .is_some_and(|dir| dir.starts_with(folder))
    }

    /// The folders of a mixed library that these files say are a show's: a
    /// season folder's says so of the folder it is in.
    pub fn show_folders(&self) -> HashSet<PathBuf> {
        let mut shows: HashSet<PathBuf> = HashSet::new();
        for dir in self.files.keys() {
            let season = dir.file_name().and_then(|name| name.to_str()).is_some_and(|n| season_from_dir(n).is_some());
            let Some(show) = (if season { dir.parent() } else { Some(dir.as_path()) }) else { continue };
            // Folders come before those in them.
            if !show.ancestors().any(|above| shows.contains(above)) {
                shows.insert(show.to_path_buf());
            }
        }
        shows
    }

    /// Which show the show folder `folder` is: what its own file says, else
    /// what the files of the folders in it agree on. One of those that names
    /// another show is left out: a season kept in the folder of a show it
    /// isn't of, whose file gives it another number than the folder's name,
    /// must not take the show along.
    fn show(&self, folder: &Path) -> Arc<Show> {
        if let Some(show) = self.shows.lock().get(folder) {
            return show.clone();
        }
        let mut show = Show::default();
        let mut below = Vec::new();
        for (dir, file) in self.within(folder) {
            if dir == folder {
                show.hint = file.show.clone();
            } else {
                let named = dir.file_name().and_then(|name| name.to_str()).and_then(season_from_dir);
                let astray = named.is_some_and(|named| file.season.is_some_and(|season| season != named));
                below.push((dir, file, astray));
            }
        }
        if !show.hint.has_ids() {
            let mut agreed: Option<ItemIds> = None;
            let mut ids = NfoIds::default();
            for (_, file, _) in below.iter().filter(|(_, file, astray)| !astray && file.show.has_ids()) {
                if agreed.as_ref().is_some_and(|agreed| agreed.conflicts_with(&file.show.ids())) {
                    ids = NfoIds::default();
                    break;
                }
                ids = joined(ids, &file.show.ids);
                agreed = Some(ItemIds::of_nfo("show", &ids));
            }
            show.hint.ids = ids;
        }
        let ids = show.hint.ids();
        for (dir, file, astray) in &below {
            let theirs = file.show.ids();
            let another = if show.hint.has_ids() { theirs.conflicts_with(&ids) } else { *astray };
            if file.show.has_ids() && another && !theirs.shares_with(&ids) {
                tracing::warn!("the .plexmatch file in {} names another show: left out", dir.display());
                show.others.insert(dir.to_path_buf());
            }
        }
        if show.hint.title.is_none() {
            let titled = || {
                below
                    .iter()
                    .filter(|(dir, ..)| !show.others.contains(*dir))
                    .filter_map(|(_, file, _)| Some((file.show.title.as_ref()?, file.show.year)))
            };
            if let Some((title, year)) = titled().next()
                && titled().all(|(other, _)| normalize_key(other) == normalize_key(title))
            {
                (show.hint.title, show.hint.year) = (Some(title.clone()), show.hint.year.or(year));
            }
        }
        let show = Arc::new(show);
        self.shows.lock().insert(folder.to_path_buf(), show.clone());
        show
    }

    /// Which show the show folder `folder` is, when a file says.
    pub fn show_hint(&self, folder: &Path) -> Option<ShowHint> {
        if self.files.is_empty() {
            return None;
        }
        Some(self.show(folder).hint.clone()).filter(|hint| *hint != ShowHint::default())
    }

    /// What the files say of the episode's file `file`, named under `root`:
    /// the nearest file's word counts.
    pub fn hint(&self, file: &Path, root: &Path) -> Option<FileHint> {
        if self.files.is_empty() {
            return None;
        }
        let folder = show_dir(file, root);
        let show = folder.as_deref().map(|folder| self.show(folder)).unwrap_or_default();
        let mut hint = FileHint { title: show.hint.title.clone(), year: show.hint.year, season: None, number: None };
        let top = folder.as_deref().unwrap_or(root);
        for dir in file.parent()?.ancestors().take_while(|dir| dir.starts_with(top) && *dir != root) {
            let Some(found) = self.files.get(dir).filter(|_| !show.others.contains(dir)) else { continue };
            hint.number = hint.number.or_else(|| found.number(&path_from(dir, file)?));
            hint.season = hint.season.or_else(|| Some((found.season?, dir.to_path_buf())));
        }
        (hint != FileHint::default()).then_some(hint)
    }

    /// Gives the episodes of `media` what the files say of them. Bonus
    /// material that a file gives a number is an episode.
    pub fn assign(&self, media: &mut [FoundFile]) {
        if self.files.is_empty() {
            return;
        }
        for file in media.iter_mut().filter(|file| file.kind == LibraryKind::Shows) {
            let Some(hint) = self.hint(&file.path, file.naming_root()) else { continue };
            let was_extra = file.extra.is_some();
            if was_extra && hint.number.is_none() {
                continue;
            }
            file.extra = None;
            let named = parse_episode(&file.path, file.naming_root());
            let hinted = parse_hinted_episode(&file.path, file.naming_root(), Some(&hint));
            let number = (hinted.season, hinted.episode, hinted.episode_end);
            file.hinted = (was_extra || number != (named.season, named.episode, named.episode_end)).then(|| {
                let (season, episode, end) = number;
                let episode = episode.map(|n| format!("E{n:02}")).unwrap_or_default();
                let end = end.map(|n| format!("-E{n:02}")).unwrap_or_default();
                format!("S{season:02}{episode}{end}")
            });
            file.hint = Some(Arc::new(hint));
        }
    }
}

/// `ids` with those of `more` it lacks.
pub(super) fn joined(ids: NfoIds, more: &NfoIds) -> NfoIds {
    NfoIds {
        tmdb: ids.tmdb.or(more.tmdb),
        imdb: ids.imdb.or_else(|| more.imdb.clone()),
        tvdb: ids.tvdb.or(more.tvdb),
        tvmaze: ids.tvmaze.or(more.tvmaze),
        musicbrainz: ids.musicbrainz,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(files: &[(&str, &str)]) -> PlexMatches {
        let files = files.iter().map(|(dir, text)| (dir.into(), Arc::new(PlexMatch::parse(text.as_bytes()))));
        PlexMatches { files: files.collect(), ..Default::default() }
    }

    fn at(season: Option<i32>, episode: i32, end: Option<i32>) -> Option<Number> {
        Some(Number { season, episode, end })
    }

    /// The season, episode and last episode of a file under `/tv`.
    fn numbered(hints: &PlexMatches, path: &str) -> (i32, Option<i32>, Option<i32>) {
        let (path, root) = (Path::new(path), Path::new("/tv"));
        let name = parse_hinted_episode(path, root, hints.hint(path, root).as_ref());
        (name.season, name.episode, name.episode_end)
    }

    #[test]
    fn a_files_hints_are_read_whatever_their_case_and_order() {
        let text = "\u{feff}# Kept by hand\r\n\r\nTmdbId: 4242\r\nTITLE:  Harbour Lights \r\nYear: 2015\r\n\
                    TvdbId: 290001\r\nimdbid: 4000001\r\nseason: 01\r\nno hint\r\nunknown: 1\r\ntitle: Another\r\n\
                    Episode: S01E01: Season 01/Landfall: Part 1.mkv\r\nep: x: a.mkv\r\nep: 3\r\nep: 4: ../b.mkv\r\n";
        let read = PlexMatch::parse(text.as_bytes());
        assert_eq!(read.show.title.as_deref(), Some("Harbour Lights"));
        assert_eq!((read.show.year, read.season), (Some(2015), Some(1)));
        let ids = &read.show.ids;
        assert_eq!((ids.tmdb, ids.tvdb, ids.imdb.as_deref()), (Some(4242), Some(290001), Some("tt4000001")));
        assert_eq!(read.episodes.len(), 1);
        assert_eq!(read.number("season 01/landfall: part 1.MKV"), at(Some(1), 1, None));

        assert_eq!(PlexMatch::parse(b"imdbid: tt4000001").show.ids.imdb.as_deref(), Some("tt4000001"));
        assert_eq!(PlexMatch::parse(b"guid: tvdb://290001").show.ids.tvdb, Some(290001));
        assert!(!PlexMatch::parse(b"guid: plex://show/5d9c07fd02391c001f57e02f").show.has_ids());
        assert!(!PlexMatch::parse(b"tmdbid: -1\ntvdbid: x\nimdbid: 0").show.has_ids());
    }

    #[test]
    fn episode_numbers() {
        for (text, wanted) in [
            ("4", at(None, 4, None)),
            ("E04", at(None, 4, None)),
            ("SP04", at(Some(0), 4, None)),
            ("s03e04", at(Some(3), 4, None)),
            ("01-02", at(None, 1, Some(2))),
            ("S01E01-E02", at(Some(1), 1, Some(2))),
            ("S01E01-E02-E03", at(Some(1), 1, Some(3))),
            ("S03E12-S03E13", at(Some(3), 12, Some(13))),
            ("S03E12-S04E01", at(Some(3), 12, None)),
            ("S03E12-S04E13", at(Some(3), 12, None)),
            ("02-01", at(None, 2, None)),
            ("S03", None),
            ("4a", None),
            ("", None),
            ("1234567", None),
        ] {
            assert_eq!(number(text), wanted, "{text}");
        }
    }

    #[test]
    fn patterns() {
        for (pattern, path, wanted) in [
            ("Bonus/Bonus {sp,1-3,+4}.mp4", "Bonus/Bonus 2.mp4", at(Some(0), 6, None)),
            ("Bonus/Bonus {sp,1-3,+4}.mp4", "Bonus/Bonus 4.mp4", None),
            ("Part {se} - {ep} - *", "part 2 - 13 - Low Tide.mkv", at(Some(2), 13, None)),
            ("Show - S{se,+2}E{ep} - *", "Show - S01E05 - Low Tide.mkv", at(Some(3), 5, None)),
            ("Show {see}", "Show 214.mkv", at(Some(2), 14, None)),
            ("*-{see}.mkv", "grp-show-1012.mkv", at(Some(10), 12, None)),
            ("* {ep}", "Low Tide 12.mkv", at(None, 12, None)),
            ("{ep,l2}*", "1204.mkv", at(None, 12, None)),
            ("{ep,-24}", "30.mkv", at(None, 6, None)),
            ("{ep,-24}", "3.mkv", None),
            (r"\{a\} {ep}", "{a} 3.mkv", at(None, 3, None)),
            ("*{ep}", "a/3.mkv", None),
            ("Show.{ep}", "Show-3.mkv", None),
        ] {
            assert_eq!(Pattern::read(pattern).unwrap().number(path), wanted, "{pattern} on {path}");
        }
        for wrong in ["", "Show", "{se}", "{ep", "{x}", "{ep,}", "{ep,3-1}", "{ep,l0}", "{see,l2}", "{ep}\\"] {
            assert!(Pattern::read(wrong).is_none(), "{wrong}");
        }
        assert!(Pattern::read(&"{ep}".repeat(200)).is_none());
    }

    #[test]
    fn a_season_counts_where_the_names_give_none() {
        let hints = files(&[
            ("/tv/Show", "tmdbid: 1\nseason: 1"),
            ("/tv/Show/Book Two", "season: 2"),
            ("/tv/Show/Season 5", "season: 3"),
        ]);
        assert_eq!(numbered(&hints, "/tv/Show/04 - Low Tide.mkv"), (1, Some(4), None));
        assert_eq!(numbered(&hints, "/tv/Show/Disc 1/04.mkv"), (1, Some(4), None));
        assert_eq!(numbered(&hints, "/tv/Show/Book Two/04.mkv"), (2, Some(4), None));
        assert_eq!(numbered(&hints, "/tv/Show/Season 5/04.mkv"), (3, Some(4), None));
        // A season folder's own number, and a file's.
        assert_eq!(numbered(&hints, "/tv/Show/Season 4/04.mkv"), (4, Some(4), None));
        assert_eq!(numbered(&hints, "/tv/Show/Book Two/S06E04.mkv"), (6, Some(4), None));
        assert_eq!(numbered(&hints, "/tv/Other/04.mkv"), (1, Some(4), None));
    }

    #[test]
    fn an_episodes_line_beats_its_name_and_the_nearest_file_counts() {
        let hints = files(&[
            ("/tv/Show", "ep: S02E07: Season 1/Pilot.mkv\nep: SP01: Season 1/S01E05.mkv\nep: 9: Season 1/b.mkv"),
            ("/tv/Show/Season 1", "ep: 03: pilot.mkv\npattern: Tape {ep}\nep: 40: Tape 4.mkv"),
        ]);
        assert_eq!(numbered(&hints, "/tv/Show/Season 1/Pilot.mkv"), (1, Some(3), None));
        assert_eq!(numbered(&hints, "/tv/Show/Season 1/S01E05.mkv"), (0, Some(1), None));
        assert_eq!(numbered(&hints, "/tv/Show/Season 1/b.mkv"), (1, Some(9), None));
        assert_eq!(numbered(&hints, "/tv/Show/Season 1/Tape 4.mkv"), (1, Some(40), None));
        assert_eq!(numbered(&hints, "/tv/Show/Season 1/Tape 5.mkv"), (1, Some(5), None));
        // In a library's own folder, a season folder's file still counts.
        let loose = files(&[("/tv/Season 2", "ep: 03: Pilot.mkv")]);
        assert_eq!(numbered(&loose, "/tv/Season 2/Pilot.mkv"), (2, Some(3), None));
    }

    #[test]
    fn season_folders_name_the_show_when_they_agree() {
        let show = Path::new("/tv/Show");
        let tmdb = |hints: &PlexMatches| hints.show_hint(show).and_then(|hint| hint.ids.tmdb);
        let one = files(&[("/tv/Show/Season 2", "tmdbid: 1\nseason: 2\ntitle: Harbour Lights\nyear: 2015")]);
        assert_eq!(tmdb(&one), Some(1));
        assert_eq!(one.show_hint(show).unwrap().title.as_deref(), Some("Harbour Lights"));
        assert_eq!(tmdb(&files(&[("/tv/Show/S1", "tmdbid: 1"), ("/tv/Show/S2", "tmdbid: 1")])), Some(1));
        assert_eq!(tmdb(&files(&[("/tv/Show/S1", "tmdbid: 1"), ("/tv/Show/S2", "tmdbid: 2")])), None);
        assert_eq!(tmdb(&files(&[("/tv/Show", "tmdbid: 3"), ("/tv/Show/S2", "tmdbid: 2")])), Some(3));
        assert_eq!(tmdb(&files(&[("/tv/Show 2", "tmdbid: 1"), ("/tv/Sho", "tmdbid: 1")])), None);

        // Another show, kept as this one's sixth season.
        let astray = files(&[("/tv/Show/Season 6", "tmdbid: 9\nseason: 1\nep: S01E02: a.mkv")]);
        assert_eq!(tmdb(&astray), None);
        assert_eq!(numbered(&astray, "/tv/Show/Season 6/04.mkv"), (6, Some(4), None));
        assert_eq!(numbered(&astray, "/tv/Show/Season 6/a.mkv"), (6, None, None));
    }

    #[test]
    fn a_mixed_librarys_show_folders() {
        let hints = files(&[("/m/Show", ""), ("/m/Show/Book Two", ""), ("/m/Group/Other/Season 1", "")]);
        assert_eq!(hints.show_folders(), HashSet::from(["/m/Show".into(), "/m/Group/Other".into()]));
    }

    #[test]
    fn a_file_is_read_again_only_when_it_changed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".plexmatch");
        std::fs::write(&path, "tmdbid: 1").unwrap();
        let mut cache = Cache::new();
        let mut read = |listed: (i64, i64)| {
            let hints = PlexMatches::read(&HashMap::from([(path.clone(), listed)]), &mut cache, true);
            (hints.show_hint(dir.path()).and_then(|hint| hint.ids.tmdb), hints.changed_in(dir.path()))
        };
        assert_eq!(read((9, 1)), (Some(1), true));
        std::fs::write(&path, "tmdbid: 2").unwrap();
        assert_eq!(read((9, 1)), (Some(1), false));
        assert_eq!(read((9, 2)), (Some(2), true));
        // One that can't be read this time says what it said before.
        std::fs::remove_file(&path).unwrap();
        assert_eq!(read((9, 3)), (Some(2), false));
        assert!(PlexMatches::read(&HashMap::new(), &mut cache, true).files.is_empty() && cache.is_empty());
    }

    #[test]
    fn any_file_reads_within_its_bounds() {
        const PIECES: &[&str] = &[
            "ep: ",
            "pattern: ",
            "season: ",
            "tmdbid: ",
            "title: ",
            "{ep}",
            "{sp,1-3,+4}",
            "{see,l4}",
            "{",
            "}",
            "*",
            "\\",
            ":",
            "\n",
            "/",
            "S01E01-E02",
            "99999",
            "-",
            ",",
            "é",
            "\0",
            "(",
            "[a-",
            "+2147483647",
            "a.mkv",
        ];
        crate::fuzz::check(
            "plexmatch",
            200,
            |rng| {
                let count = rng.below(200);
                (0..count).map(|_| *rng.pick(PIECES)).collect::<String>()
            },
            |_| 64 << 20,
            |text| {
                let read = PlexMatch::parse(text.as_bytes());
                assert!(read.patterns.len() <= MAX_PATTERNS && read.episodes.len() <= MAX_EPISODES);
                for path in ["a.mkv", "S01E01/99999-1.mkv", "é/((.mkv"] {
                    let _ = read.number(path);
                }
            },
        );
    }
}
