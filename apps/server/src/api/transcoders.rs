//! Remote transcoders, for administrators in the web app (Settings →
//! Transcoder): `/api/transcoders` ([`crate::transcoders`]).
//!
//! No answer here carries a transcoder's token, and no app is given these
//! routes (they are not among `APP_ROUTES`): what they hold opens the
//! computers that convert the server's video.

use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use pley_transcoder_api::{HwAccel, TranscoderInfo, VideoCodec};
use serde::{Deserialize, Serialize};

use crate::auth::AdminUser;
use crate::error::{ApiResult, AppError};
use crate::library::list_libraries;
use crate::state::AppState;
use crate::transcoder::{PathMap, Transcoder, TranscoderError, Trouble, Why};
use crate::transcoders::{Entry, Input, MOST, Saved, Transcoders, Unfit, room, unfit};

/// How a remote transcoder is, in a word Settings puts in its reader's
/// language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Health {
    /// It answers, and is given streams while it is on.
    Ready,
    /// Not asked yet (just added, or the server just started).
    Checking,
    /// It answers, and isn't given streams ([`RemoteView::unfit`] says why).
    Unfit,
    Unreachable,
    Timeout,
    NotPley,
    Refused,
    Clock,
    Other,
}

impl From<Why> for Health {
    fn from(why: Why) -> Self {
        match why {
            Why::Unreachable => Health::Unreachable,
            Why::Timeout => Health::Timeout,
            Why::NotPley => Health::NotPley,
            Why::Refused => Health::Refused,
            Why::Clock => Health::Clock,
            Why::Other => Health::Other,
        }
    }
}

/// What a transcoder said of itself, as Settings shows it.
#[derive(Debug, Default, Serialize)]
struct Told {
    version: Option<String>,
    /// Its version isn't the server's: it works, and is best updated with it.
    version_differs: bool,
    ffmpeg_version: Option<String>,
    /// The hardware accelerations it has a working H.264 encoder for, best
    /// first: what its hardware acceleration can be set to.
    accels: Vec<HwAccel>,
    /// The video conversions it takes at once (its `--max-jobs`).
    takes: u32,
}

impl Told {
    fn of(info: &TranscoderInfo) -> Self {
        let mut accels = Vec::new();
        for encoder in &info.capabilities.encoders {
            if encoder.hardware && encoder.codec == VideoCodec::H264 && !accels.contains(&encoder.accel) {
                accels.push(encoder.accel);
            }
        }
        Told {
            version: Some(info.version.clone()),
            version_differs: info.version != crate::VERSION,
            ffmpeg_version: info.capabilities.ffmpeg_version.clone(),
            accels,
            takes: info.limits.max_jobs,
        }
    }
}

/// A remote transcoder as an administrator sees it. Never its token.
#[derive(Debug, Serialize)]
pub struct RemoteView {
    id: i64,
    name: String,
    url: String,
    enabled: bool,
    max_streams: u32,
    hwaccel: HwAccel,
    paths: Vec<PathMap>,
    health: Health,
    #[serde(skip_serializing_if = "Option::is_none")]
    unfit: Option<Unfit>,
    /// What went wrong asking it, in the system's words.
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(flatten)]
    told: Told,
    /// HDR video converted on it stays HDR, with its hardware acceleration
    /// and the server's tone mapping.
    keeps_hdr: bool,
    /// The streams it makes now, and how many it is given at once.
    streams: usize,
    room: usize,
    /// The last stream it was offered and didn't take, which played elsewhere.
    #[serde(skip_serializing_if = "Option::is_none")]
    trouble: Option<Trouble>,
}

fn view(state: &AppState, entry: &Entry) -> RemoteView {
    let Entry { saved, client } = entry;
    let info = client.info();
    let unfit = info.as_ref().and_then(unfit);
    let health = match (&info, unfit, client.why()) {
        (Some(_), None, _) => Health::Ready,
        (Some(_), Some(_), _) => Health::Unfit,
        (None, _, Some(why)) => why.into(),
        (None, ..) => Health::Checking,
    };
    let settings = state.settings.get();
    RemoteView {
        id: saved.id,
        name: saved.name.clone(),
        url: saved.url.clone(),
        enabled: saved.enabled,
        max_streams: saved.max_streams,
        hwaccel: saved.hwaccel,
        paths: saved.paths.clone(),
        health,
        unfit,
        error: if info.is_none() { client.last_error().filter(|e| !e.is_empty()) } else { None },
        keeps_hdr: info
            .as_ref()
            .is_some_and(|i| crate::settings::keeps_hdr(&i.capabilities, saved.hwaccel, settings.tonemapping)),
        streams: state.sessions.streams_on(saved.id, None),
        room: info.as_ref().map_or(0, |info| room(saved, info)),
        told: info.as_ref().map(Told::of).unwrap_or_default(),
        trouble: client.trouble(),
    }
}

fn view_of(state: &AppState, saved: &Saved) -> ApiResult<RemoteView> {
    let entry = state.transcoders.remote(saved.id).ok_or_else(|| AppError::not_found("no such transcoder"))?;
    Ok(view(state, &entry))
}

#[derive(Serialize)]
pub struct Listed {
    transcoders: Vec<RemoteView>,
    /// How many a server has at most.
    most: usize,
    /// The server's version, which a transcoder is best run at.
    version: &'static str,
}

/// `GET /api/transcoders`: the remote transcoders, in the order streams go
/// to them, each as it last answered.
pub async fn list(State(state): State<AppState>, _admin: AdminUser) -> Json<Listed> {
    let transcoders = state.transcoders.remotes().iter().map(|entry| view(&state, entry)).collect();
    Json(Listed { transcoders, most: MOST, version: crate::VERSION })
}

/// `POST /api/transcoders`: adds one, last in the order.
pub async fn add(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(input): Json<Input>,
) -> ApiResult<(StatusCode, Json<RemoteView>)> {
    let saved = state.transcoders.add(input).await?;
    tracing::info!("{} added the remote transcoder '{}' at {}", admin.username, saved.name, saved.url);
    Ok((StatusCode::CREATED, Json(view_of(&state, &saved)?)))
}

/// `PUT /api/transcoders/{id}`: changes one. Without a token the saved one
/// stays, unless the address changes.
pub async fn update(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<i64>,
    Json(input): Json<Input>,
) -> ApiResult<Json<RemoteView>> {
    let before = state.transcoders.remote(id).ok_or_else(|| AppError::not_found("no such transcoder"))?;
    let saved = state.transcoders.update(id, input).await?;
    if saved.url != before.saved.url {
        // Its streams are at the address it had: ended there, they are
        // made again where streams go now as their players ask for more.
        end_work_on(&state, &before.client, id).await;
    }
    tracing::info!("{} changed the remote transcoder '{}'", admin.username, saved.name);
    Ok(Json(view_of(&state, &saved)?))
}

/// `DELETE /api/transcoders/{id}`: takes one away. What it was making is
/// ended there; its streams go on with another transcoder as their players
/// ask for more.
pub async fn remove(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let entry = state.transcoders.remove(id).await?;
    end_work_on(&state, &entry.client, id).await;
    entry.client.shutdown().await;
    tracing::info!("{} removed the remote transcoder '{}'", admin.username, entry.saved.name);
    Ok(StatusCode::NO_CONTENT)
}

/// Ends on `client` what remote transcoder `id` makes for this server, for
/// as long as it takes to ask: it expires what it isn't told of by itself.
async fn end_work_on(state: &AppState, client: &Transcoder, id: i64) {
    let sessions: Vec<_> =
        state.sessions.list().into_iter().filter(|s| s.job().is_some_and(|job| job.on == Some(id))).collect();
    let jobs: Vec<_> = sessions.iter().filter_map(|s| s.job()).collect();
    let conversions = state.sessions.conversions_on(id);
    let ended = async {
        futures::future::join_all(jobs.iter().map(|job| client.delete_job(&job.id))).await;
        futures::future::join_all(conversions.iter().map(|conversion| client.delete_conversion(conversion))).await;
    };
    let _ = tokio::time::timeout(Duration::from_secs(5), ended).await;
    state.events.sessions_changed(sessions.iter().map(|s| s.user_id));
}

#[derive(Deserialize)]
pub struct Order {
    ids: Vec<i64>,
}

/// `PUT /api/transcoders/order`: the order streams go to them, every one
/// named once.
pub async fn reorder(
    State(state): State<AppState>,
    _admin: AdminUser,
    Json(order): Json<Order>,
) -> ApiResult<StatusCode> {
    state.transcoders.reorder(&order.ids).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A transcoder to look at, as typed in Settings before it is saved.
#[derive(Deserialize)]
pub struct TestRequest {
    /// The saved transcoder being changed: its token is used when none is
    /// typed, and only at the address it was saved for.
    #[serde(default)]
    id: Option<i64>,
    url: String,
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    paths: Vec<PathMap>,
}

/// Whether the transcoder reads one of the server's library folders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Reads {
    /// It read a file of the folder.
    Yes,
    /// It finds no such file: the folder isn't there, or is another one.
    Missing,
    /// It couldn't be asked, or the file can't be read there.
    Failed,
    /// The folder has no file to try yet (not scanned, or empty).
    Untried,
}

#[derive(Debug, Serialize)]
struct FolderCheck {
    library: String,
    /// The folder on the server, and as the transcoder is asked for it.
    folder: String,
    theirs: String,
    reads: Reads,
}

#[derive(Debug, Serialize)]
pub struct TestOutcome {
    /// It answers, takes the token, and would be given streams.
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    why: Option<Why>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unfit: Option<Unfit>,
    /// What went wrong asking it, in the system's words.
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    /// How long its answer took.
    ms: u64,
    #[serde(flatten)]
    told: Told,
    /// Each library folder, and whether the transcoder reads it.
    folders: Vec<FolderCheck>,
}

/// Library folders a test tries at most.
const FOLDERS_TRIED: usize = 24;

/// `POST /api/transcoders/test`: looks at a transcoder as typed in, before
/// it is saved: whether it answers and takes the token, what it is, and
/// whether it reads each library folder where its folders say. It sends one
/// request for what the transcoder is, and one per library folder.
pub async fn test(
    State(state): State<AppState>,
    _admin: AdminUser,
    Json(req): Json<TestRequest>,
) -> ApiResult<Json<TestOutcome>> {
    let url = crate::transcoders::address(&req.url)?;
    let paths = crate::transcoders::folders(req.paths)?;
    let token = match (req.token.as_deref().map(str::trim).filter(|t| !t.is_empty()), req.id) {
        (Some(token), _) => crate::transcoders::token(token)?,
        (None, Some(id)) => state.transcoders.saved_token(id, &url).await?,
        (None, None) => return Err(AppError::bad_request("enter the transcoder's token")),
    };
    let started = Instant::now();
    let looked = Transcoders::check(&url, &token, paths).await;
    let ms = started.elapsed().as_millis() as u64;
    let (client, info) = match looked {
        Ok(found) => found,
        Err((why, detail)) => {
            return Ok(Json(TestOutcome {
                ok: false,
                why: Some(why),
                unfit: None,
                detail: Some(detail).filter(|d| !d.is_empty()),
                ms,
                told: Told::default(),
                folders: Vec::new(),
            }));
        }
    };
    let unfit = unfit(&info);
    let folders = if unfit.is_none() { folders_read(&state, &client).await? } else { Vec::new() };
    Ok(Json(TestOutcome { ok: unfit.is_none(), why: None, unfit, detail: None, ms, told: Told::of(&info), folders }))
}

/// Whether `client`'s transcoder reads each library folder: one file of
/// each, asked for where the transcoder's folders put it.
async fn folders_read(state: &AppState, client: &Transcoder) -> ApiResult<Vec<FolderCheck>> {
    let mut tried = Vec::new();
    'libraries: for library in list_libraries(&state.db).await? {
        for folder in library.paths() {
            if tried.len() >= FOLDERS_TRIED {
                break 'libraries;
            }
            let folder = folder.to_string_lossy().into_owned();
            let sample = sample_file(state, library.id, &folder).await?;
            tried.push((library.name.clone(), folder, sample));
        }
    }
    let checks = tried.into_iter().map(|(library, folder, sample)| async move {
        let reads = match &sample {
            None => Reads::Untried,
            Some(file) => match client.reads(file).await {
                Ok(()) => Reads::Yes,
                Err(TranscoderError::Api { status: 404, .. }) => Reads::Missing,
                Err(_) => Reads::Failed,
            },
        };
        FolderCheck { library, theirs: client.sees(&folder), folder, reads }
    });
    Ok(futures::future::join_all(checks).await)
}

/// A file of library `library_id` in `folder`, which a transcoder is asked
/// to read: not a `.strm` file, whose media isn't in the folder.
async fn sample_file(state: &AppState, library_id: i64, folder: &str) -> ApiResult<Option<String>> {
    let folder = folder.trim_end_matches(['/', '\\']);
    let within = |separator: char| format!("{folder}{separator}");
    let length = folder.chars().count() as i64 + 1;
    Ok(sqlx::query_scalar(
        "SELECT path FROM media_files
         WHERE library_id = ? AND substr(path, 1, ?) IN (?, ?) AND lower(path) NOT LIKE '%.strm'
         ORDER BY id LIMIT 1",
    )
    .bind(library_id)
    .bind(length)
    .bind(within('/'))
    .bind(within('\\'))
    .fetch_optional(&state.db.read)
    .await?)
}
