//! Deleting a movie, a season or an episode, files included, through Radarr
//! or Sonarr: Pley keeps its media folders read-only, so an administrator's
//! delete asks the service that put the files there to delete them.
//!
//! Each of the title's files must be one the service keeps, found by its
//! name and size (the service may see the folders at another path, from
//! another machine or a container): a title with a file it doesn't keep is
//! left whole, so nothing is deleted halfway or behind its back. Only those
//! files are deleted, never their folders. Then the title is kept in the
//! service unmonitored, so it isn't downloaded again, or removed from it
//! where the settings say so (`radarr_delete_removes`,
//! `sonarr_delete_removes`), and the library is scanned where the files
//! were, for the title to leave it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::arr::{Arr, ArrError, ArrFile, Connection, Service};
use crate::catalog::{FileRow, ItemRow};
use crate::db::Db;
use crate::error::AppError;
use crate::i18n;
use crate::settings::Settings;

/// Why a title couldn't be deleted.
#[derive(Debug)]
pub enum DeleteError {
    /// The service the title's files are deleted through has no address and
    /// key.
    NotSet(Service),
    /// The service doesn't have the title.
    NotThere(Service),
    /// The service doesn't keep this file of the title (its name).
    NotTheirs(Service, String),
    /// The title has no files to delete.
    NoFiles,
    /// The service failed, or refused.
    Arr(ArrError),
    Db(sqlx::Error),
}

impl From<ArrError> for DeleteError {
    fn from(err: ArrError) -> Self {
        DeleteError::Arr(err)
    }
}

impl From<sqlx::Error> for DeleteError {
    fn from(err: sqlx::Error) -> Self {
        DeleteError::Db(err)
    }
}

impl DeleteError {
    /// The answer, worded in `language`: `409` with a code apps may tell
    /// apart.
    pub fn into_app_error(self, language: &str) -> AppError {
        let t = |key: &str, values: &[(&str, &str)]| i18n::t_with(language, &format!("requests.delete.{key}"), values);
        match self {
            DeleteError::NotSet(service) => {
                AppError::ConflictAs("arr_not_set", t("notSet", &[("service", service.name())]))
            }
            DeleteError::NotThere(service) => {
                AppError::ConflictAs("not_in_arr", t("notThere", &[("service", service.name())]))
            }
            DeleteError::NotTheirs(service, file) => {
                AppError::ConflictAs("file_not_in_arr", t("notTheirs", &[("service", service.name()), ("file", &file)]))
            }
            DeleteError::NoFiles => AppError::ConflictAs("no_files", t("noFiles", &[])),
            DeleteError::Arr(err) => AppError::ConflictAs("arr_failed", err.words(language)),
            DeleteError::Db(err) => AppError::Internal(err.into()),
        }
    }
}

/// The service a title of this kind is deleted through: movies Radarr,
/// seasons and episodes Sonarr; `None` for any other kind.
pub fn service_for(kind: &str) -> Option<Service> {
    match kind {
        "movie" => Some(Service::Radarr),
        "season" | "episode" => Some(Service::Sonarr),
        _ => None,
    }
}

/// Whether a title of this kind may be offered to delete: the service it
/// would go through has an address and a key. Whether the service has the
/// title is known only once it is asked.
pub fn offered(settings: &Settings, kind: &str) -> bool {
    service_for(kind).is_some_and(|service| service.saved(settings).is_some())
}

/// What a delete did.
#[derive(Debug, Default)]
pub struct Deleted {
    /// Where the files deleted were, as Pley sees them: the library is
    /// scanned there.
    pub paths: Vec<PathBuf>,
    pub service: Option<Service>,
    /// The title was removed from the service, rather than kept unmonitored.
    pub removed: bool,
}

/// Deletes `item` (a movie, a season or an episode) through Radarr or
/// Sonarr. What was deleted before a failure is in `deleted` either way, for
/// the library to be scanned there.
pub async fn delete(
    db: &Db,
    arr: &Arr,
    settings: &Settings,
    item: &ItemRow,
    deleted: &mut Deleted,
) -> Result<(), DeleteError> {
    let Some(service) = service_for(&item.kind) else {
        return Err(DeleteError::NoFiles);
    };
    let to = service.saved(settings).ok_or(DeleteError::NotSet(service))?;
    deleted.service = Some(service);
    match service {
        Service::Radarr => delete_movie(db, arr, &to, settings.radarr_delete_removes, item, deleted).await,
        Service::Sonarr => delete_episodes(db, arr, &to, settings.sonarr_delete_removes, item, deleted).await,
    }
}

async fn delete_movie(
    db: &Db,
    arr: &Arr,
    to: &Connection,
    removes: bool,
    item: &ItemRow,
    deleted: &mut Deleted,
) -> Result<(), DeleteError> {
    let radarr = Service::Radarr;
    let ours = crate::catalog::files_for_item(db, item.id).await?;
    if ours.is_empty() {
        return Err(DeleteError::NoFiles);
    }
    let tmdb_id: Option<i64> =
        sqlx::query_scalar("SELECT tmdb_id FROM items WHERE id = ?").bind(item.id).fetch_one(&db.read).await?;
    let movie = match tmdb_id {
        Some(tmdb) => arr.movie(to, tmdb).await?,
        None => None,
    };
    let Some(movie) = movie else { return Err(DeleteError::NotThere(radarr)) };
    let movie_id = movie["id"].as_i64().ok_or(DeleteError::NotThere(radarr))?;
    let theirs = arr.movie_files(to, movie_id).await?;
    let pairs = matched(&ours, &theirs).map_err(|file| DeleteError::NotTheirs(radarr, name_of(&file.path)))?;
    delete_files(arr, radarr, to, &pairs, deleted).await?;
    if removes {
        arr.remove(radarr, to, movie_id).await?;
        deleted.removed = true;
    } else {
        arr.unmonitor_movie(to, movie).await?;
    }
    Ok(())
}

async fn delete_episodes(
    db: &Db,
    arr: &Arr,
    to: &Connection,
    removes: bool,
    item: &ItemRow,
    deleted: &mut Deleted,
) -> Result<(), DeleteError> {
    let sonarr = Service::Sonarr;
    let whole_season = item.kind == "season";
    let (show_id, season, episodes) = if whole_season {
        let episodes: Vec<i64> = sqlx::query_scalar("SELECT id FROM items WHERE parent_id = ? AND kind = 'episode'")
            .bind(item.id)
            .fetch_all(&db.read)
            .await?;
        (item.parent_id, item.idx, episodes)
    } else {
        (item.grandparent_id, item.parent_idx, vec![item.id])
    };
    let mut ours: Vec<FileRow> = Vec::new();
    for files in crate::catalog::files_for_items(db, &episodes).await?.into_values() {
        ours.extend(files);
    }
    if ours.is_empty() {
        return Err(DeleteError::NoFiles);
    }
    // In the season's order, so what a failure leaves is its last episodes.
    ours.sort_by(|a, b| a.path.cmp(&b.path));
    let (Some(show_id), Some(season)) = (show_id, season) else { return Err(DeleteError::NotThere(sonarr)) };
    let (tvdb_id, tmdb_id): (Option<i64>, Option<i64>) =
        sqlx::query_as("SELECT tvdb_id, tmdb_id FROM items WHERE id = ?").bind(show_id).fetch_one(&db.read).await?;
    let Some(series) = arr.series(to, tvdb_id, tmdb_id).await? else { return Err(DeleteError::NotThere(sonarr)) };
    let series_id = series["id"].as_i64().ok_or(DeleteError::NotThere(sonarr))?;
    let mut theirs = arr.episode_files(to, series_id).await?;
    theirs.retain(|file| file.season_number == Some(season));
    let pairs = matched(&ours, &theirs).map_err(|file| DeleteError::NotTheirs(sonarr, name_of(&file.path)))?;
    let gone: HashSet<i64> = pairs.iter().map(|(_, file)| file.id).collect();
    delete_files(arr, sonarr, to, &pairs, deleted).await?;
    if removes && arr.series_file_count(to, series_id).await? == 0 {
        arr.remove(sonarr, to, series_id).await?;
        deleted.removed = true;
        return Ok(());
    }
    // A whole season's episodes are unmonitored, those without a file too,
    // and the season itself, so none of it comes back; an episode's, those
    // its file held (one file may hold several).
    let unmonitored: Vec<i64> = arr
        .episodes(to, series_id, season)
        .await?
        .into_iter()
        .filter(|episode| whole_season || episode.episode_file_id.is_some_and(|id| gone.contains(&id)))
        .map(|episode| episode.id)
        .collect();
    let seasons = if whole_season { vec![season] } else { Vec::new() };
    arr.unmonitor_episodes(to, series, &unmonitored, &seasons).await?;
    Ok(())
}

/// Has the service delete each of its files paired (once each: a file of
/// several episodes is paired with each of their copies in Pley), noting
/// Pley's paths of those deleted.
async fn delete_files(
    arr: &Arr,
    service: Service,
    to: &Connection,
    pairs: &[(&FileRow, &ArrFile)],
    deleted: &mut Deleted,
) -> Result<(), DeleteError> {
    let mut done = HashSet::new();
    for (ours, theirs) in pairs {
        if done.insert(theirs.id) {
            arr.delete_file(service, to, theirs.id).await?;
        }
        deleted.paths.push(PathBuf::from(&ours.path));
    }
    Ok(())
}

/// Each of Pley's files with the service's file it is: the same name and
/// size. The first of Pley's that the service doesn't keep is the error. A
/// `.strm` file, which only names where its media is, is never one.
fn matched<'a, 'b>(ours: &'a [FileRow], theirs: &'b [ArrFile]) -> Result<Vec<(&'a FileRow, &'b ArrFile)>, &'a FileRow> {
    ours.iter()
        .map(|file| {
            let name = name_of(&file.path);
            let found = (!file.is_strm())
                .then(|| theirs.iter().find(|their| their.size == file.size && their.name() == name))
                .flatten();
            found.map(|their| (file, their)).ok_or(file)
        })
        .collect()
}

fn name_of(path: &str) -> String {
    Path::new(path).file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ours(id: i64, path: &str, size: i64) -> FileRow {
        FileRow {
            id,
            item_id: 1,
            library_id: 1,
            path: path.to_owned(),
            size,
            mtime: 0,
            container: None,
            duration_ms: None,
            bitrate: None,
            width: None,
            height: None,
            video_codec: None,
            audio_codec: None,
            media_info: None,
            external_subs: "[]".to_owned(),
            fingerprint: None,
            added_subs: "[]".to_owned(),
        }
    }

    fn theirs(id: i64, path: &str, size: i64) -> ArrFile {
        ArrFile { id, of: Some(1), path: path.to_owned(), size, season_number: None }
    }

    #[test]
    fn files_are_paired_by_name_and_size_wherever_the_service_sees_them() {
        let pley = [ours(1, "/media/movies/Heat (1995)/Heat (1995).mkv", 1000)];
        let radarr = [
            theirs(7, "/movies/Heat (1995)/Heat (1995) - Remux.mkv", 1000),
            theirs(8, r"D:\Movies\Heat (1995)\Heat (1995).mkv", 1000),
        ];
        let pairs = matched(&pley, &radarr).unwrap();
        assert_eq!(pairs.iter().map(|(_, file)| file.id).collect::<Vec<_>>(), [8], "a Windows path, the same name");
    }

    #[test]
    fn a_file_the_service_doesnt_keep_leaves_the_title_whole() {
        let pley = [ours(1, "/media/a.mkv", 1000), ours(2, "/media/b.mkv", 2000)];
        let radarr = [theirs(7, "/movies/a.mkv", 1000), theirs(8, "/movies/b.mkv", 2001)];
        assert_eq!(matched(&pley, &radarr).unwrap_err().id, 2, "another size is another file");
        let strm = [ours(3, "/media/c.strm", 40)];
        assert!(matched(&strm, &[theirs(9, "/movies/c.strm", 40)]).is_err(), "a .strm file is never one");
    }

    #[test]
    fn titles_are_deleted_through_the_service_that_has_them() {
        assert_eq!(service_for("movie"), Some(Service::Radarr));
        assert_eq!(service_for("season"), Some(Service::Sonarr));
        assert_eq!(service_for("episode"), Some(Service::Sonarr));
        for kind in ["show", "extra", "track", "audiobook"] {
            assert_eq!(service_for(kind), None, "{kind}");
        }
        let mut settings = Settings::default();
        assert!(!offered(&settings, "movie"));
        settings.radarr_url = "http://localhost:7878".to_owned();
        settings.radarr_api_key = "k3y".to_owned();
        assert!(offered(&settings, "movie"), "an address and a key are enough, without a profile");
        assert!(!offered(&settings, "episode"));
    }

    #[test]
    fn refusals_are_worded_in_each_language() {
        for language in i18n::LANGUAGES {
            for err in [
                DeleteError::NotSet(Service::Radarr),
                DeleteError::NotThere(Service::Sonarr),
                DeleteError::NotTheirs(Service::Radarr, "Heat.mkv".to_owned()),
                DeleteError::NoFiles,
            ] {
                let message = err.into_app_error(language).to_string();
                assert!(!message.is_empty() && !message.contains("requests.delete"), "{language}: {message}");
            }
        }
    }
}
