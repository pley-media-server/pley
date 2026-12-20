//! Recording Live TV (a DVR): series and single airings to record, and the
//! recorder that records them into a library.
//!
//! - One task plans ([`super::plan`]): every half minute, after each change
//!   of series, recordings or settings, and after each read of a guide. It
//!   schedules series' airings, marks conflicts, and starts a recording's own
//!   task shortly before it is due.
//! - A recording's task sleeps until its start (less its padding), holds its
//!   channel's tuner ([`super::tuner::Tuners::record`]) and writes what the
//!   tuner sends to `<library folder>/.pley-recordings/<id>.ts` through a
//!   writer of its own, made safe on disk every [`SYNC_EVERY`]. A tuner that
//!   ends (the provider gave up, the device was busy) is held again every
//!   [`RETRY_EVERY`], what comes added to the same file (MPEG-TS goes on
//!   from where it left off), and data the writer couldn't keep up with is
//!   logged: either way it is `interrupted`. It stops at its stop (plus
//!   padding), [`MAX_LENGTH`] at most, when its disk has less free than the
//!   settings ask, or when it is stopped.
//! - Done, its file moves into the library ([`super::paths`]) and the
//!   library is scanned there. One that recorded nothing failed.
//! - When the server stops, recordings close their files and stay
//!   `recording`; when it starts again, one whose time hasn't passed records
//!   the rest into the same file, and one whose time has is finished as it is.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio::sync::{Notify, broadcast, mpsc};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use super::plan::{self, Change, State};
use super::tuner::{RecordAs, Tune};
use super::{Access, ChannelRow, LiveSettings, LiveTv, SourceOf, folder, paths};
use crate::auth::AuthUser;
use crate::error::AppError;
use crate::events::ServerEvent;
use crate::library::scanner::Scanner;
use crate::util::now;

/// How often the plan is made again, at most this long apart.
const TICK: Duration = Duration::from_secs(30);
/// A recording's task starts this long before the recording does (it sleeps
/// until then): ticks may be [`TICK`] apart.
const LEAD: i64 = 90;
/// A recording is never longer than this.
pub const MAX_LENGTH: i64 = plan::MAX_LENGTH;
/// How late a recording may start before it counts as cut short.
const LATE: i64 = 60;
/// A tuner lost is held again this often.
const RETRY_EVERY: Duration = Duration::from_secs(10);
/// What is written is made safe on disk this often.
const SYNC_EVERY: Duration = Duration::from_secs(10);
/// Free space is looked at this often while recording.
const SPACE_EVERY: Duration = Duration::from_secs(60);
/// How often a recording under way looks again at when it ends.
const WINDOW_EVERY: Duration = Duration::from_secs(10);
/// Bytes waiting for the writer, at most: a disk slower than the tuner
/// (or one that stopped answering) has what comes past it dropped, which
/// is said, rather than hold the recording up.
const WRITER_BYTES: usize = 64 << 20;
/// A gigabyte of the settings, as the apps show sizes: 1,024³ bytes.
const GB: u64 = 1 << 30;
/// Recordings canceled, failed or deleted are listed this long.
const KEPT: i64 = 30 * 86_400;
/// Recordings' files are looked over this often: gone, back, expired, or
/// left in a work folder.
const SWEEP_EVERY: Duration = Duration::from_secs(600);
/// A file left in a work folder by no recording goes after this long.
const ORPHAN_AFTER: Duration = Duration::from_secs(86_400);
/// Recordings deleted at most at once to make room, then the space is
/// looked at again.
/// How many pages of 100 recordings making room looks through.
const ROOM_PAGES: usize = 20;
const ROOM_AT_ONCE: usize = 5;
/// Room made ahead: what a recording writes in this long at its rate.
const ROOM_AHEAD: u64 = 300;
/// The rate a recording is taken to write before its own is known: an
/// HDHomeRun's ATSC channel, 19.4 Mb/s, is about 8 GB an hour.
const RATE_GUESS: u64 = 8_000_000_000 / 3600;
/// Padding, in seconds, at most and by default.
pub const MAX_PADDING: i64 = 3600;
pub const PADDING_BEFORE: i64 = 60;
pub const PADDING_AFTER: i64 = 180;

/// Why a recording failed or was cut short.
pub mod reason {
    pub const NO_TUNER: &str = "no_tuner";
    pub const CHANNEL_GONE: &str = "channel_gone";
    pub const DISK_FULL: &str = "disk_full";
    pub const NO_LIBRARY: &str = "no_library";
    pub const WRITE_FAILED: &str = "write_failed";
    /// The folder it goes into isn't there: a disk away, a share not
    /// mounted. Pley doesn't make it, lest it write on what's below.
    pub const NO_FOLDER: &str = "no_folder";
    pub const INTERRUPTED: &str = "interrupted";
    pub const STOPPED: &str = "stopped";
    pub const RECORDING_OFF: &str = "recording_off";
    /// Deleted: past the days recordings are kept.
    pub const EXPIRED: &str = "expired";
    /// Deleted: a recording needed its room.
    pub const MADE_ROOM: &str = "made_room";
    /// Deleted by an administrator.
    pub const REMOVED: &str = "removed";
    /// Recordings take the most space the settings let them.
    pub const OVER_LIMIT: &str = "over_limit";
    /// Recorded, but not yet put into its library (a folder it couldn't
    /// write in): it stays in its work folder, tried again in a while.
    pub const NOT_MOVED: &str = "not_moved";
}

pub struct Recorder {
    scanner: Arc<Scanner>,
    /// What is played now: a recording played isn't deleted.
    sessions: Arc<crate::playback::Sessions>,
    /// When the files were last looked over.
    swept: Mutex<Option<Instant>>,
    /// Recordings left in a work folder whose move was tried again once.
    salvaged: Mutex<HashSet<i64>>,
    /// Pley's own folders, never a recordings folder ([`super::folder`]).
    protected: Vec<PathBuf>,
    /// Makes the plan again now.
    poke: Notify,
    /// The recordings whose task runs, by id.
    running: Mutex<HashMap<i64, Running>>,
    tasks: TaskTracker,
    /// The server stopping: tasks close their files and leave their state.
    stopping: Mutex<CancellationToken>,
}

/// A recording's task, as others stop it.
#[derive(Clone)]
struct Running {
    stop: CancellationToken,
    /// Why it was stopped ([`reason::STOPPED`] by its owners).
    why: Arc<Mutex<Option<&'static str>>>,
    /// The channel it records.
    channel_id: Option<i64>,
    /// The channel and source whose tuner it holds, or held last while it
    /// waits to hold one again: an administrator stopping either stops it.
    held: Arc<Mutex<Option<(i64, i64)>>>,
    /// It holds the tuner now.
    holding: Arc<std::sync::atomic::AtomicBool>,
    /// When its program ends: after, in its padding, it isn't counted
    /// among the [`plan::AT_ONCE`], as the plan counts programs alone.
    program_until: i64,
}

impl Running {
    fn new(channel_id: Option<i64>, program_until: i64) -> Self {
        Self {
            program_until,
            stop: CancellationToken::new(),
            why: Arc::default(),
            channel_id,
            held: Arc::default(),
            holding: Arc::default(),
        }
    }
}

impl Recorder {
    pub fn new(scanner: Arc<Scanner>, protected: Vec<PathBuf>, sessions: Arc<crate::playback::Sessions>) -> Self {
        Self {
            scanner,
            sessions,
            swept: Mutex::default(),
            salvaged: Mutex::default(),
            protected,
            poke: Notify::new(),
            running: Mutex::default(),
            tasks: TaskTracker::new(),
            stopping: Mutex::new(CancellationToken::new()),
        }
    }
}

/// A recording's row.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct RecordingRow {
    pub id: i64,
    pub channel_id: Option<i64>,
    pub channel_name: String,
    pub title: String,
    pub title_key: String,
    pub subtitle: Option<String>,
    pub description: Option<String>,
    pub categories: Option<String>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub program_key: Option<String>,
    pub start: i64,
    pub stop: i64,
    pub padding_before: i64,
    pub padding_after: i64,
    pub state: String,
    pub reason: Option<String>,
    pub conflict: bool,
    pub library_id: Option<i64>,
    pub path: Option<String>,
    pub bytes: i64,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub created_at: i64,
    pub tune_channel_id: Option<i64>,
    pub rec_start: Option<i64>,
    pub rec_stop: Option<i64>,
    pub root: Option<String>,
    pub file_size: Option<i64>,
    pub file_print: Option<String>,
    pub work_name: Option<String>,
}

impl RecordingRow {
    pub fn state(&self) -> State {
        match self.state.as_str() {
            "recording" => State::Recording,
            "done" => State::Done,
            "failed" => State::Failed,
            "canceled" => State::Canceled,
            "deleted" => State::Deleted,
            "missing" => State::Missing,
            _ => State::Scheduled,
        }
    }

    pub fn categories(&self) -> Vec<String> {
        self.categories.as_deref().and_then(|c| serde_json::from_str(c).ok()).unwrap_or_default()
    }

    /// When it starts and stops recording: as the plan placed it (its
    /// padding trimmed where a connection was needed), else padding and
    /// all; no longer than [`MAX_LENGTH`].
    pub fn window(&self) -> (i64, i64) {
        match (self.rec_start, self.rec_stop) {
            (Some(from), Some(until)) if from < until => (from, until.min(from + MAX_LENGTH)),
            _ => plan::padded(self.start, self.stop, self.padding_before, self.padding_after),
        }
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct OwnerRow {
    pub recording_id: i64,
    pub user_id: i64,
    pub rule_id: Option<i64>,
    pub canceled: bool,
    pub created_at: i64,
    /// They keep it: it isn't deleted for its age or for room.
    pub keep: bool,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct RuleRow {
    pub id: i64,
    pub user_id: i64,
    pub title: String,
    pub title_key: String,
    pub channel_id: Option<i64>,
    pub new_only: bool,
    pub padding_before: i64,
    pub padding_after: i64,
    pub created_at: i64,
}

/// What a program row gives the plan.
#[derive(sqlx::FromRow)]
struct ProgramFound {
    source_id: i64,
    guide_id: String,
    start: i64,
    stop: i64,
    title: String,
    subtitle: Option<String>,
    description: Option<String>,
    categories: Option<String>,
    season: Option<i64>,
    episode: Option<i64>,
    program_key: Option<String>,
    is_new: bool,
}

/// Where a recording goes: the library, its folder, and whether it is
/// named as a film.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Destination {
    pub library_id: i64,
    pub film: bool,
}

/// The library a recording of `categories` goes into, as the settings
/// say: a film into the movie library when there is one; anything into
/// the TV library, else the movie one as a film.
pub(crate) fn destination(settings: &LiveSettings, categories: &[String]) -> Option<Destination> {
    let film =
        categories.iter().any(|c| matches!(c.trim().to_lowercase().as_str(), "movie" | "movies" | "film" | "films"));
    match (settings.recordings_tv_library, settings.recordings_movie_library) {
        (_, Some(movies)) if film => Some(Destination { library_id: movies, film: true }),
        (Some(tv), _) => Some(Destination { library_id: tv, film: false }),
        (None, Some(movies)) => Some(Destination { library_id: movies, film: true }),
        (None, None) => None,
    }
}

fn internal(e: impl Into<anyhow::Error>) -> AppError {
    AppError::Internal(e.into())
}

/// How a recording's task ended.
#[derive(Debug, Default)]
struct Outcome {
    /// Something was missed: a gap, data dropped, a restart.
    gap: bool,
    /// Why it ended before its time, or never started.
    why: Option<&'static str>,
    /// The tuner was never had: why not.
    never: Option<&'static str>,
    /// The server is stopping: nothing is finished.
    shutdown: bool,
}

impl LiveTv {
    /// Starts the recorder's task, until `stopping`.
    pub fn start_recordings(self: &Arc<Self>, stopping: CancellationToken) {
        *self.recorder.stopping.lock() = stopping.clone();
        let this = self.clone();
        tokio::spawn(async move {
            this.fold_titles().await;
            loop {
                if this.settings().recording_enabled {
                    if let Err(err) = this.plan_recordings().await {
                        tracing::warn!("planning Live TV recordings failed: {err}");
                    }
                    if let Err(err) = this.start_due().await {
                        tracing::warn!("starting Live TV recordings failed: {err}");
                    }
                } else if let Err(err) = this.while_off().await {
                    tracing::warn!("stopping Live TV recordings failed: {err}");
                }
                let due = this.recorder.swept.lock().is_none_or(|at| at.elapsed() >= SWEEP_EVERY);
                if due {
                    *this.recorder.swept.lock() = Some(Instant::now());
                    if let Err(err) = this.sweep().await {
                        tracing::warn!("looking over Live TV recordings' files failed: {err}");
                    }
                }
                tokio::select! {
                    () = stopping.cancelled() => break,
                    () = this.recorder.poke.notified() => {}
                    () = tokio::time::sleep(TICK) => {}
                }
            }
        });
    }

    /// Waits a while for recordings to close their files, as the server stops.
    pub async fn stop_recordings(&self) {
        self.recorder.stopping.lock().cancel();
        self.recorder.tasks.close();
        let _ = tokio::time::timeout(Duration::from_secs(15), self.recorder.tasks.wait()).await;
    }

    /// Series, recordings or settings changed: the plan is made again now.
    pub fn recordings_changed(&self) {
        self.recorder.poke.notify_one();
    }

    /// Tells the owners of recordings `ids` (and administrators) that they changed.
    async fn tell_owners(&self, ids: &[i64]) {
        let mut users = HashSet::new();
        for id in ids {
            if let Ok(owners) = self.owners(*id).await {
                users.extend(owners.iter().map(|o| o.user_id));
            }
        }
        for user_id in users {
            self.events.send(ServerEvent::LiveRecordingsChanged { user_id });
        }
    }

    pub async fn owners(&self, id: i64) -> sqlx::Result<Vec<OwnerRow>> {
        sqlx::query_as("SELECT * FROM live_recording_owners WHERE recording_id = ? ORDER BY created_at, user_id")
            .bind(id)
            .fetch_all(&self.db.read)
            .await
    }

    pub async fn recording_row(&self, id: i64) -> sqlx::Result<Option<RecordingRow>> {
        sqlx::query_as("SELECT * FROM live_recordings WHERE id = ?").bind(id).fetch_optional(&self.db.read).await
    }

    /// Whether `user` may record: administrators always (whatever signed
    /// them in); others who may watch, as `recording` says.
    pub async fn may_record(&self, user: &AuthUser) -> bool {
        if user.is_admin || self.account_is_admin(user.id).await {
            return true;
        }
        if !self.may_watch(user).await {
            return false;
        }
        match self.settings().recording {
            Access::Admins => false,
            Access::Home => self.in_home(user.id).await,
            Access::Everyone => true,
        }
    }

    /// Whether account `user_id` may record (not when it is disabled or
    /// gone), each asked once in `known`.
    async fn may_record_cached(&self, known: &mut HashMap<i64, bool>, user_id: i64) -> Result<bool, AppError> {
        if let Some(may) = known.get(&user_id) {
            return Ok(*may);
        }
        let may = match AuthUser::load(&self.db, user_id).await.map_err(internal)? {
            Some(user) => self.may_record(&user).await,
            None => false,
        };
        known.insert(user_id, may);
        Ok(may)
    }

    /// The libraries newly chosen for recordings exist and are of their
    /// kind, and where recordings go takes files: the recordings folder
    /// when there is one (checked when it, or a library, or recording
    /// itself changes), else each library's first folder. What was chosen
    /// before isn't looked at again: a disk away for a while doesn't keep
    /// Live TV's other settings from being saved.
    /// `true` when the recordings folder was checked, and takes them: its
    /// folders may be made then ([`Self::attach_recordings_folder`]), not
    /// otherwise, so a disk away isn't stood in for by a folder made where
    /// it was.
    pub(crate) async fn check_recordings_libraries(
        &self,
        settings: &LiveSettings,
        before: &LiveSettings,
    ) -> Result<bool, AppError> {
        let chosen = [
            (settings.recordings_tv_library, before.recordings_tv_library, "shows", "TV"),
            (settings.recordings_movie_library, before.recordings_movie_library, "movies", "movie"),
        ];
        for (id, _, kind, named) in chosen {
            let Some(id) = id else { continue };
            let library = crate::library::get_library(&self.db, id).await.map_err(internal)?;
            if !library.is_some_and(|l| l.kind == kind) {
                return Err(AppError::bad_request(format!("recordings' {named} library isn't a {named} library")));
            }
        }
        let libraries_changed = settings.recordings_tv_library != before.recordings_tv_library
            || settings.recordings_movie_library != before.recordings_movie_library;
        if let Some(folder) = settings.recordings_folder.as_deref() {
            let changed = before.recordings_folder.as_deref() != Some(folder)
                || libraries_changed
                || (settings.recording_enabled && !before.recording_enabled);
            if changed {
                let found =
                    self.check_folder(folder, settings.recordings_tv_library, settings.recordings_movie_library).await;
                if let Some(problem) = found.problem {
                    return Err(AppError::ConflictAs(
                        "recordings_folder",
                        format!("recordings can't be written in {folder}: {problem}"),
                    ));
                }
            }
            return Ok(changed);
        }
        for (id, was, _, named) in chosen {
            let Some(id) = id.filter(|id| was != Some(*id)) else { continue };
            let found = self.check_library_folder(id).await;
            if let Some(problem) = found.and_then(|f| f.problem) {
                return Err(AppError::ConflictAs(
                    "recordings_folder",
                    format!("recordings can't be written in the {named} library's folder: {problem}"),
                ));
            }
        }
        Ok(false)
    }

    /// Whether folder `path` takes recordings, as the recordings folder for
    /// TV library `tv` and movie library `movies` ([`folder::check`]).
    pub async fn check_folder(&self, path: &str, tv: Option<i64>, movies: Option<i64>) -> folder::FolderCheck {
        let mut targets: Vec<(&'static str, i64)> = Vec::new();
        if let Some(tv) = tv {
            targets.push((SHOWS_FOLDER, tv));
        }
        if let Some(movies) = movies {
            targets.push((MOVIES_FOLDER, movies));
        }
        self.run_check(path.to_owned(), targets, false).await
    }

    /// Whether library `library_id`'s first folder takes recordings.
    pub async fn check_library_folder(&self, library_id: i64) -> Option<folder::FolderCheck> {
        let library = crate::library::get_library(&self.db, library_id).await.ok().flatten()?;
        let first = library.paths().into_iter().next()?;
        Some(self.run_check(first.to_string_lossy().into_owned(), Vec::new(), true).await)
    }

    async fn run_check(
        &self,
        path: String,
        targets: Vec<(&'static str, i64)>,
        must_exist: bool,
    ) -> folder::FolderCheck {
        let libraries: Vec<folder::LibraryFolders> = crate::library::list_libraries(&self.db)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|l| folder::LibraryFolders { id: l.id, folders: l.paths() })
            .collect();
        let protected = self.recorder.protected.clone();
        let data_dir = protected.first().cloned().unwrap_or_default();
        let checked = crate::util::blocking(move || {
            let mounts = crate::network::in_container().then(|| crate::folders::mounts(&data_dir));
            let cx = folder::Context {
                protected: &protected,
                libraries: &libraries,
                targets: &targets,
                mounts: mounts.as_deref(),
                must_exist,
            };
            let mut found = folder::check(&path, &cx);
            if matches!(found.problem, Some("read_only" | "denied" | "not_mounted" | "write_failed")) {
                found.hint = folder::hint(Path::new(&path));
            }
            Ok::<_, anyhow::Error>(found)
        })
        .await;
        checked.unwrap_or_default()
    }

    /// The recordings folder's folders for the libraries chosen, made, and
    /// added to those libraries' folders unless one of them holds it: the
    /// libraries whose folders changed, to be scanned.
    pub(crate) async fn attach_recordings_folder(&self, settings: &LiveSettings) -> Result<Vec<i64>, AppError> {
        let Some(folder) = settings.recordings_folder.clone() else { return Ok(Vec::new()) };
        let chosen =
            [(settings.recordings_tv_library, SHOWS_FOLDER), (settings.recordings_movie_library, MOVIES_FOLDER)];
        let mut changed = Vec::new();
        for (library_id, name) in chosen {
            let Some(library_id) = library_id else { continue };
            let Some(library) = crate::library::get_library(&self.db, library_id).await.map_err(internal)? else {
                continue;
            };
            let (root, name) = (PathBuf::from(&folder), name.to_owned());
            let made = crate::util::blocking(move || {
                std::fs::create_dir_all(&root)?;
                paths::make_folders(&root, std::slice::from_ref(&name))?;
                Ok::<_, anyhow::Error>(root.join(name))
            })
            .await
            .map_err(|err| AppError::ConflictAs("recordings_folder", format!("{err:#}")))?;
            let mut folders = library.paths();
            let real = made.canonicalize().unwrap_or_else(|_| made.clone());
            if folders.iter().any(|f| real.starts_with(f.canonicalize().unwrap_or_else(|_| f.clone()))) {
                continue;
            }
            folders.push(made);
            let json: Vec<String> = folders.iter().map(|f| f.to_string_lossy().into_owned()).collect();
            sqlx::query("UPDATE libraries SET paths = ? WHERE id = ?")
                .bind(serde_json::to_string(&json).map_err(internal)?)
                .bind(library_id)
                .execute(&self.db.write)
                .await
                .map_err(internal)?;
            tracing::info!(library = library_id, "the recordings folder was added to a library's folders");
            changed.push(library_id);
        }
        Ok(changed)
    }

    /// The folder library `library_id` must keep while it takes recordings
    /// in the recordings folder: its `TV Shows` or `Movies`.
    pub fn recordings_folder_of(&self, library_id: i64) -> Option<PathBuf> {
        let settings = self.settings();
        let folder = PathBuf::from(settings.recordings_folder.as_deref()?);
        if settings.recordings_tv_library == Some(library_id) {
            Some(folder.join(SHOWS_FOLDER))
        } else if settings.recordings_movie_library == Some(library_id) {
            Some(folder.join(MOVIES_FOLDER))
        } else {
            None
        }
    }

    /// The settings changed: the files are looked over again soon, as the
    /// days recordings are kept may have.
    pub(crate) fn settings_changed(&self) {
        *self.recorder.swept.lock() = None;
    }

    /// Library `library_id` was deleted: recordings no longer go into it.
    pub async fn library_removed(&self, library_id: i64) {
        let mut settings = (*self.settings()).clone();
        let before = settings.clone();
        if settings.recordings_tv_library == Some(library_id) {
            settings.recordings_tv_library = None;
        }
        if settings.recordings_movie_library == Some(library_id) {
            settings.recordings_movie_library = None;
        }
        if settings != before
            && let Err(err) = self.store_settings(settings).await
        {
            tracing::warn!("Live TV's settings weren't saved after a library was deleted: {err}");
        }
    }

    /// Folds the titles of programs read before titles were folded, once:
    /// a batch of rows at a time, each found by its key (a title at a time
    /// would read every row left for each title).
    async fn fold_titles(&self) {
        loop {
            let rows: Vec<(i64, String, i64, String)> = match sqlx::query_as(
                "SELECT source_id, guide_id, start, title FROM live_programs WHERE title_key IS NULL LIMIT 2000",
            )
            .fetch_all(&self.db.read)
            .await
            {
                Ok(rows) if !rows.is_empty() => rows,
                _ => return,
            };
            let folded = async {
                let mut tx = self.db.write.begin().await?;
                for (source_id, guide_id, start, title) in &rows {
                    sqlx::query(
                        "UPDATE live_programs SET title_key = ? WHERE source_id = ? AND guide_id = ? AND start = ?",
                    )
                    .bind(plan::fold(title))
                    .bind(source_id)
                    .bind(guide_id)
                    .bind(start)
                    .execute(&mut *tx)
                    .await?;
                }
                tx.commit().await
            };
            if let Err(err) = folded.await {
                tracing::warn!("folding the guide's titles failed: {err}");
                return;
            }
        }
    }

    /// Makes the plan and does what it says.
    async fn plan_recordings(&self) -> Result<(), AppError> {
        let at = now();
        let lineup = self.lineup().await?;
        // The series of those who may record now.
        let all_rules: Vec<RuleRow> =
            sqlx::query_as("SELECT * FROM live_recording_rules").fetch_all(&self.db.read).await.map_err(internal)?;
        let mut allowed: HashMap<i64, bool> = HashMap::new();
        let mut rules = Vec::new();
        for r in &all_rules {
            if self.may_record_cached(&mut allowed, r.user_id).await? {
                rules.push(plan::Rule {
                    id: r.id,
                    user_id: r.user_id,
                    title_key: r.title_key.clone(),
                    channel_id: r.channel_id,
                    new_only: r.new_only,
                    padding_before: r.padding_before,
                    padding_after: r.padding_after,
                    created_at: r.created_at,
                });
            }
        }
        // The recordings: those to come, and those of the series' titles.
        let rows: Vec<RecordingRow> = sqlx::query_as(
            "SELECT * FROM live_recordings WHERE state IN ('scheduled', 'recording') OR (state = 'canceled' AND stop > ?) \
             OR title_key IN (SELECT title_key FROM live_recording_rules)",
        )
        .bind(at)
        .fetch_all(&self.db.read)
        .await
        .map_err(internal)?;
        let ids: HashSet<i64> = rows.iter().map(|r| r.id).collect();
        let mut owners: HashMap<i64, Vec<plan::Owner>> = HashMap::new();
        let owner_rows: Vec<OwnerRow> =
            sqlx::query_as("SELECT * FROM live_recording_owners").fetch_all(&self.db.read).await.map_err(internal)?;
        for o in owner_rows.into_iter().filter(|o| ids.contains(&o.recording_id)) {
            // Someone who may no longer record has none placed on the tuners
            // (the recorder doesn't start theirs): as if they had let it go,
            // for this plan only.
            let may = o.canceled || self.may_record_cached(&mut allowed, o.user_id).await?;
            owners.entry(o.recording_id).or_default().push(plan::Owner {
                user_id: o.user_id,
                rule_id: o.rule_id,
                canceled: o.canceled || !may,
                since: o.created_at,
            });
        }
        let recordings: Vec<plan::Recording> = rows
            .iter()
            .map(|r| plan::Recording {
                id: r.id,
                channel_id: r.channel_id,
                start: r.start,
                stop: r.stop,
                padding_before: r.padding_before,
                padding_after: r.padding_after,
                state: r.state(),
                conflict: r.conflict,
                title_key: r.title_key.clone(),
                subtitle: r.subtitle.clone(),
                season: r.season,
                episode: r.episode,
                program_key: r.program_key.clone(),
                owners: owners.remove(&r.id).unwrap_or_default(),
                tune_channel_id: r.tune_channel_id,
                rec: r.rec_start.zip(r.rec_stop),
            })
            .collect();
        // The guide: the series' titles from now on, and around the series'
        // recordings to come, by the channels shown.
        let mut by_key: HashMap<(i64, &str), Vec<&ChannelRow>> = HashMap::new();
        for c in lineup.shown() {
            if let Some(key) = c.guide_key() {
                by_key.entry((c.source_id, key)).or_default().push(c);
            }
        }
        let by_id: HashMap<i64, &ChannelRow> = lineup.rows.iter().map(|c| (c.id, c)).collect();
        let mut found: Vec<ProgramFound> = Vec::new();
        let keys: HashSet<&str> = rules.iter().map(|r| r.title_key.as_str()).collect();
        for key in keys {
            found.extend(
                sqlx::query_as::<_, ProgramFound>("SELECT * FROM live_programs WHERE title_key = ? AND stop > ?")
                    .bind(key)
                    .bind(at)
                    .fetch_all(&self.db.read)
                    .await
                    .map_err(internal)?,
            );
        }
        let followed = recordings.iter().filter(|r| {
            r.state == State::Scheduled && r.start > at && r.owners.iter().any(|o| !o.canceled && o.rule_id.is_some())
        });
        for r in followed {
            let Some(c) = r.channel_id.and_then(|id| by_id.get(&id)) else { continue };
            let Some(key) = c.guide_key() else { continue };
            found.extend(
                sqlx::query_as::<_, ProgramFound>(
                    "SELECT * FROM live_programs WHERE source_id = ? AND guide_id = ? AND stop > ? AND start < ?",
                )
                .bind(c.source_id)
                .bind(key)
                .bind(r.start - plan::MOVED_WITHIN)
                .bind(r.stop + plan::MOVED_WITHIN)
                .fetch_all(&self.db.read)
                .await
                .map_err(internal)?,
            );
        }
        let mut airings: Vec<plan::Airing> = Vec::new();
        let mut seen = HashSet::new();
        for p in &found {
            for c in by_key.get(&(p.source_id, p.guide_id.as_str())).into_iter().flatten() {
                if !seen.insert((c.id, p.start)) {
                    continue;
                }
                airings.push(plan::Airing {
                    channel_id: c.id,
                    start: p.start,
                    stop: p.stop,
                    title: p.title.clone(),
                    title_key: plan::fold(&p.title),
                    subtitle: p.subtitle.clone(),
                    description: p.description.clone(),
                    categories: p.categories.as_deref().and_then(|c| serde_json::from_str(c).ok()).unwrap_or_default(),
                    season: p.season,
                    episode: p.episode,
                    program_key: p.program_key.clone(),
                    is_new: p.is_new,
                });
            }
        }
        // Where each channel can be recorded, and each source's connections.
        let mut channels: HashMap<i64, plan::Placement> = HashMap::new();
        let involved = airings.iter().map(|a| a.channel_id).chain(recordings.iter().filter_map(|r| r.channel_id));
        for id in involved {
            if channels.contains_key(&id) {
                continue;
            }
            let Some(c) = by_id.get(&id) else { continue };
            let on = std::iter::once(*c).chain(lineup.twins(c)).map(|c| (c.id, c.source_id)).collect();
            channels.insert(id, plan::Placement { on });
        }
        let sources: HashMap<i64, i64> = self
            .source_rows()
            .await
            .map_err(internal)?
            .into_iter()
            .filter(|s| s.enabled)
            .map(|s| (s.id, s.max_connections))
            .collect();
        // The channel each recording under way holds the tuner of.
        let holding: HashMap<i64, i64> = self
            .recorder
            .running
            .lock()
            .iter()
            .filter(|(_, r)| r.holding.load(std::sync::atomic::Ordering::Relaxed))
            .filter_map(|(id, r)| r.held.lock().map(|(channel, _)| (*id, channel)))
            .collect();
        let changes = plan::plan(&plan::World {
            now: at,
            rules: &rules,
            airings: &airings,
            recordings: &recordings,
            channels: &channels,
            sources: &sources,
            holding: &holding,
        });
        let changed = self.apply(&changes, &by_id).await?;
        let cleaned = self.clean_up(at).await?;
        let told: Vec<i64> = changed.into_iter().chain(cleaned).collect();
        if !told.is_empty() {
            self.tell_owners(&told).await;
        }
        Ok(())
    }

    /// Does what the plan says: the recordings it changed.
    async fn apply(&self, changes: &[Change], channels: &HashMap<i64, &ChannelRow>) -> Result<Vec<i64>, AppError> {
        if changes.is_empty() {
            return Ok(Vec::new());
        }
        let at = now();
        let mut tx = self.db.write.begin().await.map_err(internal)?;
        let mut changed = Vec::new();
        for change in changes {
            match change {
                Change::Conflict { id, conflict } => {
                    sqlx::query("UPDATE live_recordings SET conflict = ? WHERE id = ?")
                        .bind(conflict)
                        .bind(id)
                        .execute(&mut *tx)
                        .await
                        .map_err(internal)?;
                    changed.push(*id);
                }
                Change::Move { id, to } => {
                    tracing::info!(recording = id, "a recording's airing moved in the guide: following it");
                    sqlx::query(
                        "UPDATE OR IGNORE live_recordings SET start = ?, stop = ?, title = ?, subtitle = ?, description = ?, \
                         season = ?, episode = ?, program_key = ?, rec_start = NULL, rec_stop = NULL \
                         WHERE id = ? AND state = 'scheduled'",
                    )
                    .bind(to.start)
                    .bind(to.stop)
                    .bind(&to.title)
                    .bind(&to.subtitle)
                    .bind(&to.description)
                    .bind(to.season)
                    .bind(to.episode)
                    .bind(&to.program_key)
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(internal)?;
                    changed.push(*id);
                }
                Change::Place { id, channel_id, window } => {
                    sqlx::query(
                        "UPDATE live_recordings SET tune_channel_id = ?, rec_start = ?, rec_stop = ? \
                         WHERE id = ? AND state IN ('scheduled', 'recording')",
                    )
                    .bind(channel_id)
                    .bind(window.0)
                    .bind(window.1)
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(internal)?;
                }
                Change::Schedule { airing, user_id, rule_id, padding_before, padding_after, conflict, place } => {
                    let name =
                        channels.get(&airing.channel_id).map(|c| c.display_name().to_owned()).unwrap_or_default();
                    let padding = (*padding_before, *padding_after);
                    let id = upsert(&mut tx, airing, &name, padding, *conflict, *place, at).await?;
                    sqlx::query(
                        "INSERT INTO live_recording_owners (recording_id, user_id, rule_id, canceled, created_at) \
                         VALUES (?, ?, ?, 0, ?) ON CONFLICT DO NOTHING",
                    )
                    .bind(id)
                    .bind(user_id)
                    .bind(rule_id)
                    .bind(at)
                    .execute(&mut *tx)
                    .await
                    .map_err(internal)?;
                    changed.push(id);
                }
            }
        }
        tx.commit().await.map_err(internal)?;
        Ok(changed)
    }

    /// Recordings nobody wants any more go: scheduled ones are canceled,
    /// those over are forgotten, and canceled or failed ones a while after.
    async fn clean_up(&self, at: i64) -> Result<Vec<i64>, AppError> {
        let canceled: Vec<i64> = sqlx::query_scalar(
            "UPDATE live_recordings SET state = 'canceled', ended_at = ? WHERE state = 'scheduled' AND NOT EXISTS \
             (SELECT 1 FROM live_recording_owners o WHERE o.recording_id = live_recordings.id AND o.canceled = 0) \
             RETURNING id",
        )
        .bind(at)
        .fetch_all(&self.db.write)
        .await
        .map_err(internal)?;
        // Done ones stay without owners: their file is still there, still
        // counts, and still expires; administrators see them.
        sqlx::query(
            "DELETE FROM live_recordings WHERE COALESCE(reason, '') <> 'not_moved' AND \
             ((state IN ('failed', 'canceled', 'deleted') AND NOT EXISTS \
             (SELECT 1 FROM live_recording_owners o WHERE o.recording_id = live_recordings.id)) \
             OR (state IN ('failed', 'canceled', 'deleted') AND stop < ?))",
        )
        .bind(at - KEPT)
        .execute(&self.db.write)
        .await
        .map_err(internal)?;
        Ok(canceled)
    }

    /// Recording is turned off: those under way stop (what they recorded goes
    /// into the library), and those whose time passes meanwhile fail.
    async fn while_off(&self) -> Result<(), AppError> {
        let ids: Vec<i64> = self.recorder.running.lock().keys().copied().collect();
        for id in ids {
            self.stop_recording(id, reason::RECORDING_OFF);
        }
        let at = now();
        let missed: Vec<i64> = sqlx::query_scalar(
            "UPDATE live_recordings SET state = 'failed', reason = ?, ended_at = ? \
             WHERE state = 'scheduled' AND COALESCE(rec_stop, stop + padding_after) <= ? RETURNING id",
        )
        .bind(reason::RECORDING_OFF)
        .bind(at)
        .bind(at)
        .fetch_all(&self.db.write)
        .await
        .map_err(internal)?;
        let cleaned = self.clean_up(at).await?;
        let told: Vec<i64> = missed.into_iter().chain(cleaned).collect();
        if !told.is_empty() {
            self.tell_owners(&told).await;
        }
        Ok(())
    }

    /// Starts the task of each recording due soon whose task isn't running,
    /// and finishes those whose time passed while the server was stopped.
    async fn start_due(self: &Arc<Self>) -> Result<(), AppError> {
        let at = now();
        let due: Vec<RecordingRow> = sqlx::query_as(
            "SELECT * FROM live_recordings WHERE state IN ('scheduled', 'recording') AND start - padding_before <= ? \
             ORDER BY start",
        )
        .bind(at + LEAD)
        .fetch_all(&self.db.read)
        .await
        .map_err(internal)?;
        for row in due {
            if self.recorder.running.lock().contains_key(&row.id) {
                continue;
            }
            let owners = self.owners(row.id).await.map_err(internal)?;
            let wanted = owners.iter().any(|o| !o.canceled);
            let passed = row.window().1 <= at;
            if row.state() == State::Recording && (passed || !wanted || self.taker(row.id).await.is_none()) {
                // Recording when the server stopped, and over since, let go,
                // or for nobody who may record now: what was written is kept.
                let outcome = Outcome { gap: true, why: (!passed).then_some(reason::STOPPED), ..Outcome::default() };
                self.finish(&row, outcome).await;
                continue;
            }
            if !wanted {
                // Canceled by the plan's clean-up.
                continue;
            }
            if passed {
                // Its time passed while the server was stopped, or the tuners were others'.
                self.fail(&row, if row.conflict { reason::NO_TUNER } else { reason::INTERRUPTED }).await;
                continue;
            }
            // In conflict, it waits: the tuners are for the recordings placed
            // before it, until the plan finds it room.
            if row.conflict && row.state() == State::Scheduled {
                continue;
            }
            if self.recorder.running.lock().values().filter(|r| r.program_until > at).count() >= plan::AT_ONCE {
                break;
            }
            let running = Running::new(row.channel_id, row.stop);
            self.recorder.running.lock().insert(row.id, running.clone());
            let this = self.clone();
            self.recorder.tasks.spawn(async move {
                // Gone from those running however the task ends, a panic too.
                struct Ran(Arc<LiveTv>, i64);
                impl Drop for Ran {
                    fn drop(&mut self) {
                        self.0.recorder.running.lock().remove(&self.1);
                        self.0.recordings_changed();
                    }
                }
                let _ran = Ran(this.clone(), row.id);
                this.record(row, running).await;
            });
        }
        Ok(())
    }

    /// An administrator stopped channel `channel_id`, or every channel of
    /// source `source_id`: the recordings of it, or holding its tuner, or
    /// that held it last and wait to hold it again, stop.
    pub fn stop_recordings_of(&self, channel_id: Option<i64>, source_id: Option<i64>) {
        let ids: Vec<i64> = self
            .recorder
            .running
            .lock()
            .iter()
            .filter(|(_, r)| {
                let held = *r.held.lock();
                channel_id.is_some_and(|c| r.channel_id == Some(c) || held.is_some_and(|(h, _)| h == c))
                    || source_id.is_some_and(|s| held.is_some_and(|(_, hs)| hs == s))
            })
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            self.stop_recording(id, reason::STOPPED);
        }
    }

    /// Stops recording `id` if it is recording: `why` is said of it.
    pub fn stop_recording(&self, id: i64, why: &'static str) -> bool {
        let running = self.recorder.running.lock().get(&id).cloned();
        match running {
            Some(r) => {
                *r.why.lock() = Some(why);
                r.stop.cancel();
                true
            }
            None => false,
        }
    }

    async fn set_state(&self, id: i64, state: &str, reason: Option<&str>) {
        let result = sqlx::query("UPDATE live_recordings SET state = ?, reason = ?, ended_at = ? WHERE id = ?")
            .bind(state)
            .bind(reason)
            .bind(now())
            .bind(id)
            .execute(&self.db.write)
            .await;
        if let Err(err) = result {
            tracing::warn!(recording = id, "a recording's state wasn't saved: {err}");
        }
        self.tell_owners(&[id]).await;
    }

    async fn fail(&self, row: &RecordingRow, why: &str) {
        tracing::info!(recording = row.id, "a recording failed: {why}");
        self.set_state(row.id, "failed", Some(why)).await;
    }

    /// The channel and its copies, with their sources, as watching tunes them.
    async fn tunes_of(&self, id: i64) -> Result<Vec<(ChannelRow, SourceOf)>, AppError> {
        let row = self.channel_row(id).await?;
        // Hidden since it was scheduled: nobody may watch it, nor record it.
        if row.hidden {
            return Err(AppError::not_found(format!("channel {id} is hidden")));
        }
        let twins = self.twins(&row).await?;
        let mut out = Vec::with_capacity(1 + twins.len());
        for channel in std::iter::once(row).chain(twins) {
            match self.source_of(&channel).await {
                Ok(source) => out.push((channel, source)),
                Err(AppError::NotFound(_)) if !out.is_empty() => continue,
                Err(err) => return Err(err),
            }
        }
        Ok(out)
    }

    /// The owner whose rights the recording takes a connection with: an
    /// administrator among them, else the first to ask for it. Only those
    /// who may record now count: taking it away (or disabling the account)
    /// stops what they scheduled from holding a tuner.
    async fn taker(&self, id: i64) -> Option<(i64, String, bool)> {
        let owners = self.owners(id).await.ok()?;
        let mut first = None;
        for o in owners.iter().filter(|o| !o.canceled) {
            let Some(user) = AuthUser::load(&self.db, o.user_id).await.ok().flatten() else { continue };
            if !self.may_record(&user).await {
                continue;
            }
            let admin = user.is_admin;
            if admin {
                return Some((user.id, user.username, true));
            }
            first.get_or_insert((user.id, user.username, false));
        }
        first
    }

    /// The folder of library `library_id` recordings are written below:
    /// the recordings folder's own for its kind when there is one, else the
    /// library's first folder.
    async fn root_of(&self, library_id: i64) -> Option<PathBuf> {
        let library = crate::library::get_library(&self.db, library_id).await.ok().flatten()?;
        if let Some(folder) = self.settings().recordings_folder.as_deref() {
            return Some(PathBuf::from(folder).join(folder_of_kind(&library.kind)));
        }
        library.paths().into_iter().next()
    }

    /// Where recording `row` is written: below the folder it began in, once
    /// it began, else below its library's as the settings say now.
    async fn root_for(&self, row: &RecordingRow) -> Option<(i64, PathBuf)> {
        let library_id = match row.library_id {
            Some(library_id) => library_id,
            None => destination(&self.settings(), &row.categories())?.library_id,
        };
        match row.root.as_deref() {
            Some(root) => Some((library_id, PathBuf::from(root))),
            None => Some((library_id, self.root_of(library_id).await?)),
        }
    }

    /// Whether a recording below `root` may write `ahead` bytes more: the
    /// disk keeps the free space the settings ask for, and recordings stay
    /// within the most they may take. Recordings are deleted to make room
    /// when the settings say so. A disk whose free space can't be read is
    /// written on (within the most recordings take): one that fills says
    /// so, and what was recorded is kept.
    async fn room(&self, root: &Path, ahead: u64, recording: i64) -> Result<(), &'static str> {
        let settings = self.settings();
        let max = u64::from(settings.recordings_max_gb) * GB;
        for pass in 0..2 {
            let space = {
                let root = root.to_path_buf();
                crate::util::blocking(move || Ok::<_, anyhow::Error>(paths::disk_space(&root)?)).await
            };
            let (free, total) = match space {
                Ok((free, total)) => (Some(free), (total > 0).then_some(total)),
                Err(err) => {
                    tracing::debug!("the free space of a recordings folder can't be read: {err:#}");
                    (None, None)
                }
            };
            let min_free = settings.min_free_bytes(total);
            let used = self.used_bytes().await;
            let short_free = free.map_or(0, |free| (min_free + ahead).saturating_sub(free));
            let short_max = if max > 0 { (used + ahead).saturating_sub(max) } else { 0 };
            if short_free == 0 && short_max == 0 {
                return Ok(());
            }
            if pass == 1 || !settings.recordings_make_room {
                return Err(if short_free > 0 { reason::DISK_FULL } else { reason::OVER_LIMIT });
            }
            self.make_room(root, short_free, short_max, recording).await;
        }
        Err(reason::DISK_FULL)
    }

    /// The bytes recordings take: those done, and those recording.
    async fn used_bytes(&self) -> u64 {
        sqlx::query_scalar::<_, i64>(
            "SELECT COALESCE(SUM(COALESCE(file_size, bytes)), 0) FROM live_recordings \
             WHERE state IN ('done', 'recording') OR (state = 'failed' AND reason = 'not_moved')",
        )
        .fetch_one(&self.db.read)
        .await
        .map_or(0, |b| u64::try_from(b).unwrap_or(0))
    }

    /// Deletes the oldest recordings done that nobody keeps nor plays, a
    /// few at a time: `free` bytes on the disk of `root` (only those there
    /// free any), and `under_max` bytes anywhere.
    async fn make_room(&self, root: &Path, free: u64, under_max: u64, recording: i64) {
        let (mut free, mut under_max) = (free, under_max);
        let mut deleted = 0;
        // Oldest first, a page at a time: those on another disk, played or
        // that can't be deleted are passed over, and the next page looked at.
        let mut after = (i64::MIN, i64::MIN);
        for _ in 0..ROOM_PAGES {
            if (free == 0 && under_max == 0) || deleted >= ROOM_AT_ONCE {
                break;
            }
            let candidates: Vec<RecordingRow> = match sqlx::query_as(
                "SELECT * FROM live_recordings r WHERE state = 'done' AND path IS NOT NULL AND NOT EXISTS \
                 (SELECT 1 FROM live_recording_owners o WHERE o.recording_id = r.id AND o.keep AND NOT o.canceled) \
                 AND (COALESCE(ended_at, stop), id) > (?, ?) ORDER BY COALESCE(ended_at, stop), id LIMIT 100",
            )
            .bind(after.0)
            .bind(after.1)
            .fetch_all(&self.db.read)
            .await
            {
                Ok(rows) => rows,
                Err(err) => {
                    tracing::warn!("recordings to make room with weren't read: {err}");
                    return;
                }
            };
            let Some(last) = candidates.last() else { break };
            after = (last.ended_at.unwrap_or(last.stop), last.id);
            for row in candidates {
                if (free == 0 && under_max == 0) || deleted >= ROOM_AT_ONCE {
                    break;
                }
                // On the disk written on: its file's, or its folder's.
                let here = {
                    let root = root.to_path_buf();
                    let of = row.path.clone().or_else(|| row.root.clone()).map(PathBuf::from);
                    crate::util::blocking(move || {
                        Ok::<_, anyhow::Error>(of.is_some_and(|of| paths::same_disk(&of, &root)))
                    })
                    .await
                    .unwrap_or(false)
                };
                // Elsewhere, it frees nothing on this disk.
                if under_max == 0 && !here {
                    continue;
                }
                let size = u64::try_from(row.file_size.unwrap_or(row.bytes)).unwrap_or(0);
                match self.delete_file_of(&row, reason::MADE_ROOM).await {
                    Ok(true) => {
                        tracing::info!(
                            recording = row.id,
                            for_recording = recording,
                            "a recording was deleted to make room"
                        );
                        deleted += 1;
                        under_max = under_max.saturating_sub(size);
                        if here {
                            free = free.saturating_sub(size);
                        }
                    }
                    Ok(false) => {}
                    Err(err) => tracing::warn!(recording = row.id, "a recording wasn't deleted to make room: {err:#}"),
                }
            }
        }
    }

    /// The media file ids played now.
    fn played_files(&self) -> HashSet<i64> {
        self.recorder.sessions.active().iter().map(|s| s.file_id).collect()
    }

    /// Deletes recording `row`'s file, and marks it deleted for `why`:
    /// `Ok(false)` when it is played now. Only Pley's own recording is
    /// deleted: below the folder it was written in, the same size, with
    /// the same fingerprint. A file not there, or not that one, isn't
    /// deleted, and the recording is forgotten as missing.
    async fn delete_file_of(&self, row: &RecordingRow, why: &str) -> anyhow::Result<bool> {
        let Some(path) = row.path.clone() else { return Ok(false) };
        let file_id: Option<i64> = sqlx::query_scalar("SELECT id FROM media_files WHERE path = ?")
            .bind(&path)
            .fetch_optional(&self.db.read)
            .await?;
        if file_id.is_some_and(|id| self.played_files().contains(&id)) {
            return Ok(false);
        }
        let roots: Vec<PathBuf> = match (&row.root, row.library_id) {
            (Some(root), _) => vec![PathBuf::from(root)],
            (None, Some(library_id)) => {
                crate::library::get_library(&self.db, library_id).await?.map(|l| l.paths()).unwrap_or_default()
            }
            (None, None) => Vec::new(),
        };
        let (size, print) = (row.file_size, row.file_print.clone());
        let file = PathBuf::from(&path);
        let removed = crate::util::blocking(move || {
            Ok::<_, anyhow::Error>(remove_own_file(&file, &roots, size, print.as_deref())?)
        })
        .await?;
        let state = match removed {
            Removed::Deleted => "deleted",
            Removed::NotOurs => "missing",
        };
        sqlx::query("UPDATE live_recordings SET state = ?, reason = ? WHERE id = ? AND state = 'done'")
            .bind(state)
            .bind(if state == "deleted" { Some(why) } else { None })
            .bind(row.id)
            .execute(&self.db.write)
            .await?;
        if let Some(library_id) = row.library_id {
            self.recorder.scanner.enqueue_changes(library_id, vec![PathBuf::from(path)]);
        }
        self.tell_owners(&[row.id]).await;
        Ok(removed == Removed::Deleted)
    }

    /// Looks the recordings' files over: those done whose file is gone are
    /// missing, and back when it is; those past the days kept are deleted;
    /// files left in work folders are moved into their library, or go.
    async fn sweep(&self) -> Result<(), AppError> {
        // Done or missing: is the file there? Only said when its folder
        // can be read: a disk away doesn't make recordings missing.
        let rows: Vec<RecordingRow> =
            sqlx::query_as("SELECT * FROM live_recordings WHERE state IN ('done', 'missing') AND path IS NOT NULL")
                .fetch_all(&self.db.read)
                .await
                .map_err(internal)?;
        let mut changed = Vec::new();
        for row in &rows {
            let path = PathBuf::from(row.path.as_deref().unwrap_or_default());
            // Recordings from before roots were kept: their library's
            // folder holding the file. Without one, nothing is said.
            let root = match (&row.root, row.library_id) {
                (Some(root), _) => Some(PathBuf::from(root)),
                (None, Some(library_id)) => crate::library::get_library(&self.db, library_id)
                    .await
                    .ok()
                    .flatten()
                    .and_then(|l| l.paths().into_iter().find(|f| path.starts_with(f))),
                (None, None) => None,
            };
            let Some(root) = root else { continue };
            let root = Some(root);
            let size = row.file_size.and_then(|s| u64::try_from(s).ok());
            let seen =
                crate::util::blocking(move || Ok::<_, anyhow::Error>(file_seen(&path, root.as_deref(), size))).await;
            let next = match (seen.unwrap_or(Seen::Unknown), row.state()) {
                (Seen::Gone, State::Done) => "missing",
                (Seen::There, State::Missing) => "done",
                _ => continue,
            };
            sqlx::query("UPDATE live_recordings SET state = ? WHERE id = ?")
                .bind(next)
                .bind(row.id)
                .execute(&self.db.write)
                .await
                .map_err(internal)?;
            changed.push(row.id);
        }
        // Past the days kept: deleted, unless kept or played; twenty at a
        // time, so a clock set far ahead takes hours to, not one sweep. Those
        // that can't be deleted now (open elsewhere, a share away) are passed
        // over, so they never hold up the rest.
        let settings = self.settings();
        if settings.recording_enabled && settings.recordings_keep_days > 0 {
            let before = now() - i64::from(settings.recordings_keep_days) * 86_400;
            let (mut deleted, mut after) = (0, (i64::MIN, 0_i64));
            'pages: for _ in 0..ROOM_PAGES {
                let old: Vec<RecordingRow> = sqlx::query_as(
                    "SELECT * FROM live_recordings r WHERE state = 'done' AND COALESCE(ended_at, stop) < ? \
                     AND (COALESCE(ended_at, stop), id) > (?, ?) AND NOT EXISTS \
                     (SELECT 1 FROM live_recording_owners o WHERE o.recording_id = r.id AND o.keep AND NOT o.canceled) \
                     ORDER BY COALESCE(ended_at, stop), id LIMIT 100",
                )
                .bind(before)
                .bind(after.0)
                .bind(after.1)
                .fetch_all(&self.db.read)
                .await
                .map_err(internal)?;
                let Some(last) = old.last() else { break };
                after = (last.ended_at.unwrap_or(last.stop), last.id);
                for row in old {
                    match self.delete_file_of(&row, reason::EXPIRED).await {
                        Ok(true) => {
                            tracing::info!(recording = row.id, "a recording was deleted past the days kept");
                            deleted += 1;
                            if deleted >= 20 {
                                break 'pages;
                            }
                        }
                        Ok(false) => {}
                        // Open elsewhere (Windows): tried again next time.
                        Err(err) => tracing::warn!(recording = row.id, "an old recording wasn't deleted: {err:#}"),
                    }
                }
            }
        }
        // Files left in work folders.
        let roots: HashSet<String> =
            sqlx::query_scalar::<_, String>("SELECT DISTINCT root FROM live_recordings WHERE root IS NOT NULL")
                .fetch_all(&self.db.read)
                .await
                .map_err(internal)?
                .into_iter()
                .collect();
        for root in roots {
            let root = PathBuf::from(root);
            let listed = {
                let root = root.clone();
                crate::util::blocking(move || Ok::<_, anyhow::Error>(work_files(&root))).await.unwrap_or_default()
            };
            for (id, token, path, age) in listed {
                let row = self.recording_row(id).await.map_err(internal)?;
                // Only a work file of this server's own recording, named as
                // it was when it started: another server's (one folder for
                // two), or one of an id given again, is left alone.
                let Some(r) = row.filter(|r| r.work_name == token) else { continue };
                match r.state() {
                    // Under way, or to come.
                    State::Scheduled | State::Recording => {}
                    // Recorded but not put into its library, or cut short
                    // with no time to: put there now, and tried again each
                    // time until it is, as the only copy of the recording.
                    State::Failed if r.root.as_deref().is_some_and(|rr| Path::new(rr) == root) => {
                        if self.recorder.salvaged.lock().insert(id) {
                            tracing::info!(recording = id, "a recording left in its work folder goes into its library");
                        }
                        self.finish(&r, Outcome { gap: true, why: Some(reason::INTERRUPTED), ..Outcome::default() })
                            .await;
                    }
                    _ if age >= ORPHAN_AFTER => {
                        // Looked at again just before: the same work folder,
                        // and a file of its own there.
                        let (root, path) = (root.clone(), path.clone());
                        let removed = crate::util::blocking(move || {
                            let again =
                                paths::work_folder(&root)?.and_then(|dir| paths::work_file(&dir, id, token.as_deref()));
                            if again.as_deref() != Some(path.as_path()) {
                                return Ok::<_, anyhow::Error>(false);
                            }
                            std::fs::remove_file(&path)?;
                            Ok(true)
                        })
                        .await;
                        if matches!(removed, Ok(true)) {
                            tracing::info!(recording = id, "a file no recording has was deleted from a work folder");
                        }
                    }
                    _ => {}
                }
            }
        }
        if !changed.is_empty() {
            self.tell_owners(&changed).await;
        }
        Ok(())
    }

    /// Whether the disk of `root` has room for a recording to start.
    async fn space_left(&self, root: PathBuf, recording: i64) -> Result<(), &'static str> {
        self.room(&root, ROOM_AHEAD * RATE_GUESS, recording).await
    }

    /// Records `row` from its start to its stop, then finishes it.
    async fn record(self: &Arc<Self>, mut row: RecordingRow, running: Running) {
        let stopping = self.recorder.stopping.lock().clone();
        let id = row.id;
        // Until its start, as its row says then: the guide may move it, or
        // another's padding start it sooner, while this waits.
        loop {
            let wait = Duration::from_secs(u64::try_from(row.window().0 - now()).unwrap_or(0));
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = running.stop.cancelled() => {
                    // Canceled before it started: its owners' doing, nothing to finish.
                    return;
                }
                () = stopping.cancelled() => return,
            }
            match self.recording_row(id).await {
                Ok(Some(now_row)) => row = now_row,
                _ => return,
            }
            // Canceled, or in conflict now: the recorder starts it again if it fits later.
            let waiting = row.state() == State::Scheduled && row.conflict;
            if !matches!(row.state(), State::Scheduled | State::Recording) || waiting {
                return;
            }
            if row.window().0 <= now() {
                break;
            }
        }
        let from = row.window().0;
        // Recording already when the server stopped: what was written is
        // there, and is finished rather than lost if it can't go on.
        let resumed = row.state() == State::Recording;
        let cut_short = |why: &'static str| Outcome { gap: true, why: Some(why), ..Outcome::default() };
        // Nobody who may record wants it any more.
        if self.taker(id).await.is_none() {
            return if resumed {
                self.finish(&row, cut_short(reason::STOPPED)).await
            } else {
                self.fail(&row, reason::STOPPED).await
            };
        }
        // Stopped as it was moved into its library: finished, not begun again.
        if resumed && row.path.is_some() {
            return self.finish(&row, Outcome { gap: true, ..Outcome::default() }).await;
        }
        let Some((library_id, root)) = self.root_for(&row).await else {
            return self.fail(&row, reason::NO_LIBRARY).await;
        };
        if !tokio::fs::metadata(&root).await.is_ok_and(|m| m.is_dir()) {
            tracing::warn!(recording = id, "a recording's folder isn't there");
            return if resumed {
                self.finish(&row, cut_short(reason::NO_FOLDER)).await
            } else {
                self.fail(&row, reason::NO_FOLDER).await
            };
        }
        if let Err(why) = self.space_left(root.clone(), id).await {
            return if resumed { self.finish(&row, cut_short(why)).await } else { self.fail(&row, why).await };
        }
        // Its work file's own name: begun again with a new one, as another
        // server's recording of the same id may write in the same folder.
        let token = if resumed { row.work_name.clone() } else { Some(paths::new_token()) };
        let opened = {
            let (root, token) = (root.clone(), token.clone());
            crate::util::blocking(move || {
                Ok::<_, anyhow::Error>(paths::open_temp(&root, id, token.as_deref(), resumed)?)
            })
            .await
        };
        let (_, file) = match opened {
            Ok(opened) => opened,
            Err(err) => {
                tracing::warn!(recording = id, "a recording's file can't be made: {err:#}");
                return if resumed {
                    self.finish(&row, cut_short(reason::WRITE_FAILED)).await
                } else {
                    self.fail(&row, reason::WRITE_FAILED).await
                };
            }
        };
        // Due before the server started (not asked for once on): what it
        // records comes after a gap.
        let late = row.started_at.is_none() && row.created_at <= from && now() > from + LATE;
        let started = sqlx::query(
            "UPDATE live_recordings SET state = 'recording', conflict = 0, library_id = ?, root = ?, work_name = ?, \
             started_at = COALESCE(started_at, ?) WHERE id = ? AND state IN ('scheduled', 'recording')",
        )
        .bind(library_id)
        .bind(root.to_string_lossy())
        .bind(&token)
        .bind(now())
        .bind(id)
        .execute(&self.db.write)
        .await;
        if !matches!(started, Ok(done) if done.rows_affected() == 1) {
            // Canceled in the meantime.
            drop(file);
            let temp = paths::temp_of(&root, id, token.as_deref());
            if tokio::fs::symlink_metadata(&temp).await.is_ok_and(|m| m.is_file() && m.len() == 0) {
                let _ = tokio::fs::remove_file(&temp).await;
            }
            return;
        }
        row.root = Some(root.to_string_lossy().into_owned());
        row.library_id = Some(library_id);
        row.work_name = token;
        self.tell_owners(&[id]).await;
        tracing::info!(recording = id, channel = ?row.channel_id, "recording started{}", if resumed { " again" } else { "" });

        let writer = Writer::new(file);
        let mut outcome = Outcome { gap: resumed || late, ..Outcome::default() };
        let mut until = row.window().1;
        let ended = tokio::time::sleep(Duration::from_secs(u64::try_from(until - now()).unwrap_or(0)));
        tokio::pin!(ended);
        let mut space_checked = Instant::now();
        // What the file held before (a recording resumed): not this run's.
        let mut written_before = writer.written();
        let mut after = None;
        let mut had_tuner = false;
        'recording: loop {
            let tunes = match row.channel_id {
                Some(channel) => self.tunes_of(channel).await,
                None => Err(AppError::not_found("the channel is gone")),
            };
            let held = match &tunes {
                Ok(tunes) => {
                    let mut tune: Vec<Tune<'_>> = tunes
                        .iter()
                        .map(|(channel, source)| Tune {
                            channel,
                            source_name: source.name.clone(),
                            max_connections: source.max_connections,
                            user_agent: source.user_agent.clone(),
                            device: source.device,
                        })
                        .collect();
                    // The channel the plan placed it on first: what records
                    // is what the plan fitted.
                    if let Some(at) = row.tune_channel_id.and_then(|c| tune.iter().position(|t| t.channel.id == c)) {
                        let first = tune.remove(at);
                        tune.insert(0, first);
                    }
                    match self.taker(id).await {
                        Some((user_id, username, admin)) => {
                            let how = RecordAs { recording_id: id, user_id, username: &username, admin, after };
                            let held = self.tuners.record(how, &tune).await.map_err(|err| (reason::NO_TUNER, err));
                            if let Ok(h) = &held
                                && let Some(t) = tune.iter().find(|t| t.channel.id == h.channel_id)
                            {
                                *running.held.lock() = Some((h.channel_id, t.channel.source_id));
                            }
                            held
                        }
                        None => Err((reason::STOPPED, AppError::not_found("nobody wants it"))),
                    }
                }
                Err(err) => Err((reason::CHANNEL_GONE, err.again())),
            };
            match held {
                Ok(mut held) => {
                    had_tuner = true;
                    after = Some(held.serial);
                    running.holding.store(true, std::sync::atomic::Ordering::Relaxed);
                    let mut chunks = std::mem::take(&mut held.backlog).into_iter();
                    let mut space = tokio::time::interval_at(
                        tokio::time::Instant::now() + SPACE_EVERY.saturating_sub(space_checked.elapsed()),
                        SPACE_EVERY,
                    );
                    let mut window = tokio::time::interval(WINDOW_EVERY);
                    let stop = 'held: loop {
                        let chunk = if let Some(chunk) = chunks.next() {
                            Ok(chunk)
                        } else {
                            // Stops first: a tuner stopped also closes what it sends.
                            tokio::select! {
                                biased;
                                () = held.stopped.cancelled() => {
                                    outcome.why = Some(reason::STOPPED);
                                    break 'held true;
                                }
                                () = running.stop.cancelled() => {
                                    outcome.why = running.why.lock().or(Some(reason::STOPPED));
                                    break 'held true;
                                }
                                () = stopping.cancelled() => {
                                    outcome.shutdown = true;
                                    break 'held true;
                                }
                                () = &mut ended => break 'held true,
                                _ = space.tick() => {
                                    // What it writes in the next minutes, at its own rate.
                                    let written = writer.written();
                                    let rate = written.saturating_sub(written_before)
                                        / space_checked.elapsed().as_secs().max(1);
                                    written_before = written;
                                    space_checked = Instant::now();
                                    let _ = sqlx::query("UPDATE live_recordings SET bytes = ? WHERE id = ?")
                                        .bind(i64::try_from(written).unwrap_or(i64::MAX))
                                        .bind(id)
                                        .execute(&self.db.write)
                                        .await;
                                    if let Err(why) = self.room(&root, ROOM_AHEAD * rate.max(1), id).await {
                                        tracing::warn!(recording = id, why, "a recording stopped: no room for it");
                                        outcome.why = Some(why);
                                        break 'held true;
                                    }
                                    continue;
                                }
                                _ = window.tick() => {
                                    // The plan may have moved its end (its
                                    // padding given way to another's, or back):
                                    // looked at often, as the next recording
                                    // on this connection waits for it.
                                    if let Ok(Some(now_row)) = self.recording_row(id).await
                                        && now_row.window().1 != until
                                    {
                                        until = now_row.window().1;
                                        ended.as_mut().reset(
                                            tokio::time::Instant::now()
                                                + Duration::from_secs(u64::try_from(until - now()).unwrap_or(0)),
                                        );
                                    }
                                    // By the clock too: a computer that slept,
                                    // or a clock set, doesn't record on.
                                    if now() >= until {
                                        break 'held true;
                                    }
                                    continue;
                                }
                                got = held.rx.recv() => got,
                            }
                        };
                        match chunk {
                            Ok(chunk) => match writer.send(chunk) {
                                Sent::Queued => {}
                                Sent::Dropped => {
                                    if !outcome.gap {
                                        tracing::warn!(
                                            recording = id,
                                            "a recording's disk can't keep up: data was lost"
                                        );
                                    }
                                    outcome.gap = true;
                                }
                                Sent::Failed => {
                                    outcome.why = Some(reason::WRITE_FAILED);
                                    break 'held true;
                                }
                            },
                            Err(broadcast::error::RecvError::Lagged(missed)) => {
                                tracing::warn!(
                                    recording = id,
                                    "a recording fell behind its tuner: {missed} chunks of it were lost"
                                );
                                outcome.gap = true;
                            }
                            Err(broadcast::error::RecvError::Closed) if held.stopped.is_cancelled() => {
                                outcome.why = Some(reason::STOPPED);
                                break 'held true;
                            }
                            Err(broadcast::error::RecvError::Closed) => {
                                tracing::info!(recording = id, "a recording's tuner stopped: holding it again");
                                outcome.gap = true;
                                break 'held false;
                            }
                        }
                    };
                    running.holding.store(false, std::sync::atomic::Ordering::Relaxed);
                    self.tuners.unhold(held.channel_id, id);
                    if stop {
                        break 'recording;
                    }
                }
                Err((why, err)) => {
                    if why == reason::STOPPED {
                        outcome.why = Some(why);
                        break 'recording;
                    }
                    // Missed while it waits, from the start or after a while.
                    outcome.gap = true;
                    if !had_tuner {
                        outcome.never = Some(why);
                    }
                    tracing::info!(recording = id, "a recording has no tuner now: {err}");
                }
            }
            // Again in a while, unless its time is up or it is stopped. Its
            // end as the plan has it now: its padding may have given way.
            if let Ok(Some(now_row)) = self.recording_row(id).await
                && now_row.window().1 != until
            {
                until = now_row.window().1;
                ended.as_mut().reset(
                    tokio::time::Instant::now() + Duration::from_secs(u64::try_from(until - now()).unwrap_or(0)),
                );
            }
            tokio::select! {
                () = tokio::time::sleep(RETRY_EVERY) => {}
                () = &mut ended => break,
                () = running.stop.cancelled() => {
                    outcome.why = running.why.lock().or(Some(reason::STOPPED));
                    break;
                }
                () = stopping.cancelled() => {
                    outcome.shutdown = true;
                    break;
                }
            }
        }
        match writer.close().await {
            Ok(()) => {}
            Err(err) if is_full(&err) => {
                tracing::warn!(recording = id, "a recording stopped: its disk is full ({err})");
                outcome.why = Some(reason::DISK_FULL);
            }
            Err(err) => {
                tracing::warn!(recording = id, "writing a recording failed: {err}");
                outcome.why = outcome.why.or(Some(reason::WRITE_FAILED));
            }
        }
        if outcome.shutdown {
            tracing::info!(recording = id, "recording paused as the server stops");
            return;
        }
        let row = self.recording_row(id).await.ok().flatten().unwrap_or(row);
        self.finish(&row, outcome).await;
    }

    /// Moves a recording into its library, or fails it when nothing came.
    /// One that can't be moved stays in its work folder, failed as not
    /// moved, for the sweep to try again ([`Self::sweep`]).
    async fn finish(&self, row: &RecordingRow, outcome: Outcome) {
        let id = row.id;
        // The folder it was written below: kept once it started, else its
        // library's as the settings say now (none: it never started). Its
        // library deleted since, it still goes there.
        let root = match (row.root.as_deref(), row.library_id) {
            (Some(root), _) => PathBuf::from(root),
            (None, Some(library_id)) => match self.root_of(library_id).await {
                Some(root) => root,
                None => {
                    tracing::warn!(recording = id, "a recording's library is gone: its file stays in its folder");
                    return self.fail(row, reason::NO_LIBRARY).await;
                }
            },
            (None, None) => return self.fail(row, outcome.never.unwrap_or(reason::NO_TUNER)).await,
        };
        let library_id = row.library_id;
        // Only a file of its own in a work folder that is no link.
        let temp = {
            let (root, token) = (root.clone(), row.work_name.clone());
            crate::util::blocking(move || {
                Ok::<_, anyhow::Error>(
                    paths::work_folder(&root)?.and_then(|dir| paths::work_file(&dir, id, token.as_deref())),
                )
            })
            .await
        };
        // None: no file, or one that isn't its own (a link): nothing to move.
        let temp = match temp {
            Ok(temp) => temp,
            Err(err) => {
                tracing::warn!(recording = id, "a recording's work folder isn't one: {err:#}");
                return self.fail(row, reason::WRITE_FAILED).await;
            }
        };
        let bytes = match &temp {
            Some(temp) => {
                tokio::fs::symlink_metadata(temp).await.map(|m| if m.is_file() { m.len() } else { 0 }).unwrap_or(0)
            }
            None => 0,
        };
        // Where it was being moved to when the server stopped, or the
        // database couldn't be written: there, or an empty file left there.
        let chosen = row.path.as_deref().map(PathBuf::from);
        let at_chosen = match &chosen {
            Some(path) => tokio::fs::symlink_metadata(path).await.ok().filter(|m| m.is_file()).map(|m| m.len()),
            None => None,
        };
        if bytes == 0 {
            // Only the file it moved: the size it had, said before it moved.
            let moved = at_chosen.filter(|size| *size > 0 && i64::try_from(*size).ok() == row.file_size);
            if let (Some(path), Some(size)) = (chosen, moved) {
                tracing::info!(recording = id, "a recording moved before the server stopped is done");
                let print = {
                    let path = path.clone();
                    crate::util::blocking(move || Ok::<_, anyhow::Error>(crate::store::fingerprint(&path).ok()))
                        .await
                        .ok()
                        .flatten()
                };
                return self.done(row, library_id, path, size, print, &outcome).await;
            }
            if let Some(temp) = &temp {
                let _ = tokio::fs::remove_file(temp).await;
            }
            let why = match outcome.why {
                Some(
                    why @ (reason::DISK_FULL
                    | reason::OVER_LIMIT
                    | reason::WRITE_FAILED
                    | reason::NO_FOLDER
                    | reason::STOPPED
                    | reason::RECORDING_OFF),
                ) => why,
                _ => outcome.never.unwrap_or(reason::NO_TUNER),
            };
            return self.fail(row, why).await;
        }
        let Some(temp) = temp else { return };
        // Copied whole to another disk before the server stopped, its work
        // file not yet deleted: done there, not copied again.
        if let Some(path) = &chosen
            && at_chosen == Some(bytes)
            && row.file_size == i64::try_from(bytes).ok()
        {
            tracing::info!(recording = id, "a recording copied before the server stopped is done");
            let _ = tokio::fs::remove_file(&temp).await;
            let print = {
                let path = path.clone();
                crate::util::blocking(move || Ok::<_, anyhow::Error>(crate::store::fingerprint(&path).ok()))
                    .await
                    .ok()
                    .flatten()
            };
            return self.done(row, library_id, path.clone(), bytes, print, &outcome).await;
        }
        if let (Some(path), Some(0)) = (&chosen, at_chosen) {
            let _ = tokio::fs::remove_file(path).await;
        }
        let local: Option<String> =
            sqlx::query_scalar("SELECT strftime('%Y-%m-%d|%H.%M', ?, 'unixepoch', 'localtime')")
                .bind(row.start)
                .fetch_one(&self.db.read)
                .await
                .ok();
        let (date, time) = local.as_deref().and_then(|l| l.split_once('|')).unwrap_or(("0000-00-00", "00.00"));
        let film = match library_id {
            Some(library_id) => {
                destination(&self.settings(), &row.categories()).is_some_and(|d| d.library_id == library_id && d.film)
                    || crate::library::get_library(&self.db, library_id)
                        .await
                        .ok()
                        .flatten()
                        .is_some_and(|l| l.kind == "movies")
            }
            None => false,
        };
        let named = paths::Named {
            title: row.title.clone(),
            subtitle: row.subtitle.clone(),
            season: row.season,
            episode: row.episode,
            film,
            date: date.to_owned(),
            time: time.to_owned(),
        };
        let rel = paths::relative(&named);
        let placed = {
            let (temp, root) = (temp.clone(), root.clone());
            let (db, handle) = (self.db.write.clone(), tokio::runtime::Handle::current());
            crate::util::blocking(move || {
                // Its path said before it moves: a stop between finds it.
                let path = paths::place(&temp, &root, &rel, |chosen| {
                    handle
                        .block_on(
                            sqlx::query("UPDATE live_recordings SET path = ?, file_size = ? WHERE id = ?")
                                .bind(chosen.to_string_lossy())
                                .bind(i64::try_from(bytes).unwrap_or(i64::MAX))
                                .bind(id)
                                .execute(&db),
                        )
                        .map(|_| ())
                        .map_err(std::io::Error::other)
                })?;
                // What tells this file from one put in its place later.
                let print = crate::store::fingerprint(&path).ok();
                Ok::<_, anyhow::Error>((path, print))
            })
            .await
        };
        let (path, print) = match placed {
            Ok(placed) => placed,
            Err(err) => {
                tracing::warn!(
                    recording = id,
                    "a recording couldn't be put into its library, and stays in its folder: {err:#}"
                );
                // The name it was to take is free again: another recording
                // may take it, so it's no longer this one's.
                let _ = sqlx::query("UPDATE live_recordings SET path = NULL, file_size = NULL WHERE id = ?")
                    .bind(id)
                    .execute(&self.db.write)
                    .await;
                return self.fail(row, reason::NOT_MOVED).await;
            }
        };
        self.done(row, library_id, path, bytes, print, &outcome).await;
    }

    /// Recording `row` is done, its file at `path`.
    async fn done(
        &self,
        row: &RecordingRow,
        library_id: Option<i64>,
        path: PathBuf,
        bytes: u64,
        print: Option<String>,
        outcome: &Outcome,
    ) {
        let id = row.id;
        let why = outcome.why.or(outcome.gap.then_some(reason::INTERRUPTED));
        let result = sqlx::query(
            "UPDATE live_recordings SET state = 'done', reason = ?, path = ?, bytes = ?, file_size = ?, \
             file_print = ?, ended_at = ? WHERE id = ?",
        )
        .bind(why)
        .bind(path.to_string_lossy())
        .bind(bytes as i64)
        .bind(bytes as i64)
        .bind(print)
        .bind(now())
        .bind(id)
        .execute(&self.db.write)
        .await;
        if let Err(err) = result {
            tracing::warn!(recording = id, "a recording's state wasn't saved: {err}");
        }
        tracing::info!(recording = id, bytes, "recording done");
        if let Some(library_id) = library_id {
            self.recorder.scanner.enqueue_changes(library_id, vec![path]);
        }
        self.tell_owners(&[id]).await;
    }
}

/// The folder of the recordings folder that recordings into a library of
/// `kind` go in.
pub(crate) fn folder_of_kind(kind: &str) -> &'static str {
    if kind == "movies" { MOVIES_FOLDER } else { SHOWS_FOLDER }
}

/// The recordings folder's folders, added to the libraries chosen.
pub const SHOWS_FOLDER: &str = "TV Shows";
pub const MOVIES_FOLDER: &str = "Movies";

/// Whether `err` says the disk (or the quota on it) is full.
fn is_full(err: &std::io::Error) -> bool {
    matches!(err.kind(), std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded)
}

/// What [`Writer::send`] did with a chunk.
enum Sent {
    Queued,
    /// More than [`WRITER_BYTES`] wait: this one is lost.
    Dropped,
    /// The writer stopped: it failed.
    Failed,
}

/// Writes a recording's file on a task of its own, so that a slow disk
/// never holds up what reads the tuner: what doesn't fit in
/// [`WRITER_BYTES`] is dropped.
struct Writer {
    tx: mpsc::UnboundedSender<Bytes>,
    queued: Arc<std::sync::atomic::AtomicUsize>,
    /// Bytes given to the writer so far, dropped ones aside.
    sent: std::sync::atomic::AtomicU64,
    task: tokio::task::JoinHandle<std::io::Result<u64>>,
}

impl Writer {
    fn new(file: std::fs::File) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let queued = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let start = file.metadata().map_or(0, |m| m.len());
        let task = tokio::spawn(write(file, rx, queued.clone()));
        Self { tx, queued, sent: std::sync::atomic::AtomicU64::new(start), task }
    }

    /// The file's size once what was given is written.
    fn written(&self) -> u64 {
        self.sent.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn send(&self, chunk: Bytes) -> Sent {
        use std::sync::atomic::Ordering;
        if self.tx.is_closed() {
            return Sent::Failed;
        }
        if self.queued.load(Ordering::Relaxed) + chunk.len() > WRITER_BYTES {
            return Sent::Dropped;
        }
        self.queued.fetch_add(chunk.len(), Ordering::Relaxed);
        self.sent.fetch_add(chunk.len() as u64, Ordering::Relaxed);
        if self.tx.send(chunk).is_err() { Sent::Failed } else { Sent::Queued }
    }

    /// Writes what waits, and closes the file.
    async fn close(self) -> std::io::Result<()> {
        drop(self.tx);
        match self.task.await {
            Ok(result) => result.map(|_| ()),
            Err(err) => Err(std::io::Error::other(err)),
        }
    }
}

/// A recording, as apps get it.
#[derive(Debug, Clone, Serialize)]
pub struct RecordingOut {
    pub id: i64,
    pub channel_id: Option<i64>,
    pub channel_name: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub description: Option<String>,
    pub categories: Vec<String>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub start: i64,
    pub stop: i64,
    pub padding_before: i64,
    pub padding_after: i64,
    /// `scheduled`, `recording`, `done`, `failed`, `deleted` (its file is
    /// gone: [`reason`] says why) or `missing` (its file isn't where it was).
    pub state: &'static str,
    /// Why it failed or was cut short ([`reason`]).
    pub reason: Option<String>,
    /// It can't be recorded: the connections are taken by recordings before it.
    pub conflict: bool,
    pub bytes: i64,
    /// The library's item once scanned, to play it.
    pub item_id: Option<i64>,
    /// The asker owns it (administrators see everyone's).
    pub mine: bool,
    /// One of the asker's series scheduled it.
    pub series: bool,
    /// The asker keeps it: it isn't deleted for its age or for room.
    pub keep: bool,
    /// When it is deleted for its age, unless someone keeps it.
    pub expires_at: Option<i64>,
    /// Who asked for it: for administrators only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owners: Option<Vec<OwnerOut>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OwnerOut {
    pub user_id: i64,
    pub username: String,
    pub series: bool,
    pub keep: bool,
}

/// The space recordings take and have.
#[derive(Debug, Clone, Serialize)]
pub struct SpaceOut {
    /// What recordings done and under way take.
    pub used_bytes: u64,
    /// Recordings done.
    pub recordings: i64,
    /// The most they may take; none: Automatic, as much as the disks have.
    pub max_bytes: Option<u64>,
    /// What recordings may take now when that is automatic: what they take,
    /// and what each disk has free beyond what it keeps (none: unknown).
    pub could_take_bytes: Option<u64>,
    /// What recordings leave free is worked out from each disk.
    pub min_free_auto: bool,
    /// What recordings leave free on a disk whose size is unknown, or on
    /// each when that isn't automatic.
    pub min_free_bytes: u64,
    pub keep_days: u32,
    pub make_room: bool,
    /// Where recordings go now, with each disk's space (none: unknown).
    pub folders: Vec<SpaceFolder>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SpaceFolder {
    pub path: String,
    pub free_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    /// What recordings leave free on its disk.
    pub min_free_bytes: u64,
    /// The folder is there: not, when its disk is away or its share isn't
    /// mounted, and recordings fail (`no_folder`).
    pub found: bool,
}

/// A series to record, as apps get it.
#[derive(Debug, Clone, Serialize)]
pub struct RuleOut {
    pub id: i64,
    pub title: String,
    /// Its airings on this channel only; on any otherwise.
    pub channel_id: Option<i64>,
    pub channel_name: Option<String>,
    pub new_only: bool,
    pub padding_before: i64,
    pub padding_after: i64,
    /// Its recordings to come.
    pub scheduled: i64,
}

/// What `POST /api/live/recordings` takes.
#[derive(Debug, Deserialize)]
pub struct RecordInput {
    pub channel_id: i64,
    /// The program's start, as the guide has it.
    #[serde(default)]
    pub start: Option<i64>,
    /// What's on now, instead.
    #[serde(default)]
    pub now: bool,
    #[serde(default)]
    pub padding_before: Option<i64>,
    #[serde(default)]
    pub padding_after: Option<i64>,
}

/// What `POST /api/live/rules` takes.
#[derive(Debug, Deserialize)]
pub struct RuleInput {
    pub title: String,
    #[serde(default)]
    pub channel_id: Option<i64>,
    #[serde(default)]
    pub new_only: Option<bool>,
    #[serde(default)]
    pub padding_before: Option<i64>,
    #[serde(default)]
    pub padding_after: Option<i64>,
}

/// What `PUT /api/live/rules/{id}` takes.
#[derive(Debug, Deserialize)]
pub struct RulePatch {
    #[serde(default)]
    pub new_only: Option<bool>,
    #[serde(default)]
    pub padding_before: Option<i64>,
    #[serde(default)]
    pub padding_after: Option<i64>,
}

/// The most series one account has.
pub const RULES_PER_USER: i64 = 500;
/// The most characters of a series' title.
const MAX_TITLE: usize = 300;
/// The most recordings listed.
const LISTED: i64 = 1000;

fn padding(value: Option<i64>, default: i64) -> Result<i64, AppError> {
    match value {
        None => Ok(default),
        Some(v) if (0..=MAX_PADDING).contains(&v) => Ok(v),
        Some(_) => Err(AppError::bad_request("padding must be between 0 and 3600 seconds")),
    }
}

fn state_name(state: State) -> &'static str {
    match state {
        State::Scheduled => "scheduled",
        State::Recording => "recording",
        State::Done => "done",
        State::Failed => "failed",
        State::Canceled => "canceled",
        State::Deleted => "deleted",
        State::Missing => "missing",
    }
}

impl LiveTv {
    /// Recording is on, and a library is chosen for recordings.
    pub fn recordings_ready(&self) -> bool {
        let settings = self.settings();
        settings.recording_enabled
            && (settings.recordings_tv_library.is_some() || settings.recordings_movie_library.is_some())
    }

    /// Whether `user` has recordings to list: theirs, or anyone's for
    /// administrators.
    pub async fn has_recordings(&self, user: &AuthUser) -> bool {
        sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM live_recordings r WHERE r.state <> 'canceled' AND (? OR EXISTS \
             (SELECT 1 FROM live_recording_owners o WHERE o.recording_id = r.id AND o.canceled = 0 AND o.user_id = ?)))",
        )
        .bind(user.is_admin)
        .bind(user.id)
        .fetch_one(&self.db.read)
        .await
        .unwrap_or(false)
    }

    /// Refuses those who may not record, and everyone while recording is off.
    pub async fn check_record(&self, user: &AuthUser) -> Result<(), AppError> {
        self.check_access(user).await?;
        if !self.settings().recording_enabled {
            return Err(AppError::ForbiddenAs("recording_off", "recording Live TV is turned off".into()));
        }
        if self.may_record(user).await {
            Ok(())
        } else {
            Err(AppError::ForbiddenAs("no_recording_access", "recording Live TV isn't open to this account".into()))
        }
    }

    /// Marks the programs the asker records or whose series they record.
    pub(crate) async fn mark_recordings(
        &self,
        user_id: i64,
        programs: &mut HashMap<i64, Vec<super::Program>>,
    ) -> Result<(), AppError> {
        // Nothing records while recording is off.
        if programs.is_empty() || !self.settings().recording_enabled {
            return Ok(());
        }
        let theirs: Vec<(i64, i64, String, bool)> = sqlx::query_as(
            "SELECT r.channel_id, r.start, r.state, r.conflict FROM live_recordings r \
             JOIN live_recording_owners o ON o.recording_id = r.id \
             WHERE o.user_id = ? AND o.canceled = 0 AND r.state IN ('scheduled', 'recording') AND r.channel_id IS NOT NULL",
        )
        .bind(user_id)
        .fetch_all(&self.db.read)
        .await
        .map_err(internal)?;
        let rules: Vec<(String, Option<i64>)> =
            sqlx::query_as("SELECT title_key, channel_id FROM live_recording_rules WHERE user_id = ?")
                .bind(user_id)
                .fetch_all(&self.db.read)
                .await
                .map_err(internal)?;
        if theirs.is_empty() && rules.is_empty() {
            return Ok(());
        }
        let marks: HashMap<(i64, i64), &'static str> = theirs
            .into_iter()
            .map(|(channel, start, state, conflict)| {
                let mark = match (state.as_str(), conflict) {
                    ("recording", _) => "recording",
                    (_, true) => "conflict",
                    _ => "scheduled",
                };
                ((channel, start), mark)
            })
            .collect();
        for (channel, list) in programs.iter_mut() {
            for p in list {
                p.recording = marks.get(&(*channel, p.start)).copied();
                if !rules.is_empty() {
                    let key = plan::fold(&p.title);
                    p.series_rule = rules.iter().any(|(k, c)| *k == key && c.is_none_or(|c| c == *channel));
                }
            }
        }
        Ok(())
    }

    /// The asker's recordings, or everyone's for administrators: those to
    /// come first, then the rest, newest first.
    pub async fn recordings(&self, user: &AuthUser, state: Option<&str>) -> Result<Vec<RecordingOut>, AppError> {
        let admin = user.is_admin;
        let states: &[&str] = match state {
            None => &["scheduled", "recording", "done", "failed", "deleted", "missing"],
            Some("scheduled") => &["scheduled"],
            Some("recording") => &["recording"],
            Some("done") => &["done"],
            Some("failed") => &["failed"],
            Some("deleted") => &["deleted"],
            Some("missing") => &["missing"],
            Some(_) => {
                return Err(AppError::bad_request(
                    "state must be scheduled, recording, done, failed, deleted or missing",
                ));
            }
        };
        let list = vec!["?"; states.len()].join(", ");
        let sql = format!(
            "SELECT * FROM live_recordings r WHERE r.state IN ({list}) AND (? OR EXISTS (SELECT 1 FROM \
             live_recording_owners o WHERE o.recording_id = r.id AND o.canceled = 0 AND o.user_id = ?)) \
             ORDER BY r.state IN ('scheduled', 'recording') DESC, \
             CASE WHEN r.state IN ('scheduled', 'recording') THEN r.start ELSE -r.start END LIMIT ?"
        );
        let mut query = sqlx::query_as::<_, RecordingRow>(sqlx::AssertSqlSafe(sql.as_str()));
        for s in states {
            query = query.bind(*s);
        }
        let rows = query.bind(admin).bind(user.id).bind(LISTED).fetch_all(&self.db.read).await.map_err(internal)?;
        self.recordings_out(user, rows).await
    }

    async fn recordings_out(&self, user: &AuthUser, rows: Vec<RecordingRow>) -> Result<Vec<RecordingOut>, AppError> {
        let mut out = Vec::with_capacity(rows.len());
        let mut names: HashMap<i64, String> = HashMap::new();
        let keep_days = self.settings().recordings_keep_days;
        for row in rows {
            let owners: Vec<OwnerRow> =
                self.owners(row.id).await.map_err(internal)?.into_iter().filter(|o| !o.canceled).collect();
            let own = owners.iter().find(|o| o.user_id == user.id);
            let item_id: Option<i64> = match &row.path {
                Some(path) if row.state() == State::Done => {
                    sqlx::query_scalar("SELECT item_id FROM media_files WHERE path = ?")
                        .bind(path)
                        .fetch_optional(&self.db.read)
                        .await
                        .map_err(internal)?
                }
                _ => None,
            };
            let listed = if user.is_admin {
                let mut listed = Vec::with_capacity(owners.len());
                for o in &owners {
                    let username = match names.get(&o.user_id) {
                        Some(name) => name.clone(),
                        None => {
                            let name: Option<String> = sqlx::query_scalar("SELECT username FROM users WHERE id = ?")
                                .bind(o.user_id)
                                .fetch_optional(&self.db.read)
                                .await
                                .map_err(internal)?;
                            let name = name.unwrap_or_default();
                            names.insert(o.user_id, name.clone());
                            name
                        }
                    };
                    listed.push(OwnerOut { user_id: o.user_id, username, series: o.rule_id.is_some(), keep: o.keep });
                }
                Some(listed)
            } else {
                None
            };
            out.push(RecordingOut {
                id: row.id,
                channel_id: row.channel_id,
                channel_name: row.channel_name.clone(),
                title: row.title.clone(),
                subtitle: row.subtitle.clone(),
                description: row.description.clone(),
                categories: row.categories(),
                season: row.season,
                episode: row.episode,
                start: row.start,
                stop: row.stop,
                padding_before: row.padding_before,
                padding_after: row.padding_after,
                state: state_name(row.state()),
                reason: row.reason.clone(),
                conflict: row.conflict,
                bytes: row.bytes,
                item_id,
                mine: own.is_some(),
                series: own.is_some_and(|o| o.rule_id.is_some()),
                keep: own.is_some_and(|o| o.keep),
                expires_at: (row.state() == State::Done && keep_days > 0 && !owners.iter().any(|o| o.keep))
                    .then(|| row.ended_at.unwrap_or(row.stop) + i64::from(keep_days) * 86_400),
                owners: listed,
            });
        }
        Ok(out)
    }

    /// One recording, when the asker may see it.
    async fn seen_recording(&self, user: &AuthUser, id: i64) -> Result<(RecordingRow, Vec<OwnerRow>), AppError> {
        let missing = || AppError::not_found(format!("recording {id} not found"));
        let row = self.recording_row(id).await.map_err(internal)?.ok_or_else(missing)?;
        let owners: Vec<OwnerRow> = self.owners(id).await.map_err(internal)?;
        let seen = user.is_admin || owners.iter().any(|o| o.user_id == user.id && !o.canceled);
        if !seen || row.state() == State::Canceled {
            return Err(missing());
        }
        Ok((row, owners))
    }

    /// Records a program of the guide (or what's on now) for `user`.
    pub async fn record_program(&self, user: &AuthUser, input: RecordInput) -> Result<RecordingOut, AppError> {
        if !self.recordings_ready() {
            return Err(AppError::ConflictAs(
                "no_recordings_library",
                "no library is chosen for recordings in Live TV's settings".into(),
            ));
        }
        let padding_before = padding(input.padding_before, PADDING_BEFORE)?;
        let padding_after = padding(input.padding_after, PADDING_AFTER)?;
        // Shown to the asker.
        self.channel(user, input.channel_id).await?;
        let row = self.channel_row(input.channel_id).await?;
        let at = now();
        let Some(key) = row.guide_key() else {
            return Err(AppError::not_found("the channel has no guide"));
        };
        let program: Option<ProgramFound> = if input.now {
            sqlx::query_as(
                "SELECT * FROM live_programs WHERE source_id = ? AND guide_id = ? AND start <= ? AND stop > ? \
                 ORDER BY start DESC LIMIT 1",
            )
            .bind(row.source_id)
            .bind(key)
            .bind(at)
            .bind(at)
            .fetch_optional(&self.db.read)
            .await
            .map_err(internal)?
        } else {
            let Some(start) = input.start else {
                return Err(AppError::bad_request("start or now is needed"));
            };
            sqlx::query_as("SELECT * FROM live_programs WHERE source_id = ? AND guide_id = ? AND start = ?")
                .bind(row.source_id)
                .bind(key)
                .bind(start)
                .fetch_optional(&self.db.read)
                .await
                .map_err(internal)?
        };
        let Some(p) = program else {
            return Err(AppError::not_found("no such program in the guide"));
        };
        if p.stop <= at {
            return Err(AppError::bad_request("that program is over"));
        }
        let mine: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM live_recording_owners o JOIN live_recordings r ON r.id = o.recording_id \
             WHERE o.user_id = ? AND o.canceled = 0 AND r.state IN ('scheduled', 'recording')",
        )
        .bind(user.id)
        .fetch_one(&self.db.read)
        .await
        .map_err(internal)?;
        let all: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM live_recordings WHERE state = 'scheduled'")
            .fetch_one(&self.db.read)
            .await
            .map_err(internal)?;
        if mine >= plan::PER_USER as i64 {
            return Err(AppError::ConflictAs(
                "too_many_recordings",
                format!("an account has at most {} recordings to come", plan::PER_USER),
            ));
        }
        if all >= plan::SCHEDULED as i64 {
            return Err(AppError::ConflictAs(
                "too_many_scheduled",
                format!("the server has at most {} recordings to come", plan::SCHEDULED),
            ));
        }
        let airing = plan::Airing {
            channel_id: row.id,
            start: p.start,
            stop: p.stop,
            title: p.title.clone(),
            title_key: plan::fold(&p.title),
            subtitle: p.subtitle,
            description: p.description,
            categories: p.categories.as_deref().and_then(|c| serde_json::from_str(c).ok()).unwrap_or_default(),
            season: p.season,
            episode: p.episode,
            program_key: p.program_key,
            is_new: p.is_new,
        };
        let mut tx = self.db.write.begin().await.map_err(internal)?;
        let id = upsert(&mut tx, &airing, row.display_name(), (padding_before, padding_after), false, None, at).await?;
        // A failed one whose time hasn't passed is tried again.
        sqlx::query(
            "UPDATE live_recordings SET state = 'scheduled', reason = NULL WHERE id = ? AND state = 'failed' AND stop > ?",
        )
        .bind(id)
        .bind(at)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
        sqlx::query(
            "INSERT INTO live_recording_owners (recording_id, user_id, rule_id, canceled, created_at) \
             VALUES (?, ?, NULL, 0, ?) ON CONFLICT (recording_id, user_id) DO UPDATE SET canceled = 0",
        )
        .bind(id)
        .bind(user.id)
        .bind(at)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        tracing::info!(recording = id, "a recording was asked for");
        self.recordings_changed();
        self.tell_owners(&[id]).await;
        let row = self.recording_row(id).await.map_err(internal)?.ok_or_else(|| AppError::not_found("gone"))?;
        Ok(self.recordings_out(user, vec![row]).await?.remove(0))
    }

    /// Cancels or stops a recording for the asker (for everyone, when an
    /// administrator who doesn't own it asks), or takes one done or failed
    /// off their list; `file` deletes a recording's file too, for
    /// administrators only.
    pub async fn delete_recording(&self, user: &AuthUser, id: i64, file: bool) -> Result<(), AppError> {
        let (row, owners) = self.seen_recording(user, id).await?;
        if file {
            if !user.is_admin {
                return Err(AppError::forbidden("only administrators delete recordings' files"));
            }
            return self.delete_recording_file(row).await;
        }
        let owns = owners.iter().any(|o| o.user_id == user.id && !o.canceled);
        // An administrator who doesn't own it cancels it for everyone. One
        // that failed is let go rather than canceled: its series records the
        // episode at another airing.
        let mut query = sqlx::query(match (owns, row.state() == State::Failed) {
            (true, false) => "UPDATE live_recording_owners SET canceled = 1 WHERE recording_id = ? AND user_id = ?",
            (false, false) => "UPDATE live_recording_owners SET canceled = 1 WHERE recording_id = ?",
            (true, true) => "DELETE FROM live_recording_owners WHERE recording_id = ? AND user_id = ?",
            (false, true) => "DELETE FROM live_recording_owners WHERE recording_id = ?",
        })
        .bind(id);
        if owns {
            query = query.bind(user.id);
        }
        query.execute(&self.db.write).await.map_err(internal)?;
        let left: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM live_recording_owners WHERE recording_id = ? AND canceled = 0")
                .bind(id)
                .fetch_one(&self.db.write)
                .await
                .map_err(internal)?;
        if left == 0 {
            match row.state() {
                State::Recording => {
                    self.stop_recording(id, reason::STOPPED);
                }
                State::Scheduled => {
                    self.stop_recording(id, reason::STOPPED);
                    sqlx::query("UPDATE live_recordings SET state = 'canceled', ended_at = ? WHERE id = ? AND state = 'scheduled'")
                        .bind(now())
                        .bind(id)
                        .execute(&self.db.write)
                        .await
                        .map_err(internal)?;
                }
                _ => {}
            }
        }
        for o in owners.iter().filter(|o| !o.canceled) {
            self.events.send(ServerEvent::LiveRecordingsChanged { user_id: o.user_id });
        }
        self.recordings_changed();
        Ok(())
    }

    /// Deletes a recording's file for an administrator: only Pley's own
    /// recording, below the folder it was written in ([`remove_own_file`]).
    /// The recording stays, deleted, so its series doesn't record it again.
    async fn delete_recording_file(&self, row: RecordingRow) -> Result<(), AppError> {
        if row.state() != State::Done || row.path.is_none() {
            return Err(AppError::ConflictAs("no_file", "that recording has no file".into()));
        }
        match self.delete_file_of(&row, reason::REMOVED).await {
            Ok(true) => {
                tracing::info!(recording = row.id, "a recording's file was deleted");
                self.recordings_changed();
                Ok(())
            }
            Ok(false) => Err(AppError::ConflictAs("playing", "that recording is being played".into())),
            Err(err) => {
                tracing::warn!(recording = row.id, "a recording's file wasn't deleted: {err:#}");
                Err(AppError::ConflictAs("not_deleted", "the recording's file couldn't be deleted".into()))
            }
        }
    }

    /// Keeps a recording, or lets it go, for the asker: one kept isn't
    /// deleted for its age or for room. An administrator who doesn't own
    /// it may let it go for everyone who keeps it.
    pub async fn keep_recording(&self, user: &AuthUser, id: i64, keep: bool) -> Result<RecordingOut, AppError> {
        let (row, owners) = self.seen_recording(user, id).await?;
        let owns = owners.iter().any(|o| o.user_id == user.id && !o.canceled);
        if owns {
            sqlx::query("UPDATE live_recording_owners SET keep = ? WHERE recording_id = ? AND user_id = ?")
                .bind(keep)
                .bind(id)
                .bind(user.id)
                .execute(&self.db.write)
                .await
                .map_err(internal)?;
        } else if !keep {
            sqlx::query("UPDATE live_recording_owners SET keep = 0 WHERE recording_id = ?")
                .bind(id)
                .execute(&self.db.write)
                .await
                .map_err(internal)?;
        } else {
            return Err(AppError::ConflictAs("not_yours", "only those who asked for a recording keep it".into()));
        }
        self.tell_owners(&[id]).await;
        Ok(self.recordings_out(user, vec![row]).await?.remove(0))
    }

    /// The space recordings take and have, for administrators.
    pub async fn recordings_space(&self) -> Result<SpaceOut, AppError> {
        let settings = self.settings();
        let used = self.used_bytes().await;
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM live_recordings WHERE state = 'done'")
            .fetch_one(&self.db.read)
            .await
            .map_err(internal)?;
        let mut roots: Vec<PathBuf> = Vec::new();
        for library_id in [settings.recordings_tv_library, settings.recordings_movie_library].into_iter().flatten() {
            if let Some(root) = self.root_of(library_id).await
                && !roots.contains(&root)
            {
                roots.push(root);
            }
        }
        let mut folders = Vec::with_capacity(roots.len());
        // What each disk could take more, once: two folders on one disk
        // share its free space.
        let mut could_take = Some(used);
        let mut disks: Vec<PathBuf> = Vec::new();
        for root in roots {
            // Folders are made as the settings are saved: one that isn't
            // there is away, and the disk below it says nothing of it.
            let found = tokio::fs::metadata(&root).await.is_ok_and(|m| m.is_dir());
            let measured = if found {
                let root = root.clone();
                crate::util::blocking(move || {
                    let space = paths::disk_space(&root)?;
                    Ok::<_, anyhow::Error>((root, space))
                })
                .await
                .ok()
            } else {
                None
            };
            let total = measured.as_ref().map(|(_, (_, total))| *total).filter(|t| *t > 0);
            let min_free = settings.min_free_bytes(total);
            match &measured {
                Some((there, (free, _))) => {
                    let (this, known) = (there.clone(), disks.clone());
                    let seen = crate::util::blocking(move || {
                        Ok::<_, anyhow::Error>(known.iter().any(|d| paths::same_disk(d, &this)))
                    })
                    .await
                    .unwrap_or(false);
                    if !seen {
                        disks.push(there.clone());
                        could_take = could_take.map(|c| c + free.saturating_sub(min_free));
                    }
                }
                None => could_take = None,
            }
            folders.push(SpaceFolder {
                path: root.to_string_lossy().into_owned(),
                free_bytes: measured.as_ref().map(|(_, (free, _))| *free),
                total_bytes: total,
                min_free_bytes: min_free,
                found,
            });
        }
        Ok(SpaceOut {
            used_bytes: used,
            recordings: count,
            max_bytes: (settings.recordings_max_gb > 0).then(|| u64::from(settings.recordings_max_gb) * GB),
            could_take_bytes: could_take.filter(|_| !folders.is_empty()),
            min_free_auto: settings.recordings_min_free_auto,
            min_free_bytes: settings.min_free_bytes(None),
            keep_days: settings.recordings_keep_days,
            make_room: settings.recordings_make_room,
            folders,
        })
    }

    /// The asker's series.
    pub async fn rules(&self, user: &AuthUser) -> Result<Vec<RuleOut>, AppError> {
        let rows: Vec<RuleRow> =
            sqlx::query_as("SELECT * FROM live_recording_rules WHERE user_id = ? ORDER BY title COLLATE NOCASE")
                .bind(user.id)
                .fetch_all(&self.db.read)
                .await
                .map_err(internal)?;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            out.push(self.rule_out(r).await?);
        }
        Ok(out)
    }

    async fn rule_out(&self, r: RuleRow) -> Result<RuleOut, AppError> {
        let scheduled: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM live_recording_owners o JOIN live_recordings l ON l.id = o.recording_id \
             WHERE o.rule_id = ? AND o.canceled = 0 AND l.state IN ('scheduled', 'recording')",
        )
        .bind(r.id)
        .fetch_one(&self.db.read)
        .await
        .map_err(internal)?;
        let channel_name = match r.channel_id {
            Some(id) => self.channel_row(id).await.ok().map(|c| c.display_name().to_owned()),
            None => None,
        };
        Ok(RuleOut {
            id: r.id,
            title: r.title,
            channel_id: r.channel_id,
            channel_name,
            new_only: r.new_only,
            padding_before: r.padding_before,
            padding_after: r.padding_after,
            scheduled,
        })
    }

    async fn own_rule(&self, user: &AuthUser, id: i64) -> Result<RuleRow, AppError> {
        sqlx::query_as("SELECT * FROM live_recording_rules WHERE id = ? AND user_id = ?")
            .bind(id)
            .bind(user.id)
            .fetch_optional(&self.db.read)
            .await
            .map_err(internal)?
            .ok_or_else(|| AppError::not_found(format!("series {id} not found")))
    }

    /// Records a series for `user`: the one there for its title (and
    /// channel) is changed instead.
    pub async fn add_rule(&self, user: &AuthUser, input: RuleInput) -> Result<RuleOut, AppError> {
        if !self.recordings_ready() {
            return Err(AppError::ConflictAs(
                "no_recordings_library",
                "no library is chosen for recordings in Live TV's settings".into(),
            ));
        }
        let title = input.title.trim();
        let key = plan::fold(title);
        if title.chars().count() > MAX_TITLE || key.is_empty() {
            return Err(AppError::bad_request("a series' title must have letters or digits, 300 characters at most"));
        }
        if let Some(channel) = input.channel_id {
            self.channel(user, channel).await?;
        }
        let padding_before = padding(input.padding_before, PADDING_BEFORE)?;
        let padding_after = padding(input.padding_after, PADDING_AFTER)?;
        let new_only = input.new_only.unwrap_or(true);
        let there: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM live_recording_rules WHERE user_id = ? AND title_key = ? AND IFNULL(channel_id, 0) = ?",
        )
        .bind(user.id)
        .bind(&key)
        .bind(input.channel_id.unwrap_or(0))
        .fetch_optional(&self.db.read)
        .await
        .map_err(internal)?;
        let id = match there {
            Some(id) => {
                sqlx::query(
                    "UPDATE live_recording_rules SET new_only = ?, padding_before = ?, padding_after = ? WHERE id = ?",
                )
                .bind(new_only)
                .bind(padding_before)
                .bind(padding_after)
                .bind(id)
                .execute(&self.db.write)
                .await
                .map_err(internal)?;
                id
            }
            None => {
                let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM live_recording_rules WHERE user_id = ?")
                    .bind(user.id)
                    .fetch_one(&self.db.read)
                    .await
                    .map_err(internal)?;
                if count >= RULES_PER_USER {
                    return Err(AppError::ConflictAs(
                        "too_many_series",
                        format!("an account records at most {RULES_PER_USER} series"),
                    ));
                }
                sqlx::query_scalar(
                    "INSERT INTO live_recording_rules (user_id, title, title_key, channel_id, new_only, padding_before, \
                     padding_after, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
                )
                .bind(user.id)
                .bind(title)
                .bind(&key)
                .bind(input.channel_id)
                .bind(new_only)
                .bind(padding_before)
                .bind(padding_after)
                .bind(now())
                .fetch_one(&self.db.write)
                .await
                .map_err(internal)?
            }
        };
        self.after_rules(user).await;
        let rule = self.own_rule(user, id).await?;
        self.rule_out(rule).await
    }

    /// Changes one of the asker's series.
    pub async fn update_rule(&self, user: &AuthUser, id: i64, patch: RulePatch) -> Result<RuleOut, AppError> {
        let rule = self.own_rule(user, id).await?;
        let new_only = patch.new_only.unwrap_or(rule.new_only);
        let padding_before = padding(patch.padding_before, rule.padding_before)?;
        let padding_after = padding(patch.padding_after, rule.padding_after)?;
        sqlx::query("UPDATE live_recording_rules SET new_only = ?, padding_before = ?, padding_after = ? WHERE id = ?")
            .bind(new_only)
            .bind(padding_before)
            .bind(padding_after)
            .bind(id)
            .execute(&self.db.write)
            .await
            .map_err(internal)?;
        self.after_rules(user).await;
        let rule = self.own_rule(user, id).await?;
        self.rule_out(rule).await
    }

    /// Stops recording one of the asker's series: its recordings to come
    /// are canceled (those under way go on).
    pub async fn delete_rule(&self, user: &AuthUser, id: i64) -> Result<(), AppError> {
        self.own_rule(user, id).await?;
        let mut tx = self.db.write.begin().await.map_err(internal)?;
        // Let go rather than canceled: a canceled episode is one the series
        // never records again, and the series may be asked for again.
        let let_go: Vec<i64> = sqlx::query_scalar(
            "DELETE FROM live_recording_owners WHERE rule_id = ? AND canceled = 0 AND recording_id IN \
             (SELECT id FROM live_recordings WHERE state = 'scheduled') RETURNING recording_id",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await
        .map_err(internal)?;
        sqlx::query("DELETE FROM live_recording_rules WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        // A task waiting to start one nobody wants now doesn't.
        for recording in let_go {
            if self.owners(recording).await.map_err(internal)?.iter().all(|o| o.canceled) {
                self.stop_recording(recording, reason::STOPPED);
            }
        }
        self.after_rules(user).await;
        Ok(())
    }

    async fn after_rules(&self, user: &AuthUser) {
        self.events.send(ServerEvent::LiveRecordingsChanged { user_id: user.id });
        self.recordings_changed();
    }
}

/// Makes the recording of `airing`, or takes up the one there: a canceled
/// one is scheduled again. Its id.
async fn upsert(
    tx: &mut sqlx::SqliteConnection,
    airing: &plan::Airing,
    channel_name: &str,
    (padding_before, padding_after): (i64, i64),
    conflict: bool,
    place: Option<(i64, (i64, i64))>,
    at: i64,
) -> Result<i64, AppError> {
    // A canceled one taken up again is as the plan says now, its conflict
    // and its place; one there already keeps its own until the next plan.
    sqlx::query_scalar(
        "INSERT INTO live_recordings (channel_id, channel_name, title, title_key, subtitle, description, categories, \
         season, episode, program_key, start, stop, padding_before, padding_after, state, conflict, created_at, \
         tune_channel_id, rec_start, rec_stop) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'scheduled', ?, ?, ?, ?, ?) \
         ON CONFLICT (channel_id, start) DO UPDATE SET \
         conflict = CASE WHEN state = 'canceled' THEN excluded.conflict ELSE conflict END, \
         tune_channel_id = CASE WHEN state = 'canceled' THEN excluded.tune_channel_id ELSE tune_channel_id END, \
         rec_start = CASE WHEN state = 'canceled' THEN excluded.rec_start ELSE rec_start END, \
         rec_stop = CASE WHEN state = 'canceled' THEN excluded.rec_stop ELSE rec_stop END, \
         reason = CASE WHEN state = 'canceled' THEN NULL ELSE reason END, \
         state = CASE WHEN state = 'canceled' THEN 'scheduled' ELSE state END, \
         padding_before = MAX(padding_before, excluded.padding_before), \
         padding_after = MAX(padding_after, excluded.padding_after) \
         RETURNING id",
    )
    .bind(airing.channel_id)
    .bind(channel_name)
    .bind(&airing.title)
    .bind(&airing.title_key)
    .bind(&airing.subtitle)
    .bind(&airing.description)
    .bind((!airing.categories.is_empty()).then(|| serde_json::to_string(&airing.categories).unwrap_or_default()))
    .bind(airing.season)
    .bind(airing.episode)
    .bind(&airing.program_key)
    .bind(airing.start)
    .bind(airing.stop)
    .bind(padding_before)
    .bind(padding_after)
    .bind(conflict)
    .bind(at)
    .bind(place.map(|(channel, _)| channel))
    .bind(place.map(|(_, w)| w.0))
    .bind(place.map(|(_, w)| w.1))
    .fetch_one(&mut *tx)
    .await
    .map_err(internal)
}

/// Writes what comes to `file` until the sender goes: the bytes written.
async fn write(
    file: std::fs::File,
    mut rx: mpsc::UnboundedReceiver<Bytes>,
    queued: Arc<std::sync::atomic::AtomicUsize>,
) -> std::io::Result<u64> {
    let mut out = tokio::io::BufWriter::with_capacity(1 << 20, tokio::fs::File::from_std(file));
    let mut written = 0u64;
    let mut synced = Instant::now();
    while let Some(chunk) = rx.recv().await {
        queued.fetch_sub(chunk.len(), std::sync::atomic::Ordering::Relaxed);
        out.write_all(&chunk).await?;
        written += chunk.len() as u64;
        if synced.elapsed() >= SYNC_EVERY {
            out.flush().await?;
            out.get_ref().sync_data().await?;
            synced = Instant::now();
        }
    }
    out.flush().await?;
    out.get_ref().sync_all().await?;
    Ok(written)
}

/// What [`remove_own_file`] did.
#[derive(Debug, PartialEq)]
enum Removed {
    Deleted,
    /// Not there, or another file in its place: left as it is.
    NotOurs,
}

/// Deletes the recording `file`, written below one of `roots`, only when it
/// is that recording's: a file, inside them, of `size` bytes and
/// fingerprint `print` (when known).
fn remove_own_file(file: &Path, roots: &[PathBuf], size: Option<i64>, print: Option<&str>) -> std::io::Result<Removed> {
    let meta = match std::fs::symlink_metadata(file) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Removed::NotOurs),
        Err(err) => return Err(err),
    };
    let real = file.canonicalize()?;
    let inside = roots.iter().filter_map(|r| r.canonicalize().ok()).any(|r| real.starts_with(r));
    if !meta.is_file() || !inside {
        return Ok(Removed::NotOurs);
    }
    if size.is_some_and(|size| u64::try_from(size).ok() != Some(meta.len())) {
        return Ok(Removed::NotOurs);
    }
    if let Some(print) = print
        && crate::store::fingerprint(&real)? != print
    {
        return Ok(Removed::NotOurs);
    }
    // Where it is, looked at again just before: a folder swapped for a link
    // meanwhile leads somewhere else.
    if file.canonicalize().ok().as_deref() != Some(real.as_path())
        || !std::fs::symlink_metadata(&real).is_ok_and(|m| m.is_file())
    {
        return Ok(Removed::NotOurs);
    }
    std::fs::remove_file(&real)?;
    Ok(Removed::Deleted)
}

/// Whether a file is where it was.
#[derive(Debug, PartialEq)]
enum Seen {
    There,
    Gone,
    /// Its folder can't be read: a disk or share away.
    Unknown,
}

/// Whether `path` is there, told only when its folder (and `root`) can be
/// read.
fn file_seen(path: &Path, root: Option<&Path>, size: Option<u64>) -> Seen {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        // Another file in its place (of another size) isn't the recording.
        return if size.is_none_or(|size| meta.len() == size) { Seen::There } else { Seen::Gone };
    }
    let readable = |dir: &Path| std::fs::read_dir(dir).is_ok();
    if root.is_some_and(|r| !readable(r)) {
        return Seen::Unknown;
    }
    // Its folder gone with it, below a root that is there: gone too.
    let mut parent = path.parent();
    while let Some(dir) = parent {
        if readable(dir) {
            return Seen::Gone;
        }
        if root.is_some_and(|r| dir == r) {
            break;
        }
        parent = dir.parent();
    }
    Seen::Unknown
}

/// The work files below `root`: each recording's id, the token of its
/// name, its path and age. None when its work folder isn't one
/// ([`paths::work_folder`]).
fn work_files(root: &Path) -> Vec<(i64, Option<String>, PathBuf, Duration)> {
    let dir = match paths::work_folder(root) {
        Ok(Some(dir)) => dir,
        Ok(None) => return Vec::new(),
        Err(err) => {
            tracing::warn!("a recordings work folder isn't looked in: {err:#}");
            return Vec::new();
        }
    };
    let Ok(read) = std::fs::read_dir(&dir) else { return Vec::new() };
    read.flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let (id, token) = paths::parse_work_name(&name)?;
            let path = paths::work_file(&dir, id, token.as_deref())?;
            let age = std::fs::symlink_metadata(&path).ok()?.modified().ok()?.elapsed().unwrap_or_default();
            Some((id, token, path, age))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_recordings_own_file_is_deleted() {
        let dir = crate::testing::tempdir();
        let root = dir.path().join("tv");
        std::fs::create_dir_all(root.join("Show")).unwrap();
        let file = root.join("Show/a.ts");
        std::fs::write(&file, vec![0x47; 4096]).unwrap();
        let print = crate::store::fingerprint(&file).unwrap();
        let roots = [root.clone()];
        // Another file in its place, the same size: left.
        std::fs::write(&file, vec![0x48; 4096]).unwrap();
        assert_eq!(remove_own_file(&file, &roots, Some(4096), Some(&print)).unwrap(), Removed::NotOurs);
        assert!(file.exists());
        // Another size: left.
        std::fs::write(&file, vec![0x47; 100]).unwrap();
        assert_eq!(remove_own_file(&file, &roots, Some(4096), None).unwrap(), Removed::NotOurs);
        // Outside the folder it was written in: left.
        let outside = dir.path().join("b.ts");
        std::fs::write(&outside, b"x").unwrap();
        assert_eq!(remove_own_file(&outside, &roots, None, None).unwrap(), Removed::NotOurs);
        assert!(outside.exists());
        // Gone already: nothing to do.
        assert_eq!(remove_own_file(&root.join("gone.ts"), &roots, None, None).unwrap(), Removed::NotOurs);
        // Its own.
        std::fs::write(&file, vec![0x47; 4096]).unwrap();
        assert_eq!(remove_own_file(&file, &roots, Some(4096), Some(&print)).unwrap(), Removed::Deleted);
        assert!(!file.exists());
    }

    #[cfg(unix)]
    #[test]
    fn work_files_are_only_looked_for_in_a_work_folder_of_its_own() {
        let dir = crate::testing::tempdir();
        let root = dir.path().join("tv");
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("7.ts"), b"x").unwrap();
        // A link in the work folder's place: nothing there is listed.
        std::os::unix::fs::symlink(&elsewhere, root.join(paths::TEMP_DIR)).unwrap();
        assert!(work_files(&root).is_empty());
        std::fs::remove_file(root.join(paths::TEMP_DIR)).unwrap();
        // A work folder of its own: its files, but not a link among them.
        let work = root.join(paths::TEMP_DIR);
        std::fs::create_dir(&work).unwrap();
        std::fs::write(work.join("3.ts"), b"x").unwrap();
        std::os::unix::fs::symlink(elsewhere.join("7.ts"), work.join("7.ts")).unwrap();
        let ids: Vec<i64> = work_files(&root).into_iter().map(|(id, _, _, _)| id).collect();
        assert_eq!(ids, vec![3]);
    }

    #[test]
    fn a_file_is_missing_only_when_its_folder_can_be_read() {
        let dir = crate::testing::tempdir();
        let root = dir.path().join("tv");
        std::fs::create_dir_all(root.join("Show")).unwrap();
        let file = root.join("Show/a.ts");
        assert_eq!(file_seen(&file, Some(&root), None), Seen::Gone);
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(file_seen(&file, Some(&root), None), Seen::There);
        assert_eq!(file_seen(&file, Some(&root), Some(1)), Seen::There);
        // Another file in its place.
        assert_eq!(file_seen(&file, Some(&root), Some(2)), Seen::Gone);
        // Its show's folder gone, the root there: gone.
        std::fs::remove_dir_all(root.join("Show")).unwrap();
        assert_eq!(file_seen(&file, Some(&root), None), Seen::Gone);
        // The disk away: not known.
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(file_seen(&file, Some(&root), None), Seen::Unknown);
    }

    #[test]
    fn films_go_to_the_movie_library_and_the_rest_to_the_tv_one() {
        let set = |tv, movies| LiveSettings {
            recordings_tv_library: tv,
            recordings_movie_library: movies,
            ..Default::default()
        };
        let film = ["Movie".to_owned()];
        let news = ["News".to_owned()];
        let at = |library_id, film| Some(Destination { library_id, film });
        assert_eq!(destination(&set(Some(1), Some(2)), &film), at(2, true));
        assert_eq!(destination(&set(Some(1), Some(2)), &news), at(1, false));
        assert_eq!(destination(&set(Some(1), None), &film), at(1, false));
        assert_eq!(destination(&set(None, Some(2)), &news), at(2, true));
        assert_eq!(destination(&set(None, None), &news), None);
    }

    #[test]
    fn a_recording_is_no_longer_than_twelve_hours() {
        let row = RecordingRow {
            id: 1,
            channel_id: Some(1),
            channel_name: String::new(),
            title: String::new(),
            title_key: String::new(),
            subtitle: None,
            description: None,
            categories: None,
            season: None,
            episode: None,
            program_key: None,
            start: 1000,
            stop: 1000 + 86_400,
            padding_before: 60,
            padding_after: 180,
            state: "scheduled".into(),
            reason: None,
            conflict: false,
            library_id: None,
            path: None,
            bytes: 0,
            started_at: None,
            ended_at: None,
            created_at: 0,
            tune_channel_id: None,
            rec_start: None,
            rec_stop: None,
            root: None,
            file_size: None,
            file_print: None,
            work_name: None,
        };
        assert_eq!(row.window(), (940, 940 + MAX_LENGTH));
        assert_eq!(RecordingRow { stop: 2000, ..row.clone() }.window(), (940, 2180));
        // As the plan placed it, its padding trimmed.
        assert_eq!(
            RecordingRow { stop: 2000, rec_start: Some(1000), rec_stop: Some(2000), ..row }.window(),
            (1000, 2000)
        );
    }
}
