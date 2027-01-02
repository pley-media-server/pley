//! Which show each show folder of a TV library is.
//!
//! A show is found by its folder's name: its TMDB id (`{tmdb-1234}`), else
//! its title and year. Folders with the same name in a library's several
//! folders (drives) are one show, as a show spread over them is, a season
//! on each. So are names that differ only in their punctuation
//! (`Show.Name`, `Show Name`). Two different shows can have such names,
//! though, when their folders give no year: the ids of a folder's
//! `tvshow.nfo`, else those in its name (`{tvdb-123456}`,
//! `{imdb-tt1234567}`), tell them apart. What its `.plexmatch` files say
//! ([`super::plexmatch`]) comes before both, and folders whose files name the
//! same show are one show, whatever their names ([`join_hinted`]). A folder
//! whose ids differ from those of the other folders of its show is a show of
//! its own, keyed by its name's key and one of its ids
//! (`show:<title>:<year>:tvdb:123456`), with the folders that have its ids.
//! Folders without ids stay with the show of their name.
//!
//! A folder stays in the show its files are in while its ids fit the one
//! the show's key names and those of the folders that stay there before
//! it: the folder the show is named after (its path) first, so that a show
//! keeps its own folder, and with it its match and what was done with it.
//! It doesn't stay when another show's key names one of its ids and its
//! own show's names none. While a show's own folder can't be read, the show
//! is known by the ids that folder had. The folders that don't stay go to
//! the show of their ids, else to the show of their name (for one without
//! ids, the only show of the name when the name makes none).
//! A folder that leaves its show takes what was watched of its episodes
//! along, as files renamed do (the scanner's `relink`).
//!
//! The folders of a show that went into another, matched to the same title
//! ([`super::merge`]), stay in that one whatever their names and the ids they
//! had then. One that got other ids since was corrected by its owner
//! ([`corrected`]): its name makes a show again, or, while other folders of
//! that name stay, its ids or the folder itself do ([`Folder::apart`]).
//! A show whose folder doesn't fit its match goes into no other and takes
//! none in ([`doubt`]).
//!
//! A show's folders are placed together. A scan of the part of a library
//! that changed takes those of the rest to be as they were: when a folder
//! would go into or out of a show that has folders there, comes with its
//! name, or the `tvshow.nfo` of one of its folders changed, all of the
//! library is scanned instead ([`plan`]).

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use sqlx::SqliteConnection;

use super::nfo::{self, NfoIds};
use super::parse::{
    EpisodeName, episode_prefix, max_year, parse_episode, parse_hinted_episode, season_from_dir, show_dir, show_ids,
    title_and_year, years_in,
};
use super::plexmatch::{PlexMatches, ShowHint};
use super::scanner::{ItemIds, is_show_entry};
use super::sidecar::Sidecars;
use super::walk::FoundFile;
use crate::db::Db;
use crate::providers::{TvSource, without_accents};
use crate::util::{normalize_key, path_str};

/// The key of the show a folder's name makes: its TMDB id, else its title
/// and year.
pub(super) fn name_key(title: &str, year: Option<i32>, tmdb_id: Option<i64>) -> String {
    match tmdb_id {
        Some(id) => format!("show:tmdb:{id}"),
        None => format!("show:{}:{}", normalize_key(title), year.unwrap_or(0)),
    }
}

/// The key of the show the name of an episode's file, or of its folder, makes.
pub(super) fn show_key(path: &Path, root: &Path) -> String {
    let name = parse_episode(path, root);
    name_key(&name.show, name.show_year, name.show_tmdb_id)
}

/// Of a show's key, the key its folders' name makes: the key itself, or
/// what comes before the id that tells it apart. Titles in keys hold no
/// colons ([`normalize_key`]).
pub(super) fn name_key_of(key: &str) -> &str {
    match key.match_indices(':').nth(2) {
        Some((at, _)) => &key[..at],
        None => key,
    }
}

/// The ids a show's key tells it apart by (`…:tvdb:123456`).
fn ids_in_key(key: &str) -> ItemIds {
    let mut ids = ItemIds::default();
    let Some((source, id)) = key.get(name_key_of(key).len() + 1..).and_then(|rest| rest.split_once(':')) else {
        return ids;
    };
    match source {
        "tmdb" => ids.tmdb_id = id.parse().ok(),
        "tvdb" => ids.tvdb_id = id.parse().ok(),
        "imdb" => ids.imdb_id = Some(id.to_owned()),
        "tvmaze" => ids.tvmaze_id = id.parse().ok(),
        _ => {}
    }
    ids
}

/// The key of a show of the name `key` for a folder with `ids`, which
/// differ from those of the show of that name: by the first of its ids no
/// show has yet (`taken`), else by its folder.
fn apart_key(key: &str, ids: &ItemIds, folder: &Path, taken: impl Fn(&str) -> bool) -> String {
    [
        ids.tmdb_id.map(|id| format!("{key}:tmdb:{id}")),
        ids.tvdb_id.map(|id| format!("{key}:tvdb:{id}")),
        ids.imdb_id.as_ref().map(|id| format!("{key}:imdb:{id}")),
        ids.tvmaze_id.map(|id| format!("{key}:tvmaze:{id}")),
    ]
    .into_iter()
    .flatten()
    .find(|key| !taken(key))
    .unwrap_or_else(|| folder_key(key, folder))
}

/// The key of a show of the name `key` that only its folder tells apart.
fn folder_key(key: &str, folder: &Path) -> String {
    format!("{key}:folder:{}", path_str(folder))
}

/// The ids in a show folder's name.
fn named_ids(folder: &Path) -> ItemIds {
    let name = folder.file_name().map(|name| name.to_string_lossy()).unwrap_or_default();
    let (tmdb_id, tvdb_id, imdb_id) = show_ids(&name);
    ItemIds { tmdb_id, imdb_id, tvdb_id, tvmaze_id: None }
}

/// The ids a folder is known by: those of its NFO file, else those in its
/// name.
fn folder_ids(nfo: Option<ItemIds>, folder: &Path) -> ItemIds {
    nfo.filter(|ids| *ids != ItemIds::default()).unwrap_or_else(|| named_ids(folder))
}

/// A show folder of the library, as the scan found it.
#[derive(Debug, Clone)]
pub(super) struct Folder {
    pub path: PathBuf,
    /// The key of the show its name makes.
    pub key: String,
    /// The show most of its episodes are in, when any are known.
    pub current: Option<i64>,
    /// It stays in that one whatever its ids: another show, such as the one
    /// its name makes, went into it ([`super::merge`]).
    pub settled: bool,
    /// The show it leaves for one of its own, told apart from the one its
    /// name makes: that went into this show, and other folders of the name
    /// stay there ([`follow_merged`]), or fixing the show's match let it go.
    pub apart: Option<i64>,
}

/// A show of the library as the database has it.
#[derive(Debug, Clone, sqlx::FromRow)]
pub(super) struct KnownShow {
    pub id: i64,
    pub key: String,
    pub path: Option<String>,
    /// The ids of its NFO file, as the last scan read it.
    pub nfo_ids: Option<String>,
    /// What its `.plexmatch` files said then.
    pub plexmatch: Option<String>,
    /// The year and the title its NFO file gave then.
    pub nfo_year: Option<i64>,
    pub nfo_title: Option<String>,
    /// Matched by hand (Fix Match), to the title of `matched`.
    pub rematched: bool,
    #[sqlx(flatten)]
    pub matched: ItemIds,
}

/// What a [`KnownShow`] is read with, of the items `i`.
macro_rules! known_shows {
    () => {
        "SELECT i.id, i.key, i.path, n.ids AS nfo_ids, n.plexmatch,
                CASE WHEN json_valid(n.fields) THEN json_extract(n.fields, '$.year') END AS nfo_year,
                CASE WHEN json_valid(n.fields) THEN json_extract(n.fields, '$.title') END AS nfo_title,
                i.tmdb_id, i.imdb_id, i.tvdb_id, i.tvmaze_id,
                EXISTS (SELECT 1 FROM item_overrides o WHERE o.item_id = i.id AND o.field = 'match') AS rematched
         FROM items i LEFT JOIN item_nfo n ON n.item_id = i.id"
    };
}

impl KnownShow {
    /// The ids its own folder had when it was last read.
    fn ids(&self) -> ItemIds {
        let nfo = self.nfo_ids.as_deref().and_then(|ids| serde_json::from_str::<NfoIds>(ids).ok());
        let own = self.path.as_deref().map(Path::new).unwrap_or(Path::new(""));
        folder_ids(nfo.map(|ids| ItemIds::of_nfo("show", &ids)), own)
    }

    /// What its `.plexmatch` files said when they were last read.
    fn hint(&self) -> Option<ShowHint> {
        serde_json::from_str(self.plexmatch.as_deref()?).ok()
    }

    /// The ids they gave.
    fn hinted_ids(&self) -> Option<ItemIds> {
        self.hint().map(|hint| hint.ids()).filter(|ids| *ids != ItemIds::default())
    }

    /// The ids its own folder gives, each from the first that has it: its
    /// `.plexmatch` files, its NFO file, its name, and what the show is told
    /// apart by.
    fn own_ids(&self) -> ItemIds {
        let named = self.path.as_deref().map(|path| named_ids(Path::new(path)));
        [self.hinted_ids(), Some(self.ids()), named, Some(ids_in_key(&self.key))].into_iter().flatten().fold(
            ItemIds::default(),
            |own, more| ItemIds {
                tmdb_id: own.tmdb_id.or(more.tmdb_id),
                imdb_id: own.imdb_id.or(more.imdb_id),
                tvdb_id: own.tvdb_id.or(more.tvdb_id),
                tvmaze_id: own.tvmaze_id.or(more.tvmaze_id),
            },
        )
    }

    /// The title, as keys have it, and the years its own folder gives. The
    /// title is its key's, or the folder's name's when the key has its TMDB id
    /// instead; the year that of its `.plexmatch` files, else those beside that
    /// title ([`years_in`]), else its NFO file's.
    fn named(&self) -> Option<(String, Vec<i64>)> {
        let (title, year) = name_key_of(&self.key).strip_prefix("show:")?.rsplit_once(':')?;
        let folder = self.path.as_deref().and_then(|path| Path::new(path).file_name()).unwrap_or_default();
        let folder = folder.to_string_lossy();
        let (own_title, own_year) = title_and_year(&folder);
        let own = (normalize_key(&own_title), own_year.map(i64::from));
        let named =
            if title == "tmdb" { own.clone() } else { (title.to_owned(), year.parse().ok().filter(|year| *year != 0)) };
        // A show of loose files has the name of those, not its folder's.
        let mut years = if named == own { years_in(&folder) } else { named.1.into_iter().collect() };
        if let Some(year) = self.hint().and_then(|hint| hint.year) {
            years = vec![i64::from(year)];
        } else if years.is_empty() {
            years.extend(self.nfo_year);
        }
        Some((named.0, years)).filter(|(title, _)| !title.is_empty())
    }
}

/// [`name_key`] for a folder with an episode of `name`, as its `.plexmatch`
/// files have it: under the title they give, unless the folder's is the
/// same or other folders have its name and no such files (`shared` has the
/// keys of those: they are the same show's), and without a TMDB id in its
/// name when they give another.
fn hinted_key(name: &EpisodeName, hint: Option<&ShowHint>, shared: &HashSet<String>) -> String {
    let Some(hint) = hint else { return name_key(&name.show, name.show_year, name.show_tmdb_id) };
    let tmdb = name.show_tmdb_id.filter(|id| hint.ids.tmdb.is_none_or(|hinted| hinted == *id));
    match &hint.title {
        Some(title) if tmdb.is_none() && normalize_key(title) != normalize_key(&name.show) => {
            let own = name_key(&name.show, name.show_year, None);
            if shared.contains(&own) { own } else { name_key(title, hint.year.or(name.show_year), None) }
        }
        _ => name_key(&name.show, name.show_year, tmdb),
    }
}

/// Folders whose `.plexmatch` files name the same show by its ids
/// (`hinted`) take the key of one of them: of the show those ids were given
/// to before, else of the first. That show's key may be the name of a folder
/// that no longer says so: it is left to that one. The files of a show whose
/// own folder isn't among them are known by what they last said. A show
/// matched by hand is known by that match, whatever its files say.
fn join_hinted(folders: &mut [Folder], shows: &[KnownShow], hinted: &HashMap<PathBuf, ItemIds>) {
    if hinted.is_empty() {
        return;
    }
    let found: HashSet<&Path> = folders.iter().map(|f| f.path.as_path()).collect();
    let own_found =
        |show: &KnownShow| show.path.as_deref().map(Path::new).filter(|own| found.contains(own)).map(Path::to_path_buf);
    let mut known: Vec<(ItemIds, String)> = shows
        .iter()
        .filter(|s| s.rematched || own_found(s).is_none())
        .filter_map(|s| {
            let ids = if s.rematched { Some(s.matched.clone()) } else { s.hinted_ids() };
            Some((ids?, name_key_of(&s.key).to_owned()))
        })
        .collect();
    let same = |a: &ItemIds, b: &ItemIds| a.shares_with(b) && !a.conflicts_with(b);
    // Which of `known` have each id, so that thousands of folders aren't each
    // compared with thousands of shows.
    let mut having: HashMap<String, Vec<usize>> = HashMap::new();
    for (n, (ids, _)) in known.iter().enumerate() {
        each_id(ids).for_each(|id| having.entry(id).or_default().push(n));
    }
    let by_id: HashMap<i64, &KnownShow> = shows.iter().map(|s| (s.id, s)).collect();
    let mut order: Vec<(Option<&KnownShow>, usize)> = folders
        .iter()
        .enumerate()
        .filter_map(|(i, folder)| Some((folder, hinted.get(&folder.path)?, i)))
        .map(|(folder, ids, i)| {
            let show = folder.current.and_then(|id| by_id.get(&id).copied());
            // Its own folder's file must still say so.
            let says =
                |s: &KnownShow| own_found(s).is_none_or(|own| hinted.get(&own).is_some_and(|now| same(now, ids)));
            (show.filter(|s| s.hinted_ids().is_some_and(|had| same(&had, ids)) && says(s)), i)
        })
        .collect();
    // The names of folders whose files say nothing, and of no other.
    let (saying, silent): (Vec<_>, Vec<_>) = folders.iter().partition(|folder| hinted.contains_key(&folder.path));
    let saying: HashSet<&str> = saying.into_iter().map(|folder| folder.key.as_str()).collect();
    let silent: HashSet<String> =
        silent.into_iter().map(|folder| &folder.key).filter(|key| !saying.contains(key.as_str())).cloned().collect();
    order.sort_by_key(|(show, i)| (show.is_none(), show.map(|s| s.id), folders[*i].path.clone()));
    for (show, i) in order {
        let ids = &hinted[&folders[i].path];
        let first = each_id(ids).filter_map(|id| having.get(&id)).flatten().filter(|n| same(&known[**n].0, ids)).min();
        match first {
            Some(n) => folders[i].key = known[*n].1.clone(),
            None => {
                if let Some(key) = show.map(|show| name_key_of(&show.key)).filter(|key| !silent.contains(*key)) {
                    folders[i].key = key.to_owned();
                }
                each_id(ids).for_each(|id| having.entry(id).or_default().push(known.len()));
                known.push((ids.clone(), folders[i].key.clone()));
            }
        }
    }
}

/// The shows merged into others of a library ([`super::merge`]).
#[derive(Default)]
struct Merged {
    /// Their keys, each with the show it went into.
    aliases: Vec<(String, i64)>,
    /// The ids their folders had, by the show they went into ([`each_id`]).
    ids: HashMap<i64, HashSet<String>>,
    /// The keys that fixing a show's match let go of it, with that show
    /// ([`super::merge::split_show`]).
    apart: HashSet<(String, i64)>,
}

impl Merged {
    async fn load(db: &Db, library_id: i64) -> sqlx::Result<Self> {
        let aliases: Vec<(String, i64)> = sqlx::query_as(
            "SELECT a.key, a.item_id FROM item_aliases a JOIN items i ON i.id = a.item_id
             WHERE a.library_id = ? AND i.kind = 'show'",
        )
        .bind(library_id)
        .fetch_all(&db.read)
        .await?;
        let mut ids: HashMap<i64, HashSet<String>> = HashMap::new();
        if !aliases.is_empty() {
            let rows: Vec<(i64, String)> = sqlx::query_as(
                "SELECT m.item_id, m.id FROM merged_ids m JOIN items i ON i.id = m.item_id WHERE i.library_id = ?",
            )
            .bind(library_id)
            .fetch_all(&db.read)
            .await?;
            for (show, id) in rows {
                ids.entry(show).or_default().insert(id);
            }
        }
        let apart: Vec<(String, i64)> = sqlx::query_as(
            "SELECT p.key, p.item_id FROM titles_apart p JOIN items i ON i.id = p.item_id
             WHERE p.library_id = ? AND i.kind = 'show'",
        )
        .bind(library_id)
        .fetch_all(&db.read)
        .await?;
        Ok(Self { aliases, ids, apart: apart.into_iter().collect() })
    }

    /// The show each of `folders` follows: the one it is in, when its name
    /// made a show merged into that one, and for a new folder the one that
    /// the show of its name went into. A name let go of a show that still has
    /// another of that name, told apart by an id, is that other's folder's only.
    /// `ids` are those of folders.
    fn followed(&self, folders: &[Folder], ids: &HashMap<PathBuf, ItemIds>) -> Vec<Option<i64>> {
        let names: HashSet<(i64, &str)> = self.aliases.iter().map(|(key, show)| (*show, name_key_of(key))).collect();
        let keys: HashMap<&str, i64> = self.aliases.iter().map(|(key, show)| (key.as_str(), *show)).collect();
        let others = |folder: &Folder, show: i64| {
            let ids = ids.get(&folder.path).cloned().unwrap_or_else(|| named_ids(&folder.path));
            self.aliases.iter().any(|(key, into)| *into == show && tells(key, &folder.key, &ids, &folder.path))
        };
        folders
            .iter()
            .map(|folder| match folder.current {
                Some(show) => Some(show).filter(|show| {
                    names.contains(&(*show, folder.key.as_str()))
                        && (!self.apart.contains(&(folder.key.clone(), *show)) || others(folder, *show))
                }),
                None => keys.get(folder.key.as_str()).copied(),
            })
            .collect()
    }

    /// Whether fixing the match of `show` let go of the show that `folder`,
    /// whose name makes the key `name`, was told apart as, by one of its
    /// `ids` or by the folder.
    fn let_go(&self, show: i64, name: &str, ids: &ItemIds, folder: &Path) -> bool {
        self.apart.iter().any(|(key, from)| *from == show && tells(key, name, ids, folder))
    }

    /// The names of the shows merged into `show`.
    fn names(&self, show: i64) -> impl Iterator<Item = &str> {
        self.aliases.iter().filter(move |(_, into)| *into == show).map(|(key, _)| name_key_of(key))
    }
}

/// Whether a folder in `show` has `ids` that say it is another title, which
/// neither the folders merged into the show nor its match had (`known` are
/// those of the folders): none of its ids is known, or a new one differs from
/// the match's. Ids that were there as the shows were merged don't say so,
/// for a source matched them to the same title all the same. A match made by
/// hand comes before what files say.
fn corrected(show: &KnownShow, ids: &ItemIds, known: Option<&HashSet<String>>) -> bool {
    if show.rematched {
        return false;
    }
    let matched: Vec<String> = each_id(&show.matched).collect();
    let (old, new): (Vec<String>, Vec<String>) =
        each_id(ids).partition(|id| matched.contains(id) || known.is_some_and(|known| known.contains(id)));
    // (A new id of a source the match has one of differs from that one.)
    let source = |id: &str| id.split(':').next().map(str::to_owned);
    let differs = |id: &String| matched.iter().any(|matched| source(matched) == source(id));
    !new.is_empty() && (old.is_empty() || new.iter().any(differs))
}

/// What the source, or else its NFO file, gives of the title a show is
/// matched to, whatever edits made by hand say.
#[derive(Clone, Debug, Default)]
struct Given {
    /// Its title in the metadata language, its original one, and what it had
    /// before that told it apart ([`keep_source_titles`]).
    titles: Vec<String>,
    year: Option<i64>,
    /// The title or the year isn't known: it was edited before what an edit
    /// covers was kept (`item_defaults`), and is known from the next refresh
    /// on.
    unknown: bool,
}

impl Given {
    async fn of(conn: &mut SqliteConnection, show: i64) -> sqlx::Result<Self> {
        let (mut title, mut original, mut year, locked): (Option<String>, Option<String>, Option<i64>, bool) =
            sqlx::query_as("SELECT title, original_title, year, metadata_locked FROM items WHERE id = ?")
                .bind(show)
                .fetch_one(&mut *conn)
                .await?;
        let edits: Vec<(String, bool, Option<String>)> = sqlx::query_as(
            "SELECT o.field, d.field IS NOT NULL, d.value FROM item_overrides o
             LEFT JOIN item_defaults d ON d.item_id = o.item_id AND d.field = o.field
             WHERE o.item_id = ?1 AND o.field IN ('title', 'original_title', 'year')
             UNION ALL SELECT 'earlier', TRUE, t.title FROM source_titles t JOIN items i ON i.id = t.item_id
             WHERE t.item_id = ?1
               AND t.id IN ('tmdb:' || i.tmdb_id, 'tvdb:' || i.tvdb_id, 'tvmaze:' || i.tvmaze_id)",
        )
        .bind(show)
        .fetch_all(&mut *conn)
        .await?;
        let (mut unknown, mut earlier) = (false, Vec::new());
        for (field, kept, value) in edits {
            // A locked show is never refreshed: its edits are what there is
            // to go by.
            if locked && !kept {
                continue;
            }
            match field.as_str() {
                "title" => title = value,
                "year" => year = value.and_then(|year| year.parse().ok()),
                "earlier" => earlier.extend(value),
                // Many titles have none, and a refresh brings nothing then.
                _ => {
                    original = value;
                    continue;
                }
            }
            unknown |= !kept;
        }
        Ok(Self { titles: title.into_iter().chain(original).chain(earlier).collect(), year, unknown })
    }
}

/// Keeps the titles that a source gives a show with the id `id`
/// (`tvdb:123456`) when they end in what it tells them apart by
/// ([`qualified`]), in the transaction that writes them. They count as long as
/// the show has that id: another source, or another metadata language, may
/// have no such title, and two shows kept apart by it would become one. So may
/// an NFO file, whose own title isn't kept: it takes the place of this one later.
pub(crate) async fn keep_source_titles(
    conn: &mut SqliteConnection,
    show: i64,
    id: &str,
    title: Option<&str>,
    original: Option<&str>,
) -> sqlx::Result<()> {
    for title in [title, original] {
        // (As long as an NFO file's may be: each is compared with other shows'.)
        let Some(title) = title.filter(|title| qualified(title).is_some() && title.chars().count() <= 500) else {
            continue;
        };
        sqlx::query("INSERT OR IGNORE INTO source_titles (item_id, id, title) VALUES (?, ?, ?)")
            .bind(show)
            .bind(id)
            .bind(title)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// What the folder of a show says of it, and what the source gives of the
/// title it is matched to. All that needs the database or takes titles apart is
/// done once: a library can have many shows of one id, each compared with the
/// others.
pub(super) struct Told {
    id: i64,
    rematched: bool,
    pub matched: ItemIds,
    /// [`KnownShow::own_ids`]
    own: ItemIds,
    /// The title and the years its folder gives ([`KnownShow::named`]).
    name: Option<Name>,
    years: Vec<i64>,
    /// That name is longer or shorter than the title the source gives
    /// ([`Name::differs`]), and is none of those titles.
    differs: bool,
    /// The title and the country ([`with_country`]) of that name, and of those
    /// of the shows merged into it: one without a country says nothing of them.
    countries: BTreeSet<(String, &'static str)>,
    /// The titles and the year the source gives ([`Given`]).
    titles: Vec<Name>,
    /// The title, when it is the NFO file's: the source's isn't known then.
    nfo_title: Option<Name>,
    year: Option<i64>,
    unknown: bool,
}

/// How many years of a name, and of a title, are looked at. Made-up ones may have
/// hundreds, each compared with those of other shows; a show is at most left on
/// its own for one that isn't.
const MOST_YEARS: usize = 8;

/// A title as it is compared with others: as keys have it, without accents.
struct Name {
    /// The title alone ([`alone`]).
    alone: String,
    /// So is what comes before the parentheses it ends in, and whether those have a
    /// year ([`qualified`]).
    qualified: Option<(String, bool)>,
    /// The title before the country it ends in, and that ([`with_country`]).
    country: Option<(String, &'static str)>,
    /// The numbers in it that may be years.
    numbers: Vec<i64>,
}

impl Name {
    fn of(name: &str) -> Self {
        let title = alone(&plain(name));
        let numbers = name.split(|c: char| !c.is_ascii_digit()).filter_map(|digits| digits.parse().ok());
        Self {
            qualified: qualified(name).map(|(rest, qualifier)| (alone(&plain(rest)), is_year(qualifier))),
            country: with_country(&title),
            alone: title,
            numbers: numbers.filter(|number| (1800..=2200).contains(number)).take(MOST_YEARS).collect(),
        }
    }

    /// The title without the country, or a last word that could be one.
    fn bare(&self) -> &str {
        self.country.as_ref().map_or(&self.alone, |(rest, _)| rest)
    }

    /// Whether two names are of one title. "This Is Us" ends in a word, and "This
    /// Is Us (US)" in a country.
    fn is(&self, other: &Self) -> bool {
        [&self.alone, self.bare()].iter().any(|name| *name == other.alone || *name == other.bare())
    }

    /// Whether one of two names of different titles has the other in it.
    fn differs(&self, title: &Self) -> bool {
        let (own, of) = (self.bare(), title.bare());
        (of.contains(own) || !of.is_empty() && own.contains(of)) && !self.is(title)
    }
}

impl Told {
    fn new(show: KnownShow, given: Given) -> Self {
        let (own, named) = (show.own_ids(), show.named());
        let folder = show.path.as_deref().and_then(|path| Path::new(path).file_name()).and_then(folder_country);
        let (name, years): (Option<Name>, Option<Vec<i64>>) =
            named.map(|(title, years)| (Name::of(&title), years.into_iter().take(MOST_YEARS).collect())).unzip();
        let titles: Vec<Name> = given.titles.iter().map(|title| Name::of(title)).collect();
        let differs = name.as_ref().is_some_and(|own| {
            titles.iter().any(|title| own.differs(title)) && !titles.iter().any(|title| own.is(title))
        });
        // (Fix Match sets that of another show aside.)
        let nfo_title = show.nfo_title.filter(|title| given.titles.contains(title));
        Self {
            id: show.id,
            rematched: show.rematched,
            matched: show.matched,
            own,
            countries: name.iter().filter_map(|name| name.country.clone()).chain(folder).collect(),
            name,
            years: years.unwrap_or_default(),
            differs,
            titles,
            nfo_title: nfo_title.as_deref().map(Name::of),
            year: given.year,
            unknown: given.unknown,
        }
    }

    pub async fn of(conn: &mut SqliteConnection, id: i64) -> sqlx::Result<Option<Self>> {
        let Some(mut told) = Self::read(conn, id).await? else { return Ok(None) };
        let merged: Vec<String> =
            sqlx::query_scalar("SELECT key FROM item_aliases WHERE item_id = ?").bind(id).fetch_all(&mut *conn).await?;
        if merged.is_empty() {
            return Ok(Some(told));
        }
        for key in &merged {
            let title = name_key_of(key).strip_prefix("show:").and_then(|key| key.rsplit_once(':'));
            told.countries.extend(title.and_then(|(title, _)| with_country(&alone(&plain(title)))));
        }
        // A country after the year isn't in those, but in the folders' names.
        let files: Vec<String> = sqlx::query_scalar(
            "SELECT f.path FROM items e JOIN media_files f ON f.item_id = e.id
             WHERE e.grandparent_id = ? AND e.kind = 'episode'",
        )
        .bind(id)
        .fetch_all(conn)
        .await?;
        let folders = files.iter().flat_map(|file| Path::new(file).ancestors().skip(1).filter_map(Path::file_name));
        told.countries.extend(folders.collect::<BTreeSet<_>>().into_iter().filter_map(folder_country));
        Ok(Some(told))
    }

    /// The show as it is now that `gone` went into it. The countries are those of
    /// both, not read again from the names of all the shows merged into it: a scan
    /// may merge thousands into one.
    pub async fn with(mut self, conn: &mut SqliteConnection, gone: Self) -> sqlx::Result<Option<Self>> {
        self.countries.extend(gone.countries);
        let now = Self::read(conn, self.id).await?;
        Ok(now.map(|now| Self { countries: self.countries, ..now }))
    }

    /// The show without what comes from the names of those merged into it.
    async fn read(conn: &mut SqliteConnection, id: i64) -> sqlx::Result<Option<Self>> {
        let show: Option<KnownShow> = sqlx::query_as(concat!(known_shows!(), " WHERE i.id = ? AND i.kind = 'show'"))
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
        let Some(show) = show else { return Ok(None) };
        Ok(Some(Self::new(show, Given::of(conn, id).await?)))
    }
}

/// A show that casts doubt on a match, and what it has.
pub(super) type Doubt = (i64, &'static str);

/// Why shows `a` and `b`, which `source` gave one id, may be two: it gives
/// that title's details for both. A source that doesn't find a remake may
/// answer with the first show of that name. So neither may have a folder that
/// casts doubt on its match ([`folder_doubt`]), and the years they have, which
/// an NFO file may give, are the same or off by one, unless both matches are
/// settled ([`settled`]). Nor may one folder's name be longer than the other's
/// ("The Lantern Shorts" beside "The Lantern"), whatever titles the metadata
/// language or an NFO file gives; nor may the NFO files of both give titles that
/// aren't the same, as neither has the source's then. Neither counts when both
/// are settled, or when one is and that show has the other folder's name as a
/// title: a settled match says nothing of the other show's.
pub(super) fn doubt(a: &Told, b: &Told, source: TvSource) -> Option<Doubt> {
    let settled = [settled(a, b, source), settled(b, a, source)];
    for ((show, other), settled) in [(a, b), (b, a)].into_iter().zip(settled) {
        let reason = match settled {
            Some(true) => None,
            Some(false) => Some("has another id"),
            None if show.unknown => Some("was edited before what its source gives was kept"),
            None => folder_doubt(show, other),
        };
        if let Some(reason) = reason {
            return Some((show.id, reason));
        }
    }
    let names = a.name.as_ref().zip(b.name.as_ref());
    let titles = a.nfo_title.as_ref().zip(b.nfo_title.as_ref());
    let reason = if names.is_some_and(|(a, b)| a.differs(b)) {
        Some("has a folder with a longer or shorter name than the other's")
    } else {
        titles.is_some_and(|(a, b)| !a.is(b)).then_some("has an NFO file with another title than the other's")
    };
    if let Some(reason) = reason {
        let has = |show: &Told, other: &Told| {
            other.name.as_ref().is_some_and(|name| show.titles.iter().any(|title| name.is(title)))
        };
        let doubtful = match settled {
            [None, None] => Some(a),
            [None, Some(_)] => (!has(b, a)).then_some(a),
            [Some(_), None] => (!has(a, b)).then_some(b),
            [Some(_), Some(_)] => None,
        };
        if let Some(show) = doubtful {
            return Some((show.id, reason));
        }
    }
    let years = a.year.zip(b.year);
    let apart = settled != [Some(true), Some(true)] && years.is_some_and(|(a, b)| another_year(a, b));
    apart.then_some((a.id, "has another year"))
}

/// Whether the match of `show`, by `source`, is right, when that is settled: a
/// match made by hand is, and so is one to the id its folder gives, and when
/// the folders of both give one id, whichever the source has. An id of another
/// kind settles it when `other`, matched to the same title, has it
/// too, from its source or its own folder; that the show itself has it says
/// nothing, as it takes one added to its folder's name later. Another IMDb id
/// than the title's says that the match is wrong. Ids of two shows at another
/// source don't: it may have as two what `source` has as one.
fn settled(show: &Told, other: &Told, source: TvSource) -> Option<bool> {
    if show.rematched || (show.own.shares_with(&other.own) && !show.own.conflicts_with(&other.own)) {
        return Some(true);
    }
    if let Some(id) = show.own.of(source) {
        return Some(show.matched.of(source) == Some(id));
    }
    match show.own.imdb_id.as_ref().zip(other.matched.imdb_id.as_ref()) {
        Some((own, other)) => Some(own == other),
        None => show.own.shares_with(&other.matched).then_some(true),
    }
}

/// Why the name of the folder of `show` casts doubt on its match, the title
/// that `other` is matched to as well. Not when the two say the same, as the
/// folders of a show's seasons do: they are one show, whichever it is, as two
/// folders of one name are. Else, a year in it must be that title's, or off by
/// one, or be in the title itself; and a folder without a year must have what the
/// source sets after the title in parentheses, a year or a country, as it does
/// when several shows have that title. Nor may it have a country
/// ([`with_country`]) where that title, or the other folder, has another, those of
/// shows merged into either included. And its name may not be longer or shorter
/// than the title, unless the other folder's is the same: a source finds "The
/// Lantern" for "The Lantern Shorts" too. A name unlike the title is another one
/// the source has for it. What the source gives may only be left on `other`, when
/// the show has an NFO file's.
fn folder_doubt(show: &Told, other: &Told) -> Option<&'static str> {
    let own = show.name.as_ref()?;
    let one_name = other.name.as_ref().is_some_and(|name| name.alone == own.alone);
    if one_name && show.years == other.years && show.countries == other.countries {
        return None;
    }
    let titles = || show.titles.iter().chain(&other.titles);
    let told_apart = |title: &Name| title.qualified.as_ref().is_some_and(|(rest, year)| *year || *rest == own.alone);
    if show.years.is_empty() && titles().any(told_apart) {
        return Some("has a folder that lacks what the source tells the title apart by");
    }
    let given = show.year.or(other.year);
    let fits = |year: &i64| {
        given.is_none_or(|given| !another_year(given, *year)) || titles().any(|title| title.numbers.contains(year))
    };
    if !show.years.is_empty() && !show.years.iter().any(fits) {
        return Some("has a folder of another year");
    }
    let others = || titles().filter_map(|title| title.country.as_ref()).chain(&other.countries);
    let another = |(title, country): &(String, &str)| others().any(|(of, named)| of == title && named != country);
    if show.countries.iter().any(another) {
        return Some("has a folder of another country");
    }
    let same = other.name.iter().chain(&other.titles).any(|name| own.is(name));
    // Its NFO file's title stands in the place of the source's.
    let differs = show.differs || show.nfo_title.is_some() && other.titles.iter().any(|title| own.differs(title));
    (differs && !same).then_some("has a folder with a longer or shorter name than the title")
}

/// A title as keys have it without the years in it, nor what the folders of a
/// season and of an episode have after it: "the lantern" of "the lantern 1978",
/// "the lantern s01 german dl", "the lantern season 1" and "the lantern s01e01".
/// "The Lantern Specials" may be a show of its own.
fn alone(title: &str) -> String {
    let before = episode_prefix(title).filter(|before| !before.is_empty());
    let title = before.as_deref().unwrap_or(title);
    let season = |rest: &str| !rest.starts_with("special") && season_from_dir(rest).is_some();
    let season = title.match_indices(' ').find(|(at, _)| season(&title[at + 1..]));
    let title = season.map_or(title, |(at, _)| &title[..at]);
    let words = title.split(' ').enumerate().filter(|(at, word)| *at == 0 || !is_year(word)).map(|(_, word)| word);
    words.collect::<Vec<_>>().join(" ")
}

/// A title ([`alone`]) that ends in a country, and its code: "the lantern" and
/// "GB" of "the lantern uk". Countries are those Pley knows the ratings of:
/// another word of two letters may be anything.
fn with_country(title: &str) -> Option<(String, &'static str)> {
    let (rest, last) = title.rsplit_once(' ')?;
    let code = match last {
        "uk" => "gb",
        "usa" => "us",
        code => code,
    };
    let system = crate::ratings::SYSTEMS.iter().find(|system| system.country.eq_ignore_ascii_case(code))?;
    Some((rest.to_owned(), system.country))
}

/// The title and the country ([`with_country`]) that a folder's name gives, also
/// after the year, where keys end.
fn folder_country(folder: &OsStr) -> Option<(String, &'static str)> {
    let folder = folder.to_string_lossy();
    let years = years_in(&folder).into_iter().take(MOST_YEARS);
    let name = years.fold(folder.to_string(), |name, year| name.replace(&year.to_string(), ""));
    with_country(&alone(&plain(&title_and_year(&name).0)))
}

/// Whether two years are of different titles: sources and names are often off
/// by one.
fn another_year(a: i64, b: i64) -> bool {
    a.abs_diff(b) > 1
}

/// A title as keys have it, without accents: names often lack them.
fn plain(title: &str) -> String {
    normalize_key(&without_accents(title))
}

/// A title that ends in parentheses, and what they have: "The Lantern" and
/// "US" of "The Lantern (US)". Japanese and Chinese ones may be full-width.
fn qualified(title: &str) -> Option<(&str, &str)> {
    let (rest, qualifier) = title.trim_end().strip_suffix([')', '）'])?.rsplit_once(['(', '（'])?;
    Some((rest, qualifier.trim())).filter(|(rest, _)| !rest.trim().is_empty())
}

fn is_year(text: &str) -> bool {
    text.parse().is_ok_and(|year| (1900..=max_year()).contains(&year))
}

/// Folders whose show went into another ([`super::merge`]) take the key of
/// that one's name: those in it, and new ones with a name that made a show
/// merged into it. Not one that was corrected since ([`corrected`], by the
/// `ids` of folders): its name makes a show again, unless other folders of
/// the name stay, which it is told apart from then ([`Folder::apart`]). When
/// it is the folder the show is named after, every name merged into the show
/// is let go, as the show goes by what that folder says now. Folders that
/// can't be read stay: `away` are the shows that have some, which may have
/// the name. Returns what is let go so.
fn follow_merged(
    folders: &mut [Folder],
    shows: &[KnownShow],
    merged: &Merged,
    ids: &HashMap<PathBuf, ItemIds>,
    away: &HashSet<i64>,
) -> LetGo {
    let by_id: HashMap<i64, &KnownShow> = shows.iter().map(|s| (s.id, s)).collect();
    let followed = merged.followed(folders, ids);
    let mut gone = LetGo::default();
    let into: HashSet<i64> = merged.aliases.iter().map(|(_, show)| *show).collect();
    let mut leaving: Vec<(usize, i64, &ItemIds)> = Vec::new();
    for (i, (folder, follows)) in folders.iter().zip(&followed).enumerate() {
        let Some(ids) = ids.get(&folder.path) else { continue };
        let own = |id: &i64| {
            into.contains(id)
                && by_id.get(id).is_some_and(|s| s.path.as_deref().map(Path::new) == Some(folder.path.as_path()))
        };
        let Some(show) = follows.or(folder.current.filter(own)).and_then(|id| by_id.get(&id)) else { continue };
        if !corrected(show, ids, merged.ids.get(&show.id)) {
            continue;
        }
        gone.shows.insert(show.id);
        if own(&show.id) {
            gone.ids.extend(each_id(ids).map(|id| (show.id, id)));
            gone.names.extend(merged.names(show.id).map(|name| (show.id, name.to_owned())));
        } else {
            leaving.push((i, show.id, ids));
        }
    }
    let left: HashSet<usize> = leaving.iter().map(|(i, ..)| *i).collect();
    let staying: HashSet<(i64, String)> = (folders.iter().zip(&followed).enumerate())
        .filter(|(i, _)| !left.contains(i))
        .filter_map(|(_, (folder, show))| Some(((*show)?, folder.key.clone())))
        .collect();
    for (i, show, ids) in leaving {
        let name = (show, folders[i].key.clone());
        // (Folders with one TMDB id in their names are always one show.)
        let one_show = name.1.starts_with("show:tmdb:");
        let stays = staying.contains(&name) || away.contains(&show);
        if stays && !gone.names.contains(&name) && !one_show {
            folders[i].apart = Some(show);
            continue;
        }
        gone.ids.extend(each_id(ids).map(|id| (show, id)));
        if !one_show || !staying.contains(&name) {
            gone.names.insert(name);
        }
    }
    for (folder, show) in folders.iter_mut().zip(followed) {
        let Some(show) = show.and_then(|id| by_id.get(&id)) else { continue };
        if folder.apart.is_none() && !gone.names.contains(&(show.id, folder.key.clone())) {
            folder.key = name_key_of(&show.key).to_owned();
            folder.settled = folder.current.is_some();
        }
    }
    gone
}

/// Names that make a show again, which one went into another before
/// ([`follow_merged`]).
#[derive(Debug, Default)]
pub(super) struct LetGo {
    /// The show each was merged into, and the name.
    names: HashSet<(i64, String)>,
    /// The ids that said so, with that show: a folder that is merged into it
    /// with them again stays.
    ids: HashSet<(i64, String)>,
    /// The shows that a folder leaves, also alone ([`Folder::apart`]).
    shows: HashSet<i64>,
}

impl LetGo {
    pub fn is_empty(&self) -> bool {
        self.names.is_empty() && self.ids.is_empty()
    }
}

/// Before show `from` goes into show `into`: the ids their folders have and
/// those they're matched to are remembered ([`corrected`]), and so are the
/// titles that told it apart ([`keep_source_titles`]).
pub(super) async fn remember_ids(conn: &mut SqliteConnection, into: i64, from: i64) -> sqlx::Result<()> {
    for sql in [
        "INSERT OR IGNORE INTO merged_ids (item_id, id) SELECT ?, id FROM merged_ids WHERE item_id = ?",
        "INSERT OR IGNORE INTO source_titles (item_id, id, title) SELECT ?, id, title FROM source_titles WHERE item_id = ?",
    ] {
        sqlx::query(sql).bind(into).bind(from).execute(&mut *conn).await?;
    }
    let shows: Vec<KnownShow> = sqlx::query_as(concat!(known_shows!(), " WHERE i.id IN (?, ?)"))
        .bind(into)
        .bind(from)
        .fetch_all(&mut *conn)
        .await?;
    let named = |show: &KnownShow| show.path.as_deref().map(|path| named_ids(Path::new(path))).unwrap_or_default();
    let ids: HashSet<String> = shows
        .iter()
        .flat_map(|show| {
            let hinted = show.hinted_ids().unwrap_or_default();
            [show.matched.clone(), show.ids(), named(show), hinted, ids_in_key(&show.key)]
        })
        .flat_map(|ids| each_id(&ids).collect::<Vec<_>>())
        .collect();
    for id in ids {
        sqlx::query("INSERT OR IGNORE INTO merged_ids (item_id, id) VALUES (?, ?)")
            .bind(into)
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// Whether the key `key` is told apart from others of the name `name` by one
/// of `folder`'s `ids`, or by that folder.
fn tells(key: &str, name: &str, ids: &ItemIds, folder: &Path) -> bool {
    name_key_of(key) == name && (ids_in_key(key).shares_with(ids) || key == folder_key(name, folder))
}

/// Of the keys of the shows merged into the show `key` (`aliases`), the one
/// whose files are in `folder`, whose name makes the key `name`. By the id or
/// folder that tells the key apart from others of that name; else the name
/// itself, when no other key has it. `None` for the show's own, and for those
/// the name alone can't tell apart: a scan reads what their files say.
pub(super) fn merged_from<'a>(
    name: &str,
    folder: Option<&Path>,
    key: &str,
    aliases: &'a [String],
) -> Option<&'a String> {
    let tells = |key: &str| folder.is_some_and(|folder| tells(key, name, &named_ids(folder), folder));
    let own = name_key_of(key) == name;
    if own && tells(key) {
        return None;
    }
    let named: Vec<&String> = aliases.iter().filter(|alias| name_key_of(alias) == name).collect();
    if let Some(alias) = named.iter().find(|alias| tells(alias)) {
        return Some(alias);
    }
    match named[..] {
        [only] if !own && only == name => Some(only),
        _ => None,
    }
}

/// The show that the show of `key` went into ([`super::merge`]), and its key.
pub(super) async fn merged_into(
    conn: &mut SqliteConnection,
    library_id: i64,
    key: &str,
) -> sqlx::Result<Option<(i64, String)>> {
    sqlx::query_as(
        "SELECT i.id, i.key FROM item_aliases a JOIN items i ON i.id = a.item_id
         WHERE a.library_id = ? AND a.key = ? AND i.kind = 'show'",
    )
    .bind(library_id)
    .bind(key)
    .fetch_optional(&mut *conn)
    .await
}

/// Each of `ids`, told apart by whose it is.
fn each_id(ids: &ItemIds) -> impl Iterator<Item = String> {
    let ItemIds { tmdb_id, imdb_id, tvdb_id, tvmaze_id } = ids;
    [
        tmdb_id.map(|id| format!("tmdb:{id}")),
        imdb_id.as_ref().map(|id| format!("imdb:{id}")),
        tvdb_id.map(|id| format!("tvdb:{id}")),
        tvmaze_id.map(|id| format!("tvmaze:{id}")),
    ]
    .into_iter()
    .flatten()
}

/// Where a scan puts the files of a library's show folders.
#[derive(Debug, Default)]
pub(super) struct Placement {
    /// Show folder → the key of the show its files go into.
    pub keys: HashMap<PathBuf, String>,
    /// Folders that leave the show their files are in, with that show.
    pub leaving: Vec<(PathBuf, i64)>,
    /// Shows named after another folder now: the one they were named after
    /// went, or left them.
    pub paths: Vec<(i64, PathBuf)>,
    /// Shows whose key changes, with the new key: all their folders go to a
    /// show of that key, which there isn't yet.
    pub keys_changed: Vec<(i64, String)>,
    /// Names that make a show of their own again.
    pub let_go: LetGo,
}

/// The ids of the show `key` fit `ids`: none of them differs.
fn fits(shows: &[(String, ItemIds)], key: &str, ids: &ItemIds) -> bool {
    shows.iter().find(|(k, _)| k == key).is_none_or(|(_, of)| !ids.conflicts_with(of))
}

/// The show `key` is known by `ids` too.
fn add(shows: &mut Vec<(String, ItemIds)>, key: &str, ids: &ItemIds) {
    match shows.iter_mut().find(|(k, _)| k == key) {
        Some((_, of)) => join(of, ids),
        None => shows.push((key.to_owned(), ids.clone())),
    }
}

/// `of` with the ids of `ids` it lacks.
fn join(of: &mut ItemIds, ids: &ItemIds) {
    of.tmdb_id = of.tmdb_id.or(ids.tmdb_id);
    of.imdb_id = of.imdb_id.take().or_else(|| ids.imdb_id.clone());
    of.tvdb_id = of.tvdb_id.or(ids.tvdb_id);
    of.tvmaze_id = of.tvmaze_id.or(ids.tvmaze_id);
}

/// Which show each of `folders` goes into, of the library's `shows`.
/// `unavailable` are the folders the scan couldn't read; `held` keeps every
/// folder in its show (while an import brings what was done with them);
/// `merged` are the keys of shows merged into others; `nfo_ids` gives the ids
/// of a folder's `.plexmatch` or `tvshow.nfo` file.
pub(super) fn place(
    folders: Vec<Folder>,
    shows: &[KnownShow],
    merged: &HashSet<String>,
    unavailable: &[PathBuf],
    held: bool,
    mut nfo_ids: impl FnMut(&Path) -> Option<ItemIds>,
) -> Placement {
    let by_id: HashMap<i64, &KnownShow> = shows.iter().map(|s| (s.id, s)).collect();
    let mut known: HashMap<&str, Vec<&KnownShow>> = HashMap::new();
    for show in shows {
        known.entry(name_key_of(&show.key)).or_default().push(show);
    }
    let mut named: BTreeMap<String, Vec<Folder>> = BTreeMap::new();
    for folder in folders {
        named.entry(folder.key.clone()).or_default().push(folder);
    }

    let mut out = Placement::default();
    // Show key → the folders placed in it, in order.
    let mut placed: HashMap<String, Vec<PathBuf>> = HashMap::new();
    let mut settle = |out: &mut Placement, folder: Folder, target: String| {
        if let Some(show) = folder.current.and_then(|id| by_id.get(&id))
            && show.key != target
        {
            out.leaving.push((folder.path.clone(), show.id));
        }
        placed.entry(target.clone()).or_default().push(folder.path.clone());
        out.keys.insert(folder.path, target);
    };
    for (key, mut folders) in named {
        let group = known.get(key.as_str()).map(Vec::as_slice).unwrap_or_default();
        let found: HashSet<PathBuf> = folders.iter().map(|f| f.path.clone()).collect();
        // The shows of this name and the ids they're known by: the one their
        // key names, those of the folders placed in them, and while a show's
        // own folder wasn't found, the ids it had. The show the name makes
        // first.
        let mut ids_of: Vec<(String, ItemIds)> = group
            .iter()
            .map(|s| {
                let mut ids = ids_in_key(&s.key);
                if !s.path.as_deref().is_some_and(|p| found.contains(Path::new(p))) {
                    join(&mut ids, &s.ids());
                }
                (s.key.clone(), ids)
            })
            .collect();
        ids_of.sort_by(|(a, _), (b, _)| (*a != key, a).cmp(&(*b != key, b)));
        let current = |f: &Folder| f.current.and_then(|id| by_id.get(&id).copied());
        // Its show, when it is one of this name: one of another name came
        // from names read otherwise before, and the folder goes by its own
        // name now. While held, any.
        let stays_in = |f: &Folder| current(f).filter(|s| held || name_key_of(&s.key) == key);

        // A show found by its TMDB id, and a folder alone with its name
        // whose show knows no ids, have nothing to be told apart from.
        if key.starts_with("show:tmdb:")
            || (folders.len() == 1
                && folders[0].apart.is_none()
                && ids_of.iter().all(|(k, ids)| *k == key && *ids == ItemIds::default()))
        {
            for folder in folders {
                let target = stays_in(&folder).map_or_else(|| key.clone(), |s| s.key.clone());
                settle(&mut out, folder, target);
            }
            continue;
        }

        // First the folders that stay in their shows, each show's own
        // folder before its others: their ids fit those of the folders
        // there before them, and no other show of the name is told apart by
        // one of them while theirs isn't.
        folders.sort_by_cached_key(|f| {
            let rank = match stays_in(f) {
                Some(s) if s.path.as_deref().map(Path::new) == Some(f.path.as_path()) => 0,
                Some(_) => 1,
                None => 2,
            };
            (rank, f.path.clone())
        });
        let named_by = |key: &str, ids: &ItemIds| ids_in_key(key).shares_with(ids);
        let mut others = Vec::new();
        for folder in folders {
            let ids = folder_ids(nfo_ids(&folder.path), &folder.path);
            let stays = stays_in(&folder).filter(|_| folder.apart.is_none()).filter(|s| {
                held || folder.settled
                    || (fits(&ids_of, &s.key, &ids)
                        && (named_by(&s.key, &ids) || !group.iter().any(|t| named_by(&t.key, &ids))))
            });
            match stays {
                Some(show) => {
                    let target = show.key.clone();
                    add(&mut ids_of, &target, &ids);
                    settle(&mut out, folder, target);
                }
                None => others.push((folder, ids)),
            }
        }
        // Then the others: to the show of this name that has their ids, else
        // the show their name makes (the only show of the name, for a folder
        // without ids, when the name makes none), else one of their own.
        for (folder, ids) in others {
            // One that leaves a merged show, or one told apart from it, isn't
            // of the show its name made, which is in that one.
            let left = folder.apart.and_then(|id| by_id.get(&id)).map(|show| show.key.as_str());
            let apart = left.is_some() || (stays_in(&folder).is_some() && merged.contains(&key));
            let only = match ids_of.as_slice() {
                [(only, _)] if ids == ItemIds::default() && !apart => Some(only.clone()),
                _ => None,
            };
            let target = ids_of
                .iter()
                .find(|(k, of)| left != Some(k.as_str()) && ids.shares_with(of) && !ids.conflicts_with(of))
                .map(|(k, _)| k.clone())
                .or(only)
                .or_else(|| (!apart && fits(&ids_of, &key, &ids)).then(|| key.clone()))
                .unwrap_or_else(|| {
                    apart_key(&key, &ids, &folder.path, |k| {
                        ids_of.iter().any(|(s, _)| s == k) || (apart && merged.contains(k))
                    })
                });
            add(&mut ids_of, &target, &ids);
            settle(&mut out, folder, target);
        }
    }

    // A show all of whose folders go to one show that isn't there yet (their
    // names are read otherwise now, say) becomes that show: it takes its
    // key, and keeps its items and what was done with it.
    let mut taken: HashSet<String> = shows.iter().map(|s| s.key.clone()).collect();
    for show in shows {
        if placed.contains_key(&show.key) {
            continue;
        }
        let targets: HashSet<&String> =
            out.leaving.iter().filter(|(_, id)| *id == show.id).filter_map(|(f, _)| out.keys.get(f)).collect();
        if let [target] = targets.into_iter().collect::<Vec<_>>()[..]
            && taken.insert(target.clone())
        {
            out.keys_changed.push((show.id, target.clone()));
        }
    }
    let renamed: HashMap<i64, &str> = out.keys_changed.iter().map(|(id, key)| (*id, key.as_str())).collect();
    out.leaving.retain(|(_, id)| !renamed.contains_key(id));

    // A show is named after its first folder (its path) for as long as that
    // folder is its: when it went, or left the show, the first folder placed
    // in it. A folder that couldn't be read is still the show's.
    for show in shows {
        let key = renamed.get(&show.id).copied().unwrap_or(&show.key);
        let Some(folders) = placed.get(key) else { continue };
        if let Some(own) = show.path.as_deref().map(Path::new)
            && (folders.iter().any(|f| f == own)
                || (!out.keys.contains_key(own) && unavailable.iter().any(|u| own.starts_with(u))))
        {
            continue;
        }
        out.paths.push((show.id, folders[0].clone()));
    }
    out
}

/// The ids of the show in a `tvshow.nfo` file, if any; `None` when the file
/// can't be read.
fn read_nfo_ids(path: &Path) -> Option<Option<ItemIds>> {
    let entries = nfo::read(path)?;
    Some(entries.into_iter().find(is_show_entry).map(|entry| ItemIds::of_nfo("show", &entry.ids)))
}

/// The `tvshow.nfo` files a scan read, by path: their size and
/// modification time, and the ids they gave. The next scan reads only
/// those that changed.
pub(super) type NfoCache = HashMap<PathBuf, NfoEntry>;
type NfoEntry = (i64, i64, Option<ItemIds>);

/// The `tvshow.nfo` and `.plexmatch` files a scan knows of.
struct NfoFiles<'a> {
    sidecars: &'a Sidecars,
    listed: &'a HashMap<PathBuf, (i64, i64)>,
    cache: &'a NfoCache,
    /// The ids `.plexmatch` files give folders, which come first.
    hinted: &'a HashMap<PathBuf, ItemIds>,
    read_nfo: bool,
}

impl NfoFiles<'_> {
    /// `folder`'s `tvshow.nfo` file.
    fn of(&self, folder: &Path) -> Option<PathBuf> {
        self.sidecars.folder_nfo(folder, &["tvshow"]).filter(|_| self.read_nfo)
    }

    /// The ids of `folder`'s files, and the `tvshow.nfo` file they come from
    /// with what the next scan knows it by. One that couldn't be read is
    /// read again the next time.
    fn ids(&self, folder: &Path) -> (Option<ItemIds>, Option<(PathBuf, NfoEntry)>) {
        if let Some(ids) = self.hinted.get(folder) {
            return (Some(ids.clone()), None);
        }
        let Some(path) = self.of(folder) else { return (None, None) };
        let listed = self.listed.get(&path).copied();
        let ids = match (listed, self.cache.get(&path)) {
            (Some(now), Some((size, mtime, ids))) if now == (*size, *mtime) => Some(ids.clone()),
            _ => read_nfo_ids(&path),
        };
        let file = listed.zip(ids.clone()).map(|((size, mtime), ids)| (path, (size, mtime, ids)));
        (ids.flatten(), file)
    }
}

/// What a scan knows when it places a TV library's show folders.
pub(super) struct Scan<'a> {
    pub library_id: i64,
    /// The files the walk found.
    pub media: Vec<&'a FoundFile>,
    /// The library's known files, by path: the show each is in, and the
    /// length read from it.
    pub known: HashMap<&'a str, (i64, Option<i64>)>,
    pub sidecars: Arc<Sidecars>,
    pub hints: Arc<PlexMatches>,
    /// Whether NFO files are read.
    pub read_nfo: bool,
    /// The size and modification time of the NFO files the walk listed.
    pub listed: HashMap<PathBuf, (i64, i64)>,
    /// Folders the walk couldn't read.
    pub unavailable: Vec<PathBuf>,
    /// Folders stay in their shows ([`place`]).
    pub held: bool,
    /// In a scan of part of the library, the shows with show folders
    /// outside it.
    pub outside: Option<HashSet<i64>>,
}

/// Where the files of a TV library's show folders go ([`place`]), and the
/// files that change shows, with their length: they are written again
/// without being read again. `nfos` holds, by library, the `tvshow.nfo`
/// files the last scans read.
///
/// A scan of part of the library places its folders with the shows' folders
/// in the rest as they were, a show's own folder there kept as one that
/// can't be read is. `None` when that may not be where all of the library
/// would place them: a folder would go into or out of a show with folders
/// in the rest, a new folder has the name of such a show, the `tvshow.nfo`
/// or a `.plexmatch` file of one of its folders changed, or such a show would
/// take another key or folder.
pub(super) async fn plan(
    db: &Db,
    scan: Scan<'_>,
    nfos: &Mutex<HashMap<i64, NfoCache>>,
) -> anyhow::Result<Option<(Placement, HashMap<String, Option<i64>>)>> {
    let shows: Vec<KnownShow> = sqlx::query_as(concat!(known_shows!(), " WHERE i.library_id = ? AND i.kind = 'show'"))
        .bind(scan.library_id)
        .fetch_all(&db.read)
        .await?;

    // The show folders, an episode of each (whose name is the folder's),
    // and how many of their episodes each show has; then their bonus
    // material, which goes where they go.
    let mut found: BTreeMap<PathBuf, (&FoundFile, BTreeMap<i64, usize>)> = BTreeMap::new();
    let mut files: Vec<(&FoundFile, PathBuf)> = Vec::new();
    let (episodes, extras): (Vec<&FoundFile>, Vec<&FoundFile>) =
        scan.media.iter().copied().partition(|f| f.extra.is_none());
    for file in episodes {
        let Some(dir) = show_dir(&file.path, file.naming_root()) else { continue };
        let (_, counts) = found.entry(dir.clone()).or_insert_with(|| (file, BTreeMap::new()));
        if let Some((show, _)) = scan.known.get(path_str(&file.path).as_str()) {
            *counts.entry(*show).or_default() += 1;
        }
        files.push((file, dir));
    }
    for file in extras {
        if let Some(dir) = show_dir(&file.path, file.naming_root()).filter(|dir| found.contains_key(dir)) {
            files.push((file, dir));
        }
    }
    let mut hints: HashMap<PathBuf, ShowHint> =
        found.keys().filter_map(|folder| Some((folder.clone(), scan.hints.show_hint(folder)?))).collect();
    let shared: HashSet<String> = if hints.is_empty() {
        HashSet::new()
    } else {
        found
            .iter()
            .filter(|(folder, _)| !hints.contains_key(*folder))
            .map(|(_, (file, _))| parse_episode(&file.path, file.naming_root()))
            .map(|name| name_key(&name.show, name.show_year, None))
            .collect()
    };
    let merged = Merged::load(db, scan.library_id).await?;
    let by_hand: HashMap<i64, &KnownShow> = shows.iter().filter(|s| s.rematched).map(|s| (s.id, s)).collect();
    let mut folders: Vec<Folder> = found
        .into_iter()
        .map(|(path, (file, counts))| {
            let name = parse_episode(&file.path, file.naming_root());
            // The show with the most of them, the oldest of those.
            let current = counts.iter().max_by_key(|&(id, n)| (*n, Reverse(*id))).map(|(id, _)| *id);
            let hint = hints.get(&path);
            let key = hinted_key(&name, hint, &shared);
            // In a show matched by hand, a folder stays, whatever its files
            // say, unless that match let it go.
            let fixed = hint.zip(current.and_then(|id| by_hand.get(&id)));
            let apart = fixed
                .filter(|(hint, show)| !scan.held && merged.let_go(show.id, &key, &hint.ids(), &path))
                .map(|(_, show)| show.id);
            let stays = fixed.filter(|(_, show)| apart.is_none() && !merged.apart.contains(&(key.clone(), show.id)));
            let (key, settled) = match stays {
                Some((_, show)) => {
                    hints.remove(&path);
                    (name_key_of(&show.key).to_owned(), merged.names(show.id).next().is_some())
                }
                None => (key, false),
            };
            Folder { key, path, current, settled, apart }
        })
        .collect();
    let hinted: HashMap<PathBuf, ItemIds> = hints
        .iter()
        .map(|(folder, hint)| (folder.clone(), hint.ids()))
        .filter(|(_, ids)| *ids != ItemIds::default())
        .collect();
    join_hinted(&mut folders, &shows, &hinted);
    let (library_id, whole) = (scan.library_id, scan.outside.is_none());
    let cache = nfos.lock().remove(&library_id).unwrap_or_default();
    // The ids of the folders of merged shows, which say whether they still
    // follow them. (While an import holds folders in their shows, they do.)
    let (ids, cache) = if merged.aliases.is_empty() || scan.held {
        (HashMap::new(), cache)
    } else {
        let into: HashSet<i64> = merged.aliases.iter().map(|(_, show)| *show).collect();
        let names: HashSet<&str> = merged.aliases.iter().map(|(key, _)| key.as_str()).collect();
        let asked: Vec<PathBuf> = folders
            .iter()
            .filter(|f| f.current.map_or_else(|| names.contains(f.key.as_str()), |show| into.contains(&show)))
            .map(|folder| folder.path.clone())
            .collect();
        let (sidecars, listed, hinted, read_nfo) =
            (scan.sidecars.clone(), scan.listed.clone(), hinted.clone(), scan.read_nfo);
        crate::util::blocking(move || {
            let files = NfoFiles { sidecars: &sidecars, listed: &listed, cache: &cache, hinted: &hinted, read_nfo };
            let ids = asked.into_iter().map(|path| (path.clone(), folder_ids(files.ids(&path).0, &path))).collect();
            Ok((ids, cache))
        })
        .await?
    };
    let away: HashSet<i64> = if scan.unavailable.is_empty() || ids.is_empty() {
        HashSet::new()
    } else {
        let unread = |file: &str| scan.unavailable.iter().any(|folder| Path::new(file).starts_with(folder));
        scan.known.iter().filter(|(file, _)| unread(file)).map(|(_, (show, _))| *show).collect()
    };
    let let_go = follow_merged(&mut folders, &shows, &merged, &ids, &away);
    // Of a scan of part of the library, the shows it touches (by their files,
    // or by their folders' names) that have show folders in the rest too.
    let spread: HashSet<i64> = match &scan.outside {
        Some(outside) => {
            let names: HashSet<&str> = folders.iter().map(|f| f.key.as_str()).collect();
            scan.known
                .values()
                .map(|(show, _)| *show)
                .chain(shows.iter().filter(|s| names.contains(name_key_of(&s.key))).map(|s| s.id))
                .filter(|show| outside.contains(show))
                .collect()
        }
        None => HashSet::new(),
    };
    // Their own folders in the rest, which the scan didn't look at.
    let walked: HashSet<&Path> = folders.iter().map(|f| f.path.as_path()).collect();
    let kept: Vec<PathBuf> = shows
        .iter()
        .filter(|s| spread.contains(&s.id))
        .filter_map(|s| s.path.as_deref().map(PathBuf::from))
        .filter(|own| !walked.contains(own.as_path()) && !scan.known.keys().any(|f| Path::new(f).starts_with(own)))
        .collect();
    let currents: Vec<(PathBuf, String, Option<i64>)> =
        folders.iter().map(|f| (f.path.clone(), f.key.clone(), f.current)).collect();

    let (mut placement, changed, cache) = {
        let shows = shows.clone();
        let merged: HashSet<String> = merged.aliases.into_iter().map(|(key, _)| key).collect();
        let Scan { sidecars, hints, read_nfo, listed, mut unavailable, held, .. } = scan;
        unavailable.extend(kept);
        let spread = spread.clone();
        crate::util::blocking(move || {
            let files = NfoFiles { sidecars: &sidecars, listed: &listed, cache: &cache, hinted: &hinted, read_nfo };
            // The folders of shows with folders in the rest whose
            // `tvshow.nfo` or `.plexmatch` files came or changed since they
            // were last read.
            let changed: HashSet<PathBuf> = folders
                .iter()
                .filter(|f| f.current.is_some_and(|show| spread.contains(&show)))
                .filter(|f| {
                    hints.changed_in(&f.path)
                        || files
                            .of(&f.path)
                            .and_then(|nfo| Some((listed.get(&nfo)?, cache.get(&nfo))))
                            .is_some_and(|(now, before)| before.is_none_or(|(size, mtime, _)| *now != (*size, *mtime)))
                })
                .map(|f| f.path.clone())
                .collect();
            let mut read = NfoCache::new();
            let nfo_ids = |folder: &Path| {
                let (ids, file) = files.ids(folder);
                read.extend(file);
                ids
            };
            let placement = place(folders, &shows, &merged, &unavailable, held, nfo_ids);
            // A scan of part of the library listed only its files: those of
            // the rest are as they were.
            if !whole {
                let mut cache = cache;
                cache.extend(read);
                read = cache;
            }
            Ok((placement, changed, read))
        })
        .await?
    };
    nfos.lock().insert(library_id, cache);
    placement.let_go = let_go;
    // What a show with folders in the rest lets go may be those's too.
    if scan.outside.as_ref().is_some_and(|outside| placement.let_go.shows.iter().any(|show| outside.contains(show))) {
        return Ok(None);
    }

    if !spread.is_empty() {
        let key_of: HashMap<i64, &str> = shows.iter().map(|s| (s.id, s.key.as_str())).collect();
        let spread_keys: HashSet<&str> = spread.iter().filter_map(|show| key_of.get(show).copied()).collect();
        let spread_names: HashSet<&str> = spread_keys.iter().map(|key| name_key_of(key)).collect();
        // (A new folder of such a show's name may share ids with one of its
        // folders in the rest.)
        let moves = currents.iter().any(|(folder, name, current)| {
            let target = placement.keys[folder].as_str();
            let from_spread = current.is_some_and(|show| spread.contains(&show));
            let stays = current.and_then(|show| key_of.get(&show).copied()) == Some(target);
            (!stays && (from_spread || spread_keys.contains(target)))
                || (current.is_none() && spread_names.contains(name.as_str()))
                || changed.contains(folder)
        });
        if moves
            || placement.keys_changed.iter().any(|(show, _)| spread.contains(show))
            || placement.paths.iter().any(|(show, _)| spread.contains(show))
        {
            return Ok(None);
        }
    }

    let mut key_of: HashMap<i64, &str> = shows.iter().map(|s| (s.id, s.key.as_str())).collect();
    key_of.extend(placement.keys_changed.iter().map(|(id, key)| (*id, key.as_str())));
    let mut moving = HashMap::new();
    for (file, dir) in files {
        let path = path_str(&file.path);
        let (Some(target), Some((show, duration))) = (placement.keys.get(&dir), scan.known.get(path.as_str())) else {
            continue;
        };
        if key_of.get(show).is_none_or(|key| key != target) {
            moving.insert(path, *duration);
        }
    }
    Ok(Some((placement, moving)))
}

/// Before the scan writes: names let go make shows of their own again, and
/// the ids that said so are remembered; shows take the keys and are named after the
/// folders [`place`] says, and folders leave their shows ([`leave_folder`]).
pub(super) async fn prepare(conn: &mut SqliteConnection, placement: &Placement) -> sqlx::Result<()> {
    for (show, name) in &placement.let_go.names {
        sqlx::query(
            "DELETE FROM item_aliases
             WHERE item_id = ?1 AND (key = ?2 OR substr(key, 1, length(?2) + 1) = ?2 || ':')",
        )
        .bind(show)
        .bind(name)
        .execute(&mut *conn)
        .await?;
    }
    for (show, id) in &placement.let_go.ids {
        sqlx::query("INSERT OR IGNORE INTO merged_ids (item_id, id) SELECT id, ?2 FROM items WHERE id = ?1")
            .bind(show)
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }
    for (show, key) in &placement.keys_changed {
        sqlx::query("UPDATE items SET key = ? WHERE id = ?").bind(key).bind(show).execute(&mut *conn).await?;
    }
    for (show, folder) in &placement.paths {
        sqlx::query("UPDATE items SET path = ? WHERE id = ?")
            .bind(path_str(folder))
            .bind(show)
            .execute(&mut *conn)
            .await?;
    }
    for (folder, show) in &placement.leaving {
        leave_folder(conn, *show, folder).await?;
    }
    Ok(())
}

/// The seasons of show `show` in `folder`, which leaves it, lose their folder
/// until [`season_folders`] finds them another.
pub(super) async fn leave_folder(conn: &mut SqliteConnection, show: i64, folder: &Path) -> sqlx::Result<()> {
    let seasons: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, path FROM items WHERE parent_id = ? AND kind = 'season' AND path IS NOT NULL")
            .bind(show)
            .fetch_all(&mut *conn)
            .await?;
    for (season, path) in seasons {
        if Path::new(&path).starts_with(folder) {
            sqlx::query("UPDATE items SET path = NULL WHERE id = ?").bind(season).execute(&mut *conn).await?;
        }
    }
    Ok(())
}

/// The library's seasons without a folder (those [`prepare`] let go of,
/// also in a scan that stopped before) get the season folder of one of
/// their episodes' files, under the library's `roots`.
pub(super) async fn season_folders(
    conn: &mut SqliteConnection,
    library_id: i64,
    roots: &[PathBuf],
    hints: &PlexMatches,
) -> sqlx::Result<()> {
    let seasons: Vec<(i64, Option<String>)> = sqlx::query_as(
        "SELECT s.id, (SELECT f.path FROM media_files f JOIN items e ON e.id = f.item_id
                       WHERE e.parent_id = s.id ORDER BY f.id LIMIT 1)
         FROM items s WHERE s.library_id = ? AND s.kind = 'season' AND s.path IS NULL",
    )
    .bind(library_id)
    .fetch_all(&mut *conn)
    .await?;
    for (season, file) in seasons {
        let Some(file) = file else { continue };
        let file = Path::new(&file);
        let Some(root) = roots.iter().filter(|root| file.starts_with(root)).max_by_key(|root| root.as_os_str().len())
        else {
            continue;
        };
        let hint = hints.hint(file, root);
        let Some(folder) = parse_hinted_episode(file, root, hint.as_ref()).season_dir else { continue };
        sqlx::query("UPDATE items SET path = ? WHERE id = ?")
            .bind(path_str(&folder))
            .bind(season)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "show:lantern bay:0";

    fn folder(path: &str, current: Option<i64>) -> Folder {
        Folder { path: PathBuf::from(path), key: KEY.to_owned(), current, settled: false, apart: None }
    }

    fn show(id: i64, key: &str, path: &str) -> KnownShow {
        KnownShow {
            id,
            key: key.to_owned(),
            path: Some(path.to_owned()),
            nfo_ids: None,
            plexmatch: None,
            nfo_year: None,
            nfo_title: None,
            rematched: false,
            matched: ItemIds::default(),
        }
    }

    fn tvdb(id: i64) -> ItemIds {
        ItemIds { tvdb_id: Some(id), ..Default::default() }
    }

    /// The ids of each folder's `tvshow.nfo` file.
    fn nfo(files: &[(&str, ItemIds)]) -> impl FnMut(&Path) -> Option<ItemIds> + use<> {
        let files: HashMap<PathBuf, ItemIds> = files.iter().map(|(p, ids)| (PathBuf::from(p), ids.clone())).collect();
        move |folder| files.get(folder).cloned()
    }

    fn place_all(folders: Vec<Folder>, shows: &[KnownShow], ids: impl FnMut(&Path) -> Option<ItemIds>) -> Placement {
        place(folders, shows, &HashSet::new(), &[], false, ids)
    }

    fn key<'a>(placed: &'a Placement, folder: &str) -> &'a str {
        &placed.keys[Path::new(folder)]
    }

    #[test]
    fn the_first_source_both_have_an_id_of_says_whether_they_match() {
        let ids = |tmdb_id, tvdb_id, tvmaze_id| ItemIds { tmdb_id, tvdb_id, tvmaze_id, imdb_id: None };
        let same = |a: &ItemIds, b: &ItemIds| a.same_match(b) && b.same_match(a);
        assert!(same(&ids(Some(1), Some(2), None), &ids(Some(1), Some(3), None)), "TMDB before TheTVDB");
        assert!(!same(&ids(Some(1), Some(2), None), &ids(Some(4), Some(2), None)));
        assert!(same(&ids(Some(1), Some(2), None), &ids(None, Some(2), Some(5))));
        assert!(same(&ids(None, Some(2), Some(5)), &ids(Some(1), None, Some(5))));
        assert!(!same(&ids(Some(1), None, None), &ids(None, Some(1), Some(1))), "ids of different sources");
        assert!(!same(&ItemIds::default(), &ItemIds::default()));
    }

    #[test]
    fn a_merged_folder_is_corrected_by_ids_that_neither_it_nor_the_match_had() {
        let matched = ItemIds { tmdb_id: Some(1), tvdb_id: Some(10), ..Default::default() };
        let show = KnownShow { matched, ..show(7, KEY, "/a/Lantern Bay") };
        let known = HashSet::from(["tvdb:20".to_owned()]);
        let tmdb = |id| ItemIds { tmdb_id: Some(id), ..Default::default() };
        let corrected = |ids: ItemIds| corrected(&show, &ids, Some(&known));
        assert!(!corrected(ItemIds::default()));
        assert!(!corrected(tmdb(1)) && !corrected(tvdb(10)), "the match's");
        assert!(!corrected(tvdb(20)), "what it had when it was merged");
        assert!(corrected(tmdb(2)) && corrected(tvdb(30)));
        assert!(corrected(ItemIds { tmdb_id: Some(2), ..tvdb(20) }), "a new one that isn't the match's");
        let imdb_id = Some("tt1".to_owned());
        assert!(!corrected(ItemIds { imdb_id: imdb_id.clone(), ..tvdb(20) }), "one more id of the same title");
        assert!(corrected(ItemIds { imdb_id, ..Default::default() }));
        let by_hand = KnownShow { rematched: true, ..show.clone() };
        assert!(!super::corrected(&by_hand, &tmdb(2), Some(&known)), "a match made by hand stays");
    }

    const OTHER_ID: Option<&str> = Some("show 1 has another id");
    const OTHER_YEAR: Option<&str> = Some("show 1 has a folder of another year");
    const LACKS: Option<&str> = Some("show 1 has a folder that lacks what the source tells the title apart by");
    const NAMED: Option<&str> = Some("show 1 has a folder with a longer or shorter name than the title");
    const LONGER: Option<&str> = Some("show 1 has a folder with a longer or shorter name than the other's");
    const COUNTRY: Option<&str> = Some("show 1 has a folder of another country");
    const YEARS: Option<&str> = Some("show 1 has another year");
    const UNKNOWN: Option<&str> = Some("show 1 was edited before what its source gives was kept");

    fn given(titles: &[&str], year: Option<i64>) -> Given {
        Given { titles: titles.iter().map(|title| (*title).to_owned()).collect(), year, ..Given::default() }
    }

    /// A show matched to TheTVDB's 10, in this folder.
    fn in_folder(id: i64, folder: &str) -> KnownShow {
        // A release of a season has its episodes in it, named after it.
        let season = folder.find(".S0").map(|at| at + 4).filter(|end| folder[*end..].starts_with('.'));
        let file = season.map_or("S01E01".to_owned(), |end| format!("{}E01{}", &folder[..end], &folder[end..]));
        let name = parse_episode(Path::new(&format!("/a/{folder}/{file}.mkv")), Path::new("/a"));
        let key = name_key(&name.show, name.show_year, None);
        KnownShow { matched: tvdb(10), ..show(id, &key, &format!("/a/{folder}")) }
    }

    /// Show 2, whose folder gives the id of TheTVDB's 10, which it is matched
    /// to: its own match is in no doubt.
    fn sure() -> KnownShow {
        KnownShow { matched: tvdb(10), ..show(2, "show:the other:0:tvdb:10", "/a/The Other {tvdb-10}") }
    }

    /// Why `show` stays apart from [`sure`], whichever of them comes first.
    fn doubt_of(show: &KnownShow, source: TvSource, given: &Given) -> Option<String> {
        doubt_with(show, given, &sure(), &Given::default(), source)
    }

    fn doubt_with(show: &KnownShow, of: &Given, other: &KnownShow, given: &Given, source: TvSource) -> Option<String> {
        let told = |show: &KnownShow, given: &Given| Told::new(show.clone(), given.clone());
        let [a, b] = [told(show, of), told(other, given)];
        let found = doubt(&a, &b, source);
        assert_eq!(doubt(&b, &a, source).map(|(_, reason)| reason), found.map(|(_, reason)| reason));
        found.map(|(show, reason)| format!("show {show} {reason}"))
    }

    /// Show 1, matched to TheTVDB's 10 by a folder "Lantern Bay (2003)", with
    /// that title from 1978: in doubt by its name.
    fn doubtful() -> (KnownShow, Given) {
        let show = KnownShow { matched: tvdb(10), ..show(1, "show:lantern bay:2003", "/a/Lantern Bay (2003)") };
        (show, given(&["Lantern Bay"], Some(1978)))
    }

    #[test]
    fn a_match_made_by_hand_is_never_in_doubt() {
        let (show, given) = doubtful();
        assert_eq!(doubt_of(&show, TvSource::Tvdb, &given).as_deref(), OTHER_YEAR);
        let other_id = KnownShow { path: Some("/a/Lantern Bay (2003) {tvdb-20}".to_owned()), ..show.clone() };
        for show in [show, other_id] {
            assert_eq!(doubt_of(&KnownShow { rematched: true, ..show }, TvSource::Tvdb, &given), None);
        }
    }

    #[test]
    fn the_id_a_folder_gives_says_whether_its_match_is_in_doubt() {
        let (named, given) = doubtful();
        let nfo = |ids: &str| KnownShow { nfo_ids: Some(ids.to_owned()), ..named.clone() };
        let hinted = |ids: &str| KnownShow { plexmatch: Some(format!(r#"{{"ids":{ids}}}"#)), ..named.clone() };
        let path = |path: &str| KnownShow { path: Some(path.to_owned()), ..named.clone() };
        let key = |key: &str| KnownShow { key: key.to_owned(), ..named.clone() };
        for (show, expected) in [
            // The match's, whatever the years; another; only another source's.
            (path("/a/Lantern Bay (2003) {tvdb-10}"), None),
            (path("/a/Lantern Bay (1978) {tvdb-20}"), OTHER_ID),
            (path("/a/Lantern Bay (2003) {tmdb-10}"), OTHER_YEAR),
            (nfo(r#"{"tvdb":10}"#), None),
            (nfo(r#"{"tvdb":20}"#), OTHER_ID),
            (nfo(r#"{"tmdb":10,"imdb":"tt0000010"}"#), OTHER_YEAR),
            (hinted(r#"{"tvdb":10}"#), None),
            (hinted(r#"{"tvdb":20}"#), OTHER_ID),
            (key("show:lantern bay:2003:tvdb:10"), None),
            (key("show:lantern bay:2003:tvdb:20"), OTHER_ID),
            (key("show:lantern bay:2003:imdb:tt0000010"), OTHER_YEAR),
            // The files in the folder come before its name, and both before
            // what the show was once told apart by.
            (KnownShow { path: path("/a/Lantern Bay {tvdb-20}").path, ..nfo(r#"{"tvdb":10}"#) }, None),
            (KnownShow { plexmatch: hinted(r#"{"tvdb":20}"#).plexmatch, ..nfo(r#"{"tvdb":10}"#) }, OTHER_ID),
            (KnownShow { key: key("show:lantern bay:0:tvdb:10").key, ..path("/a/Lantern Bay {tvdb-20}") }, OTHER_ID),
        ] {
            assert_eq!(doubt_of(&show, TvSource::Tvdb, &given).as_deref(), expected, "{show:?}");
        }
        // Of the source that decided: TMDB here, whose match is another number.
        let matched = ItemIds { tmdb_id: Some(7), ..tvdb(10) };
        let both = KnownShow { matched, ..path("/a/Lantern Bay (1978) {tvdb-20} {tmdb-7}") };
        assert_eq!(doubt_of(&both, TvSource::Tmdb, &given), None);
        assert_eq!(doubt_of(&both, TvSource::Tvdb, &given).as_deref(), OTHER_ID);
    }

    #[test]
    fn a_folders_name_says_whether_its_match_is_in_doubt() {
        for (key, titles, year, expected) in [
            // Its year may be off by one, or the one in a title.
            ("show:lantern bay:2003", &["Lantern Bay"][..], Some(1978), OTHER_YEAR),
            ("show:lantern bay:1978", &["Lantern Bay"], Some(2003), OTHER_YEAR),
            ("show:lantern bay:2018", &["Lantern Bay"], Some(2019), None),
            ("show:lantern bay:2019", &["Lantern Bay"], Some(2018), None),
            ("show:lantern bay:2003", &["Lantern Bay"], Some(2005), OTHER_YEAR),
            ("show:lantern bay:2003", &["Lantern Bay (2003)"], Some(2005), None),
            ("show:lantern bay:2003", &["La Baie", "Lantern Bay (2003)"], Some(2005), None),
            ("show:lantern:1999", &["Lantern: 1999"], Some(1975), None),
            ("show:lantern bay:2003", &["Lantern Bay"], None, None),
            ("show:lantern bay:2003", &["Lantern Bay (US)"], Some(2003), None),
            // Without a year, what the source adds to the title, in any
            // language.
            ("show:paper tide:0", &["PAPER TIDE (2023)"], Some(2023), LACKS),
            ("show:lantern bay:0", &["La Baie", "Lantern Bay (2003)"], Some(2003), LACKS),
            ("show:akari:0", &["あかり（2019）"], Some(2019), LACKS),
            ("show:the ferrymen:0", &["The Ferrymen (US)"], Some(2015), LACKS),
            ("show:the ferrymen:0", &["The Ferrymen（US）"], Some(2015), LACKS),
            ("show:the ferrymen s01:0", &["The Ferrymen (US)"], Some(2015), LACKS),
            ("show:the ferrymen us:0", &["The Ferrymen (US)"], Some(2015), None),
            ("show:la foret:0", &["La Forêt (US)"], Some(2015), LACKS),
            ("show:la forêt:0", &["La Foret (US)"], Some(2015), LACKS),
            ("show:les passeurs:0", &["The Ferrymen (FR)"], Some(2012), None),
            ("show:the ferrymen:0", &["The Ferrymen: 2015 (US)"], Some(2015), LACKS),
            ("show:lantern bay:0", &["Lantern Bay"], Some(2022), None),
            ("show:lantern bay:0", &["Lantern (Old) Bay"], Some(2022), None),
            ("show:lantern bay:0", &["(2022)"], Some(2022), None),
            // Titles made of digits.
            ("show:1911:2022", &["1911"], Some(2022), None),
            ("show:1911:0", &["1911"], Some(2022), None),
            ("show:1911:1978", &["1911"], Some(2022), OTHER_YEAR),
            // Nothing is known of the match, or of the name.
            ("show:lantern bay:2003", &[], None, None),
            ("show::0", &["PAPER TIDE (2023)"], Some(2023), None),
            // A name that starts with a season is all of it.
            ("show:season 25 lantern:0", &["La Baie"], Some(2022), None),
            ("show:s1:0", &["La Baie"], Some(2022), None),
            ("a", &["PAPER TIDE (2023)"], Some(2023), None),
        ] {
            for key in [key.to_owned(), format!("{key}:folder:/a/Lantern: Bay")] {
                let show = KnownShow { matched: tvdb(10), ..show(1, &key, "/a/Lantern Bay") };
                let given = given(titles, year);
                assert_eq!(doubt_of(&show, TvSource::Tvdb, &given).as_deref(), expected, "{key}: {given:?}");
            }
        }
    }

    #[test]
    fn a_show_known_by_its_tmdb_id_has_the_name_of_its_folder() {
        for (path, year, expected) in [
            ("/a/Lantern Bay (2003) {tmdb-157336}", 1978, OTHER_YEAR),
            ("/a/Lantern Bay (1978) {tmdb-157336}", 1978, None),
            ("/a/{tmdb-157336}", 1978, None),
        ] {
            let show = KnownShow { matched: tvdb(10), ..show(1, "show:tmdb:157336", path) };
            let given = given(&["Lantern Bay"], Some(year));
            assert_eq!(doubt_of(&show, TvSource::Tvdb, &given).as_deref(), expected, "{path}");
            let nowhere = KnownShow { path: None, ..show };
            assert_eq!(doubt_of(&nowhere, TvSource::Tvdb, &given), None);
        }
        // By that id, the name doesn't matter.
        let matched = ItemIds { tmdb_id: Some(157_336), ..Default::default() };
        let show = KnownShow { matched, ..show(1, "show:tmdb:157336", "/a/Lantern Bay (2003) {tmdb-157336}") };
        assert_eq!(doubt_of(&show, TvSource::Tmdb, &given(&["Lantern Bay"], Some(1978))), None);
    }

    /// Each year of a folder's name may be the show's. The name of loose files
    /// is in the key alone, their folder being the library's.
    #[test]
    fn any_year_in_a_folders_name_may_be_the_shows() {
        for (key, path, expected) in [
            ("show:lantern bay 1978:1984", "/a/Lantern Bay (1978-1984)", None),
            ("show:lantern bay 2003:2009", "/a/Lantern Bay (2003-2009)", OTHER_YEAR),
            ("show:lantern bay:0", "/a/Lantern Bay [1978]", None),
            ("show:lantern bay:0", "/a/Lantern Bay [2003]", OTHER_YEAR),
            ("show:lantern bay:0", "/a/Lantern Bay", LACKS),
            ("show:lantern bay:2024", "/a/Lantern.Bay.2024.01.15.A.Guest", LACKS),
            ("show:lantern bay:2003", "/a/Shows 1978", OTHER_YEAR),
            ("show:lantern bay:1978", "/a/Shows 2003", None),
        ] {
            let show = KnownShow { matched: tvdb(10), ..show(1, key, path) };
            let given = given(&["Lantern Bay (US)"], Some(1978));
            assert_eq!(doubt_of(&show, TvSource::Tvdb, &given).as_deref(), expected, "{show:?}");
        }
    }

    /// A folder of another country's show of that name, by the source's title
    /// or the other folder's, whether or not its year fits.
    #[test]
    fn a_folder_of_another_country_casts_doubt() {
        for (folder, title, other, expected) in [
            ("Lantern Bay (UK)", "Lantern Bay (US)", "The Other", COUNTRY),
            ("Lantern Bay (UK)", "Lantern Bay", "Lantern Bay (US)", COUNTRY),
            ("Lantern.Bay.UK.S01.1080p-GRP", "Lantern Bay", "Lantern.Bay.US.S01.1080p-GRP", COUNTRY),
            ("Lantern.Bay.UK.S01-S03.1080p-GRP", "Lantern Bay", "Lantern Bay (US)", COUNTRY),
            ("Lantern Bay (UK) Season 1", "Lantern Bay", "Lantern Bay (US) Season 1", COUNTRY),
            ("Lantern.Bay.UK.S01E01.1080p-GRP", "Lantern Bay", "Lantern.Bay.US.S01E02.1080p-GRP", COUNTRY),
            ("Lantern.Bay.UK.S01E01.Fog.1080p-GRP", "Lantern Bay", "Lantern Bay (US)", COUNTRY),
            ("Lantern Bay (UK) (1978)", "Lantern Bay", "Lantern Bay (NZ)", COUNTRY),
            ("Lantern Bay (1978) (UK)", "Lantern Bay", "Lantern Bay (1979) (US)", COUNTRY),
            ("Lantern.Bay.1978.UK.S01.1080p-GRP", "Lantern Bay", "Lantern Bay (US)", COUNTRY),
            ("Lantern Bay (1978) (UK)", "Lantern Bay", "Lantern Bay (1978)", None),
            ("Lántern Bay (UK)", "Lantern Bay (US)", "The Other", COUNTRY),
            ("Lantern Bay (USA)", "Lantern Bay", "Lantern Bay UK", COUNTRY),
            ("Lantern Bay (UK)", "Lantern Bay (GB)", "Lantern Bay UK", None),
            ("Lantern Bay (USA)", "Lantern Bay (US)", "Lantern Bay US", None),
            ("Lantern Bay (UK)", "Lantern Bay", "Lantern Bay", None),
            ("Lantern Bay (UK)", "Lantern Bay", "The Lantern Bay (US)", None),
            // Not countries: a release's language, a number.
            ("Lantern Bay VF", "Lantern Bay", "Lantern Bay VO", NAMED),
            ("Lantern Bay II", "Lantern Bay", "Lantern Bay US", NAMED),
        ] {
            // The other's match is settled: only this folder can cast doubt.
            let other = KnownShow { rematched: true, ..in_folder(2, other) };
            let given = given(&[title], Some(1978));
            let found = doubt_with(&in_folder(1, folder), &given, &other, &given, TvSource::Tvdb);
            assert_eq!(found.as_deref(), expected, "{folder}, {title}, {other:?}");
        }
    }

    /// The folder of another show than the title, whose name has all of it and
    /// more, or only a part: a source finds the title for that name too.
    #[test]
    fn a_folder_with_more_or_less_than_the_title_casts_doubt() {
        for (folder, titles, other, expected) in [
            ("Lantern Bay Shorts", &["Lantern Bay"][..], "Lantern Bay", NAMED),
            ("Lantern Bay Shorts", &["Lantern Bay (US)"], "Lantern Bay (US)", NAMED),
            ("Lantern Bay Shorts (1978)", &["Lantern Bay (1978)"], "Lantern Bay (1978)", NAMED),
            ("Lantern Bay Australia", &["Lantern Bay"], "Lantern Bay", NAMED),
            ("Lantern Bay", &["The Lantern Bay"], "The Lantern Bay", NAMED),
            ("Lanternbay", &["Lantern"], "Lantern", NAMED),
            ("La Forêt Courte", &["La Foret"], "La Foret", NAMED),
            ("灯台の湾 外伝", &["Lantern Bay", "灯台の湾"], "Lantern Bay", NAMED),
            // The source has the title in one of its languages.
            ("La Foret", &["La Forêt"], "La Forêt (1978)", None),
            ("La Forêt", &["The Forest", "La Foret"], "The Forest", None),
            ("Lantern Bay", &["Lantern", "Lantern Bay"], "Lantern", None),
            ("La Forêt", &["The Lantern"], "The Lantern", None),
            // What a folder's name has beside the title, and a source's title.
            ("Lantern Bay (1978)", &["Lantern Bay"], "Lantern Bay", None),
            ("Lantern Bay (1978-1984)", &["Lantern Bay"], "Lantern Bay", None),
            ("Lantern Bay", &["Lantern Bay: 1978"], "Lantern Bay", None),
            ("1923 (1978)", &["1923"], "1923", None),
            ("1923 (1978)", &["La Forêt"], "La Forêt", None),
            ("Lantern.Bay.S01.1080p-GRP", &["Lantern Bay"], "Lantern Bay", None),
            ("Lantern Bay Season 1", &["Lantern Bay"], "Lantern Bay", None),
            ("Lantern.Bay.S01.GERMAN.DL.1080p.WEB.x264-GRP", &["Lantern Bay"], "La Baie", None),
            ("Lantern.Bay.S01.iTA.ENG.1080p-GRP", &["Lantern Bay"], "La Baie", None),
            ("Lantern.Bay.S01.PT-BR.1080p-GRP", &["Lantern Bay"], "La Baie", None),
            ("Lantern.Bay.S01.DUAL.AUDIO.1080p-GRP", &["Lantern Bay"], "La Baie", None),
            ("Lantern.Bay.S01.COMPLETE.GERMAN.1080p-GRP", &["Lantern Bay"], "La Baie", None),
            ("Lantern.Bay.Season.1.Complete", &["Lantern Bay"], "La Baie", None),
            ("Lantern Bay Season 1-3", &["Lantern Bay"], "La Baie", None),
            ("Lantern Bay S01 Part 1", &["Lantern Bay"], "La Baie", None),
            ("Lantern Bay Saison 1 VF", &["Lantern Bay"], "La Baie", None),
            ("Lantern.Bay.S00.1080p-GRP", &["Lantern Bay"], "La Baie", None),
            ("Lantern Bay Season 0", &["Lantern Bay"], "La Baie", None),
            ("Lantern Bay Season 1 Specials", &["Lantern Bay"], "La Baie", None),
            ("Lantern Bay Specials", &["Lantern Bay"], "La Baie", NAMED),
            ("Lantern Bay Shorts Season 1", &["Lantern Bay"], "La Baie", NAMED),
            ("Lantern.Bay.UK.S01.1080p-GRP", &["Lantern Bay"], "Lantern Bay", None),
            ("Lantern Bay", &["Lantern Bay US"], "Lantern Bay US", None),
            // Its last word may be a country, or a word of the title.
            ("This Is Us (US)", &["This Is Us"], "This Is Us", None),
            ("This Is Us (1978)", &["This Is Us (US)"], "This Is Us (US)", None),
            ("This.Is.Us.S01.1080p-GRP", &["This Is Us (1978)"], "This Is Us (1978)", LACKS),
            ("This Is Us Shorts", &["This Is Us"], "This Is Us", NAMED),
            // Two folders of one name.
            ("Lantern Bay Shorts", &["Lantern Bay"], "Lantern Bay Shorts (1978)", None),
            // A title without a letter or a digit says nothing.
            ("Lantern Bay", &["…"], "La Baie", None),
        ] {
            let other = KnownShow { rematched: true, ..in_folder(2, other) };
            let given = given(titles, Some(1978));
            let found = doubt_with(&in_folder(1, folder), &given, &other, &given, TvSource::Tvdb);
            assert_eq!(found.as_deref(), expected, "{folder}, {titles:?}, {other:?}");
            let settled = KnownShow { rematched: true, ..in_folder(1, folder) };
            assert_eq!(doubt_with(&settled, &given, &other, &given, TvSource::Tvdb), None, "{folder}");
        }
        // The other show remembers the title this folder has.
        let (show, other) = (in_folder(1, "Lantern Bay Shorts"), in_folder(2, "La Baie"));
        let (one, both) = (given(&["Lantern Bay"], None), given(&["Lantern Bay", "Lantern Bay Shorts"], None));
        assert_eq!(doubt_with(&show, &one, &other, &one, TvSource::Tvdb).as_deref(), NAMED);
        assert_eq!(doubt_with(&show, &one, &other, &both, TvSource::Tvdb), None);
        assert_eq!(doubt_with(&show, &both, &other, &one, TvSource::Tvdb), None);
    }

    /// A folder whose name has all of the other's and more, or a part of it, may
    /// be another show's, whatever title an NFO file or the metadata language
    /// gives the one or the other: an id or Fix Match says that it isn't.
    #[test]
    fn a_folder_with_more_or_less_than_the_other_casts_doubt() {
        let (bay, shorts) = (&["Lantern Bay"][..], &["Lantern Bay Shorts"][..]);
        let french = &["La Baie", "Wan no Akari"][..];
        for (first, titles, second, others, expected) in [
            ("Lantern Bay Shorts", shorts, "Lantern Bay", bay, LONGER),
            ("Lantern Bay", bay, "Lantern Bay Shorts", shorts, LONGER),
            ("Lantern Bay", french, "Lantern Bay Shorts", shorts, LONGER),
            ("Lantern Bay (2013)", french, "Lantern Bay Shorts", french, LONGER),
            ("Lantern.Bay.S01.1080p-GRP", french, "Lantern Bay Shorts", french, LONGER),
            ("Lantern Bay", french, "The Lantern Bay", french, LONGER),
            (
                "Lantern Bay",
                bay,
                "Lantern Bay Shorts",
                bay,
                Some("show 2 has a folder with a longer or shorter name than the title"),
            ),
            ("Lantern Bay", french, "La Baie", french, None),
            ("Lantern Bay", french, "Lantern.Bay.S01.1080p-GRP", french, None),
            ("Lantern Bay", french, "Lantern Bay (2013)", french, None),
            ("Lantern Bay", french, "Lantern Bay (UK)", french, None),
            ("Lántern Bay", french, "Lantern Bay", french, None),
            // An id settles the match of its own folder. The other's is right too
            // when that show has its name as a title.
            ("Lantern Bay", bay, "Lantern Bay Shorts {tvdb-10}", bay, None),
            ("The Lantern Bay", bay, "Lantern Bay {tvdb-10}", &["The Lantern Bay"], None),
            ("Lantern Bay Shorts", shorts, "Lantern Bay {tvdb-10}", bay, LONGER),
            ("Lantern Bay Shorts", french, "Lantern Bay (2013) {tvdb-10}", french, LONGER),
            ("Lantern Bay", french, "Lantern Bay Shorts {tvdb-10}", french, LONGER),
            ("Lantern Bay", bay, "Lantern Bay Shorts {tvdb-10}", shorts, LONGER),
            ("Lantern Bay {tvdb-10}", french, "Lantern Bay Shorts {tvdb-10}", shorts, None),
            ("La Baie", french, "Lantern Bay {tvdb-10}", french, None),
        ] {
            let (show, other) = (in_folder(1, first), in_folder(2, second));
            let (titles, others) = (given(titles, Some(2013)), given(others, Some(2013)));
            let found = doubt_with(&show, &titles, &other, &others, TvSource::Tvdb);
            assert_eq!(found.as_deref(), expected, "{first}, {titles:?}, {second}, {others:?}");
        }
        // So does Fix Match.
        let by_hand = |id, folder| KnownShow { rematched: true, ..in_folder(id, folder) };
        for (show, titles, other, expected) in [
            (in_folder(1, "Lantern Bay Shorts"), french, by_hand(2, "Lantern Bay"), LONGER),
            (in_folder(1, "Lantern Bay"), french, by_hand(2, "Lantern Bay Shorts"), LONGER),
            (in_folder(1, "Lantern Bay"), bay, by_hand(2, "Lantern Bay Shorts"), None),
            (by_hand(1, "Lantern Bay"), french, by_hand(2, "Lantern Bay Shorts"), None),
        ] {
            let given = given(titles, None);
            let found = doubt_with(&show, &given, &other, &given, TvSource::Tvdb);
            assert_eq!(found.as_deref(), expected, "{:?}, {titles:?}, {:?}", show.path, other.path);
        }
    }

    /// Titles that the NFO files of both give, and that aren't the same, may be
    /// those of two shows, neither of them the source's. One says nothing: the
    /// other show has the source's title.
    #[test]
    fn nfo_files_of_two_titles_cast_doubt() {
        const TITLED: Option<&str> = Some("show 1 has an NFO file with another title than the other's");
        let (webisodes, extras) = ("Lantern Bay Webisodes", "Lantern Bay Extras");
        let french = "La Baie";
        for (first, titled, second, other, expected) in [
            (webisodes, Some(webisodes), extras, Some(extras), TITLED),
            (french, Some("Lantern Bay"), "Wan no Akari", Some("Lántern Bay"), None),
            ("Lantern Bay", Some("Lantern Bay"), french, Some(french), TITLED),
            ("Lantern Bay", Some("Lantern Bay"), french, None, None),
            (french, Some("Lantern Bay"), "Wan no Akari", Some("Lantern Bay US"), None),
            // An id settles the match of its own folder, and the other's when
            // that show has its name.
            ("Lantern Bay", Some("Lantern Bay"), "La Baie {tvdb-10}", Some(french), TITLED),
            ("Lantern Bay", Some("The Bay"), "La Baie {tvdb-10}", Some("Lantern Bay"), None),
            ("Lantern Bay {tvdb-10}", Some("Lantern Bay"), "La Baie {tvdb-10}", Some(french), None),
        ] {
            let with = |id, folder, title: Option<&str>| {
                let source = given(&[title.unwrap_or("The Source's")], Some(2013));
                (KnownShow { nfo_title: title.map(str::to_owned), ..in_folder(id, folder) }, source)
            };
            let ((show, of), (other, given)) = (with(1, first, titled), with(2, second, other));
            let found = doubt_with(&show, &of, &other, &given, TvSource::Tvdb);
            assert_eq!(found.as_deref(), expected, "{first}, {titled:?}, {second}, {:?}", other.nfo_title);
        }
        // Nor does one that isn't the show's title, as Fix Match set it aside.
        let titled = |id, folder, title: &str| KnownShow { nfo_title: Some(title.to_owned()), ..in_folder(id, folder) };
        let (show, other) = (titled(1, "La Baie", "Another"), titled(2, "Lantern Bay", "Lantern Bay"));
        let given = given(&["Lantern Bay"], Some(2013));
        assert_eq!(doubt_with(&show, &given, &other, &given, TvSource::Tvdb), None);
    }

    /// A title that an NFO file gives doesn't make the folder's name one that the
    /// source has: the other show still has those, here in two languages.
    #[test]
    fn an_nfo_files_title_is_none_of_the_sources() {
        let source = given(&["La Baie", "Lantern Bay"], Some(1978));
        for (folder, title, other, expected) in [
            ("Lantern Bay Shorts", "Lantern Bay Shorts", "La Baie (1978)", NAMED),
            ("Lantern Bay Shorts", "Lantern Bay Shorts", "La Baie (1978) {tvdb-10}", NAMED),
            ("Lantern Bay Shorts", "Mine", "La Baie (1978)", NAMED),
            ("Lantern Bay", "Lantern Bay", "La Baie (1978)", None),
            ("Wan no Akari", "Wan no Akari", "La Baie (1978)", None),
            ("Lantern Bay Shorts {tvdb-10}", "Lantern Bay Shorts", "La Baie (1978)", None),
        ] {
            let show = KnownShow { nfo_title: Some(title.to_owned()), ..in_folder(1, folder) };
            // It may give the original title too.
            for titles in [&[title][..], &[title, "Lantern Bay"], &[title, title]] {
                let given = given(titles, Some(1978));
                let found = doubt_with(&show, &given, &in_folder(2, other), &source, TvSource::Tvdb);
                assert_eq!(found.as_deref(), expected, "{folder}, {titles:?}, {other}");
            }
        }
    }

    /// Two folders whose names say the same are one show whatever the source
    /// says of them, as two of one name are: a show isn't split by its seasons.
    #[test]
    fn folders_that_say_the_same_are_one_show() {
        for (first, second, title, year, expected) in [
            ("Lantern.Bay.S01.1080p-GRP", "Lantern.Bay.S02.1080p-GRP", "Lantern Bay (2022)", 2022, None),
            ("Lantern.Bay.S01.1080p-GRP", "Lantern.Bay.S02.1080p-GRP", "Lantern Bay (US)", 2022, None),
            ("Lantern.Bay.S01.1080p-GRP", "Lantern.Bay.S02.GERMAN.DL.1080p-GRP", "Lantern Bay (US)", 2022, None),
            ("Lantern.Bay.S01.1080p-GRP", "Lantern Bay", "Lantern Bay (2022)", 2022, None),
            ("Lantern.Bay.S01.1080p-GRP", "Lantern Bay", "Lantern Bay (US)", 2022, None),
            ("Lantern Bay (2003)", "Lantern.Bay.2003.S02.1080p-GRP", "Lantern Bay", 1978, None),
            ("Lantern Bay (UK)", "Lantern.Bay.UK.S02.1080p-GRP", "Lantern Bay (US)", 2022, None),
            ("Lantern Bay (2003) (UK)", "Lantern.Bay.2003.UK.S02.1080p-GRP", "Lantern Bay (US)", 2003, None),
            // One of them says more, or something else.
            ("Lantern.Bay.S01.1080p-GRP", "Lantern Bay (2022)", "Lantern Bay (2022)", 2022, LACKS),
            ("Lantern.Bay.S01.1080p-GRP", "Lantern Bay (US)", "Lantern Bay (US)", 2022, LACKS),
            ("Lantern Bay (2003)", "Lantern Bay (2022)", "Lantern Bay", 2022, OTHER_YEAR),
            ("Lantern.Bay.UK.S01.1080p-GRP", "Lantern.Bay.US.S02.1080p-GRP", "Lantern Bay (US)", 2022, COUNTRY),
            ("Lantern Bay (2022) (UK)", "Lantern.Bay.2022.US.S02.1080p-GRP", "Lantern Bay", 2022, COUNTRY),
            ("Lantern.Bay.S01.1080p-GRP {tvdb-20}", "Lantern Bay", "Lantern Bay (US)", 2022, OTHER_ID),
        ] {
            let given = given(&[title], Some(year));
            let found = doubt_with(&in_folder(1, first), &given, &in_folder(2, second), &given, TvSource::Tvdb);
            assert_eq!(found.as_deref(), expected, "{first}, {second}, {title}");
        }
        // Not when their NFO files give two years.
        let of = |id: i64, year: i64| KnownShow { nfo_year: Some(year), ..in_folder(id, "Lantern Bay") };
        let from = |year: i64| given(&["Lantern Bay (US)"], Some(year));
        for (year, expected) in [(2003, None), (1978, YEARS)] {
            let found = doubt_with(&of(1, 2003), &from(2003), &of(2, year), &from(year), TvSource::Tvdb);
            assert_eq!(found.as_deref(), expected, "{year}");
        }
    }

    /// A title may be a year. Of the many a made-up name may have, only some are
    /// looked at, which can only leave a show on its own.
    #[test]
    fn a_title_may_be_a_year_and_a_folder_have_many() {
        let many: Vec<String> = (1901..=2000).map(|year| year.to_string()).collect();
        let many = many.join(" ");
        for (folder, title, year, expected) in [
            ("1923", "1923", 2022, None),
            ("1923 (2022)", "1923", 2022, None),
            ("1923 (1911)", "1923", 2022, OTHER_YEAR),
            ("Lantern Bay 1911", "Lantern Bay: 1911", 2022, None),
            ("Lantern Bay 1911", "Lantern 1, 2, 3, 4, 5, 6, 7, 8 Bay 1911", 2022, None),
            ("Lantern Bay 1911", &format!("Lantern Bay {many}"), 2022, OTHER_YEAR),
            (&format!("Lantern Bay {many} (2022)"), "Lantern Bay", 2022, OTHER_YEAR),
        ] {
            let name = parse_episode(Path::new(&format!("/a/{folder}/S01E01.mkv")), Path::new("/a"));
            let key = name_key(&name.show, name.show_year, None);
            let show = KnownShow { matched: tvdb(10), ..show(1, &key, &format!("/a/{folder}")) };
            let found = doubt_of(&show, TvSource::Tvdb, &given(&[title], Some(year)));
            assert_eq!(found.as_deref(), expected, "{folder}, {title}");
        }
    }

    /// Folders that give one id are one show, also when the source has another;
    /// not when they differ on an id too.
    #[test]
    fn folders_that_give_one_id_are_one_show() {
        let named = |id: i64, ids: &str| KnownShow {
            matched: ItemIds { imdb_id: Some("tt0000001".to_owned()), ..tvdb(10) },
            ..show(id, "show:lantern bay:0", &format!("/a/Lantern Bay {ids}"))
        };
        for (first, second, expected) in [
            ("{imdb-tt0000002}", "{imdb-tt0000002}", None),
            ("{tvdb-20}", "{tvdb-20}", None),
            ("{imdb-tt0000002}", "{imdb-tt0000001}", OTHER_ID),
            ("{tvdb-20} {imdb-tt0000002}", "{tvdb-10} {imdb-tt0000002}", OTHER_ID),
        ] {
            let given = given(&["Lantern Bay"], Some(1978));
            let found = doubt_with(&named(1, first), &given, &named(2, second), &Given::default(), TvSource::Tvdb);
            assert_eq!(found.as_deref(), expected, "{first}, {second}");
        }
    }

    /// The year of `.plexmatch` files comes before the name's, and an NFO
    /// file's after it.
    #[test]
    fn the_files_in_a_folder_say_its_year() {
        let hinted = |year: i32| Some(format!(r#"{{"title":null,"year":{year},"ids":{{}}}}"#));
        for (key, plexmatch, nfo_year, expected) in [
            ("show:lantern bay:0", hinted(1978), None, None),
            ("show:lantern bay:0", hinted(2003), None, OTHER_YEAR),
            ("show:lantern bay:2003", hinted(1978), None, None),
            ("show:lantern bay:1978", hinted(2003), None, OTHER_YEAR),
            ("show:lantern bay:2003", None, Some(1978), OTHER_YEAR),
            ("show:lantern bay:0", None, None, LACKS),
            ("show:lantern bay:0", None, Some(1978), None),
            ("show:lantern bay:0", hinted(2003), Some(1978), OTHER_YEAR),
        ] {
            let show = KnownShow { matched: tvdb(10), plexmatch, nfo_year, ..show(1, key, "/a/Lantern Bay") };
            let given = given(&["Lantern Bay (1978)"], Some(1978));
            assert_eq!(doubt_of(&show, TvSource::Tvdb, &given).as_deref(), expected, "{show:?}");
        }
    }

    /// Two shows whose years, by their NFO files, aren't of one title stay
    /// two unless both matches are settled. And the title that one of them
    /// has from the source counts for the other too, whose NFO file gives its
    /// own.
    #[test]
    fn what_either_show_has_counts_for_both() {
        let plain = |id: i64| KnownShow { matched: tvdb(10), ..show(id, KEY, "/a/Lantern Bay") };
        let with_id = KnownShow { path: sure().path, ..plain(1) };
        let by_hand = KnownShow { rematched: true, ..plain(1) };
        let (from, nothing) = (|year: i64| given(&["Lantern Bay"], Some(year)), Given::default());
        for (show, other, years, expected) in [
            (plain(1), plain(2), [2003, 1978], YEARS),
            (plain(1), plain(2), [2003, 2003], None),
            (plain(1), plain(2), [2003, 2004], None),
            (with_id.clone(), plain(2), [2003, 1978], YEARS),
            (by_hand.clone(), plain(2), [2003, 1978], YEARS),
            (with_id, sure(), [2003, 1978], None),
            (by_hand, sure(), [2003, 1978], None),
        ] {
            let found = doubt_with(&show, &from(years[0]), &other, &from(years[1]), TvSource::Tvdb);
            assert_eq!(found.as_deref(), expected, "{show:?} and {other:?}: {years:?}");
        }
        assert_eq!(doubt_with(&plain(1), &from(2003), &plain(2), &nothing, TvSource::Tvdb), None);
        let named = KnownShow { key: "show:lantern bay:2003".to_owned(), ..plain(1) };
        assert_eq!(doubt_with(&named, &nothing, &plain(2), &from(1978), TvSource::Tvdb).as_deref(), OTHER_YEAR);
        let source = given(&["Lantern Bay (2003)"], Some(2003));
        assert_eq!(doubt_with(&plain(1), &from(2003), &sure(), &source, TvSource::Tvdb).as_deref(), LACKS);
    }

    /// An IMDb id, or one of a source that didn't decide, settles a match when
    /// the other show has it: the show's own may be its folder's, which says
    /// nothing of the match.
    #[test]
    fn another_sources_id_settles_a_match_when_the_other_show_has_it() {
        let ids = |imdb: Option<&str>, tmdb_id| ItemIds { tmdb_id, imdb_id: imdb.map(str::to_owned), ..tvdb(10) };
        let (_, given) = doubtful();
        for (folder, own, other, expected) in [
            ("{imdb-tt0000010}", ids(None, None), ids(Some("tt0000010"), None), None),
            ("{imdb-tt0000010}", ids(Some("tt0000010"), None), ids(None, None), OTHER_YEAR),
            ("{imdb-tt0000010}", ids(Some("tt0000020"), None), ids(Some("tt0000020"), None), OTHER_ID),
            ("{imdb-tt0000010}", ids(Some("tt0000010"), None), ids(Some("tt0000020"), None), OTHER_ID),
            ("{tmdb-7}", ids(None, Some(7)), ids(None, Some(7)), None),
            ("{tmdb-7}", ids(None, Some(7)), ids(None, None), OTHER_YEAR),
            // TMDB may have as two shows what TheTVDB has as one.
            ("{tmdb-7}", ids(None, Some(7)), ids(None, Some(8)), OTHER_YEAR),
            ("{imdb-tt0000010} {tmdb-7}", ids(None, None), ids(Some("tt0000020"), Some(7)), OTHER_ID),
        ] {
            let path = format!("/a/Lantern Bay (2003) {folder}");
            let show = KnownShow { matched: own, ..show(1, "show:lantern bay:2003", &path) };
            let other = KnownShow { matched: other, ..sure() };
            let found = doubt_with(&show, &given, &other, &Given::default(), TvSource::Tvdb);
            assert_eq!(found.as_deref(), expected, "{show:?}, {other:?}");
        }
    }

    /// An edit made by hand isn't what the source says: what it covers is.
    /// Where that isn't known, as the edit was made before it was kept, the
    /// show is in doubt until a refresh, unless its metadata is locked.
    #[tokio::test]
    async fn what_the_source_gives_is_read_under_hand_edits() {
        let dir = crate::testing::tempdir();
        let db = Db::open(&dir.path().join("pley.db")).await.unwrap();
        let setup = [
            "INSERT INTO libraries (id, name, kind, paths, created_at) VALUES (1, 'Shows', 'shows', '[]', 0)",
            "INSERT INTO items (id, library_id, kind, key, title, sort_title, year, tvdb_id, added_at, updated_at)
             VALUES (1, 1, 'show', 'show:lantern bay:0', 'Lantern Bay', '', 2003, 10, 0, 0),
                    (2, 1, 'show', 'show:the other:0:tvdb:10', 'Lantern Bay', '', 2003, 10, 0, 0)",
        ];
        for sql in setup {
            sqlx::query(sql).execute(&db.write).await.unwrap();
        }
        let mut conn = db.write.acquire().await.unwrap();
        for (edits, defaults, locked, titles, year, expected) in [
            (&[][..], &[][..], false, &["Lantern Bay"][..], Some(2003), None),
            (
                &["title", "original_title", "year"],
                &[("title", Some("La Baie")), ("original_title", Some("Lantern Bay (2003)")), ("year", Some("2004"))],
                false,
                &["La Baie", "Lantern Bay (2003)"],
                Some(2004),
                LACKS,
            ),
            // Empty there: the source has none, or the show was matched anew.
            (&["year"], &[("year", None)], false, &["Lantern Bay"], None, None),
            (&["original_title"], &[], false, &["Lantern Bay"], Some(2003), None),
            (&["year"], &[], false, &["Lantern Bay"], None, UNKNOWN),
            (&["title", "year"], &[("year", None)], false, &[], None, UNKNOWN),
            (&["title", "year"], &[], true, &["Mine"], Some(1950), None),
            (&["title", "year"], &[("year", Some("2003"))], true, &["Mine"], Some(2003), None),
        ] {
            for sql in ["DELETE FROM item_overrides", "DELETE FROM item_defaults"] {
                sqlx::query(sql).execute(&mut *conn).await.unwrap();
            }
            sqlx::query("UPDATE items SET title = ?, year = ?, metadata_locked = ? WHERE id = 1")
                .bind(if edits.contains(&"title") { "Mine" } else { "Lantern Bay" })
                .bind(if edits.contains(&"year") { 1950 } else { 2003 })
                .bind(locked)
                .execute(&mut *conn)
                .await
                .unwrap();
            for field in edits {
                sqlx::query("INSERT INTO item_overrides (item_id, field, value) VALUES (1, ?, 'an edit')")
                    .bind(field)
                    .execute(&mut *conn)
                    .await
                    .unwrap();
            }
            for (field, value) in defaults {
                sqlx::query("INSERT INTO item_defaults (item_id, field, value) VALUES (1, ?, ?)")
                    .bind(field)
                    .bind(value)
                    .execute(&mut *conn)
                    .await
                    .unwrap();
            }
            let given = Given::of(&mut conn, 1).await.unwrap();
            assert_eq!((&given.titles[..], given.year), (&super::tests::given(titles, None).titles[..], year));
            let edited = format!("{edits:?} over {defaults:?}, locked: {locked}");
            // Not by the years here: the other show's is another for an edit.
            sqlx::query("UPDATE items SET year = ? WHERE id = 2").bind(year).execute(&mut *conn).await.unwrap();
            let [a, b] =
                [Told::of(&mut conn, 1).await.unwrap().unwrap(), Told::of(&mut conn, 2).await.unwrap().unwrap()];
            for found in [doubt(&a, &b, TvSource::Tvdb), doubt(&b, &a, TvSource::Tvdb)] {
                let found = found.map(|(show, reason)| format!("show {show} {reason}"));
                assert_eq!(found.as_deref(), expected, "{edited}");
            }
        }
    }

    /// A title that told a show apart counts as long as the show has the id it
    /// came with, and goes with the show into another. Only such a title is
    /// kept, also when an NFO file's takes its place, but not that one.
    #[tokio::test]
    async fn a_title_that_told_a_show_apart_counts_while_the_show_has_its_id() {
        let dir = crate::testing::tempdir();
        let db = Db::open(&dir.path().join("pley.db")).await.unwrap();
        for sql in [
            "INSERT INTO libraries (id, name, kind, paths, created_at) VALUES (1, 'Shows', 'shows', '[]', 0)",
            "INSERT INTO items (id, library_id, kind, key, title, sort_title, tvdb_id, added_at, updated_at)
             VALUES (1, 1, 'show', 'show:lantern bay:0', 'Lantern Bay', '', 10, 0, 0),
                    (2, 1, 'show', 'show:lantern bay:1978', 'Lantern Bay', '', 10, 0, 0)",
        ] {
            sqlx::query(sql).execute(&db.write).await.unwrap();
        }
        let mut conn = db.write.acquire().await.unwrap();
        for (nfo, title, original) in [
            (None, "Lantern Bay", Some("The Bay")),
            (None, "Lantern Bay (US)", Some("The Bay (1980)")),
            (Some(r#"{"title": "Mine (1979)", "original_title": "Mine"}"#), "Lantern Bay (1978)", None),
        ] {
            sqlx::query("DELETE FROM item_nfo").execute(&mut *conn).await.unwrap();
            if let Some(fields) = nfo {
                sqlx::query(
                    "INSERT INTO item_nfo (item_id, path, size, mtime, ids, fields) VALUES (1, '', 0, 0, '{}', ?)",
                )
                .bind(fields)
                .execute(&mut *conn)
                .await
                .unwrap();
            }
            keep_source_titles(&mut conn, 1, "tvdb:10", Some(title), original).await.unwrap();
        }
        // Longer than an NFO file's may be.
        let long = format!("{} (US)", "a".repeat(500));
        keep_source_titles(&mut conn, 1, "tvdb:10", Some(&long), None).await.unwrap();
        let kept = ["Lantern Bay", "Lantern Bay (1978)", "Lantern Bay (US)", "The Bay (1980)"];
        assert_eq!(Given::of(&mut conn, 1).await.unwrap().titles, kept);
        assert_eq!(Given::of(&mut conn, 2).await.unwrap().titles, ["Lantern Bay"]);
        remember_ids(&mut conn, 2, 1).await.unwrap();
        assert_eq!(Given::of(&mut conn, 2).await.unwrap().titles, kept);
        sqlx::query("UPDATE items SET tmdb_id = 5 WHERE id = 1").execute(&mut *conn).await.unwrap();
        assert_eq!(Given::of(&mut conn, 1).await.unwrap().titles, kept, "another source's id beside it");
        sqlx::query("UPDATE items SET tvdb_id = 11 WHERE id = 1").execute(&mut *conn).await.unwrap();
        assert_eq!(Given::of(&mut conn, 1).await.unwrap().titles, ["Lantern Bay"], "another match there");
        sqlx::query("DELETE FROM items WHERE id = 2").execute(&mut *conn).await.unwrap();
        let of_2: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM source_titles WHERE item_id = 2")
            .fetch_one(&mut *conn)
            .await
            .unwrap();
        assert_eq!(of_2, 0);
    }

    /// Places folders of the name "Lantern Bay", whose show went into show 1,
    /// of the key `into`.
    fn place_merged(
        folders: Vec<Folder>,
        into: &str,
        others: &[KnownShow],
        ids: &[(&str, ItemIds)],
    ) -> (Placement, LetGo) {
        place_merged_while(folders, into, others, ids, &HashSet::new())
    }

    /// As [`place_merged`], while shows `away` have folders that can't be read.
    fn place_merged_while(
        mut folders: Vec<Folder>,
        into: &str,
        others: &[KnownShow],
        ids: &[(&str, ItemIds)],
        away: &HashSet<i64>,
    ) -> (Placement, LetGo) {
        let matched = ItemIds { tmdb_id: Some(1), ..Default::default() };
        let mut shows = vec![KnownShow { matched, ..show(1, into, "/a/Lantern Bay (2020)") }];
        shows.extend_from_slice(others);
        let merged = Merged { aliases: vec![(KEY.to_owned(), 1)], ..Default::default() };
        let of = ids.iter().map(|(path, ids)| (PathBuf::from(path), ids.clone())).collect();
        let gone = follow_merged(&mut folders, &shows, &merged, &of, away);
        (place(folders, &shows, &HashSet::from([KEY.to_owned()]), &[], false, nfo(ids)), gone)
    }

    #[test]
    fn a_corrected_folder_leaves_the_others_of_its_name_in_the_merged_show() {
        let into = "show:lantern bay:2020";
        let own = format!("{KEY}:tvdb:9");
        // Each time until it is there, and so does a new one once it is:
        // what says so isn't taken for an id of the merged show's folders.
        let folders = vec![folder("/a/Lantern Bay", Some(1)), folder("/b/Lantern Bay", Some(1))];
        let (placed, gone) = place_merged(folders, into, &[], &[("/b/Lantern Bay", tvdb(9))]);
        assert_eq!((key(&placed, "/a/Lantern Bay"), key(&placed, "/b/Lantern Bay")), (into, own.as_str()));
        assert!(gone.is_empty() && gone.shows.contains(&1), "{gone:?}");
        let apart = show(2, &own, "/b/Lantern Bay");
        let folders = ["/a/Lantern Bay", "/b/Lantern Bay", "/c/Lantern Bay"];
        let folders = folders.into_iter().zip([Some(1), Some(2), None]).map(|(path, show)| folder(path, show));
        let ids = [("/b/Lantern Bay", tvdb(9)), ("/c/Lantern Bay", tvdb(9))];
        let (placed, _) = place_merged(folders.collect(), into, std::slice::from_ref(&apart), &ids);
        assert_eq!((key(&placed, "/a/Lantern Bay"), key(&placed, "/b/Lantern Bay")), (into, own.as_str()));
        assert_eq!(key(&placed, "/c/Lantern Bay"), own);
        // One that leaves that show doesn't go by the name, which is merged.
        let folders = vec![folder("/a/Lantern Bay", Some(1)), folder("/b/Lantern Bay", Some(2))];
        let (placed, _) = place_merged(folders, into, &[apart], &[("/b/Lantern Bay", tvdb(8))]);
        assert_eq!(key(&placed, "/b/Lantern Bay"), format!("{KEY}:tvdb:8"));
        // The only folder of the name takes the name along.
        let (placed, gone) =
            place_merged(vec![folder("/b/Lantern Bay", Some(1))], into, &[], &[("/b/Lantern Bay", tvdb(9))]);
        assert_eq!(key(&placed, "/b/Lantern Bay"), KEY);
        assert_eq!(gone.names, HashSet::from([(1, KEY.to_owned())]));
        // Not while a folder that can't be read may have it too.
        let folders = vec![folder("/b/Lantern Bay", Some(1))];
        let (placed, gone) =
            place_merged_while(folders, into, &[], &[("/b/Lantern Bay", tvdb(9))], &HashSet::from([1]));
        assert_eq!(key(&placed, "/b/Lantern Bay"), own);
        assert!(gone.is_empty(), "{gone:?}");
    }

    #[test]
    fn a_corrected_folder_leaves_a_merged_show_of_its_own_name() {
        let into = format!("{KEY}:tvdb:5");
        let imdb = ItemIds { imdb_id: Some("tt1".to_owned()), ..Default::default() };
        let folders = vec![folder("/a/Lantern Bay", Some(1)), folder("/b/Lantern Bay", Some(1))];
        let (placed, _) = place_merged(folders, &into, &[], &[("/b/Lantern Bay", imdb)]);
        assert_eq!(key(&placed, "/a/Lantern Bay"), into);
        assert_eq!(key(&placed, "/b/Lantern Bay"), format!("{KEY}:imdb:tt1"));
    }

    #[test]
    fn a_merged_shows_files_are_known_by_their_folder() {
        let [plain, second] = [KEY.to_owned(), format!("{KEY}:tvdb:2")];
        let by_folder = format!("{KEY}:folder:/b/Lantern.Bay");
        let other = "show:lantern bay:2020";
        let from = |folder: &str, key: &str, aliases: &[&String]| {
            let aliases: Vec<String> = aliases.iter().map(|alias| (*alias).clone()).collect();
            merged_from(KEY, Some(Path::new(folder)), key, &aliases).cloned()
        };
        assert_eq!(from("/a/Lantern Bay", other, &[&plain]), Some(plain.clone()));
        assert_eq!(from("/a/Lantern Bay {tvdb-2}", other, &[&plain, &second]), Some(second.clone()));
        assert_eq!(from("/b/Lantern.Bay", other, &[&by_folder]), Some(by_folder.clone()));
        // Never to the show its name alone makes, which is another one's.
        assert_eq!(from("/a/Lantern Bay", other, &[&second]), None);
        assert_eq!(from("/a/Lantern Bay", other, &[&plain, &second]), None, "one of two");
        // Nor the show's own files, which another of its name went into.
        assert_eq!(from("/a/Lantern Bay {tvdb-1}", KEY, &[&second]), None);
        assert_eq!(from("/a/Lantern Bay {tvdb-2}", KEY, &[&second]), Some(second.clone()));
        assert_eq!(from("/a/Lantern Bay {tvdb-2}", &second, &[&plain]), None);
    }

    #[test]
    fn folders_of_one_name_are_one_show_unless_their_ids_differ() {
        let folders = vec![
            folder("/b/Lantern Bay", None),
            folder("/a/Lantern.Bay", None),
            folder("/a/Lantern Bay", None),
            folder("/c/Lantern Bay", None),
        ];
        let ids = nfo(&[("/a/Lantern Bay", tvdb(1)), ("/b/Lantern Bay", tvdb(2)), ("/c/Lantern Bay", tvdb(2))]);
        let placed = place_all(folders, &[], ids);
        assert_eq!(key(&placed, "/a/Lantern Bay"), KEY);
        // Without ids, a folder stays with the show of its name.
        assert_eq!(key(&placed, "/a/Lantern.Bay"), KEY);
        // Another show's ids: a show of its own, with the folders that share them.
        assert_eq!(key(&placed, "/b/Lantern Bay"), "show:lantern bay:0:tvdb:2");
        assert_eq!(key(&placed, "/c/Lantern Bay"), "show:lantern bay:0:tvdb:2");
        assert!(placed.leaving.is_empty() && placed.paths.is_empty());
    }

    #[test]
    fn folders_whose_plexmatch_files_name_one_show_are_one() {
        let named = |path: &str, title: &str, current| Folder {
            path: PathBuf::from(path),
            key: name_key(title, None, None),
            current,
            settled: false,
            apart: None,
        };
        let joined = |shows: &[KnownShow], hinted: &[(&str, ItemIds)], current| {
            let mut folders = vec![
                named("/a/Part One", "Part One", None),
                named("/a/Part Two", "Part Two", current),
                named("/a/Other", "Other", None),
            ];
            let hinted = hinted.iter().map(|(path, ids)| (PathBuf::from(path), ids.clone())).collect();
            join_hinted(&mut folders, shows, &hinted);
            folders.into_iter().map(|folder| folder.key).collect::<Vec<_>>()
        };
        let both = [("/a/Part One", tvdb(1)), ("/a/Part Two", tvdb(1))];
        assert_eq!(joined(&[], &both, None), ["show:part one:0", "show:part one:0", "show:other:0"]);
        let differ = [("/a/Part One", tvdb(1)), ("/a/Part Two", tvdb(2))];
        assert_eq!(joined(&[], &differ, None), ["show:part one:0", "show:part two:0", "show:other:0"]);

        // The show those ids were given to before takes the others in, also
        // when its own folder wasn't scanned.
        let known = |path: &str| {
            let hint = ShowHint { ids: NfoIds { tvdb: Some(1), ..Default::default() }, ..Default::default() };
            let plexmatch = Some(serde_json::to_string(&hint).unwrap());
            [KnownShow { plexmatch, ..show(7, "show:part two:0", path) }]
        };
        let kept = ["show:part two:0", "show:part two:0", "show:other:0"];
        assert_eq!(joined(&known("/a/Part Two"), &both, Some(7)), kept);
        assert_eq!(joined(&known("/b/Part Two"), &both[..1], None), kept);
    }

    /// A show of several folders has the key of one and is named after
    /// another, whichever's episode was saved first. Once the files of the
    /// folder that made the key say nothing, the others leave it to that one.
    #[test]
    fn a_show_is_left_to_the_folder_that_made_its_key() {
        let hint = ShowHint { ids: NfoIds { tvdb: Some(1), ..Default::default() }, ..Default::default() };
        let plexmatch = Some(serde_json::to_string(&hint).unwrap());
        for own in ["/a/Part One", "/a/Part Two", "/a/Part Three"] {
            let shows = [KnownShow { plexmatch: plexmatch.clone(), ..show(7, "show:part one:0", own) }];
            let mut folders: Vec<Folder> = ["Part One", "Part Two", "Part Three"]
                .map(|name| {
                    let path = PathBuf::from(format!("/a/{name}"));
                    Folder { path, key: name_key(name, None, None), current: Some(7), settled: false, apart: None }
                })
                .into();
            let hinted = ["/a/Part Two", "/a/Part Three"].map(|path| (PathBuf::from(path), tvdb(1)));
            join_hinted(&mut folders, &shows, &hinted.into());
            let keys: Vec<&str> = folders.iter().map(|folder| folder.key.as_str()).collect();
            assert_eq!(keys, ["show:part one:0", "show:part three:0", "show:part three:0"], "named after {own}");
        }
    }

    #[test]
    fn a_plexmatch_files_title_names_a_folder_that_has_another() {
        let key = |path: &str, title: Option<&str>, tmdb| {
            let file = PathBuf::from(format!("/tv/{path}/S01E01.mkv"));
            let ids = NfoIds { tmdb, ..Default::default() };
            let hint = ShowHint { title: title.map(str::to_owned), year: Some(2015), ids };
            let shared = HashSet::from([name_key("two drives", None, None)]);
            hinted_key(&parse_episode(&file, Path::new("/tv")), Some(&hint), &shared)
        };
        // Another folder of its name says nothing.
        assert_eq!(key("Two Drives", Some("Lantern Bay"), None), name_key("two drives", None, None));
        assert_eq!(key("box", Some("Lantern Bay"), None), "show:lantern bay:2015");
        // The title it has already: with the folders of that name.
        assert_eq!(key("Lantern Bay", Some("Lantern Bay"), None), KEY);
        assert_eq!(key("Lantern Bay {tmdb-5}", None, Some(6)), KEY);
        assert_eq!(key("Lantern Bay {tmdb-5}", None, None), name_key("Lantern Bay", None, Some(5)));
    }

    #[test]
    fn ids_from_different_sources_name_no_other_show() {
        let folders = vec![folder("/a/Lantern Bay", None), folder("/b/Lantern Bay", None)];
        let tmdb = ItemIds { tmdb_id: Some(10), ..Default::default() };
        let placed = place_all(folders, &[], nfo(&[("/a/Lantern Bay", tvdb(1)), ("/b/Lantern Bay", tmdb)]));
        assert_eq!(key(&placed, "/b/Lantern Bay"), KEY);
    }

    #[test]
    fn the_ids_in_a_folders_name_count_unless_its_nfo_file_has_some() {
        let mut named = folder("/b/Lantern Bay {tvdb-2}", None);
        named.key = KEY.to_owned();
        let folders = vec![folder("/a/Lantern Bay", None), named, folder("/c/Lantern Bay {tvdb-3}", None)];
        let placed = place_all(folders, &[], nfo(&[("/a/Lantern Bay", tvdb(1)), ("/c/Lantern Bay {tvdb-3}", tvdb(1))]));
        assert_eq!(key(&placed, "/b/Lantern Bay {tvdb-2}"), "show:lantern bay:0:tvdb:2");
        assert_eq!(key(&placed, "/c/Lantern Bay {tvdb-3}"), KEY);
    }

    #[test]
    fn a_show_merged_by_name_keeps_its_own_folder() {
        for (own, leaves, apart) in [
            ("/a/Lantern Bay", "/b/Lantern Bay", "show:lantern bay:0:tvdb:2"),
            ("/b/Lantern Bay", "/a/Lantern Bay", "show:lantern bay:0:tvdb:1"),
        ] {
            let shows = [show(7, KEY, own)];
            let folders = vec![folder("/a/Lantern Bay", Some(7)), folder("/b/Lantern Bay", Some(7))];
            let placed = place_all(folders, &shows, nfo(&[("/a/Lantern Bay", tvdb(1)), ("/b/Lantern Bay", tvdb(2))]));
            assert_eq!(key(&placed, own), KEY);
            assert_eq!(key(&placed, leaves), apart);
            assert_eq!(placed.leaving, [(PathBuf::from(leaves), 7)]);
            assert!(placed.paths.is_empty(), "its own folder stays");
        }
    }

    #[test]
    fn folders_stay_in_their_shows_until_their_ids_say_otherwise() {
        let apart = "show:lantern bay:0:tvdb:2";
        let shows = [show(7, KEY, "/a/Lantern Bay"), show(8, apart, "/b/Lantern Bay")];
        let folders = vec![
            folder("/a/Lantern Bay", Some(7)),
            // Its NFO file went: it stays.
            folder("/b/Lantern Bay", Some(8)),
            // New ones: without ids, or with those of the show of the name,
            // that show; with others, one of their own.
            folder("/c/Lantern Bay", None),
            folder("/d/Lantern Bay", None),
            folder("/e/Lantern Bay", None),
            // With the id the other show's key names, which its folder no
            // longer gives: that show.
            folder("/f/Lantern Bay", None),
        ];
        let ids = nfo(&[
            ("/a/Lantern Bay", tvdb(1)),
            ("/d/Lantern Bay", tvdb(1)),
            ("/e/Lantern Bay", tvdb(3)),
            ("/f/Lantern Bay", tvdb(2)),
        ]);
        let placed = place_all(folders, &shows, ids);
        assert_eq!(key(&placed, "/a/Lantern Bay"), KEY);
        assert_eq!(key(&placed, "/b/Lantern Bay"), apart);
        assert_eq!(key(&placed, "/c/Lantern Bay"), KEY);
        assert_eq!(key(&placed, "/d/Lantern Bay"), KEY);
        assert_eq!(key(&placed, "/e/Lantern Bay"), "show:lantern bay:0:tvdb:3");
        assert_eq!(key(&placed, "/f/Lantern Bay"), apart);
        assert!(placed.leaving.is_empty());
    }

    #[test]
    fn a_folder_whose_ids_changed_doesnt_push_out_the_folder_a_show_is_named_after() {
        // The show of the name, and another told apart by TheTVDB id 2,
        // whose only folder's NFO file now names a third show (and which
        // comes first by name): each keeps its own folder.
        let apart = "show:lantern bay:0:tvdb:2";
        let shows = [show(7, KEY, "/b/Lantern Bay x"), show(8, apart, "/a/Lantern Bay")];
        let folders = vec![folder("/b/Lantern Bay x", Some(7)), folder("/a/Lantern Bay", Some(8))];
        let placed = place_all(folders, &shows, nfo(&[("/b/Lantern Bay x", tvdb(1)), ("/a/Lantern Bay", tvdb(3))]));
        assert_eq!(key(&placed, "/b/Lantern Bay x"), KEY);
        // Its key names another show now: it takes the third show's, with
        // its items.
        let third = "show:lantern bay:0:tvdb:3";
        assert_eq!(key(&placed, "/a/Lantern Bay"), third);
        assert_eq!(placed.keys_changed, [(8, third.to_owned())]);
        assert!(placed.leaving.is_empty());
    }

    #[test]
    fn a_folder_goes_to_the_show_whose_key_names_its_ids() {
        // Told apart, then its NFO file corrected to the other show's id:
        // it joins that show instead of staying a second one.
        let apart = "show:lantern bay:0:tvdb:2";
        let shows = [show(7, KEY, "/a/Lantern Bay"), show(8, apart, "/b/Lantern Bay")];
        let folders = vec![folder("/a/Lantern Bay", Some(7)), folder("/b/Lantern Bay", Some(8))];
        let placed = place_all(folders, &shows, nfo(&[("/a/Lantern Bay", tvdb(1)), ("/b/Lantern Bay", tvdb(1))]));
        assert_eq!(key(&placed, "/b/Lantern Bay"), KEY);
        assert_eq!(placed.leaving, [(PathBuf::from("/b/Lantern Bay"), 8)]);

        // The show of the name went, the other stayed: a folder without ids
        // joins it, the only show of the name.
        let only = [show(8, apart, "/b/Lantern Bay")];
        let folders = vec![folder("/b/Lantern Bay", Some(8)), folder("/c/Lantern Bay", None)];
        let placed = place_all(folders, &only, nfo(&[("/b/Lantern Bay", tvdb(2))]));
        assert_eq!(key(&placed, "/c/Lantern Bay"), apart);

        // A show of the name whose folder gets the id the other's key names
        // goes into that one.
        let shows = [show(7, KEY, "/c/Lantern Bay"), show(8, apart, "/b/Lantern Bay")];
        let folders = vec![folder("/b/Lantern Bay", Some(8)), folder("/c/Lantern Bay", Some(7))];
        let placed = place_all(folders, &shows, nfo(&[("/c/Lantern Bay", tvdb(2))]));
        assert_eq!(key(&placed, "/c/Lantern Bay"), apart);
        assert_eq!(placed.leaving, [(PathBuf::from("/c/Lantern Bay"), 7)]);
        assert!(placed.keys_changed.is_empty(), "{:?}", placed.keys_changed);
    }

    #[test]
    fn a_show_whose_own_folder_cant_be_read_is_known_by_its_ids() {
        let mut own = show(7, KEY, "/a/Lantern Bay");
        own.nfo_ids = Some(r#"{"tvdb":1}"#.to_owned());
        // Alone with its name, a new folder with other ids is another show.
        let placed = place(
            vec![folder("/b/Lantern Bay", None)],
            &[own.clone()],
            &HashSet::new(),
            &[PathBuf::from("/a")],
            false,
            { nfo(&[("/b/Lantern Bay", tvdb(2))]) },
        );
        assert_eq!(key(&placed, "/b/Lantern Bay"), "show:lantern bay:0:tvdb:2");
        // The show stays named after its folder; one with its ids joins it.
        let placed = place(
            vec![folder("/c/Lantern Bay", None)],
            &[own.clone()],
            &HashSet::new(),
            &[PathBuf::from("/a")],
            false,
            { nfo(&[("/c/Lantern Bay", tvdb(1))]) },
        );
        assert_eq!(key(&placed, "/c/Lantern Bay"), KEY);
        assert!(placed.paths.is_empty());
        // A folder gone for good: the show is named after the one that came.
        let placed = place_all(vec![folder("/c/Lantern Bay", None)], &[own], nfo(&[("/c/Lantern Bay", tvdb(1))]));
        assert_eq!(placed.paths, [(7, PathBuf::from("/c/Lantern Bay"))]);
    }

    #[test]
    fn a_show_whose_own_folder_leaves_is_named_after_one_that_stays() {
        let shows = [show(7, KEY, "/a/Lantern Bay")];
        let folders = vec![folder("/a/Lantern Bay", Some(7)), folder("/b/Lantern Bay", Some(7))];
        // /a/ is out of the show's name now (`Lantern Bay` elsewhere).
        let mut renamed = folders;
        renamed[0].key = "show:harbor lights:0".to_owned();
        let placed = place_all(renamed, &shows, |_: &Path| None);
        assert_eq!(key(&placed, "/a/Lantern Bay"), "show:harbor lights:0");
        assert_eq!(key(&placed, "/b/Lantern Bay"), KEY);
        assert_eq!(placed.leaving, [(PathBuf::from("/a/Lantern Bay"), 7)]);
        assert_eq!(placed.paths, [(7, PathBuf::from("/b/Lantern Bay"))]);
    }

    #[test]
    fn a_folder_alone_with_its_name_reads_no_nfo_file() {
        let shows = [show(9, "show:other show:0", "/a/Other Show")];
        let mut other = folder("/a/Other Show", Some(9));
        other.key = "show:other show:0".to_owned();
        // A show found by its TMDB id, in two folders.
        let mut by_id = folder("/b/Lantern Bay {tmdb-5}", None);
        by_id.key = "show:tmdb:5".to_owned();
        let mut also = by_id.clone();
        also.path = PathBuf::from("/c/Lantern Bay {tmdb-5}");
        let folders = vec![folder("/a/Lantern Bay", None), other, by_id, also];
        let placed = place_all(folders, &shows, |folder: &Path| panic!("read {folder:?}"));
        assert_eq!(key(&placed, "/a/Lantern Bay"), KEY);
        assert_eq!(key(&placed, "/a/Other Show"), "show:other show:0");
        assert_eq!(key(&placed, "/b/Lantern Bay {tmdb-5}"), "show:tmdb:5");
        assert_eq!(key(&placed, "/c/Lantern Bay {tmdb-5}"), "show:tmdb:5");
    }

    #[test]
    fn a_folder_in_a_show_of_another_name_goes_by_its_own() {
        // Its files went to a show of another name, as names were read
        // before: it goes to the show of its name, unless that's held.
        let shows = [show(9, "show:tv:0", "/media/tv")];
        for held in [false, true] {
            let folders = vec![folder("/media/tv/Lantern Bay", Some(9))];
            let placed = place(folders, &shows, &HashSet::new(), &[], held, |_: &Path| None);
            assert_eq!(key(&placed, "/media/tv/Lantern Bay"), if held { "show:tv:0" } else { KEY });
            // Its only folder: the show takes the key, keeping its items.
            let renamed: &[(i64, String)] = if held { &[] } else { &[(9, KEY.to_owned())] };
            assert_eq!(placed.keys_changed, renamed);
            assert!(placed.leaving.is_empty());
        }
        // Two shows whose folders now make one name: the first takes the
        // key, the other's folder goes into it.
        let shows = [show(8, "show:bay:0", "/a/Lantern Bay"), show(9, "show:tv:0", "/b/Lantern Bay")];
        let folders = vec![folder("/a/Lantern Bay", Some(8)), folder("/b/Lantern Bay", Some(9))];
        let placed = place_all(folders, &shows, |_: &Path| None);
        assert_eq!(placed.keys_changed, [(8, KEY.to_owned())]);
        assert_eq!(placed.leaving, [(PathBuf::from("/b/Lantern Bay"), 9)]);
    }

    #[test]
    fn held_folders_stay_in_their_shows() {
        let shows = [show(7, KEY, "/a/Lantern Bay")];
        let folders = vec![folder("/a/Lantern Bay", Some(7)), folder("/b/Lantern Bay", Some(7))];
        let ids = nfo(&[("/a/Lantern Bay", tvdb(1)), ("/b/Lantern Bay", tvdb(2))]);
        let placed = place(folders, &shows, &HashSet::new(), &[], true, ids);
        assert_eq!(key(&placed, "/b/Lantern Bay"), KEY);
        assert!(placed.leaving.is_empty());
    }

    #[test]
    fn keys_say_which_ids_tell_a_show_apart() {
        assert_eq!(name_key("Lantern Bay", None, None), KEY);
        assert_eq!(name_key("Lantern.Bay!", Some(2004), None), "show:lantern bay:2004");
        assert_eq!(name_key("Lantern Bay", Some(2004), Some(5)), "show:tmdb:5");
        assert_eq!(name_key_of("show:lantern bay:0:tvdb:2"), KEY);
        assert_eq!(name_key_of(KEY), KEY);
        assert_eq!(name_key_of("show:tmdb:5"), "show:tmdb:5");
        assert_eq!(ids_in_key("show:lantern bay:0:tvdb:2"), tvdb(2));
        let imdb = ItemIds { imdb_id: Some("tt7000001".into()), ..Default::default() };
        assert_eq!(ids_in_key("show:lantern bay:0:imdb:tt7000001"), imdb);
        assert_eq!(ids_in_key(KEY), ItemIds::default());
        assert_eq!(ids_in_key("show:lantern bay:0:folder:C:\\tv\\Lantern Bay"), ItemIds::default());

        let ids = ItemIds { tmdb_id: Some(5), tvdb_id: Some(2), ..Default::default() };
        let folder = Path::new("/b/Lantern Bay");
        assert_eq!(apart_key(KEY, &ids, folder, |_| false), "show:lantern bay:0:tmdb:5");
        let taken = |k: &str| k.ends_with(":tmdb:5");
        assert_eq!(apart_key(KEY, &ids, folder, taken), "show:lantern bay:0:tvdb:2");
        assert_eq!(apart_key(KEY, &ids, folder, |_| true), "show:lantern bay:0:folder:/b/Lantern Bay");
    }
}
