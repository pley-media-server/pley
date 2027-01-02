//! Title logos: a movie's or show's title drawn as a picture, which apps show
//! in place of the plain title on its page and in Home's hero.
//!
//! A logo is picked when the title's metadata is fetched (TMDB's `logos`,
//! else another source's), after the item's NFO file and hand edits are
//! written: one only ever stands for the title the item shows, so a logo in
//! another language, or for a title edited by hand, is not taken, and the
//! plain title is shown instead. A logo chosen by hand and a local file
//! (`clearlogo.png`, Kodi's name) always win. Logos are stored as other
//! artwork is ([`crate::store`]) and measured ([`measure`]) so that apps
//! make room for one before it loads.

use std::path::Path;

use crate::db::Db;
use crate::metadata::same_language;
use crate::store::{self, Store};
use crate::util::{normalize_key, now};

/// Logos read for their measure at a time.
const MEASURED: i64 = 500;

/// A logo a metadata source has for a title.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    /// Where the PNG is downloaded from (never an SVG: see [`tmdb_url`]).
    pub url: String,
    /// The language of its words (ISO 639-1), `None` for a logo without any.
    pub language: Option<String>,
    /// The country its words are written for (ISO 3166-1 alpha-2), when the
    /// source tells regional variants apart: TheTVDB's Traditional Chinese
    /// (`TW`) and Brazilian Portuguese (`BR`).
    pub region: Option<String>,
    pub width: i64,
    pub votes: f64,
    /// Drawn as a vector picture at the source (TMDB's SVGs, served as PNGs):
    /// sharp, but sometimes rendered at a small size, so a PNG of the same
    /// width is preferred.
    pub vector: bool,
}

/// What a metadata source says of a title, for its logo to be picked.
#[derive(Debug, Clone, Default)]
pub struct Offer {
    /// Whether `logos` is every logo there is to pick from: not when a
    /// source asked didn't answer, nor from a source without logos (TVmaze).
    /// Only a complete offer with none that fits removes a logo.
    pub complete: bool,
    /// The language the title is shown in, with its region (`zh-TW`): the
    /// metadata language, or the title's original one where that is kept.
    pub language: String,
    /// The title in that language, as the source gives it.
    pub title: String,
    /// The title in its original language, when it differs.
    pub original_title: Option<String>,
    /// The original language (ISO 639-1).
    pub original_language: Option<String>,
    pub logos: Vec<Candidate>,
}

/// The address of a TMDB logo as a PNG. TMDB keeps some logos as SVGs and
/// serves every one as a PNG too (the same path, `.png`), at any size: Pley
/// never fetches, stores or serves an SVG.
pub fn tmdb_url(images: &str, file_path: &str) -> String {
    let path = match file_path.strip_suffix(".svg") {
        Some(stem) => format!("{stem}.png"),
        None => file_path.to_owned(),
    };
    format!("{images}/original{path}")
}

/// Whether the offer's title is `shown`, the title the item shows: a logo
/// stands for no other (an NFO file's or a hand-edited one).
pub fn stands_for(offer: &Offer, shown: &str) -> bool {
    let shown = normalize_key(shown);
    !shown.is_empty() && shown == normalize_key(&offer.title)
}

/// The logos that could show for a title that shows `shown`, best first:
/// those in the offer's language (of its region first, then of none, then of
/// another), then those without words, then those in the original language
/// when the title shown is the original title. None when `shown` isn't the
/// source's title ([`stands_for`]): a logo would show another.
pub fn ranked<'a>(offer: &'a Offer, shown: &str) -> Vec<&'a Candidate> {
    if !stands_for(offer, shown) {
        return Vec::new();
    }
    let region = offer.language.split(['-', '_']).nth(1).filter(|r| !r.is_empty());
    let shown = normalize_key(shown);
    let original_shown = offer.original_title.as_deref().is_none_or(|o| normalize_key(o) == shown);
    let rank = |c: &Candidate| match c.language.as_deref() {
        Some(l) if same_language(l, &offer.language) => match (region, c.region.as_deref()) {
            (Some(wanted), Some(r)) if r.eq_ignore_ascii_case(wanted) => Some((0, 0)),
            (None, None) => Some((0, 0)),
            (None, _) | (_, None) => Some((0, 1)),
            _ => Some((0, 2)),
        },
        None => Some((1, 0)),
        Some(l) if original_shown && offer.original_language.as_deref().is_some_and(|o| same_language(o, l)) => {
            Some((2, 0))
        }
        _ => None,
    };
    let mut ranked: Vec<_> = offer.logos.iter().filter_map(|c| Some((rank(c)?, c))).collect();
    ranked.sort_by(|(ra, a), (rb, b)| {
        ra.cmp(rb).then(a.vector.cmp(&b.vector)).then(b.width.cmp(&a.width)).then(b.votes.total_cmp(&a.votes))
    });
    ranked.into_iter().map(|(_, c)| c).collect()
}

/// The logo to show for a title that shows `shown`: [`ranked`]'s first.
pub fn pick<'a>(offer: &'a Offer, shown: &str) -> Option<&'a Candidate> {
    ranked(offer, shown).into_iter().next()
}

/// Whether a logo in `language` could still be shown for the offer's title
/// though the source wasn't asked for logos in it: the original language,
/// when the title shown is the original title.
pub fn wants_original(offer: &Offer, asked: &[&str]) -> Option<String> {
    let language = offer.original_language.as_deref()?;
    let original_shown =
        offer.original_title.as_deref().is_none_or(|o| normalize_key(o) == normalize_key(&offer.title));
    (original_shown && !asked.iter().any(|a| same_language(a, language))).then(|| language.to_owned())
}

/// Write the logo `offer` gives movie or show `item_id`, once its NFO file
/// and hand edits are written. A logo chosen by hand, or a local file, is
/// kept. The best one that downloads is taken; when none does, the one
/// there was stays until the next refresh. A title shown that isn't the
/// source's, or a complete offer with none for it, removes an old logo,
/// which stood for another title or language; an incomplete one (a source
/// didn't answer) leaves it, and leaves it to be looked for again. A title,
/// or a logo, that changed during the download stays as it is now.
pub async fn settle(db: &Db, store: &Store, item_id: i64, offer: &Offer) -> anyhow::Result<()> {
    let row: Option<(String, Option<String>, bool)> = sqlx::query_as(
        "SELECT title, logo, EXISTS (SELECT 1 FROM item_overrides o WHERE o.item_id = items.id AND o.field = 'logo')
         FROM items WHERE id = ? AND kind IN ('movie', 'show')",
    )
    .bind(item_id)
    .fetch_optional(&db.read)
    .await?;
    let Some((shown, current, by_hand)) = row else { return Ok(()) };
    let logo = if by_hand || current.as_deref().is_some_and(is_local) {
        current.clone()
    } else if !stands_for(offer, &shown) {
        None
    } else {
        let ranked = ranked(offer, &shown);
        if ranked.is_empty() && !offer.complete {
            return Ok(());
        }
        let mut found = None;
        for candidate in &ranked {
            match store.remote(&candidate.url).await {
                Ok(blob) => {
                    found = Some(blob);
                    break;
                }
                Err(err) => tracing::debug!("logo download failed for {}: {err:#}", candidate.url),
            }
        }
        // None downloads: the one there was stays, and is looked for again
        // at the next refresh rather than at every scan.
        if found.is_none() && !ranked.is_empty() { current.clone() } else { found }
    };
    let at = now();
    // `updated_at` is the version in the item's picture addresses: it moves
    // only when the logo does. Only while the item is still what was read:
    // an edit, a logo chosen by hand or a scan meanwhile wins.
    sqlx::query(
        "UPDATE items SET updated_at = CASE WHEN logo IS NOT ?1 THEN ?2 ELSE updated_at END, logo = ?1, logo_at = ?2
         WHERE id = ?3 AND title = ?4 AND logo IS ?5
           AND ?6 = EXISTS (SELECT 1 FROM item_overrides o WHERE o.item_id = items.id AND o.field = 'logo')",
    )
    .bind(&logo)
    .bind(at)
    .bind(item_id)
    .bind(&shown)
    .bind(&current)
    .bind(by_hand)
    .execute(&db.write)
    .await?;
    measure(db, store, Some(item_id)).await;
    Ok(())
}

/// Title logos are turned off: none is downloaded for `item_id`, and it is
/// looked for once they are on again. The one there is stays until then,
/// unless the title it stood for changed.
pub async fn put_off(db: &Db, store: &Store, item_id: i64, mut offer: Offer) -> anyhow::Result<()> {
    offer.logos.clear();
    offer.complete = false;
    settle(db, store, item_id, &offer).await?;
    sqlx::query("UPDATE items SET logo_at = NULL WHERE id = ?").bind(item_id).execute(&db.write).await?;
    Ok(())
}

/// A logo from a file of the library (`clearlogo.png`), not a stored one.
fn is_local(logo: &str) -> bool {
    !store::is_blob(logo) && Path::new(logo).exists()
}

/// A movie or show whose logo is picked from its sources' (see [`settle`]).
#[derive(Debug)]
pub struct Automatic {
    pub kind: String,
    /// The title it shows.
    pub title: String,
    pub tmdb_id: Option<i64>,
    pub tvdb_id: Option<i64>,
    /// Whether it has a logo already, found online.
    pub has_logo: bool,
}

/// Movie or show `item_id`, unless its logo was chosen by hand or is a local
/// file: then no source is asked for one.
pub async fn automatic(db: &Db, item_id: i64) -> sqlx::Result<Option<Automatic>> {
    #[allow(clippy::type_complexity)]
    let row: Option<(String, String, Option<i64>, Option<i64>, Option<String>, bool)> = sqlx::query_as(
        "SELECT kind, title, tmdb_id, tvdb_id, logo,
                EXISTS (SELECT 1 FROM item_overrides o WHERE o.item_id = items.id AND o.field = 'logo')
         FROM items WHERE id = ? AND kind IN ('movie', 'show')",
    )
    .bind(item_id)
    .fetch_optional(&db.read)
    .await?;
    Ok(row.filter(|(.., logo, by_hand)| !by_hand && !logo.as_deref().is_some_and(is_local)).map(
        |(kind, title, tmdb_id, tvdb_id, logo, _)| Automatic {
            kind,
            title,
            tmdb_id,
            tvdb_id,
            has_logo: logo.is_some(),
        },
    ))
}

/// Measure logos not measured yet (all of them, or item `only`'s): a new
/// logo has no aspect until it is (the `items_logo_changed` trigger clears
/// it), however it was written. A logo that can't be read is measured as 0,
/// "unknown", so that it isn't read again until it changes.
pub async fn measure(db: &Db, store: &Store, only: Option<i64>) {
    // [`MEASURED`] at a time, until none is left (or none of a batch could
    // be written, which the next call tries again).
    loop {
        let rows: Vec<(i64, String)> = match sqlx::query_as(
            "SELECT id, logo FROM items WHERE logo IS NOT NULL AND logo_aspect IS NULL AND (?1 IS NULL OR id = ?1)
             LIMIT ?2",
        )
        .bind(only)
        .bind(MEASURED)
        .fetch_all(&db.read)
        .await
        {
            Ok(rows) => rows,
            Err(err) => {
                tracing::warn!("measuring title logos failed: {err}");
                return;
            }
        };
        let last = (rows.len() as i64) < MEASURED;
        let mut measured = 0;
        for (id, logo) in rows {
            let path = if store::is_blob(&logo) { store.path(&logo) } else { Some(Path::new(&logo).to_path_buf()) };
            let aspect = match path {
                Some(path) => tokio::task::spawn_blocking(move || aspect_of(&path)).await.ok().flatten(),
                None => None,
            };
            // Only while it is still the same logo.
            let written = sqlx::query("UPDATE items SET logo_aspect = ? WHERE id = ? AND logo = ?")
                .bind(aspect.unwrap_or(0.0))
                .bind(id)
                .bind(&logo)
                .execute(&db.write)
                .await;
            if written.is_ok_and(|r| r.rows_affected() > 0) {
                measured += 1;
            }
        }
        if last || measured == 0 {
            return;
        }
    }
}

/// Width over height, read from the picture's header alone.
fn aspect_of(path: &Path) -> Option<f64> {
    let (w, h) = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.into_dimensions().ok()?;
    (w > 0 && h > 0).then(|| f64::from(w) / f64::from(h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn logo(url: &str, language: Option<&str>, width: i64) -> Candidate {
        Candidate {
            url: url.into(),
            language: language.map(Into::into),
            region: None,
            width,
            votes: 0.0,
            vector: false,
        }
    }

    fn offer(title: &str, original: Option<&str>, original_language: &str, logos: Vec<Candidate>) -> Offer {
        Offer {
            complete: true,
            language: "en".into(),
            title: title.into(),
            original_title: original.map(Into::into),
            original_language: Some(original_language.into()),
            logos,
        }
    }

    /// The logo picked for `offer` when its title is shown in `language`.
    fn pick(offer: &Offer, language: &str, shown: &str) -> Option<Candidate> {
        super::pick(&Offer { language: language.into(), ..offer.clone() }, shown).cloned()
    }

    #[test]
    fn a_logo_in_the_metadata_language_comes_first_then_one_without_words() {
        let o = offer("Inception", None, "en", vec![logo("none", None, 900), logo("fr", Some("fr"), 400)]);
        assert_eq!(pick(&o, "fr", "Inception").unwrap().url, "fr");
        let o = offer("Inception", None, "en", vec![logo("none", None, 900), logo("de", Some("de"), 400)]);
        assert_eq!(pick(&o, "fr", "Inception").unwrap().url, "none");
    }

    #[test]
    fn the_original_languages_logo_only_when_the_original_title_is_shown() {
        // A French library shows "Le Parrain": an English logo would say "The Godfather".
        let o = offer("Le Parrain", Some("The Godfather"), "en", vec![logo("en", Some("en"), 900)]);
        assert_eq!(pick(&o, "fr", "Le Parrain"), None);
        // "Inception" is "Inception" in French too.
        let o = offer("Inception", None, "en", vec![logo("en", Some("en"), 900)]);
        assert_eq!(pick(&o, "fr", "Inception").unwrap().url, "en");
        // Not English unless it is the original language.
        let o = offer("Akira", None, "ja", vec![logo("en", Some("en"), 900), logo("ja", Some("ja"), 300)]);
        assert_eq!(pick(&o, "fr", "Akira").unwrap().url, "ja");
    }

    #[test]
    fn no_logo_for_a_title_edited_by_hand_or_by_an_nfo_file() {
        let o = offer("Alien", None, "en", vec![logo("en", Some("en"), 900)]);
        assert_eq!(pick(&o, "en", "Alien: Director's Cut"), None);
        // Case and punctuation don't make another title.
        assert!(pick(&o, "en", "ALIEN").is_some());
    }

    #[test]
    fn a_png_beats_a_vector_then_the_widest_then_the_best_liked() {
        let mut vector = logo("svg", Some("en"), 2000);
        vector.vector = true;
        let mut liked = logo("liked", Some("en"), 800);
        liked.votes = 5.0;
        let o = offer(
            "Dune",
            None,
            "en",
            vec![vector, logo("narrow", Some("en"), 400), logo("wide", Some("en"), 800), liked],
        );
        assert_eq!(pick(&o, "en", "Dune").unwrap().url, "liked");
    }

    #[test]
    fn a_logo_of_the_languages_region_comes_first() {
        let regional = |url: &str, region: Option<&str>| Candidate {
            region: region.map(Into::into),
            ..logo(url, Some("zh"), 400)
        };
        let logos = vec![regional("tw", Some("TW")), regional("zh", None), logo("none", None, 900)];
        let o = offer("Lost", None, "en", logos);
        assert_eq!(pick(&o, "zh-TW", "Lost").unwrap().url, "tw");
        assert_eq!(pick(&o, "zh-CN", "Lost").unwrap().url, "zh");
        assert_eq!(pick(&o, "zh", "Lost").unwrap().url, "zh");
        // Another region's still comes before one without words.
        let o = offer("Lost", None, "en", vec![regional("tw", Some("TW")), logo("none", None, 900)]);
        assert_eq!(pick(&o, "zh-CN", "Lost").unwrap().url, "tw");
    }

    #[test]
    fn norwegian_and_chinese_logos_are_found_under_each_of_their_codes() {
        let o = offer("Trollhunter", None, "no", vec![logo("none", None, 900), logo("no", Some("no"), 400)]);
        assert_eq!(pick(&o, "nb-NO", "Trollhunter").unwrap().url, "no");
        let o = offer("Drunken Master", None, "cn", vec![logo("zh", Some("zh"), 400)]);
        assert_eq!(pick(&o, "fr", "Drunken Master").unwrap().url, "zh");
        assert_eq!(wants_original(&o, &["zh", "en"]), None);
    }

    #[test]
    fn tmdb_svgs_are_fetched_as_pngs() {
        assert_eq!(tmdb_url("https://i", "/a.svg"), "https://i/original/a.png");
        assert_eq!(tmdb_url("https://i", "/a.png"), "https://i/original/a.png");
    }

    #[test]
    fn the_original_language_is_asked_for_only_when_it_could_be_shown() {
        let o = offer("Akira", None, "ja", vec![]);
        assert_eq!(wants_original(&o, &["fr", "en"]).as_deref(), Some("ja"));
        assert_eq!(wants_original(&o, &["ja", "en"]), None);
        let o = offer("Le Parrain", Some("Il padrino"), "it", vec![]);
        assert_eq!(wants_original(&o, &["fr", "en"]), None);
    }

    /// A store with movie 1, "Alien", whose logo is `logo`, looked for at
    /// time 1, and the pictures at `downloads` stored as if downloaded
    /// before (any other address is never downloaded in a test).
    async fn alien(logo: Option<&str>, downloads: &[&str]) -> (Db, Store) {
        let dir = crate::testing::tempdir();
        let db = Db::open(&dir.path().join("pley.db")).await.unwrap();
        let store = Store::new(db.clone(), &dir.path().join("m"), &dir.path().join("media"), &dir.path().join("c"));
        sqlx::query(
            "INSERT INTO libraries (id, name, kind, paths, created_at) VALUES (1, 'Movies', 'movies', '[]', 0)",
        )
        .execute(&db.write)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO items (id, library_id, kind, key, title, sort_title, logo, logo_at, added_at, updated_at)
             VALUES (1, 1, 'movie', 'm', 'Alien', 'alien', ?, 1, 0, 0)",
        )
        .bind(logo)
        .execute(&db.write)
        .await
        .unwrap();
        for (i, url) in downloads.iter().enumerate() {
            let blob = store.put(format!("\u{89}PNG {i}").as_bytes(), "png").await.unwrap();
            sqlx::query("INSERT INTO remote_images (url, blob, fetched_at) VALUES (?, ?, 0)")
                .bind(url)
                .bind(blob)
                .execute(&db.write)
                .await
                .unwrap();
        }
        (db, store)
    }

    async fn logo_of(db: &Db) -> (Option<String>, Option<i64>) {
        sqlx::query_as("SELECT logo, logo_at FROM items WHERE id = 1").fetch_one(&db.read).await.unwrap()
    }

    async fn known(db: &Db, url: &str) -> String {
        sqlx::query_scalar("SELECT blob FROM remote_images WHERE url = ?").bind(url).fetch_one(&db.read).await.unwrap()
    }

    const GONE: &str = "https://example.invalid/gone.png";
    const THERE: &str = "https://example.invalid/there.png";

    #[tokio::test]
    async fn an_incomplete_answer_with_no_logo_that_fits_leaves_the_one_there_is() {
        let (db, store) = alien(Some("blob:old.png"), &[]).await;
        let mut o = offer("Alien", None, "en", vec![logo(GONE, Some("de"), 900)]);
        o.complete = false;
        settle(&db, &store, 1, &o).await.unwrap();
        assert_eq!(logo_of(&db).await, (Some("blob:old.png".into()), Some(1)), "kept, to be looked for again");

        // A complete one removes it.
        o.complete = true;
        settle(&db, &store, 1, &o).await.unwrap();
        let (logo, at) = logo_of(&db).await;
        assert_eq!(logo, None);
        assert!(at.unwrap() > 1);
    }

    #[tokio::test]
    async fn a_title_shown_that_isnt_the_sources_has_no_logo_whatever_the_answer() {
        let (db, store) = alien(Some("blob:old.png"), &[THERE]).await;
        let mut o = offer("Alien: Romulus", None, "en", vec![logo(THERE, Some("en"), 900)]);
        o.complete = false;
        settle(&db, &store, 1, &o).await.unwrap();
        assert_eq!(logo_of(&db).await.0, None);
    }

    #[tokio::test]
    async fn the_next_best_logo_is_taken_when_the_best_doesnt_download() {
        let (db, store) = alien(Some("blob:old.png"), &[THERE]).await;
        let o = offer("Alien", None, "en", vec![logo(GONE, Some("en"), 900), logo(THERE, Some("en"), 400)]);
        settle(&db, &store, 1, &o).await.unwrap();
        assert_eq!(logo_of(&db).await.0, Some(known(&db, THERE).await));

        // None downloads: the one there is stays, not looked for at every scan.
        let o = offer("Alien", None, "en", vec![logo(GONE, Some("en"), 900)]);
        settle(&db, &store, 1, &o).await.unwrap();
        let (logo, at) = logo_of(&db).await;
        assert_eq!(logo, Some(known(&db, THERE).await));
        assert!(at.unwrap() > 1);
    }

    /// Settles `offer` while `edit` is written, after the title was read and
    /// before its logo is: as during a download that takes a while.
    async fn settle_during(db: &Db, store: &Store, offer: &Offer, edit: &str) {
        // The one connection that writes, held: what `settle` found waits.
        let mut writer = db.write.acquire().await.unwrap();
        let mut settling = Box::pin(settle(db, store, 1, offer));
        let waiting = tokio::time::timeout(std::time::Duration::from_millis(500), &mut settling).await;
        assert!(waiting.is_err(), "its logo is yet to be written");
        sqlx::raw_sql(sqlx::AssertSqlSafe(edit.to_owned())).execute(&mut *writer).await.unwrap();
        drop(writer);
        settling.await.unwrap();
    }

    #[tokio::test]
    async fn an_edit_made_while_a_logo_downloads_wins_over_it() {
        // Another logo chosen by hand.
        let (db, store) = alien(Some("blob:old.png"), &[THERE]).await;
        let o = offer("Alien", None, "en", vec![logo(THERE, Some("en"), 900)]);
        let chosen = "INSERT INTO item_overrides (item_id, field, value) VALUES (1, 'logo', 'blob:mine.png');
                      UPDATE items SET logo = 'blob:mine.png' WHERE id = 1";
        settle_during(&db, &store, &o, chosen).await;
        assert_eq!(logo_of(&db).await.0.as_deref(), Some("blob:mine.png"));

        // Another title, which the logo doesn't stand for.
        let (db, store) = alien(Some("blob:old.png"), &[THERE]).await;
        let retitled = "UPDATE items SET title = 'Alien (1979)', logo = NULL, logo_at = NULL WHERE id = 1";
        settle_during(&db, &store, &o, retitled).await;
        assert_eq!(logo_of(&db).await, (None, None), "looked for again");

        // Nothing changed meanwhile: the logo found is written.
        let (db, store) = alien(None, &[THERE]).await;
        settle_during(&db, &store, &o, "SELECT 1").await;
        assert_eq!(logo_of(&db).await.0, Some(known(&db, THERE).await));
    }

    #[tokio::test]
    async fn turned_off_none_is_downloaded_and_it_is_looked_for_again_later() {
        let (db, store) = alien(None, &[THERE]).await;
        let o = offer("Alien", None, "en", vec![logo(THERE, Some("en"), 900)]);
        put_off(&db, &store, 1, o.clone()).await.unwrap();
        assert_eq!(logo_of(&db).await, (None, None));

        let (db, store) = alien(Some("blob:old.png"), &[THERE]).await;
        put_off(&db, &store, 1, o).await.unwrap();
        assert_eq!(logo_of(&db).await, (Some("blob:old.png".into()), None), "kept");

        // It stood for another title.
        let renamed = offer("Alien: Romulus", None, "en", vec![]);
        put_off(&db, &store, 1, renamed).await.unwrap();
        assert_eq!(logo_of(&db).await, (None, None));
    }

    #[tokio::test]
    async fn a_title_edited_or_set_by_an_nfo_file_drops_the_logo_found_online() {
        let (db, _store) = alien(Some("blob:old.png"), &[]).await;
        crate::overrides::set(&db, 1, &[("title".into(), Some("Alien: Director's Cut".into()))]).await.unwrap();
        assert_eq!(logo_of(&db).await, (None, None), "looked for again");

        // One chosen by hand stays.
        crate::overrides::set(&db, 1, &[("logo".into(), Some("blob:mine.png".into()))]).await.unwrap();
        crate::overrides::set(&db, 1, &[("title".into(), Some("Alien (1979)".into()))]).await.unwrap();
        assert_eq!(logo_of(&db).await.0.as_deref(), Some("blob:mine.png"));
    }
}
