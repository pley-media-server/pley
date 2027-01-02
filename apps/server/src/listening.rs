//! The rows of a music library's Recommended tab that come from what someone
//! plays there: Jump Back In, Rediscover, Because You Played and Not Played
//! Yet. Each is of one person's own plays; no one sees another's.
//!
//! The picks change once a day, not with each visit: what's shown in the
//! morning is there to go back to in the evening.

use std::collections::{HashMap, HashSet};

use crate::catalog::{self, ItemRow, ME_CTE, VISIBLE, VISIBLE_ITEMS};
use crate::db::Db;
use crate::rows::ROW_SIZE;

const DAY: i64 = 86_400;
/// How many of the last tracks played Jump Back In is made from.
const RECENT_TRACKS: i64 = 1000;
/// Albums of one artist played a track here and there, from which the artist
/// stands for them: their music was shuffled, no album of it chosen.
const SHUFFLED_ALBUMS: usize = 3;
/// An album is rediscovered when it hasn't been played for this long, and
/// until then it's one to jump back to.
const FORGOTTEN_AFTER: i64 = 90 * DAY;
/// The plays that make an album one someone liked: twice through and at
/// least this many tracks, or this many tracks of a long one.
const LIKED_PLAYS: i64 = 6;
const LIKED_PLAYS_OF_LONG: i64 = 20;
/// Albums Rediscover has, for apps to take turns showing.
const REDISCOVER_SIZE: usize = 10;
/// Because You Played goes by an artist among the most played of these days.
const SEED_DAYS: i64 = 60;
const SEED_ARTISTS: i64 = 3;
/// Artists like the one played, and the albums of each, at most.
const SIMILAR_ARTISTS: usize = 20;
const ALBUMS_EACH: usize = 2;

#[derive(Debug, Default)]
pub struct Rows {
    /// Albums, and artists whose music was shuffled, last played first.
    pub recent: Vec<ItemRow>,
    /// Albums played a lot, then not for months. Their `play_count` is their
    /// tracks' plays together, and `last_played_at` the last of them.
    pub rediscover: Vec<ItemRow>,
    /// An artist's name, and albums by the artists most like them.
    pub because: Option<(String, Vec<ItemRow>)>,
    /// Albums no track of which was ever played.
    pub unplayed: Vec<ItemRow>,
}

/// The rows of `library_id` for `user_id` at `now` (unix seconds).
pub async fn rows(db: &Db, user_id: i64, library_id: i64, now: i64) -> sqlx::Result<Rows> {
    let day = now.div_euclid(DAY);
    let (recent, rediscover, unplayed) = tokio::try_join!(
        recent(db, user_id, library_id, now),
        rediscover(db, user_id, library_id, now),
        unplayed(db, user_id, library_id),
    )?;
    // An album is on the page once: what was just played isn't suggested,
    // nor the same one twice.
    let shown: HashSet<i64> = recent.iter().chain(&rediscover).map(|r| r.id).collect();
    let because = because(db, user_id, library_id, now, &shown).await?;
    let suggested: HashSet<i64> = because.iter().flat_map(|(_, albums)| albums.iter().map(|a| a.id)).collect();
    let mut unplayed: Vec<i64> = unplayed.into_iter().filter(|id| !suggested.contains(id)).collect();
    shuffle_for(&mut unplayed, day);
    unplayed.truncate(ROW_SIZE);
    Ok(Rows { recent, rediscover, because, unplayed: catalog::items_by_ids(db, user_id, &unplayed).await? })
}

/// Where an item falls in the order of `day`: the same all day, another the next.
fn place(id: i64, day: i64) -> u64 {
    // SplitMix64's finalizer: ids and days next to each other land far apart.
    let mut x = (id as u64).wrapping_add((day as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn shuffle_for(ids: &mut [i64], day: i64) {
    ids.sort_by_key(|id| (place(*id, day), *id));
}

/// A track played, newest first: its album, the tracks that has, its artist.
#[derive(Debug, Clone, Copy, sqlx::FromRow)]
struct Played {
    album_id: i64,
    album_tracks: i64,
    artist_id: Option<i64>,
}

async fn recent(db: &Db, user_id: i64, library_id: i64, now: i64) -> sqlx::Result<Vec<ItemRow>> {
    let played: Vec<Played> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{ME_CTE} SELECT p.id AS album_id, COALESCE(p.leaf_count, 0) AS album_tracks, i.grandparent_id AS artist_id
         FROM user_item_state s CROSS JOIN {VISIBLE_ITEMS}
         WHERE s.user_id = (SELECT uid FROM me) AND s.last_played_at >= ? AND i.id = s.item_id
           AND i.kind = 'track' AND i.library_id = ? AND p.id IS NOT NULL AND {VISIBLE}
         ORDER BY s.last_played_at DESC, i.id DESC LIMIT ?"
    )))
    .bind(user_id)
    .bind(now - FORGOTTEN_AFTER)
    .bind(library_id)
    .bind(RECENT_TRACKS)
    .fetch_all(&db.read)
    .await?;
    let mut ids = jump_back(&played);
    ids.truncate(ROW_SIZE);
    catalog::items_by_ids(db, user_id, &ids).await
}

/// What to jump back to, from the tracks played, newest first. An album is
/// there once two of its tracks were played (or its only one); an artist,
/// for three or more albums played a track each. Then the albums of the
/// odd track, so that a mix's fifty don't push out what was chosen.
fn jump_back(played: &[Played]) -> Vec<i64> {
    let mut tracks: HashMap<i64, i64> = HashMap::new();
    for p in played {
        *tracks.entry(p.album_id).or_default() += 1;
    }
    let chosen = |p: &Played| tracks[&p.album_id] >= p.album_tracks.clamp(1, 2);
    let mut odd_albums: HashMap<i64, HashSet<i64>> = HashMap::new();
    for p in played.iter().filter(|p| !chosen(p)) {
        if let Some(artist) = p.artist_id {
            odd_albums.entry(artist).or_default().insert(p.album_id);
        }
    }
    let shuffled =
        |p: &Played| p.artist_id.filter(|a| odd_albums.get(a).is_some_and(|albums| albums.len() >= SHUFFLED_ALBUMS));
    let (mut first, mut rest) = (Vec::new(), Vec::new());
    let mut seen = HashSet::new();
    for p in played {
        let (id, list) = if chosen(p) {
            (p.album_id, &mut first)
        } else if let Some(artist) = shuffled(p) {
            (artist, &mut first)
        } else {
            (p.album_id, &mut rest)
        };
        if seen.insert(id) {
            list.push(id);
        }
    }
    first.extend(rest);
    first
}

async fn rediscover(db: &Db, user_id: i64, library_id: i64, now: i64) -> sqlx::Result<Vec<ItemRow>> {
    let found: Vec<(i64, i64, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{ME_CTE} SELECT p.id, SUM(s.play_count) AS plays, MAX(s.last_played_at) AS last
         FROM user_item_state s CROSS JOIN {VISIBLE_ITEMS}
         WHERE s.user_id = (SELECT uid FROM me) AND s.last_played_at IS NOT NULL AND i.id = s.item_id
           AND i.kind = 'track' AND i.library_id = ? AND p.id IS NOT NULL
         GROUP BY p.id
         HAVING last < ? AND (plays >= ? OR plays >= MAX(?, 2 * COALESCE(p.leaf_count, 0))) AND MAX({VISIBLE})"
    )))
    .bind(user_id)
    .bind(library_id)
    .bind(now - FORGOTTEN_AFTER)
    .bind(LIKED_PLAYS_OF_LONG)
    .bind(LIKED_PLAYS)
    .fetch_all(&db.read)
    .await?;
    let plays: HashMap<i64, (i64, i64)> = found.into_iter().map(|(id, plays, last)| (id, (plays, last))).collect();
    let mut ids: Vec<i64> = plays.keys().copied().collect();
    shuffle_for(&mut ids, now.div_euclid(DAY));
    ids.truncate(REDISCOVER_SIZE);
    let mut albums = catalog::items_by_ids(db, user_id, &ids).await?;
    for album in &mut albums {
        let (count, last) = plays[&album.id];
        album.play_count = count;
        album.last_played_at = Some(last);
    }
    Ok(albums)
}

/// `shown` has the albums already on the page.
async fn because(
    db: &Db,
    user_id: i64,
    library_id: i64,
    now: i64,
    shown: &HashSet<i64>,
) -> sqlx::Result<Option<(String, Vec<ItemRow>)>> {
    let day = now.div_euclid(DAY);
    let seeds: Vec<(i64, String)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{ME_CTE} SELECT gp.id, gp.title FROM play_history h CROSS JOIN {VISIBLE_ITEMS}
         WHERE h.user_id = (SELECT uid FROM me) AND h.viewed_at >= ? AND i.id = h.item_id
           AND i.kind = 'track' AND i.library_id = ? AND gp.id IS NOT NULL AND {VISIBLE}
         GROUP BY gp.id ORDER BY COUNT(*) DESC, gp.id LIMIT ?"
    )))
    .bind(user_id)
    .bind(now - SEED_DAYS * DAY)
    .bind(library_id)
    .bind(SEED_ARTISTS)
    .fetch_all(&db.read)
    .await?;
    if seeds.is_empty() {
        return Ok(None);
    }
    let genres = artist_genres(db, library_id).await?;
    let mut by_artist = albums_left(db, user_id, library_id, shown).await?;
    by_artist.values_mut().for_each(|albums| shuffle_for(albums, day));
    // Each of them has its day; one with nothing to suggest gives its day up.
    for turn in 0..seeds.len() {
        let (seed, name) = &seeds[(day as usize).wrapping_add(turn) % seeds.len()];
        // Of those with an album to suggest: the most alike are often the
        // ones just played, and would leave the row without any.
        let mut similar = similar_artists(*seed, &genres);
        similar.retain(|(artist, _)| by_artist.contains_key(artist));
        let similar = most_alike(similar, day);
        // An album of each artist, the most alike first, then a second.
        let mut ids: Vec<i64> = (0..ALBUMS_EACH)
            .flat_map(|n| similar.iter().map(move |artist| (artist, n)))
            .filter_map(|(artist, n)| by_artist.get(artist)?.get(n).copied())
            .collect();
        ids.truncate(ROW_SIZE);
        if !ids.is_empty() {
            return Ok(Some((name.clone(), catalog::items_by_ids(db, user_id, &ids).await?)));
        }
    }
    Ok(None)
}

/// The albums of each artist of a library that `user_id` can see, without those of `shown`.
async fn albums_left(
    db: &Db,
    user_id: i64,
    library_id: i64,
    shown: &HashSet<i64>,
) -> sqlx::Result<HashMap<i64, Vec<i64>>> {
    let albums: Vec<(i64, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{ME_CTE} SELECT i.parent_id, i.id FROM {VISIBLE_ITEMS}
         WHERE i.library_id = ? AND i.kind = 'album' AND i.parent_id IS NOT NULL AND {VISIBLE}"
    )))
    .bind(user_id)
    .bind(library_id)
    .fetch_all(&db.read)
    .await?;
    let mut by_artist: HashMap<i64, Vec<i64>> = HashMap::new();
    for (artist, album) in albums.into_iter().filter(|(_, album)| !shown.contains(album)) {
        by_artist.entry(artist).or_default().push(album);
    }
    Ok(by_artist)
}

/// The genres of each artist of a library, in lower case: theirs and their albums'.
async fn artist_genres(db: &Db, library_id: i64) -> sqlx::Result<HashMap<i64, HashSet<String>>> {
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT CASE WHEN i.kind = 'album' THEN i.parent_id ELSE i.id END, g.genre
         FROM item_genres g JOIN items i ON i.id = g.item_id
         WHERE g.library_id = ? AND g.kind IN ('artist', 'album')",
    )
    .bind(library_id)
    .fetch_all(&db.read)
    .await?;
    let mut genres: HashMap<i64, HashSet<String>> = HashMap::new();
    for (artist, genre) in rows {
        genres.entry(artist).or_default().insert(genre.to_lowercase());
    }
    Ok(genres)
}

/// The artists like `seed`, with how alike (0 to 1): the share of their
/// genres they have in common. Without one in common they aren't alike.
fn similar_artists(seed: i64, genres: &HashMap<i64, HashSet<String>>) -> Vec<(i64, f64)> {
    let Some(ours) = genres.get(&seed) else { return Vec::new() };
    genres
        .iter()
        .filter(|(id, _)| **id != seed)
        .filter_map(|(&id, theirs)| {
            let shared = ours.intersection(theirs).count();
            (shared > 0).then(|| (id, shared as f64 / ours.union(theirs).count() as f64))
        })
        .collect()
}

/// The artists most alike, best first. Going by genres, many are as alike as
/// each other: those take turns by the day.
fn most_alike(mut artists: Vec<(i64, f64)>, day: i64) -> Vec<i64> {
    artists.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| place(a.0, day).cmp(&place(b.0, day))));
    artists.into_iter().take(SIMILAR_ARTISTS).map(|(id, _)| id).collect()
}

/// The albums with no track played, or started.
async fn unplayed(db: &Db, user_id: i64, library_id: i64) -> sqlx::Result<Vec<i64>> {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "{ME_CTE} SELECT i.id FROM {VISIBLE_ITEMS}
         WHERE i.library_id = ? AND i.kind = 'album' AND i.leaf_count > 0 AND {VISIBLE}
           AND i.id NOT IN (SELECT t.parent_id FROM user_item_state s JOIN items t ON t.id = s.item_id
                            WHERE s.user_id = (SELECT uid FROM me) AND t.kind = 'track' AND t.parent_id IS NOT NULL
                              AND (s.play_count > 0 OR s.watched = 1 OR s.last_played_at IS NOT NULL))"
    )))
    .bind(user_id)
    .bind(library_id)
    .fetch_all(&db.read)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn played(list: &[(i64, i64, i64)]) -> Vec<Played> {
        list.iter()
            .map(|&(album_id, album_tracks, artist)| Played { album_id, album_tracks, artist_id: Some(artist) })
            .collect()
    }

    #[test]
    fn albums_chosen_come_before_the_odd_track() {
        // A mix's tracks (albums 1 and 2), then an album, then a single.
        let list = played(&[(1, 10, 101), (2, 10, 102), (3, 10, 103), (3, 10, 103), (4, 1, 104)]);
        assert_eq!(jump_back(&list), [3, 4, 1, 2]);
    }

    #[test]
    fn an_artist_shuffled_stands_for_their_albums() {
        let list = played(&[(1, 10, 9), (2, 10, 9), (3, 10, 9), (4, 10, 9), (4, 10, 9), (5, 10, 8)]);
        assert_eq!(jump_back(&list), [9, 4, 5], "the album played by itself stays");
    }

    #[test]
    fn artists_are_alike_by_the_genres_they_share() {
        let genres = [(1, vec!["house", "disco"]), (2, vec!["house"]), (3, vec!["house", "disco"]), (4, vec!["jazz"])]
            .into_iter()
            .map(|(id, g)| (id, g.into_iter().map(str::to_owned).collect()))
            .collect();
        assert_eq!(most_alike(similar_artists(1, &genres), 20_000), [3, 2]);
        assert_eq!(similar_artists(9, &genres), [], "no genres, no one like them");
    }

    #[test]
    fn artists_as_alike_take_turns_behind_the_most_alike() {
        let artists: Vec<(i64, f64)> = (1..=200).map(|id| (id, if id == 150 { 1.0 } else { 0.5 })).collect();
        let (today, tomorrow) = (most_alike(artists.clone(), 20_000), most_alike(artists, 20_001));
        assert_eq!((today.len(), today[0], tomorrow[0]), (SIMILAR_ARTISTS, 150, 150));
        assert_ne!(today, tomorrow);
    }

    #[test]
    fn a_days_order_holds_for_the_day() {
        let order = |day| {
            let mut ids: Vec<i64> = (1..=40).collect();
            shuffle_for(&mut ids, day);
            ids
        };
        assert_eq!(order(20_000), order(20_000));
        assert_ne!(order(20_000), order(20_001));
        assert_ne!(order(20_000), (1..=40).collect::<Vec<_>>());
    }
}
