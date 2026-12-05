//! Deleting a movie, a season or an episode, files included, as an
//! administrator asks.
//!
//! Pley deletes the title's files itself: each must be in one of its
//! library's folders, and is deleted as the file it is, never through a
//! link to somewhere else. With it go the subtitles, pictures and NFO files
//! named after it, and a folder left holding nothing but such files, up to
//! the library's own folder. A movie's bonus material goes with it.
//!
//! Where the settings say so (`radarr_deletes`, `sonarr_deletes`), Radarr or
//! Sonarr deletes them instead, the service that put them there. Each of the
//! title's files must then be one the service keeps, found by its name and
//! size (the service may see the folders at another path, from another
//! machine or a container): a title with a file it doesn't keep is left
//! whole, so nothing is deleted halfway or behind its back. Only those files
//! are deleted, never their folders. Then the title is kept in the service
//! unmonitored, so it isn't downloaded again, or removed from it where the
//! settings say so (`radarr_delete_removes`, `sonarr_delete_removes`).
//!
//! Either way, the library is scanned where the files were, for the title to
//! leave it.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use super::arr::{Arr, ArrError, ArrFile, Connection, Service};
use crate::catalog::{FileRow, ItemRow};
use crate::db::Db;
use crate::error::AppError;
use crate::i18n;
use crate::library::walk::is_sidecar_file;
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
    /// This file of the title isn't in one of its library's folders (its
    /// name), or isn't a file.
    NotInLibrary(String),
    /// Pley may not delete files where the title's are: a folder mounted
    /// read-only, or one it hasn't the right to write to.
    NoWrite,
    /// The service failed, or refused.
    Arr(ArrError),
    Io(io::Error),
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

impl From<io::Error> for DeleteError {
    fn from(err: io::Error) -> Self {
        match err.kind() {
            io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => DeleteError::NoWrite,
            _ => DeleteError::Io(err),
        }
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
            DeleteError::NotInLibrary(file) => {
                AppError::ConflictAs("not_in_library", t("notInLibrary", &[("file", &file)]))
            }
            DeleteError::NoWrite => AppError::ConflictAs("no_write", t("noWrite", &[])),
            DeleteError::Arr(err) => AppError::ConflictAs("arr_failed", err.words(language)),
            DeleteError::Io(err) => AppError::Internal(err.into()),
            DeleteError::Db(err) => AppError::Internal(err.into()),
        }
    }
}

/// The service a title of this kind is deleted through, where the settings
/// say so: movies Radarr, seasons and episodes Sonarr; `None` for any other
/// kind.
pub fn service_for(kind: &str) -> Option<Service> {
    match kind {
        "movie" => Some(Service::Radarr),
        "season" | "episode" => Some(Service::Sonarr),
        _ => None,
    }
}

/// Whether the settings have `service` delete titles, rather than Pley.
fn through(settings: &Settings, service: Service) -> bool {
    match service {
        Service::Radarr => settings.radarr_deletes,
        Service::Sonarr => settings.sonarr_deletes,
    }
}

/// Whether a title of this kind may be offered to delete: a movie, a season
/// or an episode, and where Radarr or Sonarr deletes it, the service has an
/// address and a key. Whether the service has the title is known only once
/// it is asked.
pub fn offered(settings: &Settings, kind: &str) -> bool {
    service_for(kind).is_some_and(|service| !through(settings, service) || service.saved(settings).is_some())
}

/// What a delete did.
#[derive(Debug, Default)]
pub struct Deleted {
    /// Where the files deleted were, as Pley sees them: the library is
    /// scanned there.
    pub paths: Vec<PathBuf>,
    /// The service that deleted them; `None`: Pley did.
    pub service: Option<Service>,
    /// The title was removed from the service, rather than kept unmonitored.
    pub removed: bool,
}

/// Deletes `item` (a movie, a season or an episode), by itself or through
/// Radarr or Sonarr. What was deleted before a failure is in `deleted`
/// either way, for the library to be scanned there.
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
    if !through(settings, service) {
        return delete_here(db, item, deleted).await;
    }
    let to = service.saved(settings).ok_or(DeleteError::NotSet(service))?;
    deleted.service = Some(service);
    match service {
        Service::Radarr => delete_movie(db, arr, &to, settings.radarr_delete_removes, item, deleted).await,
        Service::Sonarr => delete_episodes(db, arr, &to, settings.sonarr_delete_removes, item, deleted).await,
    }
}

/// The episodes of a season (its own id for an episode).
async fn episodes_of(db: &Db, item: &ItemRow) -> sqlx::Result<Vec<i64>> {
    if item.kind != "season" {
        return Ok(vec![item.id]);
    }
    sqlx::query_scalar("SELECT id FROM items WHERE parent_id = ? AND kind = 'episode'")
        .bind(item.id)
        .fetch_all(&db.read)
        .await
}

/// The files of these items, in the order of their paths.
async fn files_of(db: &Db, items: &[i64]) -> sqlx::Result<Vec<FileRow>> {
    let mut files: Vec<FileRow> = crate::catalog::files_for_items(db, items).await?.into_values().flatten().collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

/// Pley deletes the title's files itself: a movie's with its bonus
/// material's, a season's episodes', an episode's.
async fn delete_here(db: &Db, item: &ItemRow, deleted: &mut Deleted) -> Result<(), DeleteError> {
    let items = if item.kind == "movie" {
        let mut ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM items WHERE parent_id = ? AND kind = 'extra'")
            .bind(item.id)
            .fetch_all(&db.read)
            .await?;
        ids.push(item.id);
        ids
    } else {
        episodes_of(db, item).await?
    };
    let files = files_of(db, &items).await?;
    if files.is_empty() {
        return Err(DeleteError::NoFiles);
    }
    let mut roots: HashMap<i64, Vec<PathBuf>> = HashMap::new();
    let mut on_disk = Vec::with_capacity(files.len());
    for file in files {
        let folders = match roots.entry(file.library_id) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let library = crate::library::get_library(db, file.library_id).await?;
                entry.insert(library.map(|library| library.paths()).unwrap_or_default())
            }
        };
        on_disk.push((PathBuf::from(file.path), folders.clone()));
    }
    let (paths, result) = tokio::task::spawn_blocking(move || {
        let mut paths = Vec::new();
        let result = delete_from_disk(&on_disk, &mut paths);
        (paths, result)
    })
    .await
    .map_err(|err| DeleteError::Io(io::Error::other(err)))?;
    deleted.paths = paths;
    result
}

/// A file to delete: where it is, the library's folder it is in, and Pley's
/// path of it.
struct Target<'a> {
    file: PathBuf,
    root: PathBuf,
    path: &'a Path,
}

/// Deletes each file (Pley's path of it, with its library's folders), then
/// what goes with it, noting in `deleted` each of those paths that is gone.
/// Nothing is deleted unless every file is in one of its library's folders.
fn delete_from_disk(files: &[(PathBuf, Vec<PathBuf>)], deleted: &mut Vec<PathBuf>) -> Result<(), DeleteError> {
    let mut targets: Vec<Target> = Vec::new();
    for (path, roots) in files {
        match target(path, roots)? {
            Some(target) => targets.push(target),
            None => deleted.push(path.clone()),
        }
    }
    let mut done = HashSet::new();
    for target in &targets {
        if !done.insert(&target.file) {
            deleted.push(target.path.to_owned());
            continue;
        }
        match std::fs::remove_file(&target.file) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }
        deleted.push(target.path.to_owned());
    }
    // What goes with the files is tidied as well as it can be: the title is
    // gone either way.
    for target in &targets {
        if let Err(err) = delete_sidecars(&target.file) {
            tracing::debug!("couldn't delete what goes with {}: {err}", target.file.display());
        }
    }
    let mut folders: Vec<(&Path, &Path)> =
        targets.iter().filter_map(|target| Some((target.file.parent()?, target.root.as_path()))).collect();
    // The deepest first, for a folder's own to be gone when it is looked at.
    folders.sort_by(|a, b| b.0.components().count().cmp(&a.0.components().count()).then(a.cmp(b)));
    folders.dedup();
    for (folder, root) in folders {
        if let Err(err) = prune(folder, root) {
            tracing::debug!("couldn't remove the folder {}: {err}", folder.display());
        }
    }
    Ok(())
}

/// Where Pley's file at `path` is, its folder's links resolved, and the
/// library's folder (of `roots`) it is in; `None` when it is already gone.
/// A file outside the library's folders, or a folder, is refused.
fn target<'a>(path: &'a Path, roots: &[PathBuf]) -> Result<Option<Target<'a>>, DeleteError> {
    let refused = || DeleteError::NotInLibrary(name_of(&path.to_string_lossy()));
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else { return Err(refused()) };
    let folder = match std::fs::canonicalize(folder) {
        Ok(folder) => folder,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    let Some(root) =
        roots.iter().filter_map(|root| std::fs::canonicalize(root).ok()).find(|root| folder.starts_with(root))
    else {
        return Err(refused());
    };
    let file = folder.join(name);
    // The file itself, never what a link to it points at.
    match std::fs::symlink_metadata(&file) {
        Ok(meta) if meta.is_dir() => Err(refused()),
        Ok(_) => Ok(Some(Target { file, root, path })),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.into()),
    }
}

/// Deletes the subtitles, pictures and NFO files named after `file`, next
/// to it: `Heat.en.srt`, `Heat.nfo`, `Heat-poster.jpg`.
fn delete_sidecars(file: &Path) -> io::Result<()> {
    let (Some(folder), Some(stem)) = (file.parent(), file.file_stem().and_then(|stem| stem.to_str())) else {
        return Ok(());
    };
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() && !entry.file_type()?.is_symlink() {
            continue;
        }
        let path = entry.path();
        if entry.file_name().to_str().is_some_and(|name| goes_with(name, stem)) && is_sidecar_file(&path) {
            std::fs::remove_file(path)?;
        }
    }
    Ok(())
}

/// Whether a sidecar file named `name` goes with the media file of this
/// stem: the stem, then a dot (`Heat.en.srt`), or a dash and one word
/// (`Heat-poster.jpg`, not `Heat-2-poster.jpg`, another file's).
fn goes_with(name: &str, stem: &str) -> bool {
    match name.strip_prefix(stem) {
        Some(rest) if rest.starts_with('.') => true,
        Some(rest) => rest
            .strip_prefix('-')
            .and_then(|rest| rest.split_once('.'))
            .is_some_and(|(word, _)| !word.is_empty() && word.chars().all(char::is_alphabetic)),
        None => false,
    }
}

/// Removes `folder` when it holds nothing but sidecar files, those
/// included, then each folder above it left empty, up to the library's
/// folder `root`, which stays.
fn prune(folder: &Path, root: &Path) -> io::Result<()> {
    let mut folder = folder;
    let mut first = true;
    while folder != root && folder.starts_with(root) {
        let mut sidecars = Vec::new();
        for entry in std::fs::read_dir(folder)? {
            let entry = entry?;
            let path = entry.path();
            if !first || !entry.file_type()?.is_file() || !is_sidecar_file(&path) {
                return Ok(());
            }
            sidecars.push(path);
        }
        for path in sidecars {
            std::fs::remove_file(path)?;
        }
        std::fs::remove_dir(folder)?;
        first = false;
        let Some(parent) = folder.parent() else { break };
        folder = parent;
    }
    Ok(())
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
    let (show_id, season) =
        if whole_season { (item.parent_id, item.idx) } else { (item.grandparent_id, item.parent_idx) };
    // In the season's order, so what a failure leaves is its last episodes.
    let ours = files_of(db, &episodes_of(db, item).await?).await?;
    if ours.is_empty() {
        return Err(DeleteError::NoFiles);
    }
    let (Some(show_id), Some(season)) = (show_id, season) else { return Err(DeleteError::NotThere(sonarr)) };
    let (tvdb_id, tmdb_id): (Option<i64>, Option<i64>) =
        sqlx::query_as("SELECT tvdb_id, tmdb_id FROM items WHERE id = ?").bind(show_id).fetch_one(&db.read).await?;
    let Some(series) = arr.series(to, tvdb_id, tmdb_id).await? else { return Err(DeleteError::NotThere(sonarr)) };
    let series_id = series["id"].as_i64().ok_or(DeleteError::NotThere(sonarr))?;
    let mut theirs = arr.episode_files(to, series_id).await?;
    theirs.retain(|file| file.season_number == Some(season));
    let pairs = matched(&ours, &theirs).map_err(|file| DeleteError::NotTheirs(sonarr, name_of(&file.path)))?;
    let gone: HashSet<i64> = pairs.iter().map(|(_, file)| file.id).collect();
    // A whole season's episodes are unmonitored, those without a file too,
    // and the season itself, so none of it comes back; an episode's, those
    // its file held (one file may hold several). Sonarr is asked before the
    // files are deleted: then it no longer says which episodes they held.
    let unmonitored: Vec<i64> = arr
        .episodes(to, series_id, season)
        .await?
        .into_iter()
        .filter(|episode| whole_season || episode.episode_file_id.is_some_and(|id| gone.contains(&id)))
        .map(|episode| episode.id)
        .collect();
    delete_files(arr, sonarr, to, &pairs, deleted).await?;
    if removes && arr.series_file_count(to, series_id).await? == 0 {
        arr.remove(sonarr, to, series_id).await?;
        deleted.removed = true;
        return Ok(());
    }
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
    fn titles_are_offered_where_pley_or_the_service_can_delete_them() {
        assert_eq!(service_for("movie"), Some(Service::Radarr));
        assert_eq!(service_for("season"), Some(Service::Sonarr));
        assert_eq!(service_for("episode"), Some(Service::Sonarr));
        let mut settings = Settings::default();
        for kind in ["show", "extra", "track", "audiobook"] {
            assert_eq!(service_for(kind), None, "{kind}");
            assert!(!offered(&settings, kind), "{kind}");
        }
        assert!(offered(&settings, "movie") && offered(&settings, "episode"), "Pley deletes them itself");
        settings.radarr_deletes = true;
        settings.sonarr_deletes = true;
        assert!(!offered(&settings, "movie"), "Radarr has no address");
        settings.radarr_url = "http://localhost:7878".to_owned();
        settings.radarr_api_key = "k3y".to_owned();
        assert!(offered(&settings, "movie"), "an address and a key are enough, without a profile");
        assert!(!offered(&settings, "episode"));
    }

    #[test]
    fn sidecars_go_with_the_file_named_as_they_are() {
        for name in ["Heat.en.srt", "Heat.nfo", "Heat-poster.jpg", "Heat.forced.en.ass"] {
            assert!(goes_with(name, "Heat"), "{name}");
        }
        for name in ["Heat 2.nfo", "Heat-2-poster.jpg", "Heat-.jpg", "poster.jpg", "Heater.nfo"] {
            assert!(!goes_with(name, "Heat"), "{name}");
        }
    }

    fn write(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"x").unwrap();
    }

    #[test]
    fn a_movie_goes_with_its_folder_when_nothing_else_is_left_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Movies");
        let heat = root.join("Heat (1995)");
        let ronin = root.join("Ronin (1998)");
        for path in [
            heat.join("Heat (1995).mkv"),
            heat.join("Heat (1995).en.srt"),
            heat.join("poster.jpg"),
            heat.join("Extras/Making of.mkv"),
            ronin.join("Ronin (1998).mkv"),
        ] {
            write(&path);
        }
        let roots = vec![root.clone()];
        let files = [(heat.join("Heat (1995).mkv"), roots.clone()), (heat.join("Extras/Making of.mkv"), roots)];
        let mut deleted = Vec::new();
        delete_from_disk(&files, &mut deleted).unwrap();
        assert_eq!(deleted, [heat.join("Heat (1995).mkv"), heat.join("Extras/Making of.mkv")]);
        assert!(!heat.exists(), "the folder, its subtitles and poster");
        assert!(ronin.join("Ronin (1998).mkv").exists() && root.exists(), "the library's folder stays");
    }

    #[test]
    fn an_episode_leaves_its_season_folder_and_what_else_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Shows");
        let season = root.join("Night Harbor/Season 01");
        for name in ["S01E01.mkv", "S01E01.nfo", "S01E01-thumb.jpg", "S01E02.mkv", "S01E02.nfo", "folder.jpg"] {
            write(&season.join(name));
        }
        let mut deleted = Vec::new();
        delete_from_disk(&[(season.join("S01E01.mkv"), vec![root])], &mut deleted).unwrap();
        let mut left: Vec<String> = std::fs::read_dir(&season)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["S01E02.mkv", "S01E02.nfo", "folder.jpg"]);
    }

    #[test]
    fn nothing_is_deleted_unless_every_file_is_in_the_library() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Movies");
        let elsewhere = dir.path().join("Elsewhere");
        write(&root.join("Heat/Heat.mkv"));
        write(&elsewhere.join("Ronin.mkv"));
        let roots = vec![root.clone()];
        let files =
            [(root.join("Heat/Heat.mkv"), roots.clone()), (root.join("Heat/../../Elsewhere/Ronin.mkv"), roots.clone())];
        let err = delete_from_disk(&files, &mut Vec::new()).unwrap_err();
        assert!(matches!(&err, DeleteError::NotInLibrary(name) if name == "Ronin.mkv"), "{err:?}");
        assert!(root.join("Heat/Heat.mkv").exists() && elsewhere.join("Ronin.mkv").exists());

        // A file already gone is noted, for the library to forget it.
        let mut deleted = Vec::new();
        delete_from_disk(&[(root.join("Gone/Gone.mkv"), roots)], &mut deleted).unwrap();
        assert_eq!(deleted, [root.join("Gone/Gone.mkv")]);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_deleted_never_what_it_points_at() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Movies");
        let real = dir.path().join("Elsewhere/Heat.mkv");
        write(&real);
        std::fs::create_dir_all(root.join("Heat")).unwrap();
        std::os::unix::fs::symlink(&real, root.join("Heat/Heat.mkv")).unwrap();
        // A folder linked from outside the library isn't in it.
        std::os::unix::fs::symlink(real.parent().unwrap(), root.join("Linked")).unwrap();
        let roots = vec![root.clone()];
        let err = delete_from_disk(&[(root.join("Linked/Heat.mkv"), roots.clone())], &mut Vec::new()).unwrap_err();
        assert!(matches!(err, DeleteError::NotInLibrary(_)), "{err:?}");
        delete_from_disk(&[(root.join("Heat/Heat.mkv"), roots)], &mut Vec::new()).unwrap();
        assert!(real.exists() && !root.join("Heat").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_pley_cant_write_to_is_said_so() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Movies");
        write(&root.join("Heat/Heat.mkv"));
        std::fs::set_permissions(root.join("Heat"), std::fs::Permissions::from_mode(0o555)).unwrap();
        let result = delete_from_disk(&[(root.join("Heat/Heat.mkv"), vec![root.clone()])], &mut Vec::new());
        std::fs::set_permissions(root.join("Heat"), std::fs::Permissions::from_mode(0o755)).unwrap();
        // Root may write anywhere: then the file is simply gone.
        if root.join("Heat/Heat.mkv").exists() {
            assert!(matches!(result, Err(DeleteError::NoWrite)), "{result:?}");
        }
    }

    #[test]
    fn refusals_are_worded_in_each_language() {
        for language in i18n::LANGUAGES {
            for err in [
                DeleteError::NotSet(Service::Radarr),
                DeleteError::NotThere(Service::Sonarr),
                DeleteError::NotTheirs(Service::Radarr, "Heat.mkv".to_owned()),
                DeleteError::NoFiles,
                DeleteError::NotInLibrary("Heat.mkv".to_owned()),
                DeleteError::NoWrite,
            ] {
                let message = err.into_app_error(language).to_string();
                assert!(!message.is_empty() && !message.contains("requests.delete"), "{language}: {message}");
            }
        }
    }
}
