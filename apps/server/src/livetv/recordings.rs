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
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use parking_lot::Mutex;
use tokio::io::AsyncWriteExt;
use tokio::sync::{Notify, broadcast, mpsc};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use super::plan::{self, Change, State};
use super::tuner::{RecordAs, Tune};
use super::{Access, ChannelRow, LiveSettings, LiveTv, SourceOf, paths};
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
pub const MAX_LENGTH: i64 = 12 * 3600;
/// A tuner lost is held again this often.
const RETRY_EVERY: Duration = Duration::from_secs(10);
/// What is written is made safe on disk this often.
const SYNC_EVERY: Duration = Duration::from_secs(10);
/// Free space is looked at this often while recording.
const SPACE_EVERY: Duration = Duration::from_secs(60);
/// Chunks waiting for the writer, at most: a disk slower than the tuner
/// makes the recording fall behind the tuner's own buffer, which is said.
const WRITER_CHUNKS: usize = 512;
/// Recordings canceled or failed are kept this long.
const KEPT: i64 = 30 * 86_400;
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
    pub const INTERRUPTED: &str = "interrupted";
    pub const STOPPED: &str = "stopped";
}

pub struct Recorder {
    scanner: Arc<Scanner>,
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
}

impl Recorder {
    pub fn new(scanner: Arc<Scanner>) -> Self {
        Self {
            scanner,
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
}

impl RecordingRow {
    pub fn state(&self) -> State {
        match self.state.as_str() {
            "recording" => State::Recording,
            "done" => State::Done,
            "failed" => State::Failed,
            "canceled" => State::Canceled,
            _ => State::Scheduled,
        }
    }

    pub fn categories(&self) -> Vec<String> {
        self.categories.as_deref().and_then(|c| serde_json::from_str(c).ok()).unwrap_or_default()
    }

    /// When it starts and stops recording: padding and all, and no longer
    /// than [`MAX_LENGTH`].
    pub fn window(&self) -> (i64, i64) {
        let from = self.start - self.padding_before;
        (from, (self.stop + self.padding_after).min(from + MAX_LENGTH))
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct OwnerRow {
    pub recording_id: i64,
    pub user_id: i64,
    pub rule_id: Option<i64>,
    pub canceled: bool,
    pub created_at: i64,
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
                if let Err(err) = this.plan_recordings().await {
                    tracing::warn!("planning Live TV recordings failed: {err}");
                }
                if let Err(err) = this.start_due().await {
                    tracing::warn!("starting Live TV recordings failed: {err}");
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

    /// The libraries chosen for recordings exist, are of their kind, and
    /// their first folder takes files.
    pub(crate) async fn check_recordings_libraries(&self, settings: &LiveSettings) -> Result<(), AppError> {
        let chosen =
            [(settings.recordings_tv_library, "shows", "TV"), (settings.recordings_movie_library, "movies", "movie")];
        for (id, kind, named) in chosen {
            let Some(id) = id else { continue };
            let library = crate::library::get_library(&self.db, id).await.map_err(internal)?;
            let Some(library) = library.filter(|l| l.kind == kind) else {
                return Err(AppError::bad_request(format!("recordings' {named} library isn't a {named} library")));
            };
            let Some(root) = library.paths().into_iter().next() else {
                return Err(AppError::bad_request(format!("recordings' {named} library has no folder")));
            };
            let writable = crate::util::blocking(move || {
                let dir = paths::make_folders(&root, &[paths::TEMP_DIR.to_owned()])?;
                let probe = dir.join(format!("probe-{}", uuid::Uuid::new_v4().simple()));
                std::fs::File::create_new(&probe)?;
                std::fs::remove_file(&probe)?;
                Ok::<_, anyhow::Error>(())
            })
            .await;
            if let Err(err) = writable {
                return Err(AppError::bad_request(format!(
                    "recordings can't be written in the {named} library's folder: {err:#}"
                )));
            }
        }
        Ok(())
    }

    /// Folds the titles of programs read before titles were folded, once.
    async fn fold_titles(&self) {
        let titles: Vec<String> =
            sqlx::query_scalar("SELECT DISTINCT title FROM live_programs WHERE title_key IS NULL LIMIT 100000")
                .fetch_all(&self.db.read)
                .await
                .unwrap_or_default();
        for batch in titles.chunks(500) {
            let Ok(mut tx) = self.db.write.begin().await else { return };
            for title in batch {
                let _ = sqlx::query("UPDATE live_programs SET title_key = ? WHERE title = ? AND title_key IS NULL")
                    .bind(plan::fold(title))
                    .bind(title)
                    .execute(&mut *tx)
                    .await;
            }
            let _ = tx.commit().await;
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
            let may = match allowed.get(&r.user_id) {
                Some(may) => *may,
                None => {
                    let user = AuthUser::load(&self.db, r.user_id).await.map_err(internal)?;
                    let may = match &user {
                        Some(user) => self.may_record(user).await,
                        None => false,
                    };
                    allowed.insert(r.user_id, may);
                    may
                }
            };
            if may {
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
            owners.entry(o.recording_id).or_default().push(plan::Owner {
                user_id: o.user_id,
                rule_id: o.rule_id,
                canceled: o.canceled,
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
        let changes = plan::plan(&plan::World {
            now: at,
            rules: &rules,
            airings: &airings,
            recordings: &recordings,
            channels: &channels,
            sources: &sources,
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
                         season = ?, episode = ?, program_key = ? WHERE id = ? AND state = 'scheduled'",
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
                Change::Schedule { airing, user_id, rule_id, padding_before, padding_after, conflict } => {
                    let name =
                        channels.get(&airing.channel_id).map(|c| c.display_name().to_owned()).unwrap_or_default();
                    let id = upsert(&mut tx, airing, &name, *padding_before, *padding_after, *conflict, at).await?;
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
        sqlx::query(
            "DELETE FROM live_recordings WHERE (state IN ('done', 'failed', 'canceled') AND NOT EXISTS \
             (SELECT 1 FROM live_recording_owners o WHERE o.recording_id = live_recordings.id)) \
             OR (state IN ('failed', 'canceled') AND stop < ?)",
        )
        .bind(at - KEPT)
        .execute(&self.db.write)
        .await
        .map_err(internal)?;
        Ok(canceled)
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
            if !owners.iter().any(|o| !o.canceled) {
                continue;
            }
            if row.window().1 <= at {
                // Its time passed while the server was stopped.
                match row.state() {
                    State::Recording => {
                        let outcome = Outcome { gap: true, ..Outcome::default() };
                        self.finish(&row, outcome).await;
                    }
                    _ => self.fail(&row, reason::INTERRUPTED).await,
                }
                continue;
            }
            if self.recorder.running.lock().len() >= plan::AT_ONCE {
                break;
            }
            let running = Running { stop: CancellationToken::new(), why: Arc::default() };
            self.recorder.running.lock().insert(row.id, running.clone());
            let this = self.clone();
            self.recorder.tasks.spawn(async move {
                let id = row.id;
                this.record(row, running).await;
                this.recorder.running.lock().remove(&id);
                this.recordings_changed();
            });
        }
        Ok(())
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
    /// administrator among them, else the first to ask for it.
    async fn taker(&self, id: i64) -> Option<(i64, String, bool)> {
        let owners = self.owners(id).await.ok()?;
        let mut first = None;
        for o in owners.iter().filter(|o| !o.canceled) {
            let user = AuthUser::load(&self.db, o.user_id).await.ok().flatten()?;
            let admin = user.is_admin;
            if admin {
                return Some((user.id, user.username, true));
            }
            first.get_or_insert((user.id, user.username, false));
        }
        first
    }

    /// The folder of library `library_id` recordings are written below.
    async fn root_of(&self, library_id: i64) -> Option<PathBuf> {
        crate::library::get_library(&self.db, library_id).await.ok().flatten()?.paths().into_iter().next()
    }

    /// Whether the disk of `root` has the free space the settings ask for.
    async fn space_left(&self, root: PathBuf) -> bool {
        let min = u64::from(self.settings().recordings_min_free_gb) * 1_000_000_000;
        match crate::util::blocking(move || Ok::<_, anyhow::Error>(paths::free_bytes(&root)?)).await {
            Ok(free) => free >= min,
            Err(err) => {
                tracing::warn!("the free space of a recordings folder can't be read: {err:#}");
                true
            }
        }
    }

    /// Records `row` from its start to its stop, then finishes it.
    async fn record(self: &Arc<Self>, row: RecordingRow, running: Running) {
        let stopping = self.recorder.stopping.lock().clone();
        let (from, until) = row.window();
        let wait = Duration::from_secs(u64::try_from(from - now()).unwrap_or(0));
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            () = running.stop.cancelled() => {
                // Canceled before it started: its owners' doing, nothing to finish.
                return;
            }
            () = stopping.cancelled() => return,
        }
        let id = row.id;
        // Where it goes, as the settings say now; kept once it started.
        let destination = match row.library_id {
            Some(library_id) => Some(library_id),
            None => destination(&self.settings(), &row.categories()).map(|d| d.library_id),
        };
        let Some((library_id, root)) = (match destination {
            Some(library_id) => self.root_of(library_id).await.map(|root| (library_id, root)),
            None => None,
        }) else {
            return self.fail(&row, reason::NO_LIBRARY).await;
        };
        if !self.space_left(root.clone()).await {
            return self.fail(&row, reason::DISK_FULL).await;
        }
        let opened = {
            let root = root.clone();
            crate::util::blocking(move || Ok::<_, anyhow::Error>(paths::open_temp(&root, id)?)).await
        };
        let (_, file) = match opened {
            Ok(opened) => opened,
            Err(err) => {
                tracing::warn!(recording = id, "a recording's file can't be made: {err:#}");
                return self.fail(&row, reason::WRITE_FAILED).await;
            }
        };
        // Recording already when the server stopped: what follows comes after a gap.
        let resumed = row.state() == State::Recording;
        let _ = sqlx::query(
            "UPDATE live_recordings SET state = 'recording', conflict = 0, library_id = ?, \
             started_at = COALESCE(started_at, ?) WHERE id = ?",
        )
        .bind(library_id)
        .bind(now())
        .bind(id)
        .execute(&self.db.write)
        .await;
        self.tell_owners(&[id]).await;
        tracing::info!(recording = id, channel = ?row.channel_id, "recording started{}", if resumed { " again" } else { "" });

        let (tx, rx) = mpsc::channel::<Bytes>(WRITER_CHUNKS);
        let writer = tokio::spawn(write(file, rx));
        let mut outcome = Outcome { gap: resumed, ..Outcome::default() };
        let ended = async {
            tokio::time::sleep(Duration::from_secs(u64::try_from(until - now()).unwrap_or(0))).await;
        };
        tokio::pin!(ended);
        let mut space_checked = Instant::now();
        let mut after = None;
        let mut had_tuner = false;
        'recording: loop {
            let tunes = match row.channel_id {
                Some(channel) => self.tunes_of(channel).await,
                None => Err(AppError::not_found("the channel is gone")),
            };
            let held = match &tunes {
                Ok(tunes) => {
                    let tune: Vec<Tune<'_>> = tunes
                        .iter()
                        .map(|(channel, source)| Tune {
                            channel,
                            source_name: source.name.clone(),
                            max_connections: source.max_connections,
                            user_agent: source.user_agent.clone(),
                            device: source.device,
                        })
                        .collect();
                    match self.taker(id).await {
                        Some((user_id, username, admin)) => {
                            let how = RecordAs { recording_id: id, user_id, username: &username, admin, after };
                            self.tuners.record(how, &tune).await.map_err(|err| (reason::NO_TUNER, err))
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
                    let mut chunks = std::mem::take(&mut held.backlog).into_iter();
                    let mut space = tokio::time::interval_at(
                        tokio::time::Instant::now() + SPACE_EVERY.saturating_sub(space_checked.elapsed()),
                        SPACE_EVERY,
                    );
                    loop {
                        let chunk = if let Some(chunk) = chunks.next() {
                            Ok(chunk)
                        } else {
                            tokio::select! {
                                got = held.rx.recv() => got,
                                () = held.stopped.cancelled() => {
                                    outcome.why = Some(reason::STOPPED);
                                    self.tuners.unhold(held.channel_id, id);
                                    break 'recording;
                                }
                                () = running.stop.cancelled() => {
                                    outcome.why = running.why.lock().or(Some(reason::STOPPED));
                                    self.tuners.unhold(held.channel_id, id);
                                    break 'recording;
                                }
                                () = stopping.cancelled() => {
                                    outcome.shutdown = true;
                                    self.tuners.unhold(held.channel_id, id);
                                    break 'recording;
                                }
                                () = &mut ended => {
                                    self.tuners.unhold(held.channel_id, id);
                                    break 'recording;
                                }
                                _ = space.tick() => {
                                    space_checked = Instant::now();
                                    if !self.space_left(root.clone()).await {
                                        tracing::warn!(recording = id, "a recording stopped: its disk is full");
                                        outcome.why = Some(reason::DISK_FULL);
                                        self.tuners.unhold(held.channel_id, id);
                                        break 'recording;
                                    }
                                    continue;
                                }
                            }
                        };
                        match chunk {
                            Ok(chunk) => {
                                if tx.send(chunk).await.is_err() {
                                    outcome.why = Some(reason::WRITE_FAILED);
                                    self.tuners.unhold(held.channel_id, id);
                                    break 'recording;
                                }
                            }
                            Err(broadcast::error::RecvError::Lagged(missed)) => {
                                tracing::warn!(
                                    recording = id,
                                    "a recording fell behind its tuner: {missed} chunks of it were lost"
                                );
                                outcome.gap = true;
                            }
                            Err(broadcast::error::RecvError::Closed) => {
                                tracing::info!(recording = id, "a recording's tuner stopped: holding it again");
                                outcome.gap = true;
                                self.tuners.unhold(held.channel_id, id);
                                break;
                            }
                        }
                    }
                }
                Err((why, err)) => {
                    if why == reason::STOPPED {
                        outcome.why = Some(why);
                        break 'recording;
                    }
                    if had_tuner {
                        outcome.gap = true;
                    } else {
                        outcome.never = Some(why);
                    }
                    tracing::info!(recording = id, "a recording has no tuner now: {err}");
                }
            }
            // Again in a while, unless its time is up or it is stopped.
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
        drop(tx);
        match writer.await {
            Ok(Ok(_)) => {}
            Ok(Err(err)) => {
                tracing::warn!(recording = id, "writing a recording failed: {err}");
                outcome.why = outcome.why.or(Some(reason::WRITE_FAILED));
            }
            Err(err) => tracing::warn!(recording = id, "a recording's writer failed: {err}"),
        }
        if outcome.shutdown {
            tracing::info!(recording = id, "recording paused as the server stops");
            return;
        }
        let row = self.recording_row(id).await.ok().flatten().unwrap_or(row);
        self.finish(&row, outcome).await;
    }

    /// Moves a recording into its library, or fails it when nothing came.
    async fn finish(&self, row: &RecordingRow, outcome: Outcome) {
        let id = row.id;
        let Some(library_id) = row.library_id else {
            return self.fail(row, outcome.never.unwrap_or(reason::NO_TUNER)).await;
        };
        let Some(root) = self.root_of(library_id).await else {
            tracing::warn!(recording = id, "a recording's library is gone: its file stays in its folder");
            return self.fail(row, reason::NO_LIBRARY).await;
        };
        let temp = paths::temp_of(&root, id);
        let bytes =
            tokio::fs::symlink_metadata(&temp).await.map(|m| if m.is_file() { m.len() } else { 0 }).unwrap_or(0);
        if bytes == 0 {
            let _ = tokio::fs::remove_file(&temp).await;
            let why = match outcome.why {
                Some(why @ (reason::DISK_FULL | reason::WRITE_FAILED | reason::STOPPED)) => why,
                _ => outcome.never.unwrap_or(reason::NO_TUNER),
            };
            return self.fail(row, why).await;
        }
        let local: Option<String> =
            sqlx::query_scalar("SELECT strftime('%Y-%m-%d|%H.%M', ?, 'unixepoch', 'localtime')")
                .bind(row.start)
                .fetch_one(&self.db.read)
                .await
                .ok();
        let (date, time) = local.as_deref().and_then(|l| l.split_once('|')).unwrap_or(("0000-00-00", "00.00"));
        let film = destination(&self.settings(), &row.categories())
            .is_some_and(|d| d.library_id == library_id && d.film)
            || crate::library::get_library(&self.db, library_id)
                .await
                .ok()
                .flatten()
                .is_some_and(|l| l.kind == "movies");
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
            crate::util::blocking(move || Ok::<_, anyhow::Error>(paths::place(&temp, &root, &rel)?)).await
        };
        let path = match placed {
            Ok(path) => path,
            Err(err) => {
                tracing::warn!(
                    recording = id,
                    "a recording couldn't be put into its library, and stays in its folder: {err:#}"
                );
                return self.fail(row, reason::WRITE_FAILED).await;
            }
        };
        let why = outcome.why.or(outcome.gap.then_some(reason::INTERRUPTED));
        let result = sqlx::query(
            "UPDATE live_recordings SET state = 'done', reason = ?, path = ?, bytes = ?, ended_at = ? WHERE id = ?",
        )
        .bind(why)
        .bind(path.to_string_lossy())
        .bind(bytes as i64)
        .bind(now())
        .bind(id)
        .execute(&self.db.write)
        .await;
        if let Err(err) = result {
            tracing::warn!(recording = id, "a recording's state wasn't saved: {err}");
        }
        tracing::info!(recording = id, bytes, "recording done");
        self.recorder.scanner.enqueue_changes(library_id, vec![path]);
        self.tell_owners(&[id]).await;
    }
}

/// Makes the recording of `airing`, or takes up the one there: a canceled
/// one is scheduled again. Its id.
async fn upsert(
    tx: &mut sqlx::SqliteConnection,
    airing: &plan::Airing,
    channel_name: &str,
    padding_before: i64,
    padding_after: i64,
    conflict: bool,
    at: i64,
) -> Result<i64, AppError> {
    sqlx::query_scalar(
        "INSERT INTO live_recordings (channel_id, channel_name, title, title_key, subtitle, description, categories, \
         season, episode, program_key, start, stop, padding_before, padding_after, state, conflict, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'scheduled', ?, ?) \
         ON CONFLICT (channel_id, start) DO UPDATE SET \
         state = CASE WHEN state = 'canceled' THEN 'scheduled' ELSE state END, \
         reason = CASE WHEN state = 'canceled' THEN NULL ELSE reason END, \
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
    .fetch_one(&mut *tx)
    .await
    .map_err(internal)
}

/// Writes what comes to `file` until the sender goes: the bytes written.
async fn write(file: std::fs::File, mut rx: mpsc::Receiver<Bytes>) -> std::io::Result<u64> {
    let mut out = tokio::io::BufWriter::with_capacity(1 << 20, tokio::fs::File::from_std(file));
    let mut written = 0u64;
    let mut synced = Instant::now();
    while let Some(chunk) = rx.recv().await {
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

#[cfg(test)]
mod tests {
    use super::*;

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
        };
        assert_eq!(row.window(), (940, 940 + MAX_LENGTH));
        assert_eq!(RecordingRow { stop: 2000, ..row }.window(), (940, 2180));
    }
}
