//! Movies of a library matched to the same TMDB entry are one movie, with
//! each copy a version.
//!
//! The scanner tells movies apart by their files' names: their TMDB id
//! (`{tmdb-157336}`), else their title and year. When TMDB corrects a film's
//! year or title, a download manager names the copies it fetches after with
//! the new ones, and the copies would stay two movies that metadata matches
//! to the same title. [`same_titles`] makes them one: the files and bonus
//! material go to the movie added first (one keyed by its TMDB id before
//! it), with what people did with either (watched, ratings, My List,
//! playlists, collections, labels, hand edits, track and version choices).
//! The keys the other's files made are kept in `item_aliases`, so that a
//! later scan of them finds the movie they went into.
//!
//! [`split`] undoes it when someone fixes the movie's match: each file goes
//! back to the movie its own name makes, to be matched on its own. Those
//! movies stay apart from it (`titles_apart`) even when matched to its title
//! again: an automatic match that put two films together would do it again
//! after the split. Fixing either's match by hand forgets that.
//!
//! Shows are told apart by their folders' names ([`super::shows`]), and those
//! matched to the same entry, of whichever source describes them (TMDB,
//! TheTVDB or TVmaze), are one show in the same way: the seasons
//! and episodes only one has go to the other, and an episode both have is one
//! with a version from each. Not when what a show's folder says of it, by its
//! name or its files, doesn't fit its match, which may be another show's of
//! the same name ([`doubt`]). [`split_show`] undoes it.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use sqlx::SqliteConnection;

use super::parse::show_dir;
use super::scanner::{ItemIds, episode_apart, movie_for_file, movie_key, update_counts};
use super::shows::{Doubt, Told, doubt, leave_folder, merged_from, name_key_of, remember_ids, show_key};
use super::{LibraryRow, mixed};
use crate::db::Db;
use crate::util::now;

/// A movie or show, and the ids it was matched to.
#[derive(sqlx::FromRow)]
struct Matched {
    id: i64,
    kind: String,
    #[sqlx(flatten)]
    ids: ItemIds,
    /// What a show is compared by.
    #[sqlx(skip)]
    told: Option<Told>,
    /// The first show it stays apart from though matched to the same title, and
    /// why ([`doubt`]).
    #[sqlx(skip)]
    held: Option<(i64, Doubt)>,
}

impl Matched {
    fn ids(&self) -> &ItemIds {
        self.told.as_ref().map_or(&self.ids, |told| &told.matched)
    }

    /// Why this show and `other`, matched to the same title, stay two.
    fn doubt(&self, other: &Self) -> Option<Doubt> {
        let (a, b) = (other.told.as_ref()?, self.told.as_ref()?);
        doubt(a, b, a.matched.deciding(&b.matched)?)
    }
}

/// Merge the movies of a library that share a TMDB id, and its shows that
/// share the id of a source ([`ItemIds::same_match`]), except those kept
/// apart ([`mergeable`]) and shows that may be two all the same ([`doubt`]).
/// Returns each title merged with the one it went into.
pub async fn same_titles(db: &Db, library_id: i64) -> sqlx::Result<Vec<(i64, i64)>> {
    // Most scans have nothing to merge, and compare shows that stay two again
    // all the same: only a merge holds up every other change to the database.
    let mut reader = db.read.acquire().await?;
    if merge_all(&mut reader, library_id, false).await?.is_empty() {
        return Ok(Vec::new());
    }
    drop(reader);
    let mut tx = db.write.begin().await?;
    let merged = merge_all(&mut tx, library_id, true).await?;
    if !merged.is_empty() {
        update_counts(&mut tx, library_id).await?;
    }
    tx.commit().await?;
    // Hand edits that came with the other copies show.
    let mut into: Vec<i64> = merged.iter().map(|&(_, into)| into).collect();
    into.sort_unstable();
    into.dedup();
    for id in into {
        crate::overrides::apply_tree(db, id).await?;
    }
    Ok(merged)
}

/// Merges the titles of a library as [`same_titles`] says, or with `write`
/// false only finds the first to merge. What a pair has in common is compared
/// in memory and the database asked only about one that would merge: a library
/// can have thousands of shows matched to one id.
async fn merge_all(conn: &mut SqliteConnection, library_id: i64, write: bool) -> sqlx::Result<Vec<(i64, i64)>> {
    // The titles keyed by their TMDB id first, then the first added. A movie
    // and a show can have the same id.
    let rows: Vec<Matched> = sqlx::query_as(
        "WITH titles AS (SELECT * FROM items WHERE library_id = ? AND kind IN ('movie', 'show'))
         SELECT id, kind, tmdb_id, imdb_id, tvdb_id, tvmaze_id FROM titles
         WHERE (kind, tmdb_id) IN (SELECT kind, tmdb_id FROM titles GROUP BY kind, tmdb_id HAVING COUNT(*) > 1)
            OR (kind = 'show' AND (
                tvdb_id IN (SELECT tvdb_id FROM titles WHERE kind = 'show' GROUP BY tvdb_id HAVING COUNT(*) > 1)
                OR tvmaze_id IN (SELECT tvmaze_id FROM titles WHERE kind = 'show'
                                 GROUP BY tvmaze_id HAVING COUNT(*) > 1)))
         ORDER BY kind, key NOT LIKE kind || ':tmdb:%', added_at, id",
    )
    .bind(library_id)
    .fetch_all(&mut *conn)
    .await?;
    let mut merged = Vec::new();
    // The titles that stay, which the next goes into: the first it may go
    // into, or it stays too.
    let mut kept: Vec<Matched> = Vec::new();
    for mut title in rows {
        let id = title.id;
        if title.kind == "show" {
            title.told = Told::of(conn, id).await?;
            if title.told.is_none() {
                continue; // Gone since the list was read.
            }
        }
        let mut into = None;
        for other in kept.iter_mut().filter(|other| other.kind == title.kind) {
            if !other.ids().same_match(title.ids()) {
                continue;
            }
            if let Some(doubt) = title.doubt(other) {
                title.held.get_or_insert((other.id, doubt));
            } else if mergeable(conn, library_id, other.id, id).await? {
                into = Some(other);
                break;
            }
        }
        let Some(other) = into else {
            kept.push(title);
            continue;
        };
        let into = other.id;
        merged.push((id, into));
        if !write {
            return Ok(merged);
        }
        let kind = title.kind.as_str();
        if kind == "show" {
            remember_ids(conn, into, id).await?;
            merge_seasons(conn, into, id).await?;
            strictest_limits(conn, into, id).await?;
        }
        merge_into(conn, into, id).await?;
        if let Some((told, gone)) = other.told.take().zip(title.told) {
            // The next is compared with what came with this one too.
            other.told = told.with(conn, gone).await?;
        }
        tracing::info!("merged {kind} {id} into {into}, matched to the same title");
    }
    for (id, (other, (show, reason))) in kept.iter().filter_map(|title| Some((title.id, title.held?))) {
        tracing::debug!("show {id} stays apart from {other}, matched to the same title: show {show} {reason}");
    }
    Ok(merged)
}

/// The seasons and episodes of show `from` go to show `into`: into the same
/// season or episode when it has it, else as they are.
async fn merge_seasons(conn: &mut SqliteConnection, into: i64, from: i64) -> sqlx::Result<()> {
    for (season, same) in children(conn, "season", into, from).await? {
        let Some(same) = same else {
            sqlx::query("UPDATE items SET key = replace(key, ?, ?), parent_id = ? WHERE id = ?")
                .bind(format!("season:{from}:"))
                .bind(format!("season:{into}:"))
                .bind(into)
                .bind(season)
                .execute(&mut *conn)
                .await?;
            sqlx::query(
                "UPDATE items INDEXED BY items_parent SET grandparent_id = ? WHERE parent_id = ? AND kind = 'episode'",
            )
            .bind(into)
            .bind(season)
            .execute(&mut *conn)
            .await?;
            continue;
        };
        for (episode, copy) in children(conn, "episode", same, season).await? {
            match copy {
                Some(copy) => merge_into(conn, copy, episode).await?,
                None => {
                    sqlx::query(
                        "UPDATE items SET key = replace(key, ?, ?), parent_id = ?, grandparent_id = ? WHERE id = ?",
                    )
                    .bind(format!("episode:{season}:"))
                    .bind(format!("episode:{same}:"))
                    .bind(same)
                    .bind(into)
                    .bind(episode)
                    .execute(&mut *conn)
                    .await?;
                }
            }
        }
        merge_into(conn, same, season).await?;
    }
    Ok(())
}

/// The seasons of show `from`, or the episodes of season `from` (`kind`),
/// each with the same one of `into`, if it has it. (`INDEXED BY`: see the
/// scanner's `update_counts`.)
async fn children(
    conn: &mut SqliteConnection,
    kind: &str,
    into: i64,
    from: i64,
) -> sqlx::Result<Vec<(i64, Option<i64>)>> {
    sqlx::query_as(
        "SELECT c.id, s.id FROM items c INDEXED BY items_parent
         LEFT JOIN items s ON s.library_id = c.library_id AND s.key = replace(c.key, ?3, ?4)
         WHERE c.parent_id = ?1 AND c.kind = ?2",
    )
    .bind(from)
    .bind(kind)
    .bind(format!("{kind}:{from}:"))
    .bind(format!("{kind}:{into}:"))
    .fetch_all(&mut *conn)
    .await
}

/// Whether movie or show `from` goes into `into`: still matched to the same
/// title (a match may have changed since the list was read), and not kept
/// apart from it, by its own key or one merged into it.
async fn mergeable(conn: &mut SqliteConnection, library_id: i64, into: i64, from: i64) -> sqlx::Result<bool> {
    let matches = [ids_of(conn, into).await?, ids_of(conn, from).await?];
    let [Some(a), Some(b)] = matches else { return Ok(false) };
    if !a.same_match(&b) {
        return Ok(false);
    }
    sqlx::query_scalar(
        "SELECT NOT EXISTS (SELECT 1 FROM titles_apart p WHERE p.library_id = ?1 AND (
                (p.item_id = ?2 AND p.key IN (SELECT key FROM items WHERE id = ?3
                                              UNION ALL SELECT key FROM item_aliases WHERE item_id = ?3))
                OR (p.item_id = ?3 AND p.key IN (SELECT key FROM items WHERE id = ?2
                                                 UNION ALL SELECT key FROM item_aliases WHERE item_id = ?2))))",
    )
    .bind(library_id)
    .bind(into)
    .bind(from)
    .fetch_one(&mut *conn)
    .await
}

/// Movie `from` goes into `into`, both of one library, when a scan found its
/// files all to be `into`'s versions (copies a name once made a movie of its
/// own): what was done with it goes with them. Whether it went.
pub(super) async fn absorb(conn: &mut SqliteConnection, from: i64, into: i64) -> sqlx::Result<bool> {
    let left: bool = sqlx::query_scalar(
        "SELECT ?1 != ?2
            AND EXISTS (SELECT 1 FROM items a JOIN items b ON b.library_id = a.library_id
                        WHERE a.id = ?1 AND b.id = ?2 AND a.kind = 'movie' AND b.kind = 'movie')
            AND NOT EXISTS (SELECT 1 FROM media_files WHERE item_id = ?1)",
    )
    .bind(from)
    .bind(into)
    .fetch_one(&mut *conn)
    .await?;
    if left {
        merge_into(conn, into, from).await?;
        tracing::info!("movie {from}, whose files are versions of movie {into} now, went into it");
    }
    Ok(left)
}

/// Move everything of `from` to `into`, then delete `from`. What both have,
/// `into`'s wins, except what adds up: plays, watched, the latest position.
async fn merge_into(conn: &mut SqliteConnection, into: i64, from: i64) -> sqlx::Result<()> {
    let statements = [
        // Its files' keys now find `into`, and so do the keys of the titles
        // that went into it before.
        "INSERT INTO item_aliases (library_id, key, item_id) SELECT library_id, key, ?1 FROM items WHERE id = ?2
         ON CONFLICT(library_id, key) DO UPDATE SET item_id = excluded.item_id",
        "UPDATE item_aliases SET item_id = ?1 WHERE item_id = ?2",
        "UPDATE media_files SET item_id = ?1 WHERE item_id = ?2",
        // (That of a show or a season is found only in its own folder.)
        "INSERT OR IGNORE INTO item_nfo (item_id, path, size, mtime, ids, fields, locked)
         SELECT ?1, path, size, mtime, ids, fields, locked FROM item_nfo
         WHERE item_id = ?2 AND EXISTS (SELECT 1 FROM items WHERE id = ?2 AND kind IN ('movie', 'episode'))",
    ];
    for sql in statements {
        sqlx::query(sql).bind(into).bind(from).execute(&mut *conn).await?;
    }
    carry(conn, into, from).await
}

/// How a person's state of an item (`excluded`) joins their state of
/// another: the latest position, watched if either is, plays added up, the
/// latest play (or mark) and rating.
macro_rules! state_joined {
    () => {
        "ON CONFLICT(user_id, item_id) DO UPDATE SET
            position_ms = CASE WHEN excluded.updated_at > user_item_state.updated_at
                               THEN excluded.position_ms ELSE user_item_state.position_ms END,
            watched = MAX(user_item_state.watched, excluded.watched),
            play_count = user_item_state.play_count + excluded.play_count,
            last_played_at = CASE WHEN user_item_state.last_played_at IS NULL THEN excluded.last_played_at
                                  WHEN excluded.last_played_at IS NULL THEN user_item_state.last_played_at
                                  ELSE MAX(user_item_state.last_played_at, excluded.last_played_at) END,
            marked = CASE WHEN excluded.last_played_at > COALESCE(user_item_state.last_played_at, 0)
                          THEN excluded.marked ELSE user_item_state.marked END,
            rating = CASE WHEN excluded.rated_at > COALESCE(user_item_state.rated_at, 0)
                          THEN excluded.rating ELSE user_item_state.rating END,
            rated_at = CASE WHEN excluded.rated_at > COALESCE(user_item_state.rated_at, 0)
                            THEN excluded.rated_at ELSE user_item_state.rated_at END,
            updated_at = MAX(user_item_state.updated_at, excluded.updated_at)"
    };
}
pub(super) use state_joined;

/// The ids `item` is matched to.
async fn ids_of(conn: &mut SqliteConnection, item: i64) -> sqlx::Result<Option<ItemIds>> {
    sqlx::query_as("SELECT tmdb_id, imdb_id, tvdb_id, tvmaze_id FROM items WHERE id = ?")
        .bind(item)
        .fetch_optional(conn)
        .await
}

/// A title matched by hand (Fix Match) is the title chosen, with the ids
/// found for it, whatever `into`'s name finds, unless `into` was matched by
/// hand too. What the edits of `into` cover was then another title's.
async fn carry_match(conn: &mut SqliteConnection, into: i64, from: i64) -> sqlx::Result<()> {
    let had = ids_of(conn, into).await?;
    let matched = sqlx::query(
        "UPDATE items SET tmdb_id = f.tmdb_id, imdb_id = f.imdb_id, tvdb_id = f.tvdb_id, tvmaze_id = f.tvmaze_id,
                          metadata_at = NULL
         FROM items f
         WHERE items.id = ?1 AND f.id = ?2
           AND EXISTS (SELECT 1 FROM item_overrides o WHERE o.item_id = ?2 AND o.field = ?3)
           AND NOT EXISTS (SELECT 1 FROM item_overrides m WHERE m.item_id = ?1 AND m.field = ?3)
           AND (items.tmdb_id IS NOT f.tmdb_id OR items.imdb_id IS NOT f.imdb_id OR items.tvdb_id IS NOT f.tvdb_id
                OR items.tvmaze_id IS NOT f.tvmaze_id)",
    )
    .bind(into)
    .bind(from)
    .bind(crate::overrides::MATCH)
    .execute(&mut *conn)
    .await?;
    if matched.rows_affected() == 0 {
        return Ok(());
    }
    let has = ids_of(conn, into).await?;
    if had.zip(has).is_some_and(|(had, has)| had != ItemIds::default() && !had.shares_with(&has)) {
        crate::overrides::rematched(conn, into).await?;
    }
    Ok(())
}

/// Gives `into` what people did with `from` (watched, plays, ratings,
/// history, My List, playlists, collections, labels, hand edits, Fix Match,
/// track choices) and its bonus material, then deletes `from`. What both
/// have, `into`'s wins, except what adds up ([`state_joined`]). `into` was
/// in the library since `from` was.
pub(super) async fn carry(conn: &mut SqliteConnection, into: i64, from: i64) -> sqlx::Result<()> {
    carry_match(conn, into, from).await?;
    let statements = [
        // What was kept apart from it is from `into` too, and what was kept
        // apart from others stays apart as `into`.
        "INSERT OR IGNORE INTO titles_apart (library_id, key, item_id) SELECT library_id, key, ?1 FROM titles_apart
         WHERE item_id = ?2",
        "INSERT OR IGNORE INTO titles_apart (library_id, key, item_id)
         SELECT p.library_id, i.key, p.item_id FROM titles_apart p JOIN items f ON f.id = ?2 JOIN items i ON i.id = ?1
         WHERE p.library_id = f.library_id AND p.key = f.key AND p.item_id != ?1",
        // Bonus material.
        "UPDATE items SET parent_id = ?1 WHERE parent_id = ?2",
        concat!(
            "INSERT INTO user_item_state (user_id, item_id, position_ms, watched, play_count, last_played_at,
                                          updated_at, rating, rated_at, marked)
             SELECT user_id, ?1, position_ms, watched, play_count, last_played_at, updated_at, rating, rated_at, marked
             FROM user_item_state WHERE item_id = ?2 ",
            state_joined!()
        ),
        "UPDATE play_history SET item_id = ?1 WHERE item_id = ?2",
        "INSERT INTO watchlist (user_id, item_id, added_at) SELECT user_id, ?1, added_at FROM watchlist WHERE item_id = ?2
         ON CONFLICT(user_id, item_id) DO UPDATE SET added_at = MIN(watchlist.added_at, excluded.added_at)",
        "INSERT OR IGNORE INTO continue_watching_hidden (user_id, item_id, hidden_at)
         SELECT user_id, ?1, hidden_at FROM continue_watching_hidden WHERE item_id = ?2",
        "INSERT INTO shows_marked_watched (user_id, item_id, marked_at)
         SELECT user_id, ?1, marked_at FROM shows_marked_watched WHERE item_id = ?2
         ON CONFLICT(user_id, item_id) DO UPDATE SET marked_at = MAX(shows_marked_watched.marked_at, excluded.marked_at)",
        // In a playlist that has `into` already, `from` goes (with `from`).
        "UPDATE playlist_items SET item_id = ?1
         WHERE item_id = ?2 AND playlist_id NOT IN (SELECT playlist_id FROM playlist_items WHERE item_id = ?1)",
        "INSERT OR IGNORE INTO collection_items (collection_id, item_id, position)
         SELECT collection_id, ?1, position FROM collection_items WHERE item_id = ?2",
        "INSERT OR IGNORE INTO item_labels (item_id, label) SELECT ?1, label FROM item_labels WHERE item_id = ?2",
        "INSERT OR IGNORE INTO stream_preferences (user_id, item_id, audio_language, audio_title, subtitles,
                                                   subtitle_language, subtitle_title, subtitle_forced, updated_at)
         SELECT user_id, ?1, audio_language, audio_title, subtitles, subtitle_language, subtitle_title,
                subtitle_forced, updated_at
         FROM stream_preferences WHERE item_id = ?2",
        "INSERT OR IGNORE INTO version_picks (user_id, item_id, file_id, edition, height, updated_at)
         SELECT user_id, ?1, file_id, edition, height, updated_at FROM version_picks WHERE item_id = ?2",
        "INSERT OR IGNORE INTO version_defaults (item_id, file_id, edition, height, updated_at)
         SELECT ?1, file_id, edition, height, updated_at FROM version_defaults WHERE item_id = ?2",
        "INSERT OR IGNORE INTO item_overrides (item_id, field, value)
         SELECT ?1, field, value FROM item_overrides WHERE item_id = ?2",
        "UPDATE requests SET item_id = ?1 WHERE item_id = ?2",
        "UPDATE items SET added_at = MIN(added_at, (SELECT added_at FROM items WHERE id = ?2)), updated_at = ?3
         WHERE id = ?1",
        // Cast, genres and the rest of what is left of it go with it.
        "DELETE FROM items WHERE id = ?2",
    ];
    let now = now();
    for sql in statements {
        sqlx::query(sql).bind(into).bind(from).bind(now).execute(&mut *conn).await?;
    }
    Ok(())
}

/// The id of the last item made: those made after have higher ones.
pub(super) async fn last_item(conn: &mut SqliteConnection) -> sqlx::Result<i64> {
    sqlx::query_scalar("SELECT last FROM item_ids").fetch_one(conn).await
}

/// An item, the season or album it is in, and the show or artist.
pub(super) type Place = [Option<i64>; 3];

/// Where `item` is; `None` once it's gone.
pub(super) async fn place(conn: &mut SqliteConnection, item: i64) -> sqlx::Result<Option<Place>> {
    let found: Option<(Option<i64>, Option<i64>)> =
        sqlx::query_as("SELECT parent_id, grandparent_id FROM items WHERE id = ?")
            .bind(item)
            .fetch_optional(conn)
            .await?;
    Ok(found.map(|(parent, grandparent)| [Some(item), parent, grandparent]))
}

/// A file that was at `was` is now at `made`: those of `made` that were
/// themselves made for it (after the item `last`) get what kept people from
/// the ones the file was in, their labels and the content rating set by
/// hand. A profile kept from a title by its label isn't shown a copy of it
/// that became a title of its own. One that was in the library before has
/// labels of its own.
///
/// What only lets people in stays behind, for it was said of another title:
/// a label profiles always see (and none never sees), and a rating that is
/// above no profile's age limit. The new title is then hidden from those
/// with an age limit until its own rating is known.
pub(super) async fn keep_limits(conn: &mut SqliteConnection, made: Place, was: Place, last: i64) -> sqlx::Result<()> {
    for (made, was) in made.into_iter().zip(was) {
        let (Some(made), Some(was)) = (made, was) else { continue };
        if made <= last || made == was {
            continue;
        }
        for sql in [
            "INSERT OR IGNORE INTO item_labels (item_id, label)
             SELECT ?1, l.label FROM item_labels l
             WHERE l.item_id = ?2
               AND (NOT EXISTS (SELECT 1 FROM user_label_rules r WHERE r.label = l.label AND r.kind = 'show')
                    OR EXISTS (SELECT 1 FROM user_label_rules r WHERE r.label = l.label AND r.kind = 'hide'))",
            // Of the ratings of several titles whose files make this one,
            // the strictest: none at all, else the highest age.
            "INSERT INTO item_overrides (item_id, field, value)
             SELECT m.id, o.field, o.value
             FROM item_overrides o JOIN items w ON w.id = o.item_id JOIN items m ON m.id = ?1
             WHERE o.item_id = ?2 AND o.field = 'content_rating'
               AND (w.rating_age IS NULL
                    OR NOT EXISTS (SELECT 1 FROM users u WHERE NOT u.is_admin AND u.max_age >= w.rating_age)
                    OR EXISTS (SELECT 1 FROM users u WHERE NOT u.is_admin AND u.max_age < w.rating_age))
               AND (w.rating_age IS NULL OR w.rating_age > m.rating_age
                    OR NOT EXISTS (SELECT 1 FROM item_overrides k WHERE k.item_id = m.id AND k.field = o.field))
             ON CONFLICT (item_id, field) DO UPDATE SET value = excluded.value",
            "UPDATE items SET content_rating = w.content_rating, content_rating_country = w.content_rating_country,
                              rating_age = w.rating_age
             FROM items w JOIN item_overrides o ON o.item_id = w.id AND o.field = 'content_rating'
             WHERE items.id = ?1 AND w.id = ?2
               AND EXISTS (SELECT 1 FROM item_overrides k
                           WHERE k.item_id = ?1 AND k.field = o.field AND k.value IS o.value)",
        ] {
            sqlx::query(sql).bind(made).bind(was).execute(&mut *conn).await?;
        }
    }
    Ok(())
}

/// Before show `from` goes into show `into`: what was said of `from` lets no
/// one in who was kept from `into`. Its labels that only let people in go,
/// and so does its content rating set by hand when that is below the one
/// `into` has. When it is above, it is the show's: none at all is above every
/// age limit, but not one still to be fetched.
async fn strictest_limits(conn: &mut SqliteConnection, into: i64, from: i64) -> sqlx::Result<()> {
    sqlx::query(
        "DELETE FROM item_labels
         WHERE item_id = ?2 AND label NOT IN (SELECT label FROM item_labels WHERE item_id = ?1)
           AND EXISTS (SELECT 1 FROM user_label_rules r WHERE r.label = item_labels.label AND r.kind = 'show')
           AND NOT EXISTS (SELECT 1 FROM user_label_rules r WHERE r.label = item_labels.label AND r.kind = 'hide')",
    )
    .bind(into)
    .bind(from)
    .execute(&mut *conn)
    .await?;
    let ages: Option<(Option<i64>, Option<i64>)> = sqlx::query_as(
        "SELECT i.rating_age, f.rating_age
         FROM items i JOIN items f ON f.id = ?2 JOIN item_overrides o ON o.item_id = f.id AND o.field = 'content_rating'
         WHERE i.id = ?1 AND (i.rating_age IS NOT NULL OR i.metadata_at IS NOT NULL)",
    )
    .bind(into)
    .bind(from)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((has, edited)) = ages else { return Ok(()) };
    let age = |age: Option<i64>| age.unwrap_or(i64::MAX);
    let statements: &[&str] = match age(edited).cmp(&age(has)) {
        Ordering::Less => &["DELETE FROM item_overrides WHERE item_id = ?2 AND field = 'content_rating'"],
        Ordering::Equal => &[],
        Ordering::Greater => &[
            // What `into` had is its default, unless that was an edit too.
            "INSERT INTO item_defaults (item_id, field, value)
             SELECT i.id, c.value, CASE c.value WHEN 'content_rating' THEN i.content_rating
                                                WHEN 'content_rating_country' THEN i.content_rating_country
                                                ELSE CAST(i.rating_age AS TEXT) END
             FROM items i, json_each('[\"content_rating\", \"content_rating_country\", \"rating_age\"]') c
             WHERE i.id = ?1
               AND NOT EXISTS (SELECT 1 FROM item_overrides o WHERE o.item_id = i.id AND o.field = 'content_rating')
             ON CONFLICT (item_id, field) DO UPDATE SET value = excluded.value",
            "INSERT INTO item_overrides (item_id, field, value)
             SELECT ?1, field, value FROM item_overrides WHERE item_id = ?2 AND field = 'content_rating'
             ON CONFLICT (item_id, field) DO UPDATE SET value = excluded.value",
            // At once: another show may go into this one next.
            "UPDATE items SET content_rating = f.content_rating, content_rating_country = f.content_rating_country,
                              rating_age = f.rating_age
             FROM items f WHERE items.id = ?1 AND f.id = ?2",
        ],
    };
    for sql in statements {
        sqlx::query(*sql).bind(into).bind(from).execute(&mut *conn).await?;
    }
    Ok(())
}

/// Whether fixing the match of show `show` lets others go ([`split_show`]),
/// some of whose files may leave it only in the next scan: it has shows that
/// went into it, or that an earlier fix let go and no scan has made yet.
pub(super) async fn lets_shows_go(db: &Db, show: i64) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM items i WHERE i.id = ?1 AND i.kind = 'show'
            AND (EXISTS (SELECT 1 FROM item_aliases a WHERE a.item_id = i.id)
                 OR EXISTS (SELECT 1 FROM titles_apart p WHERE p.item_id = i.id
                              AND NOT EXISTS (SELECT 1 FROM items o WHERE o.library_id = p.library_id AND o.key = p.key))))",
    )
    .bind(show)
    .fetch_one(&db.read)
    .await
}

/// Before a movie is matched by hand: what it was kept apart from is
/// forgotten (the person says what it is), its files that its own key
/// doesn't make go back to the movies their names make, kept apart from it
/// (with its labels, see [`keep_limits`]), and the keys merged into it are
/// let go. Returns those movies, which have yet to be matched.
pub async fn split(db: &Db, lib: &LibraryRow, movie: i64) -> sqlx::Result<Vec<i64>> {
    let roots = lib.paths();
    let mut tx = db.write.begin().await?;
    let key: Option<String> = sqlx::query_scalar("SELECT key FROM items WHERE id = ? AND kind = 'movie'")
        .bind(movie)
        .fetch_optional(&mut *tx)
        .await?;
    let Some(key) = key else { return Ok(Vec::new()) };
    sqlx::query(
        "DELETE FROM titles_apart WHERE library_id = ?1 AND (item_id = ?2 OR key = ?3
            OR key IN (SELECT key FROM item_aliases WHERE item_id = ?2))",
    )
    .bind(lib.id)
    .bind(movie)
    .bind(&key)
    .execute(&mut *tx)
    .await?;
    let aliases = sqlx::query("DELETE FROM item_aliases WHERE item_id = ?").bind(movie).execute(&mut *tx).await?;
    if aliases.rows_affected() == 0 {
        // Never merged: nothing to split.
        tx.commit().await?;
        return Ok(Vec::new());
    }
    let files: Vec<(i64, String)> = sqlx::query_as("SELECT id, path FROM media_files WHERE item_id = ? ORDER BY id")
        .bind(movie)
        .fetch_all(&mut *tx)
        .await?;
    let rooted =
        |path: &Path| roots.iter().filter(|r| path.starts_with(r)).max_by_key(|r| r.as_os_str().len()).cloned();
    let mut leaving: Vec<(i64, String, PathBuf)> = Vec::new();
    let mut stays = false;
    for (id, path) in files {
        let path = PathBuf::from(path);
        let Some(root) = rooted(&path) else {
            stays = true;
            continue;
        };
        if movie_key(&path, &root) == key {
            stays = true;
        } else {
            leaving.push((id, path.to_string_lossy().into_owned(), root));
        }
    }
    // A movie none of whose files make its key (its own copy went) keeps its
    // first one, and with it what people did with it. That file's key stays
    // its alias, or the next scan of the file would make it a movie again
    // and leave this one without files, to be removed.
    if !stays && !leaving.is_empty() {
        let (_, path, root) = leaving.remove(0);
        sqlx::query("INSERT OR REPLACE INTO item_aliases (library_id, key, item_id) VALUES (?, ?, ?)")
            .bind(lib.id)
            .bind(movie_key(Path::new(&path), &root))
            .bind(movie)
            .execute(&mut *tx)
            .await?;
    }
    let last = last_item(&mut tx).await?;
    let mut made = Vec::new();
    for (file, path, root) in leaving {
        let duration: Option<i64> = sqlx::query_scalar("SELECT duration_ms FROM media_files WHERE id = ?")
            .bind(file)
            .fetch_one(&mut *tx)
            .await?;
        let path = Path::new(&path);
        let id = movie_for_file(&mut tx, lib.id, path, &root, duration, false).await?;
        sqlx::query("UPDATE media_files SET item_id = ? WHERE id = ?").bind(id).bind(file).execute(&mut *tx).await?;
        sqlx::query("INSERT OR IGNORE INTO titles_apart (library_id, key, item_id) VALUES (?, ?, ?)")
            .bind(lib.id)
            .bind(movie_key(path, &root))
            .bind(movie)
            .execute(&mut *tx)
            .await?;
        if id != movie && !made.contains(&id) {
            keep_limits(&mut tx, [Some(id), None, None], [Some(movie), None, None], last).await?;
            made.push(id);
        }
    }
    tx.commit().await?;
    Ok(made)
}

/// As [`split`], for a show: the files in folders whose name made a show
/// merged into it ([`merged_from`]) go back to that show, each with its
/// season and episode. An episode none of whose files stays takes what was
/// done with it along. Those of folders whose names alone don't say which
/// they made leave in the next scan. `read_nfo`: whether scans read NFO files.
pub async fn split_show(db: &Db, lib: &LibraryRow, show: i64, read_nfo: bool) -> anyhow::Result<Vec<i64>> {
    let roots = naming_roots(db, lib, show, read_nfo).await?;
    let mut tx = db.write.begin().await?;
    let row: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT key, path FROM items WHERE id = ? AND kind = 'show'")
            .bind(show)
            .fetch_optional(&mut *tx)
            .await?;
    let Some((key, own_folder)) = row else { return Ok(Vec::new()) };
    let own_folder = own_folder.map(PathBuf::from);
    let aliases: Vec<String> =
        sqlx::query_scalar("SELECT key FROM item_aliases WHERE item_id = ?").bind(show).fetch_all(&mut *tx).await?;
    // (Not what an earlier fix let go that no scan has made a show yet: its
    // folder is still to leave.)
    sqlx::query(
        "DELETE FROM titles_apart
         WHERE library_id = ?1 AND (key = ?3 OR key IN (SELECT key FROM item_aliases WHERE item_id = ?2)
            OR (item_id = ?2 AND key IN (SELECT key FROM items WHERE library_id = ?1)))",
    )
    .bind(lib.id)
    .bind(show)
    .bind(&key)
    .execute(&mut *tx)
    .await?;
    // A key that makes another show now isn't this one's to give files to.
    let taken: HashSet<String> = sqlx::query_scalar(
        "SELECT key FROM items WHERE library_id = ? AND key IN (SELECT key FROM item_aliases WHERE item_id = ?)",
    )
    .bind(lib.id)
    .bind(show)
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .collect();
    for sql in ["DELETE FROM item_aliases WHERE item_id = ?", "DELETE FROM merged_ids WHERE item_id = ?"] {
        sqlx::query(sql).bind(show).execute(&mut *tx).await?;
    }
    let files: Vec<(i64, String, i64)> = sqlx::query_as(
        "SELECT f.id, f.path, e.id FROM media_files f JOIN items e ON e.id = f.item_id
         WHERE e.grandparent_id = ? AND e.kind = 'episode' ORDER BY f.id",
    )
    .bind(show)
    .fetch_all(&mut *tx)
    .await?;
    let mut leaving: Vec<(i64, PathBuf, &Path, i64, String)> = Vec::new();
    // A name that leaves in the next scan.
    let mut later: Option<String> = None;
    let mut stays = false;
    for (file, path, episode) in files {
        let path = PathBuf::from(path);
        let Some(root) = roots.get(&path) else {
            stays = true;
            continue;
        };
        let name = show_key(&path, root);
        let folder = show_dir(&path, root);
        let merged = merged_from(&name, folder.as_deref(), &key, &aliases);
        match merged.filter(|alias| !taken.contains(*alias)) {
            Some(alias) => leaving.push((file, path, root, episode, alias.clone())),
            // (A `.plexmatch` file may give the show's folder another name.)
            None if name == name_key_of(&key) || (folder.is_some() && folder == own_folder) => stays = true,
            None => later = later.or(Some(name)),
        }
    }
    // As for a movie, a show none of whose own files is left keeps those of
    // the first of the others.
    let first = match leaving.first() {
        _ if stays => None,
        Some((.., name)) => Some(name.clone()),
        None => later.and_then(|name| aliases.iter().find(|alias| name_key_of(alias) == name).cloned()),
    };
    for alias in aliases.iter().filter(|alias| first.as_ref() != Some(alias)) {
        sqlx::query("INSERT INTO titles_apart (library_id, key, item_id) VALUES (?, ?, ?)")
            .bind(lib.id)
            .bind(alias)
            .bind(show)
            .execute(&mut *tx)
            .await?;
    }
    if let Some(first) = first {
        leaving.retain(|(.., name)| *name != first);
        sqlx::query("INSERT INTO item_aliases (library_id, key, item_id) VALUES (?, ?, ?)")
            .bind(lib.id)
            .bind(first)
            .bind(show)
            .execute(&mut *tx)
            .await?;
    }
    let last = last_item(&mut tx).await?;
    let mut made = Vec::new();
    let mut left_folders: HashSet<PathBuf> = HashSet::new();
    for (file, path, root, episode, name) in leaving {
        left_folders.extend(show_dir(&path, root));
        let Some(was) = place(&mut tx, episode).await? else { continue };
        let now = episode_apart(&mut tx, lib.id, &path, root, name, episode).await?;
        sqlx::query("UPDATE media_files SET item_id = ? WHERE id = ?")
            .bind(now[0])
            .bind(file)
            .execute(&mut *tx)
            .await?;
        keep_limits(&mut tx, now, was, last).await?;
        // What is left empty goes into what was made of it: the episode,
        // then its season.
        for (from, into) in was.into_iter().zip(now).take(2) {
            let (Some(from), Some(into)) = (from, into) else { continue };
            let left: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM media_files WHERE item_id = ?1)
                     OR EXISTS (SELECT 1 FROM items WHERE parent_id = ?1)",
            )
            .bind(from)
            .fetch_one(&mut *tx)
            .await?;
            if !left {
                carry(&mut tx, into, from).await?;
            }
        }
        made.extend(now[2].filter(|id| !made.contains(id)));
    }
    if !made.is_empty() {
        // They have been in the library since their files were.
        for below in ["i.id", "i.parent_id", "i.grandparent_id"] {
            let sql = format!(
                "UPDATE items SET added_at = MIN(items.added_at, f.added_at)
                 FROM (SELECT {below} AS item, MIN(m.added_at) AS added_at
                       FROM media_files m JOIN items i ON i.id = m.item_id
                       WHERE i.library_id = ?1 AND i.kind = 'episode' AND i.grandparent_id > ?2 GROUP BY 1) f
                 WHERE items.id = f.item AND items.id > ?2"
            );
            sqlx::query(sqlx::AssertSqlSafe(sql)).bind(lib.id).bind(last).execute(&mut *tx).await?;
        }
        // A season that stays isn't read from a folder that left: the next
        // scan finds it another.
        for folder in &left_folders {
            leave_folder(&mut tx, show, folder).await?;
        }
        update_counts(&mut tx, lib.id).await?;
    }
    tx.commit().await?;
    Ok(made)
}

/// The folder that a scan reads the name of each of show `show`'s files from
/// ([`mixed::naming_roots`]), by file.
async fn naming_roots(
    db: &Db,
    lib: &LibraryRow,
    show: i64,
    read_nfo: bool,
) -> anyhow::Result<HashMap<PathBuf, PathBuf>> {
    let files: Vec<String> = sqlx::query_scalar(
        "SELECT f.path FROM media_files f JOIN items e ON e.id = f.item_id
         WHERE e.grandparent_id = ? AND e.kind = 'episode'",
    )
    .bind(show)
    .fetch_all(&db.read)
    .await?;
    let lib = lib.clone();
    crate::util::blocking(move || {
        Ok(mixed::naming_roots(files.into_iter().map(PathBuf::from).collect(), &lib, read_nfo))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A match that comes with another item is another title's, unless the
    /// two were the same one: only then are defaults under edits its own.
    #[tokio::test]
    async fn a_match_carried_to_an_item_leaves_the_earlier_titles_defaults() {
        let dir = crate::testing::tempdir();
        let db = Db::open(&dir.path().join("pley.db")).await.unwrap();
        for sql in [
            "INSERT INTO libraries (id, name, kind, paths, created_at) VALUES (1, 'Shows', 'shows', '[]', 0)",
            "INSERT INTO items (id, library_id, kind, key, title, sort_title, tmdb_id, imdb_id, added_at, updated_at)
             VALUES (1, 1, 'show', 'a', 'A', 'a', 10, NULL, 0, 0), (2, 1, 'show', 'b', 'B', 'b', 20, NULL, 0, 0),
                    (3, 1, 'show', 'c', 'C', 'c', 30, NULL, 0, 0), (4, 1, 'show', 'd', 'D', 'd', 30, 'tt30', 0, 0)",
            "INSERT INTO item_overrides (item_id, field, value) VALUES (1, 'content_rating', 'TV-MA'),
                    (3, 'content_rating', 'TV-MA'), (2, 'match', '20'), (4, 'match', '30')",
            "INSERT INTO item_defaults (item_id, field, value) VALUES (1, 'content_rating', 'TV-G'),
                    (3, 'content_rating', 'TV-14')",
        ] {
            sqlx::query(sql).execute(&db.write).await.unwrap();
        }
        let mut tx = db.write.begin().await.unwrap();
        carry(&mut tx, 1, 2).await.unwrap();
        carry(&mut tx, 3, 4).await.unwrap();
        tx.commit().await.unwrap();
        let kept: Vec<(i64, Option<i64>, Option<String>)> = sqlx::query_as(
            "SELECT i.id, i.tmdb_id, d.value FROM items i JOIN item_defaults d ON d.item_id = i.id ORDER BY i.id",
        )
        .fetch_all(&db.read)
        .await
        .unwrap();
        assert_eq!(kept, [(1, Some(20), None), (3, Some(30), Some("TV-14".to_owned()))]);
    }

    /// A library of shows matched to TheTVDB's 10 and given the title "The
    /// Lantern" of 1978: each with its key after `show:`, and what else `sql`
    /// does.
    async fn lanterns(db: &Db, keys: &[&str], sql: &[&str]) {
        sqlx::query("INSERT INTO libraries (id, name, kind, paths, created_at) VALUES (1, 'Shows', 'shows', '[]', 0)")
            .execute(&db.write)
            .await
            .unwrap();
        for key in keys {
            sqlx::query(
                "INSERT INTO items (library_id, kind, key, title, sort_title, year, tvdb_id, metadata_at, added_at,
                                    updated_at)
                 VALUES (1, 'show', 'show:' || ?, 'The Lantern', '', 1978, 10, 1, 0, 0)",
            )
            .bind(key)
            .execute(&db.write)
            .await
            .unwrap();
        }
        for sql in sql {
            sqlx::query(sqlx::AssertSqlSafe(*sql)).execute(&db.write).await.unwrap();
        }
    }

    /// Every scan compares shows that stay two though they have one id. It asks
    /// the database nothing about such a pair, which thousands of them would
    /// make millions of questions, and doesn't wait for, or hold up, a change.
    #[tokio::test]
    async fn shows_in_doubt_are_compared_without_a_query_or_the_writer() {
        let dir = crate::testing::tempdir();
        let db = Db::open(&dir.path().join("pley.db")).await.unwrap();
        // Without what each question reads, it would fail.
        lanterns(&db, &["the lantern:1978", "the lantern:1990", "the lantern:2003"], &["DROP TABLE titles_apart"])
            .await;
        let writer = db.write.acquire().await.unwrap();
        let merged = tokio::time::timeout(std::time::Duration::from_secs(20), same_titles(&db, 1)).await;
        assert_eq!(merged.expect("it waited for the writer").unwrap(), []);
        drop(writer);
        sqlx::query("UPDATE items SET key = 'show:la lanterne:1979' WHERE id = 3").execute(&db.write).await.unwrap();
        same_titles(&db, 1).await.expect_err("a pair in no doubt asks it");
    }

    /// A show that another went into is compared with the next as it is then:
    /// with the other's hand match, the ids that brings, the title that told it
    /// apart and the country its folder has, and no more by a title that an edit
    /// now covers.
    #[tokio::test]
    async fn what_came_with_a_show_counts_for_the_next() {
        for (keys, sql, expected) in [
            (
                ["the lantern:0", "la lanterne:0", "the lantern us:0"],
                "UPDATE items SET title = 'The Lantern (US)' WHERE id = 3",
                1,
            ),
            (
                ["the lantern:0", "la lanterne:0", "the lantern us:0"],
                "UPDATE items SET title = 'The Lantern (US)' WHERE id = 3;
                 INSERT INTO item_overrides (item_id, field, value) VALUES (2, 'match', '10')",
                2,
            ),
            (
                ["the lantern:1978", "la lanterne:1978", "die laterne:1978"],
                "UPDATE items SET tmdb_id = 5 WHERE id IN (1, 2); UPDATE items SET tvdb_id = NULL WHERE id = 1;
                 INSERT INTO item_overrides (item_id, field, value) VALUES (2, 'match', '5')",
                2,
            ),
            (
                ["the lantern:1978", "la lanterne:1978", "the lantern:0"],
                "INSERT INTO source_titles (item_id, id, title) VALUES (2, 'tvdb:10', 'The Lantern (US)')",
                1,
            ),
            (
                ["the lantern:1978", "la lanterne:1978", "die laterne:1978"],
                "UPDATE items SET path = '/a/La Lanterne (1978) {tvdb-10}' WHERE id = 2;
                 INSERT INTO item_overrides (item_id, field, value) VALUES (2, 'title', 'Mine')",
                1,
            ),
            (["the lantern:0", "the lantern uk:0", "the lantern us:0"], "SELECT 1", 1),
            // Or of one that went into it in an earlier scan.
            (
                ["the lantern:0", "la lanterne:0", "the lantern us:0"],
                "INSERT INTO item_aliases (library_id, key, item_id) VALUES (1, 'show:the lantern uk:0', 1)",
                1,
            ),
            // Its key lacks a country that comes after the year.
            (
                ["the lantern:0", "the lantern:1978", "the lantern:1979"],
                "UPDATE items SET path = '/a/The Lantern (1978) (UK)' WHERE id = 2;
                 UPDATE items SET path = '/a/The Lantern (1979) (US)' WHERE id = 3",
                1,
            ),
            // Also when the next one's own match is settled.
            (
                ["the lantern:0", "the lantern uk:0", "the lantern us:0"],
                "UPDATE items SET path = '/a/The Lantern (US) {tvdb-10}' WHERE id = 3",
                1,
            ),
            (["the lantern:1978", "la lanterne:1978", "die laterne:1978"], "SELECT 1", 2),
        ] {
            let dir = crate::testing::tempdir();
            let db = Db::open(&dir.path().join("pley.db")).await.unwrap();
            lanterns(&db, &keys, &sql.split(';').collect::<Vec<_>>()).await;
            assert_eq!(same_titles(&db, 1).await.unwrap(), [(2, 1), (3, 1)][..expected], "{sql}");
        }
    }

    /// The names of the shows that went into one are read with it once, not
    /// again after each merge: thousands of folders may make one show.
    #[tokio::test]
    async fn the_names_of_merged_shows_are_read_once() {
        let dir = crate::testing::tempdir();
        let db = Db::open(&dir.path().join("pley.db")).await.unwrap();
        // A name that changes as its show goes: read again, it would keep the
        // third apart.
        let change = "CREATE TRIGGER change AFTER INSERT ON item_aliases WHEN new.key = 'show:la lanterne:0'
                      BEGIN UPDATE item_aliases SET key = 'show:the lantern uk:0' WHERE key = new.key; END";
        lanterns(&db, &["the lantern:0", "la lanterne:0", "the lantern us:0"], &[change]).await;
        assert_eq!(same_titles(&db, 1).await.unwrap(), [(2, 1), (3, 1)]);
    }

    /// The merges of a scan are made all or none.
    #[tokio::test]
    async fn a_merge_that_fails_undoes_those_before_it() {
        let dir = crate::testing::tempdir();
        let db = Db::open(&dir.path().join("pley.db")).await.unwrap();
        let fail = "CREATE TRIGGER fail BEFORE DELETE ON items WHEN old.id = 3 BEGIN SELECT RAISE(ABORT, 'no'); END";
        lanterns(&db, &["the lantern:1978", "la lanterne:1978", "die laterne:1978"], &[fail]).await;
        same_titles(&db, 1).await.unwrap_err();
        let left = "SELECT (SELECT COUNT(*) FROM items), (SELECT COUNT(*) FROM item_aliases)";
        let left: (i64, i64) = sqlx::query_as(left).fetch_one(&db.read).await.unwrap();
        assert_eq!(left, (3, 0));
        sqlx::query("DROP TRIGGER fail").execute(&db.write).await.unwrap();
        assert_eq!(same_titles(&db, 1).await.unwrap(), [(2, 1), (3, 1)]);
    }

    /// Shows a scan makes one keep everyone out that either did: a rating by
    /// hand or a label that lets people in was said of one of them.
    #[tokio::test]
    async fn a_merged_show_keeps_the_strictest_limits_of_both() {
        let dir = crate::testing::tempdir();
        let db = Db::open(&dir.path().join("pley.db")).await.unwrap();
        for sql in [
            "INSERT INTO libraries (id, name, kind, paths, created_at) VALUES (1, 'Shows', 'shows', '[]', 0)",
            "INSERT INTO users (id, username, password_hash, created_at, max_age) VALUES (2, 'kid', '', 0, 7)",
            "INSERT INTO user_label_rules (user_id, label, kind) VALUES (2, 'Fine', 'show'), (2, 'Scary', 'hide')",
            "INSERT INTO items (id, library_id, kind, key, title, sort_title, tmdb_id, content_rating, rating_age,
                                metadata_at, added_at, updated_at)
             VALUES (1, 1, 'show', 'a', 'A', 'a', 10, 'TV-MA', 17, 1, 0, 0), (2, 1, 'show', 'b', 'B', 'b', 10, 'TV-Y', 0, 1, 1, 0),
                    (3, 1, 'show', 'c', 'C', 'c', 20, 'TV-Y', 0, 1, 0, 0), (4, 1, 'show', 'd', 'D', 'd', 20, 'TV-MA', 17, 1, 1, 0),
                    (5, 1, 'show', 'e', 'E', 'e', 30, NULL, NULL, 1, 0, 0), (6, 1, 'show', 'f', 'F', 'f', 30, 'TV-Y', 0, 1, 1, 0),
                    (7, 1, 'show', 'g', 'G', 'g', 40, NULL, NULL, NULL, 0, 0), (8, 1, 'show', 'h', 'H', 'h', 40, 'TV-MA', 17, 1, 1, 0),
                    (9, 1, 'show', 'i', 'I', 'i', 50, 'TV-G', 0, 1, 0, 0), (10, 1, 'show', 'j', 'J', 'j', 50, 'TV-MA', 17, 1, 1, 0),
                    (11, 1, 'show', 'k', 'K', 'k', 50, 'TV-14', 14, 1, 2, 0)",
            "INSERT INTO item_overrides (item_id, field, value) VALUES (2, 'content_rating', 'TV-Y'),
                    (3, 'content_rating', 'TV-Y'), (4, 'content_rating', 'TV-MA'), (6, 'content_rating', 'TV-Y'),
                    (8, 'content_rating', 'TV-MA'), (10, 'content_rating', 'TV-MA'), (11, 'content_rating', 'TV-14')",
            "INSERT INTO item_defaults (item_id, field, value) VALUES (3, 'content_rating', 'TV-PG')",
            "INSERT INTO item_labels (item_id, label) VALUES (2, 'Fine'), (2, 'Scary'), (2, 'Ours'), (3, 'Fine'), (4, 'Fine')",
        ] {
            sqlx::query(sql).execute(&db.write).await.unwrap();
        }
        assert_eq!(same_titles(&db, 1).await.unwrap(), [(2, 1), (4, 3), (6, 5), (8, 7), (10, 9), (11, 9)]);
        let rated: Vec<(i64, Option<String>)> = sqlx::query_as(
            "SELECT i.id, o.value FROM items i LEFT JOIN item_overrides o ON o.item_id = i.id AND o.field = 'content_rating'
             ORDER BY i.id",
        )
        .fetch_all(&db.read)
        .await
        .unwrap();
        // (Not fetched yet isn't the same as unrated; of three, the strictest.)
        let adults = Some("TV-MA".to_owned());
        assert_eq!(rated, [(1, None), (3, adults.clone()), (5, None), (7, adults.clone()), (9, adults)]);
        let kept: Vec<(i64, Option<String>)> =
            sqlx::query_as("SELECT item_id, value FROM item_defaults WHERE field = 'content_rating' ORDER BY item_id")
                .fetch_all(&db.read)
                .await
                .unwrap();
        // What the source gave, not an edit before.
        let kept: Vec<(i64, Option<&str>)> = kept.iter().map(|(id, value)| (*id, value.as_deref())).collect();
        assert_eq!(kept, [(3, Some("TV-PG")), (7, None), (9, Some("TV-G"))]);
        let labels: Vec<(i64, String)> =
            sqlx::query_as("SELECT item_id, label FROM item_labels ORDER BY item_id, label")
                .fetch_all(&db.read)
                .await
                .unwrap();
        let labels: Vec<(i64, &str)> = labels.iter().map(|(id, label)| (*id, label.as_str())).collect();
        assert_eq!(labels, [(1, "Ours"), (1, "Scary"), (3, "Fine")]);
    }
}
