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
use serde::{Deserialize, Serialize};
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
pub const MAX_LENGTH: i64 = plan::MAX_LENGTH;
/// How late a recording may start before it counts as cut short.
const LATE: i64 = 60;
/// A tuner lost is held again this often.
const RETRY_EVERY: Duration = Duration::from_secs(10);
/// What is written is made safe on disk this often.
const SYNC_EVERY: Duration = Duration::from_secs(10);
/// Free space is looked at this often while recording.
const SPACE_EVERY: Duration = Duration::from_secs(60);
/// Bytes waiting for the writer, at most: a disk slower than the tuner
/// (or one that stopped answering) has what comes past it dropped, which
/// is said, rather than hold the recording up.
const WRITER_BYTES: usize = 64 << 20;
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
    pub const RECORDING_OFF: &str = "recording_off";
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
    /// The channel it records.
    channel_id: Option<i64>,
    /// The channel and source whose tuner it holds, or held last while it
    /// waits to hold one again: an administrator stopping either stops it.
    held: Arc<Mutex<Option<(i64, i64)>>>,
    /// It holds the tuner now.
    holding: Arc<std::sync::atomic::AtomicBool>,
}

impl Running {
    fn new(channel_id: Option<i64>) -> Self {
        Self {
            stop: CancellationToken::new(),
            why: Arc::default(),
            channel_id,
            held: Arc::default(),
            holding: Arc::default(),
        }
    }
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
    pub tune_channel_id: Option<i64>,
    pub rec_start: Option<i64>,
    pub rec_stop: Option<i64>,
    pub root: Option<String>,
    pub file_size: Option<i64>,
    pub file_print: Option<String>,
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

    /// The libraries newly chosen for recordings exist, are of their kind,
    /// and their first folder takes files. Those chosen before aren't looked
    /// at again: a disk away for a while doesn't keep Live TV's other
    /// settings from being saved.
    pub(crate) async fn check_recordings_libraries(
        &self,
        settings: &LiveSettings,
        before: &LiveSettings,
    ) -> Result<(), AppError> {
        let chosen = [
            (settings.recordings_tv_library, before.recordings_tv_library, "shows", "TV"),
            (settings.recordings_movie_library, before.recordings_movie_library, "movies", "movie"),
        ];
        for (id, was, kind, named) in chosen {
            let Some(id) = id.filter(|id| was != Some(*id)) else { continue };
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
            if self.recorder.running.lock().len() >= plan::AT_ONCE {
                break;
            }
            let running = Running::new(row.channel_id);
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
        let Some((library_id, root)) = self.root_for(&row).await else {
            return self.fail(&row, reason::NO_LIBRARY).await;
        };
        if !self.space_left(root.clone()).await {
            return if resumed {
                self.finish(&row, cut_short(reason::DISK_FULL)).await
            } else {
                self.fail(&row, reason::DISK_FULL).await
            };
        }
        let opened = {
            let root = root.clone();
            crate::util::blocking(move || Ok::<_, anyhow::Error>(paths::open_temp(&root, id, resumed)?)).await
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
            "UPDATE live_recordings SET state = 'recording', conflict = 0, library_id = ?, root = ?, \
             started_at = COALESCE(started_at, ?) WHERE id = ? AND state IN ('scheduled', 'recording')",
        )
        .bind(library_id)
        .bind(root.to_string_lossy())
        .bind(now())
        .bind(id)
        .execute(&self.db.write)
        .await;
        if !matches!(started, Ok(done) if done.rows_affected() == 1) {
            // Canceled in the meantime.
            drop(file);
            let temp = paths::temp_of(&root, id);
            if tokio::fs::symlink_metadata(&temp).await.is_ok_and(|m| m.is_file() && m.len() == 0) {
                let _ = tokio::fs::remove_file(&temp).await;
            }
            return;
        }
        row.root = Some(root.to_string_lossy().into_owned());
        row.library_id = Some(library_id);
        self.tell_owners(&[id]).await;
        tracing::info!(recording = id, channel = ?row.channel_id, "recording started{}", if resumed { " again" } else { "" });

        let writer = Writer::new(file);
        let mut outcome = Outcome { gap: resumed || late, ..Outcome::default() };
        let mut until = row.window().1;
        let ended = tokio::time::sleep(Duration::from_secs(u64::try_from(until - now()).unwrap_or(0)));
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
                                    space_checked = Instant::now();
                                    if !self.space_left(root.clone()).await {
                                        tracing::warn!(recording = id, "a recording stopped: its disk is full");
                                        outcome.why = Some(reason::DISK_FULL);
                                        break 'held true;
                                    }
                                    // The plan may have moved its end (its
                                    // padding given way to another's, or back).
                                    if let Ok(Some(now_row)) = self.recording_row(id).await
                                        && now_row.window().1 != until
                                    {
                                        until = now_row.window().1;
                                        ended.as_mut().reset(
                                            tokio::time::Instant::now()
                                                + Duration::from_secs(u64::try_from(until - now()).unwrap_or(0)),
                                        );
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
    /// One that can't be moved stays in its work folder, failed, for the
    /// sweep to try again ([`Self::sweep`]).
    async fn finish(&self, row: &RecordingRow, outcome: Outcome) {
        let id = row.id;
        let Some(library_id) = row.library_id else {
            return self.fail(row, outcome.never.unwrap_or(reason::NO_TUNER)).await;
        };
        let root = match row.root.as_deref() {
            Some(root) => PathBuf::from(root),
            None => match self.root_of(library_id).await {
                Some(root) => root,
                None => {
                    tracing::warn!(recording = id, "a recording's library is gone: its file stays in its folder");
                    return self.fail(row, reason::NO_LIBRARY).await;
                }
            },
        };
        let temp = paths::temp_of(&root, id);
        let bytes =
            tokio::fs::symlink_metadata(&temp).await.map(|m| if m.is_file() { m.len() } else { 0 }).unwrap_or(0);
        if bytes == 0 {
            let _ = tokio::fs::remove_file(&temp).await;
            let why = match outcome.why {
                Some(why @ (reason::DISK_FULL | reason::WRITE_FAILED | reason::STOPPED | reason::RECORDING_OFF)) => why,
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
            crate::util::blocking(move || {
                let path = paths::place(&temp, &root, &rel)?;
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
                return self.fail(row, reason::WRITE_FAILED).await;
            }
        };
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
        self.recorder.scanner.enqueue_changes(library_id, vec![path]);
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
    task: tokio::task::JoinHandle<std::io::Result<u64>>,
}

impl Writer {
    fn new(file: std::fs::File) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let queued = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let task = tokio::spawn(write(file, rx, queued.clone()));
        Self { tx, queued, task }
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
    /// `scheduled`, `recording`, `done` or `failed`.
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
    /// Who asked for it: for administrators only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owners: Option<Vec<OwnerOut>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OwnerOut {
    pub user_id: i64,
    pub username: String,
    pub series: bool,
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
            "SELECT EXISTS (SELECT 1 FROM live_recordings r JOIN live_recording_owners o ON o.recording_id = r.id \
             WHERE r.state <> 'canceled' AND o.canceled = 0 AND (? OR o.user_id = ?))",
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
            None => &["scheduled", "recording", "done", "failed"],
            Some("scheduled") => &["scheduled"],
            Some("recording") => &["recording"],
            Some("done") => &["done"],
            Some("failed") => &["failed"],
            Some(_) => return Err(AppError::bad_request("state must be scheduled, recording, done or failed")),
        };
        let list = vec!["?"; states.len()].join(", ");
        let sql = format!(
            "SELECT * FROM live_recordings r WHERE r.state IN ({list}) AND EXISTS (SELECT 1 FROM live_recording_owners o \
             WHERE o.recording_id = r.id AND o.canceled = 0 AND (? OR o.user_id = ?)) \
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
                    listed.push(OwnerOut { user_id: o.user_id, username, series: o.rule_id.is_some() });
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
                "too_many_recordings",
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

    /// Deletes a recording's file, below its library's folder only, and
    /// the recording with it.
    async fn delete_recording_file(&self, row: RecordingRow) -> Result<(), AppError> {
        let (Some(path), Some(library_id)) = (row.path.clone(), row.library_id) else {
            return Err(AppError::ConflictAs("no_file", "that recording has no file".into()));
        };
        if row.state() != State::Done {
            return Err(AppError::ConflictAs("no_file", "that recording has no file".into()));
        }
        let library = crate::library::get_library(&self.db, library_id).await.map_err(internal)?;
        let roots: Vec<PathBuf> = library.map(|l| l.paths()).unwrap_or_default();
        let file = PathBuf::from(&path);
        let removed = crate::util::blocking(move || {
            let real = match file.canonicalize() {
                Ok(real) => real,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
                Err(err) => return Err(err.into()),
            };
            let inside = roots.iter().filter_map(|r| r.canonicalize().ok()).any(|r| real.starts_with(r));
            if !inside || !std::fs::symlink_metadata(&file)?.is_file() {
                anyhow::bail!("the recording's file isn't in its library's folder");
            }
            std::fs::remove_file(&real)?;
            Ok(true)
        })
        .await;
        match removed {
            Ok(_) => {}
            Err(err) => {
                tracing::warn!(recording = row.id, "a recording's file wasn't deleted: {err:#}");
                return Err(AppError::ConflictAs("not_deleted", "the recording's file couldn't be deleted".into()));
            }
        }
        let owners = self.owners(row.id).await.map_err(internal)?;
        sqlx::query("DELETE FROM live_recordings WHERE id = ?")
            .bind(row.id)
            .execute(&self.db.write)
            .await
            .map_err(internal)?;
        tracing::info!(recording = row.id, "a recording's file was deleted");
        self.recorder.scanner.enqueue_changes(library_id, vec![PathBuf::from(path)]);
        for o in owners {
            self.events.send(ServerEvent::LiveRecordingsChanged { user_id: o.user_id });
        }
        Ok(())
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
            tune_channel_id: None,
            rec_start: None,
            rec_stop: None,
            root: None,
            file_size: None,
            file_print: None,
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
