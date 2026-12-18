//! Which version (file) of a title plays when none is named.
//!
//! A movie's files are listed tallest first, then in the order they were
//! scanned. An administrator can make one of a movie's versions its default
//! (a director's cut over the theatrical one at the same height): it is then
//! listed first, for everyone, and plays where nothing else decides. Each
//! user's own pick of a version, of a movie or an episode, is remembered
//! too, as their audio and subtitle choices are, and the item's page starts
//! with it; picking the default again forgets it, so that they follow the
//! default from then on.
//!
//! A choice names its file, and the file's edition and height: when the file
//! is replaced (a better copy downloaded under another name), the version of
//! the same edition and height takes its place, else the tallest of the same
//! edition.

use crate::catalog::FileRow;
use crate::db::Db;
use crate::library::parse::edition;
use crate::util::now;

/// A version as a choice remembers it.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Choice {
    pub file_id: i64,
    pub edition: Option<String>,
    pub height: Option<i64>,
}

impl Choice {
    fn of(file: &FileRow, movie: bool) -> Self {
        Choice { file_id: file.id, edition: edition_of(file, movie), height: file.height }
    }

    /// The file of `files` (in their order) that this choice names now.
    pub fn find(&self, files: &[FileRow], movie: bool) -> Option<i64> {
        if let Some(file) = files.iter().find(|f| f.id == self.file_id) {
            return Some(file.id);
        }
        let same_edition = |f: &&FileRow| edition_of(f, movie) == self.edition;
        files
            .iter()
            .filter(same_edition)
            .find(|f| f.height == self.height)
            // An edition of its own is worth keeping at another height; an
            // untagged copy at another height may be any cut.
            .or_else(|| files.iter().filter(same_edition).find(|_| self.edition.is_some()))
            .map(|f| f.id)
    }
}

fn edition_of(file: &FileRow, movie: bool) -> Option<String> {
    edition(std::path::Path::new(&file.path), movie)
}

/// The movie's default version, as the administrator chose it.
pub async fn default_choice(db: &Db, item_id: i64) -> sqlx::Result<Option<Choice>> {
    sqlx::query_as("SELECT file_id, edition, height FROM version_defaults WHERE item_id = ?")
        .bind(item_id)
        .fetch_optional(&db.read)
        .await
}

/// The defaults of those of `ids` that have one.
pub async fn default_choices(db: &Db, ids: &[i64]) -> sqlx::Result<Vec<(i64, Choice)>> {
    let mut out = Vec::new();
    for chunk in ids.chunks(500) {
        let sql = format!(
            "SELECT item_id, file_id, edition, height FROM version_defaults WHERE item_id IN ({})",
            vec!["?"; chunk.len()].join(",")
        );
        let mut query = sqlx::query_as::<_, (i64, i64, Option<String>, Option<i64>)>(sqlx::AssertSqlSafe(sql));
        for id in chunk {
            query = query.bind(id);
        }
        out.extend(
            query
                .fetch_all(&db.read)
                .await?
                .into_iter()
                .map(|(item, file_id, edition, height)| (item, Choice { file_id, edition, height })),
        );
    }
    Ok(out)
}

/// Make `file` the movie's default version, or (`None`) let the tallest be.
pub async fn set_default(db: &Db, item_id: i64, file: Option<&FileRow>) -> sqlx::Result<()> {
    let Some(file) = file else {
        sqlx::query("DELETE FROM version_defaults WHERE item_id = ?").bind(item_id).execute(&db.write).await?;
        return Ok(());
    };
    let choice = Choice::of(file, true);
    sqlx::query(
        "INSERT INTO version_defaults (item_id, file_id, edition, height, updated_at) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT(item_id) DO UPDATE SET file_id = excluded.file_id, edition = excluded.edition,
             height = excluded.height, updated_at = excluded.updated_at",
    )
    .bind(item_id)
    .bind(choice.file_id)
    .bind(&choice.edition)
    .bind(choice.height)
    .bind(now())
    .execute(&db.write)
    .await?;
    Ok(())
}

/// Puts the default version of a movie first among its `files` (tallest
/// first otherwise).
pub fn put_first(files: &mut [FileRow], default: Option<&Choice>) {
    if let Some(id) = default.and_then(|d| d.find(files, true))
        && let Some(at) = files.iter().position(|f| f.id == id)
    {
        files[..=at].rotate_right(1);
    }
}

/// The version `user_id` last picked of the item.
pub async fn picked(db: &Db, user_id: i64, item_id: i64) -> sqlx::Result<Option<Choice>> {
    sqlx::query_as("SELECT file_id, edition, height FROM version_picks WHERE user_id = ? AND item_id = ?")
        .bind(user_id)
        .bind(item_id)
        .fetch_optional(&db.read)
        .await
}

/// Remember that `user_id` picked `file` of the item, whose `files` are in
/// their order. The first of them, the default, is a pick no more: the user
/// follows the default again. So is `None`.
pub async fn pick(
    db: &Db,
    user_id: i64,
    item_id: i64,
    files: &[FileRow],
    file: Option<&FileRow>,
    movie: bool,
) -> sqlx::Result<()> {
    let Some(file) = file.filter(|f| files.first().is_none_or(|first| first.id != f.id)) else {
        sqlx::query("DELETE FROM version_picks WHERE user_id = ? AND item_id = ?")
            .bind(user_id)
            .bind(item_id)
            .execute(&db.write)
            .await?;
        return Ok(());
    };
    let choice = Choice::of(file, movie);
    sqlx::query(
        "INSERT INTO version_picks (user_id, item_id, file_id, edition, height, updated_at) VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(user_id, item_id) DO UPDATE SET file_id = excluded.file_id, edition = excluded.edition,
             height = excluded.height, updated_at = excluded.updated_at",
    )
    .bind(user_id)
    .bind(item_id)
    .bind(choice.file_id)
    .bind(&choice.edition)
    .bind(choice.height)
    .bind(now())
    .execute(&db.write)
    .await?;
    Ok(())
}

/// The file that plays for `user_id` when none is named: their pick, else
/// the first of `files` (the default).
pub async fn playing(db: &Db, user_id: i64, item_id: i64, files: &[FileRow], movie: bool) -> sqlx::Result<Option<i64>> {
    let picked = picked(db, user_id, item_id).await?.and_then(|p| p.find(files, movie));
    Ok(picked.or_else(|| files.first().map(|f| f.id)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(id: i64, path: &str, height: i64) -> FileRow {
        FileRow {
            id,
            item_id: 1,
            library_id: 1,
            path: path.into(),
            size: 0,
            mtime: 0,
            container: None,
            duration_ms: None,
            bitrate: None,
            width: None,
            height: Some(height),
            video_codec: None,
            audio_codec: None,
            media_info: None,
            external_subs: "[]".into(),
            fingerprint: None,
            added_subs: "[]".into(),
        }
    }

    fn cuts() -> Vec<FileRow> {
        vec![
            file(1, "/m/Blade Runner (1982)/Blade Runner (1982) {edition-Final Cut} - 2160p.mkv", 2160),
            file(2, "/m/Blade Runner (1982)/Blade Runner (1982) - 1080p.mkv", 1080),
            file(3, "/m/Blade Runner (1982)/Blade Runner (1982) {edition-Final Cut} - 1080p.mkv", 1080),
            file(4, "/m/Blade Runner (1982)/Blade Runner (1982) {edition-Workprint} - 1080p.mkv", 1080),
        ]
    }

    #[test]
    fn a_choice_finds_its_file_then_its_edition_and_height_then_its_edition() {
        let files = cuts();
        let workprint = Choice::of(&files[3], true);
        assert_eq!(workprint.edition.as_deref(), Some("Workprint"));
        assert_eq!(workprint.find(&files, true), Some(4));
        let replaced = Choice { file_id: 99, ..Choice::of(&files[2], true) };
        assert_eq!(replaced.find(&files, true), Some(3), "the Final Cut at 1080p");
        let upgraded = Choice { file_id: 99, height: Some(720), ..Choice::of(&files[2], true) };
        assert_eq!(upgraded.find(&files, true), Some(1), "the tallest Final Cut");
        let untagged = Choice { file_id: 99, height: Some(720), ..Choice::of(&files[1], true) };
        assert_eq!(untagged.find(&files, true), None, "an untagged copy at another height may be any cut");
        let gone = Choice { file_id: 99, edition: Some("Director's Cut".into()), height: Some(1080) };
        assert_eq!(gone.find(&files, true), None);
    }

    #[test]
    fn the_default_goes_first_and_the_rest_keep_their_order() {
        let mut files = cuts();
        put_first(&mut files, Some(&Choice::of(&cuts()[2], true)));
        assert_eq!(files.iter().map(|f| f.id).collect::<Vec<_>>(), [3, 1, 2, 4]);
        let mut files = cuts();
        put_first(&mut files, None);
        put_first(&mut files, Some(&Choice { file_id: 99, edition: None, height: Some(480) }));
        assert_eq!(files.iter().map(|f| f.id).collect::<Vec<_>>(), [1, 2, 3, 4]);
    }

    #[tokio::test]
    async fn picks_are_remembered_until_the_default_is_picked_again() {
        let dir = crate::testing::tempdir();
        let db = Db::open(&dir.path().join("pley.db")).await.unwrap();
        for sql in [
            "INSERT INTO users (id, username, password_hash, created_at) VALUES (1, 'ann', 'x', 0), (2, 'bo', 'x', 0)",
            "INSERT INTO libraries (id, name, kind, paths, created_at) VALUES (1, 'Movies', 'movies', '[]', 0)",
            "INSERT INTO items (id, library_id, kind, key, title, sort_title, added_at, updated_at)
             VALUES (1, 1, 'movie', 'movie-1', 'Blade Runner', 'Blade Runner', 0, 0)",
        ] {
            sqlx::query(sql).execute(&db.write).await.unwrap();
        }
        let files = cuts();
        assert_eq!(playing(&db, 1, 1, &files, true).await.unwrap(), Some(1));
        pick(&db, 1, 1, &files, Some(&files[3]), true).await.unwrap();
        assert_eq!(playing(&db, 1, 1, &files, true).await.unwrap(), Some(4));
        assert_eq!(playing(&db, 2, 1, &files, true).await.unwrap(), Some(1), "another user's isn't");
        pick(&db, 1, 1, &files, Some(&files[0]), true).await.unwrap();
        assert_eq!(picked(&db, 1, 1).await.unwrap(), None, "the default, picked again, is followed");
    }
}
