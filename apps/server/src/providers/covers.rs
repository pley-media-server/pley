//! Covers of albums and audiobooks: a title's source is asked for the cover
//! as the title is looked up, and again later for one it still misses
//! (`items.cover_due_at`).

use super::is_local;
use crate::db::Db;
use crate::store::Store;
use crate::util::now;

const DAY: i64 = 86_400;

/// Why a title got no cover.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum NoCover {
    /// Its source has none.
    Missing,
    /// It couldn't be downloaded.
    Failed,
}

impl NoCover {
    fn of(err: &anyhow::Error) -> Self {
        let status = err.downcast_ref::<reqwest::Error>().and_then(reqwest::Error::status);
        if status == Some(reqwest::StatusCode::NOT_FOUND) { Self::Missing } else { Self::Failed }
    }

    /// When to ask again (`items.cover_due_at`), for a title in the library
    /// since `added`: a day after a download failed. A cover the source
    /// doesn't have is asked for as titles not found are looked up
    /// ([`crate::metadata::looked_up_again`]), less and less often.
    fn due(self, now: i64, added: i64) -> i64 {
        now + match self {
            Self::Missing => now.saturating_sub(added).clamp(DAY, 30 * DAY),
            Self::Failed => DAY,
        }
    }
}

/// The cover at `url`, where the source has one, as a stored reference.
pub(super) async fn fetch(store: &Store, url: Option<&str>) -> Result<String, NoCover> {
    let url = url.ok_or(NoCover::Missing)?;
    store.remote(url).await.map_err(|err| {
        tracing::debug!("artwork download failed for {url}: {err:#}");
        NoCover::of(&err)
    })
}

/// [`fetch`] for a title being looked up: its new poster, and when to ask
/// again (`items.cover_due_at`). A cover in its files or next to them
/// (`current`) wins: none is fetched.
pub(super) async fn look_up(
    store: &Store,
    in_files: bool,
    current: Option<&str>,
    url: Option<&str>,
    added: i64,
) -> (Option<String>, Option<i64>) {
    if in_files || is_local(current) {
        return (None, None);
    }
    match fetch(store, url).await {
        Ok(poster) => (Some(poster), None),
        Err(why) => (None, Some(why.due(now(), added))),
    }
}

/// A title due to be asked for its cover again.
#[derive(Debug, sqlx::FromRow)]
pub(super) struct Due {
    pub(super) id: i64,
    pub(super) musicbrainz_id: Option<String>,
    added_at: i64,
    metadata_at: i64,
}

/// At most `limit` titles of a library, of `kind` (`album` or `audiobook`),
/// that were found, have no cover and are due to be asked for one. Those with
/// one in their files aren't, nor those with files not read yet, which may
/// have one: a cover from elsewhere would stay in its place.
pub(super) async fn due(db: &Db, library_id: i64, kind: &str, limit: i64) -> sqlx::Result<Vec<Due>> {
    // The same files as `api/items.rs` takes a cover from.
    sqlx::query_as(
        "SELECT id, musicbrainz_id, added_at, metadata_at FROM items
         WHERE library_id = ? AND kind = ? AND metadata_locked = 0 AND metadata_at > 0 AND poster IS NULL
           AND (cover_due_at IS NULL OR cover_due_at <= unixepoch())
           AND NOT EXISTS (
             SELECT 1 FROM media_files f JOIN items t ON t.id = f.item_id
             WHERE t.parent_id = items.id AND f.probed = 0)
           AND NOT EXISTS (
             SELECT 1 FROM (
               SELECT f.media_info FROM media_files f JOIN items t ON t.id = f.item_id
               WHERE t.parent_id = items.id AND f.media_info IS NOT NULL ORDER BY t.disc, t.idx LIMIT 5
             ) WHERE CASE WHEN json_valid(media_info) THEN json_extract(media_info, '$.has_cover_art') END)
         ORDER BY cover_due_at, added_at DESC LIMIT ?",
    )
    .bind(library_id)
    .bind(kind)
    .bind(limit)
    .fetch_all(&db.read)
    .await
}

impl Due {
    /// Saves what came of asking for the cover alone, unless the title got a
    /// cover or was looked up again meanwhile.
    pub(super) async fn save(&self, db: &Db, cover: &Result<String, NoCover>) -> sqlx::Result<()> {
        let now = now();
        let due = cover.as_ref().err().map(|why| why.due(now, self.added_at));
        sqlx::query(
            "UPDATE items SET poster = ?1, cover_due_at = ?2, updated_at = CASE WHEN ?1 IS NULL THEN updated_at ELSE ?3 END
             WHERE id = ?4 AND poster IS NULL AND metadata_at = ?5",
        )
        .bind(cover.as_ref().ok())
        .bind(due)
        .bind(now)
        .bind(self.id)
        .bind(self.metadata_at)
        .execute(&db.write)
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The answer to a picture at an address that answers with `status`.
    async fn refused(status: &'static str) -> anyhow::Error {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", server.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut socket, _) = server.accept().await.unwrap();
            let _ = socket.read(&mut [0; 1024]).await;
            let answer = format!("HTTP/1.1 {status}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
            let _ = socket.write_all(answer.as_bytes()).await;
        });
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        http.get(url).send().await.unwrap().error_for_status().unwrap_err().into()
    }

    #[tokio::test]
    async fn covers_are_asked_for_again_later() {
        assert_eq!(NoCover::of(&refused("404 Not Found").await), NoCover::Missing);
        for status in ["403 Forbidden", "429 Too Many Requests", "503 Service Unavailable"] {
            assert_eq!(NoCover::of(&refused(status).await), NoCover::Failed, "{status}");
        }
        assert_eq!(NoCover::of(&anyhow::anyhow!("not a picture")), NoCover::Failed);

        // However long ago the title came, a download that failed is tried
        // a day later. A cover the source doesn't have waits up to a month.
        let now = 1_800_000_000;
        for (days, missing) in [(0, 1), (1, 1), (9, 9), (400, 30)] {
            let added = now - days * DAY;
            assert_eq!(NoCover::Failed.due(now, added), now + DAY, "{days}");
            assert_eq!(NoCover::Missing.due(now, added), now + missing * DAY, "{days}");
        }
        assert_eq!(NoCover::Missing.due(now, now + 5 * DAY), now + DAY, "added in the future");
    }
}
