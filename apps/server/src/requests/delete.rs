//! Deleting a movie, a show, a season or an episode, files included, as an
//! administrator asks, where the settings let them (`delete_with`).
//!
//! Who deletes the files is the settings' choice, or with `either`, the
//! administrator's as they delete: Pley itself, which needs write access to
//! the library's folders, or Radarr for movies and Sonarr for shows, so
//! Pley's access to the media can stay read-only.
//!
//! - Pley deletes only files in one of the title's library's folders, each
//!   as the file it is, never through a link. It first moves every one to a
//!   hidden name next to it, and puts them all back if one can't be moved,
//!   so a title is never left half deleted for want of the right to write.
//!   With the files go the subtitles, pictures and NFO files named after
//!   them, and folders left holding nothing else, never the library's own.
//!   Should Pley stop between moving and deleting, the files stay, hidden,
//!   under their `.pley-deleting-` names: nothing more is ever deleted.
//! - Radarr or Sonarr deletes its own files of the title, one by one, to its
//!   recycle bin where it has one: each of Pley's files must be one of its
//!   files, by name and size, or nothing is deleted.
//!
//! Where the service has the title, the administrator may also have it
//! unmonitored there, so it isn't downloaded again, or removed. It is
//! unmonitored before any file goes, so a failure in between never leaves a
//! title it would download again. The library is then scanned where the
//! files were, for the title to leave it.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::arr::{Arr, ArrError, ArrFile, Connection, Service};
use crate::catalog::{FileRow, ItemRow};
use crate::db::Db;
use crate::error::AppError;
use crate::i18n;
use crate::library::walk::is_sidecar_file;
use crate::settings::Settings;

/// Who deletes a title's files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum By {
    /// Radarr or Sonarr, whichever keeps titles of its kind.
    Arr,
    /// Pley itself.
    Pley,
}

/// What becomes of the title in Radarr or Sonarr, where it is there.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InArr {
    /// It stays as it is, monitored or not: it may be downloaded again.
    #[default]
    Keep,
    /// It is unmonitored, so it isn't downloaded again: a movie, the
    /// episodes deleted (a season's with the season), or a show with every
    /// season.
    Unmonitor,
    /// It is unmonitored, then once its files are gone, a movie or a show
    /// is removed, with an import list exclusion; a season or an episode
    /// removes its show only where those were all the show's files.
    Remove,
}

/// Why a title couldn't be deleted.
#[derive(Debug)]
pub enum DeleteError {
    /// The service the title's kind needs has no address and key.
    NotSet(Service),
    /// The service doesn't have this title.
    NotThere(Service),
    /// The title has no id it is found by in the service (TMDB's for Radarr,
    /// TheTVDB's or TMDB's for Sonarr).
    NoId(Service),
    /// The service was to delete the files, but this one of Pley's (its
    /// name) isn't one of the service's.
    FileNotThere(Service, String),
    /// The title has no files to delete.
    NoFiles,
    /// This file of the title isn't in one of its library's folders (its
    /// name), or isn't a file.
    NotInLibrary(String),
    /// Pley may not delete files where the title's are: a folder mounted
    /// read-only, or one it hasn't the right to write to.
    NoWrite,
    /// The title is being deleted already.
    Busy,
    /// The service failed, or refused, before any file was deleted.
    Arr(ArrError),
    /// Some of the files were deleted, then deleting another failed: how
    /// many were, of how many, and why.
    Partly {
        deleted: usize,
        of: usize,
        why: String,
    },
    /// The files were deleted, then the service failed, or refused.
    ArrAfter(ArrError),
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
    /// The code apps tell it apart by.
    pub fn code(&self) -> &'static str {
        match self {
            DeleteError::NotSet(_) => "arr_not_set",
            DeleteError::NotThere(_) | DeleteError::NoId(_) => "not_in_arr",
            DeleteError::FileNotThere(..) => "file_not_in_arr",
            DeleteError::NoFiles => "no_files",
            DeleteError::NotInLibrary(_) => "not_in_library",
            DeleteError::NoWrite => "no_write",
            DeleteError::Busy => "deleting",
            DeleteError::Arr(_) => "arr_failed",
            DeleteError::Partly { .. } => "partly_deleted",
            DeleteError::ArrAfter(_) => "arr_failed_after",
            DeleteError::Io(_) | DeleteError::Db(_) => "failed",
        }
    }

    /// What happened, worded in `language`; `None` for a failure of Pley's
    /// own, which isn't worded.
    pub fn words(&self, language: &str) -> Option<String> {
        let t = |key: &str, values: &[(&str, &str)]| i18n::t_with(language, &format!("requests.delete.{key}"), values);
        Some(match self {
            DeleteError::NotSet(service) => t("notSet", &[("service", service.name())]),
            DeleteError::NotThere(service) => t("notThere", &[("service", service.name())]),
            DeleteError::NoId(service) => t("noId", &[("service", service.name())]),
            DeleteError::FileNotThere(service, file) => {
                t("fileNotThere", &[("service", service.name()), ("file", file)])
            }
            DeleteError::NoFiles => t("noFiles", &[]),
            DeleteError::NotInLibrary(file) => t("notInLibrary", &[("file", file)]),
            DeleteError::NoWrite => t("noWrite", &[]),
            DeleteError::Busy => t("busy", &[]),
            DeleteError::Arr(err) => err.words(language),
            DeleteError::Partly { deleted, of, why } => i18n::t_count(
                language,
                "requests.delete.partly",
                *of as u64,
                &[("deleted", &deleted.to_string()), ("why", why)],
            ),
            DeleteError::ArrAfter(err) => t("arrAfter", &[("why", &err.words(language))]),
            DeleteError::Io(_) | DeleteError::Db(_) => return None,
        })
    }

    /// The answer, worded in `language`: `409` with a code apps may tell
    /// apart.
    pub fn into_app_error(self, language: &str) -> AppError {
        match self.words(language) {
            Some(words) => AppError::ConflictAs(self.code(), words),
            None => match self {
                DeleteError::Db(err) => AppError::Internal(err.into()),
                DeleteError::Io(err) => AppError::Internal(err.into()),
                other => AppError::Internal(anyhow::anyhow!("{other:?}")),
            },
        }
    }
}

/// The service that keeps a title of this kind: movies Radarr, shows,
/// seasons and episodes Sonarr; `None` for any other kind, which can't be
/// deleted.
pub fn service_for(kind: &str) -> Option<Service> {
    match kind {
        "movie" => Some(Service::Radarr),
        "show" | "season" | "episode" => Some(Service::Sonarr),
        _ => None,
    }
}

/// Whether a title of this kind may be offered to delete: one the settings
/// let someone delete, Pley or the service, where the service has an
/// address and a key.
pub fn offered(settings: &Settings, kind: &str) -> bool {
    !ways(settings, kind).is_empty()
}

/// Who the settings let delete a title of this kind, the default first:
/// Radarr or Sonarr, whose recycle bin keeps what it deletes where it has
/// one, where it has an address and a key, then Pley.
pub fn ways(settings: &Settings, kind: &str) -> Vec<By> {
    let Some(service) = service_for(kind) else { return Vec::new() };
    let mut ways = Vec::new();
    if settings.delete_with.arr() && service.saved(settings).is_some() {
        ways.push(By::Arr);
    }
    if settings.delete_with.pley() {
        ways.push(By::Pley);
    }
    ways
}

/// What a delete would do, for the dialog that asks first: how much goes,
/// who may delete it and whether they can, and whether the service has the
/// title.
#[derive(Debug, Serialize)]
pub struct Plan {
    /// The files that go, and their size in bytes.
    pub files: usize,
    pub bytes: i64,
    /// Who the settings let delete it, the default first, each with whether
    /// it can.
    pub ways: Vec<Way>,
    /// The service that keeps titles of its kind, where it has an address
    /// and a key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service: Option<Service>,
    /// Whether that service has the title: then it may be unmonitored or
    /// removed there.
    pub in_service: bool,
    /// Where it doesn't, or couldn't be asked, why, worded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_why: Option<String>,
}

/// Who may delete a title's files, and whether they can.
#[derive(Debug, Serialize)]
pub struct Way {
    pub by: By,
    pub able: bool,
    /// Where it can't, the code of why (as a delete answers it), and why,
    /// worded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

impl Way {
    fn able(by: By) -> Self {
        Way { by, able: true, code: None, why: None }
    }

    fn refused(by: By, err: &DeleteError, language: &str) -> Self {
        Way { by, able: false, code: Some(err.code()), why: err.words(language) }
    }
}

/// What a delete did.
#[derive(Debug, Default)]
pub struct Deleted {
    /// Where the files deleted were, as Pley sees them: the library is
    /// scanned there.
    pub paths: Vec<PathBuf>,
    /// Who deleted them.
    pub by: Option<By>,
    /// The service the title was unmonitored in, or removed from.
    pub service: Option<Service>,
    /// The title was removed from the service, rather than unmonitored.
    pub removed: bool,
}

/// The titles being deleted, by id: one is deleted once at a time.
static DELETING: LazyLock<Mutex<HashSet<i64>>> = LazyLock::new(Default::default);

/// A title being deleted, until dropped.
struct Deleting(i64);

impl Deleting {
    fn start(id: i64) -> Result<Self, DeleteError> {
        let mut deleting = DELETING.lock().unwrap_or_else(|e| e.into_inner());
        if !deleting.insert(id) {
            return Err(DeleteError::Busy);
        }
        Ok(Deleting(id))
    }
}

impl Drop for Deleting {
    fn drop(&mut self) {
        DELETING.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
    }
}

/// How the title is found in Radarr or Sonarr.
enum Leaving {
    /// One of Radarr's movies.
    Movie { movie: Value, id: i64 },
    /// Episodes of one of Sonarr's shows, with these seasons (a season's
    /// own), or the whole show.
    Episodes { series: Value, series_id: i64, episodes: Vec<i64>, seasons: Vec<i64>, whole_show: bool },
}

/// The title as Radarr or Sonarr has it.
struct Found {
    service: Service,
    to: Connection,
    leaving: Leaving,
    /// Its files that are Pley's, in the order of Pley's paths, where each
    /// of Pley's is one of them; else the name of the first that isn't.
    files: Result<Vec<ArrFile>, String>,
    /// Those are all the files the movie or the show has there.
    all: bool,
}

impl Found {
    fn arr_id(&self) -> i64 {
        match self.leaving {
            Leaving::Movie { id, .. } => id,
            Leaving::Episodes { series_id, .. } => series_id,
        }
    }
}

/// What a delete would do (see [`Plan`]), worded in `language`. Nothing
/// changes: Pley looks at the files' folders, and asks the service what it
/// has.
pub async fn plan(
    db: &Db,
    arr: &Arr,
    settings: &Settings,
    item: &ItemRow,
    language: &str,
) -> Result<Plan, DeleteError> {
    let service = service_for(&item.kind).ok_or(DeleteError::NoFiles)?;
    let files = files_to_delete(db, item).await?;
    let mut plan = Plan {
        files: files.len(),
        bytes: files.iter().map(|file| file.size).sum(),
        ways: Vec::new(),
        service: service.saved(settings).map(|_| service),
        in_service: false,
        service_why: None,
    };
    let found = match plan.service {
        Some(_) => Some(find(db, arr, settings, item, &files).await),
        None => None,
    };
    match &found {
        Some(Ok(_)) => plan.in_service = true,
        Some(Err(err)) => plan.service_why = err.words(language),
        None => {}
    }
    for by in ways(settings, &item.kind) {
        let way = match (by, &found) {
            _ if files.is_empty() => Way::refused(by, &DeleteError::NoFiles, language),
            (By::Arr, Some(Ok(Found { files: Ok(_), .. }))) => Way::able(by),
            (By::Arr, Some(Ok(Found { files: Err(name), .. }))) => {
                Way::refused(by, &DeleteError::FileNotThere(service, name.clone()), language)
            }
            (By::Arr, Some(Err(err))) => Way::refused(by, err, language),
            (By::Arr, None) => Way::refused(by, &DeleteError::NotSet(service), language),
            (By::Pley, _) => match pley_can(db, &files).await? {
                Ok(()) => Way::able(by),
                Err(err) => Way::refused(by, &err, language),
            },
        };
        plan.ways.push(way);
    }
    Ok(plan)
}

/// Whether Pley can delete these files, as far as can be told without
/// trying: each is in one of its library's folders, and Pley may write to
/// each folder. It can't tell of a file locked against deleting, nor of
/// some network shares, where deleting refuses later, nothing deleted.
async fn pley_can(db: &Db, files: &[FileRow]) -> Result<Result<(), DeleteError>, DeleteError> {
    let on_disk = on_disk(db, files).await?;
    let check = tokio::task::spawn_blocking(move || {
        let mut folders = HashSet::new();
        for (path, roots) in &on_disk {
            if let Some(target) = target(path, roots)? {
                folders.insert(target.file.parent().map(Path::to_owned).unwrap_or_default());
            }
        }
        folders.iter().try_for_each(|folder| may_write(folder))
    });
    // A drive that doesn't answer (a network share gone away) mustn't hold
    // the dialog: deleting finds out.
    match tokio::time::timeout(Duration::from_secs(5), check).await {
        Ok(Ok(result)) => Ok(result),
        Ok(Err(err)) => Err(DeleteError::Io(io::Error::other(err))),
        Err(_) => Ok(Ok(())),
    }
}

/// Whether Pley may make and remove files in `folder`: not on a drive
/// mounted read-only, nor where it hasn't the right to write.
fn may_write(folder: &Path) -> Result<(), DeleteError> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(path) = std::ffi::CString::new(folder.as_os_str().as_bytes()) else { return Ok(()) };
        // SAFETY: `path` is a valid C string for the duration of the call.
        if unsafe { libc::access(path.as_ptr(), libc::W_OK | libc::X_OK) } != 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        // Windows has no such check: a folder marked read-only still lets
        // its files be deleted, so deleting finds out.
        let _ = folder;
        Ok(())
    }
}

/// Deletes `item` (a movie, a show, a season or an episode), its files by
/// `by`, and has it kept, unmonitored or removed in the service as
/// `in_arr` says. What was deleted before a failure is in `deleted` either
/// way, for the library to be scanned there.
pub async fn delete(
    db: &Db,
    arr: &Arr,
    settings: &Settings,
    item: &ItemRow,
    by: By,
    in_arr: InArr,
    deleted: &mut Deleted,
) -> Result<(), DeleteError> {
    let service = service_for(&item.kind).ok_or(DeleteError::NoFiles)?;
    let _deleting = Deleting::start(item.id)?;
    let files = files_to_delete(db, item).await?;
    if files.is_empty() {
        return Err(DeleteError::NoFiles);
    }
    // The service is asked first, so that a title it doesn't have, or whose
    // files aren't all its own, is refused before anything changes.
    let found = match by == By::Arr || in_arr != InArr::Keep {
        true => Some(find(db, arr, settings, item, &files).await?),
        false => None,
    };
    match (by, found) {
        (By::Pley, found) => {
            // Every file is moved aside first: if one can't be, they all go
            // back, and if the service then can't unmonitor the title, too.
            let on_disk = on_disk(db, &files).await?;
            let staged = blocking(move || stage(&on_disk)).await??;
            if let Some(found) = found.as_ref().filter(|_| in_arr != InArr::Keep) {
                if let Err(err) = unmonitor(arr, found).await {
                    blocking(move || staged.restore()).await?;
                    return Err(DeleteError::Arr(err));
                }
                deleted.service = Some(found.service);
            }
            deleted.by = Some(By::Pley);
            let (paths, result) = blocking(move || {
                let mut paths = Vec::new();
                let result = staged.finish(&mut paths);
                (paths, result)
            })
            .await?;
            deleted.paths = paths;
            result?;
            if let Some(found) = &found {
                after(arr, found, in_arr, deleted).await.map_err(DeleteError::ArrAfter)?;
            }
        }
        (By::Arr, found) => {
            let found = found.ok_or(DeleteError::NotSet(service))?;
            let theirs = found.files.clone().map_err(|name| DeleteError::FileNotThere(service, name))?;
            if in_arr != InArr::Keep {
                unmonitor(arr, &found).await?;
                deleted.service = Some(found.service);
            }
            deleted.by = Some(By::Arr);
            for (gone, their) in theirs.iter().enumerate() {
                if let Err(err) = arr.delete_file(service, &found.to, their.id).await {
                    if gone == 0 {
                        return Err(DeleteError::Arr(err));
                    }
                    let why = err.words(&settings.language);
                    return Err(DeleteError::Partly { deleted: gone, of: theirs.len(), why });
                }
                // Pley's path of it, for the scan.
                if let Some(file) = files.iter().find(|f| f.size == their.size && name_of(&f.path) == their.name()) {
                    deleted.paths.push(PathBuf::from(&file.path));
                }
            }
            if in_arr == InArr::Remove {
                remove(arr, &found, deleted).await.map_err(DeleteError::ArrAfter)?;
            }
        }
    }
    Ok(())
}

/// Runs blocking file work off the async threads.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, DeleteError> {
    tokio::task::spawn_blocking(work).await.map_err(|err| DeleteError::Io(io::Error::other(err)))
}

/// Unmonitors the title in the service, before its files go.
async fn unmonitor(arr: &Arr, found: &Found) -> Result<(), ArrError> {
    match &found.leaving {
        Leaving::Movie { movie, .. } => arr.unmonitor_movie(&found.to, movie.clone()).await,
        Leaving::Episodes { series, episodes, seasons, whole_show, .. } => {
            arr.unmonitor_episodes(&found.to, series.clone(), episodes, seasons, *whole_show).await
        }
    }
}

/// Once Pley deleted the files: the title is removed from the service
/// where asked, else the service looks at its folder again, for the files
/// to leave it now.
async fn after(arr: &Arr, found: &Found, in_arr: InArr, deleted: &mut Deleted) -> Result<(), ArrError> {
    if in_arr == InArr::Remove && remove(arr, found, deleted).await? {
        return Ok(());
    }
    arr.rescan(found.service, &found.to, found.arr_id()).await
}

/// Removes the title from the service, its files gone: a movie, or a show
/// whole or with no files left. Whether it was.
async fn remove(arr: &Arr, found: &Found, deleted: &mut Deleted) -> Result<bool, ArrError> {
    let removes = match found.leaving {
        Leaving::Movie { .. } => true,
        Leaving::Episodes { whole_show, .. } => whole_show || found.all,
    };
    if removes {
        arr.remove(found.service, &found.to, found.arr_id()).await?;
        deleted.service = Some(found.service);
        deleted.removed = true;
    }
    Ok(removes)
}

/// The title's files: a movie's with its bonus material's, a show's or a
/// season's episodes', an episode's; in the order of their paths.
async fn files_to_delete(db: &Db, item: &ItemRow) -> sqlx::Result<Vec<FileRow>> {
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
    files_of(db, &items).await
}

/// The episodes of a show or a season (its own id for an episode).
async fn episodes_of(db: &Db, item: &ItemRow) -> sqlx::Result<Vec<i64>> {
    let sql = match item.kind.as_str() {
        "show" => "SELECT id FROM items WHERE grandparent_id = ? AND kind = 'episode'",
        "season" => "SELECT id FROM items WHERE parent_id = ? AND kind = 'episode'",
        _ => return Ok(vec![item.id]),
    };
    sqlx::query_scalar(sql).bind(item.id).fetch_all(&db.read).await
}

/// The files of these items, in the order of their paths.
async fn files_of(db: &Db, items: &[i64]) -> sqlx::Result<Vec<FileRow>> {
    let mut files: Vec<FileRow> = crate::catalog::files_for_items(db, items).await?.into_values().flatten().collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

/// Each file's path, with its library's folders.
async fn on_disk(db: &Db, files: &[FileRow]) -> sqlx::Result<Vec<(PathBuf, Vec<PathBuf>)>> {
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
        on_disk.push((PathBuf::from(&file.path), folders.clone()));
    }
    Ok(on_disk)
}

/// The title as the service that keeps its kind has it, with the service's
/// files of it matched to Pley's `files`. Only asks: nothing changes.
async fn find(
    db: &Db,
    arr: &Arr,
    settings: &Settings,
    item: &ItemRow,
    files: &[FileRow],
) -> Result<Found, DeleteError> {
    let service = service_for(&item.kind).ok_or(DeleteError::NoFiles)?;
    let to = service.saved(settings).ok_or(DeleteError::NotSet(service))?;
    match service {
        Service::Radarr => {
            let tmdb_id: Option<i64> =
                sqlx::query_scalar("SELECT tmdb_id FROM items WHERE id = ?").bind(item.id).fetch_one(&db.read).await?;
            let Some(tmdb) = tmdb_id else { return Err(DeleteError::NoId(service)) };
            let movie = arr.movie(&to, tmdb).await?.ok_or(DeleteError::NotThere(service))?;
            let id = movie["id"].as_i64().ok_or(DeleteError::NotThere(service))?;
            let theirs = arr.movie_files(&to, id).await?;
            // The movie's own files: Radarr doesn't keep its bonus material,
            // which stays where Radarr deletes.
            let mine: Vec<&FileRow> = files.iter().filter(|file| file.item_id == item.id).collect();
            let matched = matched(&mine, &theirs);
            let all = matched.as_ref().is_ok_and(|ours| ours.len() == theirs.len());
            Ok(Found { service, to, leaving: Leaving::Movie { movie, id }, files: matched, all })
        }
        Service::Sonarr => episodes_found(db, arr, to, item, files).await,
    }
}

/// A show, a season or an episode as Sonarr has it: the episodes to
/// unmonitor (a whole season's or show's, those without a file too, so none
/// of it comes back; those Pley's files held, as one file may hold
/// several), and Sonarr's files that are Pley's.
async fn episodes_found(
    db: &Db,
    arr: &Arr,
    to: Connection,
    item: &ItemRow,
    files: &[FileRow],
) -> Result<Found, DeleteError> {
    let sonarr = Service::Sonarr;
    let not_there = || DeleteError::NotThere(sonarr);
    let whole_show = item.kind == "show";
    let whole_season = item.kind == "season";
    let (show_id, season) = match item.kind.as_str() {
        "show" => (Some(item.id), None),
        "season" => (item.parent_id, item.idx),
        _ => (item.grandparent_id, item.parent_idx),
    };
    let Some(show_id) = show_id else { return Err(not_there()) };
    if !whole_show && season.is_none() {
        return Err(not_there());
    }
    let (tvdb_id, tmdb_id): (Option<i64>, Option<i64>) =
        sqlx::query_as("SELECT tvdb_id, tmdb_id FROM items WHERE id = ?").bind(show_id).fetch_one(&db.read).await?;
    if tvdb_id.is_none() && tmdb_id.is_none() {
        return Err(DeleteError::NoId(sonarr));
    }
    let Some(series) = arr.series(&to, tvdb_id, tmdb_id).await? else { return Err(not_there()) };
    let series_id = series["id"].as_i64().ok_or_else(not_there)?;
    let all = arr.episodes(&to, series_id).await?;
    let theirs = arr.episode_files(&to, series_id).await?;
    let mine: Vec<&FileRow> = files.iter().collect();
    let matched = matched(&mine, &theirs);
    // Sonarr's files of the title: those with the name and size of one of
    // Pley's, whatever folder Sonarr sees them in, so episodes numbered
    // otherwise there (another ordering) are still the right ones.
    let mut held: HashSet<i64> = theirs
        .iter()
        .filter(|their| mine.iter().any(|file| file.size == their.size && name_of(&file.path) == their.name()))
        .map(|their| their.id)
        .collect();
    // Named otherwise there: to unmonitor, never to delete, the files of
    // the episodes Pley deletes, by number.
    let by_number = held.is_empty() && !whole_show;
    if by_number {
        let ours: HashSet<i64> = if whole_season {
            sqlx::query_scalar("SELECT idx FROM items WHERE parent_id = ? AND kind = 'episode' AND idx IS NOT NULL")
                .bind(item.id)
                .fetch_all(&db.read)
                .await?
                .into_iter()
                .collect()
        } else {
            item.idx.into_iter().collect()
        };
        held = all
            .iter()
            .filter(|episode| Some(episode.season) == season && ours.contains(&episode.episode_number))
            .filter_map(|episode| episode.file())
            .collect();
    }
    let episodes: Vec<i64> = all
        .iter()
        .filter(|episode| {
            whole_show
                || (Some(episode.season) == season
                    && (whole_season || (by_number && item.idx == Some(episode.episode_number))))
                || episode.file().is_some_and(|id| held.contains(&id))
        })
        .map(|episode| episode.id)
        .collect();
    if episodes.is_empty() && !whole_show {
        return Err(not_there());
    }
    let every = matched.as_ref().is_ok_and(|ours| {
        let ours: HashSet<i64> = ours.iter().map(|their| their.id).collect();
        !ours.is_empty() && theirs.iter().all(|their| ours.contains(&their.id))
    });
    let seasons = season.filter(|_| whole_season).into_iter().collect();
    Ok(Found {
        service: sonarr,
        to,
        leaving: Leaving::Episodes { series, series_id, episodes, seasons, whole_show },
        files: matched,
        all: every,
    })
}

/// The service's files that are Pley's `mine`, one for each, by name and
/// size, in `mine`'s order; else the name of the first of Pley's that isn't
/// one of them, or is like two. A `.strm` file never is.
fn matched(mine: &[&FileRow], theirs: &[ArrFile]) -> Result<Vec<ArrFile>, String> {
    let mut used = HashSet::new();
    let mut out = Vec::with_capacity(mine.len());
    for file in mine {
        let name = name_of(&file.path);
        let mut like = theirs.iter().filter(|their| their.size == file.size && their.name() == name);
        match (like.next(), like.next()) {
            (Some(their), None) if !file.is_strm() && used.insert(their.id) => out.push(their.clone()),
            _ => return Err(name),
        }
    }
    Ok(out)
}

/// A file to delete: where it is, the library's folder it is in, and Pley's
/// path of it.
#[derive(Debug)]
struct Target {
    file: PathBuf,
    root: PathBuf,
    path: PathBuf,
}

/// A title's files, each moved to a hidden name next to it, to be deleted
/// or put back.
#[derive(Debug)]
struct Staged {
    targets: Vec<Target>,
    /// Where each target was moved, by index; `None` for one listed twice,
    /// or gone as it was to be moved.
    moved: Vec<Option<PathBuf>>,
    /// Pley's paths of files already gone.
    gone: Vec<PathBuf>,
}

/// Moves each file (Pley's path of it, with its library's folders) to a
/// hidden name next to it, which a scan doesn't take for media. Nothing is
/// moved unless every file is in one of its library's folders, and if one
/// can't be moved, those that were are moved back. Moving a file needs the
/// same right as deleting it.
fn stage(files: &[(PathBuf, Vec<PathBuf>)]) -> Result<Staged, DeleteError> {
    let mut staged = Staged { targets: Vec::new(), moved: Vec::new(), gone: Vec::new() };
    for (path, roots) in files {
        match target(path, roots)? {
            Some(target) => staged.targets.push(target),
            None => staged.gone.push(path.clone()),
        }
    }
    let mut seen = HashSet::new();
    for i in 0..staged.targets.len() {
        let file = staged.targets[i].file.clone();
        if !seen.insert(file.clone()) {
            staged.moved.push(None);
            continue;
        }
        let aside = file.with_file_name(format!(".pley-deleting-{}", uuid::Uuid::new_v4().simple()));
        match std::fs::rename(&file, &aside) {
            Ok(()) => staged.moved.push(Some(aside)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => staged.moved.push(None),
            Err(err) => {
                staged.restore();
                return Err(err.into());
            }
        }
    }
    Ok(staged)
}

impl Staged {
    /// Moves the files back where they were.
    fn restore(&self) {
        self.restore_from(0);
    }

    /// Moves the files back where they were, from the `from`th on.
    fn restore_from(&self, from: usize) {
        for (target, aside) in self.targets.iter().zip(&self.moved).skip(from) {
            if let Some(aside) = aside
                && let Err(err) = std::fs::rename(aside, &target.file)
            {
                tracing::warn!("couldn't put {} back: {err}", target.file.display());
            }
        }
    }

    /// Deletes the files moved aside, then what goes with them, noting in
    /// `deleted` Pley's path of each that is gone.
    fn finish(self, deleted: &mut Vec<PathBuf>) -> Result<(), DeleteError> {
        deleted.extend(self.gone.iter().cloned());
        let of = self.targets.len();
        for (i, (target, aside)) in self.targets.iter().zip(&self.moved).enumerate() {
            if let Some(aside) = aside
                && let Err(err) = std::fs::remove_file(aside)
                && err.kind() != io::ErrorKind::NotFound
            {
                // Moved, yet not deleted: it and what is left go back.
                self.restore_from(i);
                if i == 0 {
                    return Err(err.into());
                }
                return Err(DeleteError::Partly { deleted: i, of, why: err.to_string() });
            }
            deleted.push(target.path.clone());
        }
        // What goes with the files is tidied as well as it can be: the title
        // is gone either way.
        for target in &self.targets {
            if let Err(err) = delete_sidecars(&target.file) {
                tracing::debug!("couldn't delete what goes with {}: {err}", target.file.display());
            }
        }
        let mut folders: Vec<(&Path, &Path)> =
            self.targets.iter().filter_map(|target| Some((target.file.parent()?, target.root.as_path()))).collect();
        // The deepest first, for a folder's own to be gone when it is looked
        // at.
        folders.sort_by(|a, b| b.0.components().count().cmp(&a.0.components().count()).then(a.cmp(b)));
        folders.dedup();
        for (folder, root) in folders {
            if let Err(err) = prune(folder, root) {
                tracing::debug!("couldn't remove the folder {}: {err}", folder.display());
            }
        }
        Ok(())
    }
}

/// Where Pley's file at `path` is, its folder's links resolved, and the
/// library's folder (of `roots`) it is in; `None` when it is already gone.
/// A file outside the library's folders, or a folder, is refused.
fn target(path: &Path, roots: &[PathBuf]) -> Result<Option<Target>, DeleteError> {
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
        Ok(_) => Ok(Some(Target { file, root, path: path.to_owned() })),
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
/// included, then each folder above it left so (a show's, with its
/// `tvshow.nfo` and poster, once its last season is gone), up to the
/// library's folder `root`, which stays.
fn prune(folder: &Path, root: &Path) -> io::Result<()> {
    let mut folder = folder;
    while folder != root && folder.starts_with(root) {
        let mut sidecars = Vec::new();
        for entry in std::fs::read_dir(folder)? {
            let entry = entry?;
            let path = entry.path();
            if !entry.file_type()?.is_file() || !is_sidecar_file(&path) {
                return Ok(());
            }
            sidecars.push(path);
        }
        for path in sidecars {
            std::fs::remove_file(path)?;
        }
        std::fs::remove_dir(folder)?;
        let Some(parent) = folder.parent() else { break };
        folder = parent;
    }
    Ok(())
}

fn name_of(path: &str) -> String {
    Path::new(path).file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::DeleteWith;

    #[test]
    fn titles_are_offered_to_whoever_the_settings_let_delete_them() {
        assert_eq!(service_for("movie"), Some(Service::Radarr));
        for kind in ["show", "season", "episode"] {
            assert_eq!(service_for(kind), Some(Service::Sonarr), "{kind}");
        }
        let mut settings = Settings::default();
        assert!(!offered(&settings, "movie"), "off until set");
        settings.delete_with = DeleteWith::Pley;
        for kind in ["extra", "track", "audiobook"] {
            assert!(!offered(&settings, kind), "{kind}");
        }
        assert_eq!(ways(&settings, "show"), [By::Pley]);

        settings.delete_with = DeleteWith::Arr;
        assert!(!offered(&settings, "movie"), "Radarr has no address");
        settings.radarr_url = "http://localhost:7878".to_owned();
        settings.radarr_api_key = "k3y".to_owned();
        assert_eq!(ways(&settings, "movie"), [By::Arr], "an address and a key, without a profile");
        assert!(!offered(&settings, "episode"), "Sonarr has none");

        settings.delete_with = DeleteWith::Either;
        assert_eq!(ways(&settings, "movie"), [By::Arr, By::Pley], "Radarr's recycle bin first");
        assert_eq!(ways(&settings, "episode"), [By::Pley]);
    }

    fn file(path: &str, size: i64) -> FileRow {
        FileRow {
            id: 1,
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
            external_subs: String::new(),
            fingerprint: None,
            added_subs: String::new(),
        }
    }

    fn theirs(files: &[(i64, &str, i64)]) -> Vec<ArrFile> {
        let files: Vec<Value> =
            files.iter().map(|(id, path, size)| serde_json::json!({"id": id, "path": path, "size": size})).collect();
        serde_json::from_value(Value::Array(files)).unwrap()
    }

    #[test]
    fn the_services_files_are_pleys_by_name_and_size_alone() {
        let mine = [file("/media/Heat (1995)/Heat.mkv", 10), file("/media/Heat (1995)/Heat.part2.mkv", 20)];
        let mine: Vec<&FileRow> = mine.iter().collect();
        // Another machine's paths, with its own separators.
        let found = theirs(&[(7, r"M:\Movies\Heat\Heat.part2.mkv", 20), (6, "/movies/Heat/Heat.mkv", 10)]);
        let ids: Vec<i64> = matched(&mine, &found).unwrap().iter().map(|f| f.id).collect();
        assert_eq!(ids, [6, 7], "in Pley's order");

        let resized = theirs(&[(6, "/movies/Heat/Heat.mkv", 11), (7, "/movies/Heat/Heat.part2.mkv", 20)]);
        assert_eq!(matched(&mine, &resized).unwrap_err(), "Heat.mkv", "another copy");
        let twice = theirs(&[(6, "/a/Heat.mkv", 10), (8, "/b/Heat.mkv", 10), (7, "/a/Heat.part2.mkv", 20)]);
        assert_eq!(matched(&mine, &twice).unwrap_err(), "Heat.mkv", "like two of theirs: neither is taken");
        let strm = [file("/media/Heat.strm", 10)];
        let strm: Vec<&FileRow> = strm.iter().collect();
        assert!(matched(&strm, &theirs(&[(6, "/movies/Heat.strm", 10)])).is_err(), "never a .strm file");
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

    /// Deletes these files as Pley does: moved aside, then deleted.
    fn delete_from_disk(files: &[(PathBuf, Vec<PathBuf>)], deleted: &mut Vec<PathBuf>) -> Result<(), DeleteError> {
        stage(files)?.finish(deleted)
    }

    fn names_in(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> =
            std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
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
        assert_eq!(names_in(&season), ["S01E02.mkv", "S01E02.nfo", "folder.jpg"]);
    }

    #[test]
    fn a_whole_show_takes_its_folder_and_its_pictures() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Shows");
        let show = root.join("Night Harbor");
        for path in ["Season 01/S01E01.mkv", "Season 02/S02E01.mkv", "Season 02/season.jpg", "tvshow.nfo", "poster.jpg"]
        {
            write(&show.join(path));
        }
        write(&root.join("Other/Season 01/S01E01.mkv"));
        let roots = vec![root.clone()];
        let files = [(show.join("Season 01/S01E01.mkv"), roots.clone()), (show.join("Season 02/S02E01.mkv"), roots)];
        delete_from_disk(&files, &mut Vec::new()).unwrap();
        assert!(!show.exists(), "its seasons, then the show's own folder holding only pictures and NFO files");
        assert_eq!(names_in(&root), ["Other"]);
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

    #[test]
    fn files_moved_aside_go_back_where_they_were() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Shows");
        let season = root.join("Night Harbor/Season 01");
        write(&season.join("S01E01.mkv"));
        write(&season.join("S01E02.mkv"));
        let roots = vec![root.clone()];
        let staged = stage(&[(season.join("S01E01.mkv"), roots.clone()), (season.join("S01E02.mkv"), roots)]).unwrap();
        let hidden = names_in(&season);
        assert!(hidden.iter().all(|name| name.starts_with(".pley-deleting-")), "{hidden:?}");
        assert!(!crate::library::walk::is_playable_extension(&season.join(&hidden[0])), "a scan skips them");
        staged.restore();
        assert_eq!(names_in(&season), ["S01E01.mkv", "S01E02.mkv"]);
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

    /// Whether this process may write where it hasn't the right to, as root
    /// may: then the checks below can't be seen.
    #[cfg(unix)]
    fn writes_anywhere() -> bool {
        // SAFETY: geteuid has no preconditions.
        unsafe { libc::geteuid() == 0 }
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_pley_cant_write_to_is_said_so_and_nothing_goes() {
        use std::os::unix::fs::PermissionsExt;
        if writes_anywhere() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Shows");
        let one = root.join("Show/Season 01");
        let two = root.join("Show/Season 02");
        write(&one.join("S01E01.mkv"));
        write(&two.join("S02E01.mkv"));
        std::fs::set_permissions(&two, std::fs::Permissions::from_mode(0o555)).unwrap();
        assert!(matches!(may_write(&two), Err(DeleteError::NoWrite)));
        assert!(may_write(&one).is_ok());
        let roots = vec![root.clone()];
        let files = [(one.join("S01E01.mkv"), roots.clone()), (two.join("S02E01.mkv"), roots)];
        let result = delete_from_disk(&files, &mut Vec::new());
        std::fs::set_permissions(&two, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(result, Err(DeleteError::NoWrite)), "{result:?}");
        assert_eq!(names_in(&one), ["S01E01.mkv"], "the first season's file is back: the show isn't half deleted");
        assert_eq!(names_in(&two), ["S02E01.mkv"]);
    }

    #[test]
    fn one_title_is_deleted_once_at_a_time() {
        let first = Deleting::start(-7).unwrap();
        assert!(matches!(Deleting::start(-7), Err(DeleteError::Busy)));
        let other = Deleting::start(-8).unwrap();
        drop(first);
        Deleting::start(-7).unwrap();
        drop(other);
    }

    #[test]
    fn refusals_are_worded_in_each_language() {
        for language in i18n::LANGUAGES {
            for err in [
                DeleteError::NotSet(Service::Radarr),
                DeleteError::NotThere(Service::Sonarr),
                DeleteError::NoId(Service::Radarr),
                DeleteError::FileNotThere(Service::Radarr, "Heat.mkv".to_owned()),
                DeleteError::NoFiles,
                DeleteError::NotInLibrary("Heat.mkv".to_owned()),
                DeleteError::NoWrite,
                DeleteError::Busy,
                DeleteError::Partly { deleted: 2, of: 5, why: "x".to_owned() },
                DeleteError::Partly { deleted: 1, of: 1, why: "x".to_owned() },
                DeleteError::ArrAfter(ArrError::Unauthorized { service: Service::Radarr }),
            ] {
                let message = err.into_app_error(language).to_string();
                assert!(!message.is_empty() && !message.contains("requests.delete"), "{language}: {message}");
                assert!(!message.contains("{{"), "{language}: {message}");
            }
        }
    }
}
