//! Client for the pley transcoder (a separate program; see docs/TRANSCODER.md).
//!
//! The server never links or runs FFmpeg itself. In *managed* mode it spawns
//! the `pley-transcoder` executable (found next to the server binary unless
//! configured), reads the announced address, supervises it (restarting with
//! backoff) and forwards its log output. In *external* mode it talks to a
//! transcoder running elsewhere (`transcoder_url`).

use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use axum::http::HeaderValue;
use bytes::Bytes;
use parking_lot::{Mutex, RwLock};
use pley_transcoder_api::{
    Announce, BitrateChanged, BitrateRequest, ConversionStatus, CoverRequest, ErrorBody, Fingerprint,
    FingerprintRequest, Frames, FramesRequest, HoldRequest, HwAccel, JobCreated, JobRequest, JobStatus,
    KeyframesRequest, LiveCreated, LiveRequest, LiveStatus, MediaInfo, PrefetchRequest, Prefetched, ProbeRequest,
    SUBTITLES_COMPLETE_HEADER, SubtitleRequest, TOKEN_ENV, ThumbnailRequest, TranscoderInfo, TranscoderStatus,
    TrickplayInfo, TrickplayRequest, sign,
};
use reqwest::Method;
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::Notify;

use crate::config::Config;
use crate::error::AppError;

#[derive(Debug, thiserror::Error)]
pub enum TranscoderError {
    #[error("the transcoder is not available{}", .0.as_deref().map(|e| format!(": {e}")).unwrap_or_default())]
    Unavailable(Option<String>),
    #[error("{message}")]
    Api { status: u16, code: String, message: String },
    #[error("transcoder request failed: {0}")]
    Http(#[from] reqwest::Error),
}

impl TranscoderError {
    /// The transcoder no longer knows the job (it restarted or expired the
    /// job). Other 404s (segment out of range, missing input) are not this.
    pub fn is_job_gone(&self) -> bool {
        matches!(self, TranscoderError::Api { status: 404, code, .. } if code == "job_not_found")
    }
}

/// Refuses `path`, a file the transcoder is to read, when it is a link that
/// doesn't lead to a file of its kind
/// ([`crate::library::walk::leads_to_its_kind`]): a film or a subtitle file
/// swapped for a link to another kind of file since the scan is read by no
/// transcode, download, frame grab or subtitle copy, whichever asks for it.
/// A file gone (a share asleep) is the transcoder's to tell, as before.
///
/// A `.strm` file is refused too: it is text, which names where its media
/// is. What plays it gives the transcoder the server's own address for that
/// media instead ([`crate::strm::input`]); nothing else reads it.
async fn of_its_kind(path: &str) -> TranscoderResult<()> {
    let named = std::path::PathBuf::from(path);
    if crate::library::walk::is_strm(&named) {
        return Err(TranscoderError::Api {
            status: 404,
            code: "not_found".into(),
            message: "a .strm file's media is read only to play it".into(),
        });
    }
    let astray = tokio::task::spawn_blocking(move || {
        std::fs::symlink_metadata(&named).is_ok_and(|meta| meta.file_type().is_symlink())
            && !crate::library::walk::leads_to_its_kind(&named)
    })
    .await
    .unwrap_or(true);
    if astray {
        return Err(TranscoderError::Api {
            status: 404,
            code: "not_found".into(),
            message: "the file is a link to another kind of file".into(),
        });
    }
    Ok(())
}

/// [`of_its_kind`] for what a job reads: its file, and a subtitle file to burn in.
async fn job_of_its_kind(req: &JobRequest) -> TranscoderResult<()> {
    of_its_kind(&req.input).await?;
    if let Some(path) = req.subtitle.as_ref().and_then(|s| s.external_path.as_deref()) {
        of_its_kind(path).await?;
    }
    Ok(())
}

impl From<TranscoderError> for AppError {
    fn from(err: TranscoderError) -> Self {
        match err {
            // Why it isn't (its binary's path, the last words it said as it
            // went, which name files and accounts) is for the log and the
            // administrators' `/api/transcoder`, not for every client.
            TranscoderError::Unavailable(_) => {
                AppError::Unavailable("the transcoder isn't running: try again in a moment".into())
            }
            TranscoderError::Api { status: 404, message, .. } => AppError::NotFound(message),
            TranscoderError::Api { status: 400, message, .. } => AppError::BadRequest(message),
            TranscoderError::Api { status: 503, message, .. } => AppError::Unavailable(message),
            TranscoderError::Api { status: 504, message, .. } => AppError::Unavailable(message),
            // Not running, or not answering: a moment's trouble, not a bug.
            TranscoderError::Http(e) if e.is_connect() || e.is_timeout() => {
                AppError::Unavailable("the transcoder is not reachable".into())
            }
            other => AppError::Internal(anyhow::anyhow!(other.to_string())),
        }
    }
}

#[derive(Default)]
struct Node {
    base: Option<String>,
    info: Option<TranscoderInfo>,
    error: Option<String>,
    /// What kind of trouble `error` is, for a transcoder at an address.
    why: Option<Why>,
}

/// Why a transcoder at an address doesn't answer as one: what Settings
/// tells whoever set it up, in their language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// Nothing answers there: not running, another address, a firewall.
    Unreachable,
    /// It didn't answer in time.
    Timeout,
    /// Something answers, which isn't a Pley transcoder.
    NotPley,
    /// It refused the token.
    Refused,
    /// Its clock and the server's are too far apart for signed requests.
    Clock,
    Other,
}

impl Why {
    pub fn of(err: &TranscoderError) -> Self {
        match err {
            TranscoderError::Api { status: 401, code, .. } if code == "clock" => Why::Clock,
            TranscoderError::Api { status: 401 | 403, .. } => Why::Refused,
            // A transcoder says why in its own words (`ErrorBody`); what
            // answers otherwise, or redirects, is something else.
            TranscoderError::Api { code, .. } if code == "http" || code == "bad_answer" => Why::NotPley,
            TranscoderError::Http(err) if err.is_timeout() => Why::Timeout,
            TranscoderError::Http(err) if err.is_connect() => Why::Unreachable,
            _ => Why::Other,
        }
    }
}

/// A folder of the server's as a transcoder on another computer sees it:
/// the same share mounted elsewhere, or under another drive letter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct PathMap {
    /// The folder on the server.
    pub from: String,
    /// The same folder on the transcoder's computer.
    pub to: String,
}

impl PathMap {
    /// `path`, a file in `from`, as the transcoder names it in `to`;
    /// `None` for a file elsewhere. What follows the folder keeps its
    /// names, with the separators of the transcoder's system.
    fn apply(&self, path: &str) -> Option<String> {
        let from = self.from.trim_end_matches(is_separator);
        let (folder, rest) = (path.get(..from.len())?, path.get(from.len()..)?);
        // Windows tells no capitals from small letters in a path.
        let same = if cfg!(windows) { folder.eq_ignore_ascii_case(from) } else { folder == from };
        if !same || !(rest.is_empty() || rest.starts_with(is_separator)) {
            return None;
        }
        let windows = self.to.contains('\\') || self.to.as_bytes().get(1) == Some(&b':');
        let theirs = if windows { '\\' } else { '/' };
        let to = self.to.trim_end_matches(['/', '\\']);
        let rest: String = rest.chars().map(|c| if is_separator(c) { theirs } else { c }).collect();
        Some(format!("{to}{rest}"))
    }
}

/// Whether `c` parts a path's names on the server: `\` is one on Windows,
/// and a letter like any other elsewhere.
fn is_separator(c: char) -> bool {
    c == '/' || (cfg!(windows) && c == '\\')
}

/// `path` as a transcoder with these folders sees it: by the longest
/// folder it is in, or as it is when it is in none (the same path there).
fn mapped(paths: &[PathMap], path: &str) -> String {
    paths
        .iter()
        .filter_map(|map| Some((map.from.trim_end_matches(is_separator).len(), map.apply(path)?)))
        .max_by_key(|(len, _)| *len)
        .map_or_else(|| path.to_owned(), |(_, theirs)| theirs)
}

/// A transcoder on another computer, which an administrator added in
/// Settings ([`crate::transcoders`]): it converts video beside the
/// server's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    pub id: i64,
    pub name: String,
    /// The hardware acceleration it encodes with: its own choice, since its
    /// GPU isn't the server's.
    pub hwaccel: HwAccel,
    /// The server's folders as it sees them; a file in none of them is
    /// named to it as it is here.
    pub paths: Vec<PathMap>,
}

/// The most a remote transcoder's answer may hold where it is read whole
/// (its JSON and its playlists; segments and files are passed on as they
/// come): a film's playlist is some hundred kilobytes.
const REMOTE_ANSWER_MAX: usize = 8 << 20;

pub struct Transcoder {
    http: reqwest::Client,
    token: String,
    managed: Option<ManagedSpec>,
    /// Set for a transcoder an administrator added ([`Transcoder::remote`]).
    remote: Option<Remote>,
    node: RwLock<Node>,
    ready: Notify,
    started: AtomicBool,
    stopping: AtomicBool,
    stop: Notify,
    supervisor: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// When each file was last read ahead (see [`Transcoder::prefetch_soon`]).
    prefetched: Mutex<HashMap<String, Instant>>,
    /// The last stream it was offered and didn't take, while none it took
    /// came after ([`Transcoder::note_refusal`]).
    trouble: Mutex<Option<Trouble>>,
}

/// A stream a remote transcoder was offered and didn't take: what its
/// administrator reads in Settings, since the stream itself played elsewhere.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Trouble {
    /// When, in seconds since 1970.
    pub at: i64,
    /// What it answered. It names the file as the transcoder was asked for
    /// it: for administrators alone.
    pub message: String,
}

/// The most of an answer kept as a [`Trouble`].
const TROUBLE_MAX: usize = 500;

/// A file is read ahead of a playback at most this often.
const PREFETCH_EVERY: Duration = Duration::from_secs(120);
/// Files remembered as read ahead before the oldest are forgotten.
const PREFETCHES_KEPT: usize = 512;
/// The transcoder's last lines on its error output kept, to say why it
/// went (an error report with its causes takes a few).
const LAST_WORDS: usize = 12;
/// How often background work waiting for transcodes asks again.
pub const TRANSCODING_LOOK: Duration = Duration::from_secs(5);

#[derive(Clone)]
struct ManagedSpec {
    binary: PathBuf,
    args: Vec<OsString>,
}

pub type TranscoderResult<T> = Result<T, TranscoderError>;

/// An answer the transcoder gave that isn't what its API says.
pub(crate) fn bad_answer(why: impl std::fmt::Display) -> TranscoderError {
    TranscoderError::Api { status: 502, code: "bad_answer".into(), message: format!("the transcoder's answer {why}") }
}

/// Whether `id` is a name a transcoder gives a job or a conversion: short,
/// of letters, digits, `-` and `_`. The server asks for a job by its name
/// in an address, so a name that would lead elsewhere there (`../status`)
/// is no answer.
fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

impl Transcoder {
    /// A transcoder's answer, whole. The server's own (the one it starts,
    /// or the one its configuration names) is Pley's, set up with the
    /// token they share: its answers (subtitles, pictures, JSON) are read
    /// whole, here alone. One added in Settings gives only JSON and
    /// playlists this way, read up to [`REMOTE_ANSWER_MAX`].
    #[allow(clippy::disallowed_methods)]
    async fn whole(&self, mut resp: reqwest::Response) -> TranscoderResult<Bytes> {
        if self.remote.is_none() {
            return Ok(resp.bytes().await?);
        }
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await? {
            if body.len() + chunk.len() > REMOTE_ANSWER_MAX {
                return Err(bad_answer(format_args!("is larger than {REMOTE_ANSWER_MAX} bytes")));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body.into())
    }

    async fn whole_text(&self, resp: reqwest::Response) -> TranscoderResult<String> {
        String::from_utf8(self.whole(resp).await?.into()).map_err(|_| bad_answer("isn't text"))
    }

    async fn whole_json<T: DeserializeOwned>(&self, resp: reqwest::Response) -> TranscoderResult<T> {
        serde_json::from_slice(&self.whole(resp).await?)
            .map_err(|err| bad_answer(format_args!("wasn't understood: {err}")))
    }

    async fn api_error(&self, resp: reqwest::Response) -> TranscoderError {
        let status = resp.status().as_u16();
        match self.whole_json::<ErrorBody>(resp).await {
            Ok(body) => TranscoderError::Api { status, code: body.code, message: body.message },
            Err(_) => TranscoderError::Api {
                status,
                code: "http".into(),
                message: format!("transcoder returned HTTP {status}"),
            },
        }
    }

    pub fn new(config: &Config) -> Arc<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .pool_idle_timeout(Duration::from_secs(90))
            .no_proxy()
            .build()
            .expect("http client");
        let (token, managed, base) = match &config.transcoder_url {
            Some(url) => {
                let token = config.transcoder_token.clone().unwrap_or_default();
                if token.is_empty() {
                    tracing::warn!(
                        "the transcoder at {url} is used without a token: anyone who can reach it can use it \
                         (set transcoder_token here and {TOKEN_ENV} there)"
                    );
                }
                (token, None, Some(url.trim_end_matches('/').to_owned()))
            }
            None => {
                let token = crate::auth::new_token();
                let binary = config.transcoder_path.clone().unwrap_or_else(default_transcoder_path);
                let args: Vec<OsString> = vec![
                    "--listen".into(),
                    "127.0.0.1:0".into(),
                    "--announce".into(),
                    "--exit-with-parent".into(),
                    "--work-dir".into(),
                    config.transcode_dir.clone().into_os_string(),
                    "--ffmpeg".into(),
                    config.ffmpeg.clone().into_os_string(),
                    "--ffprobe".into(),
                    config.ffprobe.clone().into_os_string(),
                    "--max-jobs".into(),
                    config.transcoder_max_jobs.to_string().into(),
                ];
                (token, Some(ManagedSpec { binary, args }), None)
            }
        };
        Arc::new(Self {
            http,
            token,
            managed,
            remote: None,
            node: RwLock::new(Node { base, ..Default::default() }),
            ready: Notify::new(),
            started: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            stop: Notify::new(),
            supervisor: Mutex::new(None),
            prefetched: Mutex::default(),
            trouble: Mutex::default(),
        })
    }

    /// The client of a transcoder an administrator added, at `url`
    /// (`http://host:7540`), which shares `token` with it. Followed
    /// nowhere else: an answer that redirects is an error, so no request
    /// goes to another address than the one the administrator gave.
    pub fn remote(url: &str, token: String, remote: Remote) -> Arc<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .pool_idle_timeout(Duration::from_secs(90))
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .expect("http client");
        Arc::new(Self {
            http,
            token,
            managed: None,
            remote: Some(remote),
            node: RwLock::new(Node { base: Some(url.trim_end_matches('/').to_owned()), ..Default::default() }),
            ready: Notify::new(),
            started: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            stop: Notify::new(),
            supervisor: Mutex::new(None),
            prefetched: Mutex::default(),
            trouble: Mutex::default(),
        })
    }

    pub fn is_managed(&self) -> bool {
        self.managed.is_some()
    }

    /// What an administrator set for it, when it is one they added.
    pub fn as_remote(&self) -> Option<&Remote> {
        self.remote.as_ref()
    }

    /// The remote transcoder's id; `None` for the server's own.
    pub fn remote_id(&self) -> Option<i64> {
        self.remote.as_ref().map(|remote| remote.id)
    }

    /// How the log names it.
    fn called(&self) -> String {
        match &self.remote {
            Some(remote) => format!("remote transcoder '{}'", remote.name),
            None => "transcoder".to_owned(),
        }
    }

    /// `req` as this transcoder is asked: the server's own as it is. One
    /// on another computer gets the files' paths as it sees them
    /// ([`Remote::paths`]), its own hardware acceleration, and the size of
    /// the file meant, so it converts no other file found at that path.
    async fn theirs<'a>(&self, req: &'a JobRequest) -> std::borrow::Cow<'a, JobRequest> {
        let Some(remote) = &self.remote else { return std::borrow::Cow::Borrowed(req) };
        let mut theirs = req.clone();
        let file = PathBuf::from(&req.input);
        theirs.input_size = tokio::task::spawn_blocking(move || std::fs::metadata(file).map(|meta| meta.len()).ok())
            .await
            .ok()
            .flatten();
        theirs.input = mapped(&remote.paths, &req.input);
        if let Some(path) = theirs.subtitle.as_mut().and_then(|subtitle| subtitle.external_path.as_mut()) {
            *path = mapped(&remote.paths, path);
        }
        theirs.options.hwaccel = remote.hwaccel;
        std::borrow::Cow::Owned(theirs)
    }

    /// Notes that a request never reached it, so nothing more is sent its
    /// way until it answers `/v1/info` again (asked every few seconds).
    pub fn mark_unreachable(&self, why: &TranscoderError) {
        if self.remote.is_some() && self.is_available() {
            tracing::warn!("{} doesn't answer: {why}", self.called());
            self.set_failed(why);
        }
    }

    /// Notes that it didn't take a stream it was offered, and why.
    pub fn note_refusal(&self, why: &TranscoderError) {
        let message = match why {
            TranscoderError::Api { message, .. } => message.clone(),
            // Without the address asked, which reqwest adds to its errors.
            other => crate::transcoders::without_address(other),
        };
        let message = message.chars().take(TROUBLE_MAX).collect();
        *self.trouble.lock() = Some(Trouble { at: crate::util::now(), message });
    }

    /// Notes that it took a stream: what it refused before is over.
    pub fn took_a_stream(&self) {
        if self.remote.is_some() {
            *self.trouble.lock() = None;
        }
    }

    /// The last stream it didn't take, while none it took came after.
    pub fn trouble(&self) -> Option<Trouble> {
        self.trouble.lock().clone()
    }

    pub fn start(self: &Arc<Self>) {
        self.started.store(true, Ordering::SeqCst);
        let this = self.clone();
        let task = if let Some(spec) = self.managed.clone() {
            tokio::spawn(async move { this.supervise(spec).await })
        } else {
            tokio::spawn(async move { this.watch_external().await })
        };
        *self.supervisor.lock() = Some(task);
    }

    /// Stop supervising; a managed transcoder is asked to exit (it stops its
    /// ffmpeg processes first) and killed only if it does not.
    pub async fn shutdown(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.stop.notify_waiters();
        let task = self.supervisor.lock().take();
        if let Some(task) = task
            && tokio::time::timeout(Duration::from_secs(15), task).await.is_err()
        {
            tracing::warn!("the transcoder supervisor did not stop in time");
        }
    }

    pub fn info(&self) -> Option<TranscoderInfo> {
        self.node.read().info.clone()
    }

    /// What it is, asked now rather than as it last said.
    pub async fn info_now(&self) -> TranscoderResult<TranscoderInfo> {
        let base = self.base()?;
        self.fetch_info(&base).await
    }

    pub fn base_url(&self) -> Option<String> {
        self.node.read().base.clone()
    }

    pub fn last_error(&self) -> Option<String> {
        self.node.read().error.clone()
    }

    /// What kind of trouble [`Transcoder::last_error`] is.
    pub fn why(&self) -> Option<Why> {
        self.node.read().why
    }

    /// Whether it reads `path`, a file of the server's, where it sees it
    /// ([`Remote::paths`]): asked to look at the file, as before playing it.
    pub async fn reads(&self, path: &str) -> TranscoderResult<()> {
        let req = ProbeRequest { path: self.sees(path), urgent: true };
        self.post_json::<_, MediaInfo>("/v1/probe", &req, Duration::from_secs(20)).await.map(|_| ())
    }

    /// `path`, a file of the server's, as this transcoder is asked for it.
    pub fn sees(&self, path: &str) -> String {
        self.remote.as_ref().map_or_else(|| path.to_owned(), |remote| mapped(&remote.paths, path))
    }

    pub fn is_available(&self) -> bool {
        self.node.read().info.is_some()
    }

    /// Wait until the transcoder answered `/v1/info` (or the timeout elapses).
    /// Returns immediately when it was never started or failed permanently.
    pub async fn wait_ready(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            let notified = self.ready.notified();
            if self.is_available() {
                return true;
            }
            if !self.started.load(Ordering::SeqCst) || self.last_error().is_some_and(|e| e.contains("not found")) {
                return false;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let _ = tokio::time::timeout(deadline - now, notified).await;
        }
    }

    // ---------------------------------------------------------------- API

    pub async fn probe(&self, path: &str) -> TranscoderResult<MediaInfo> {
        of_its_kind(path).await?;
        let req = ProbeRequest { path: path.to_owned(), urgent: false };
        self.post_json("/v1/probe", &req, Duration::from_secs(150)).await
    }

    /// [`Transcoder::probe`] for someone waiting to play what is probed: it
    /// waits for no playback starting, nor behind a library scan's probes.
    pub async fn probe_now(&self, path: &str) -> TranscoderResult<MediaInfo> {
        of_its_kind(path).await?;
        let req = ProbeRequest { path: path.to_owned(), urgent: true };
        self.post_json("/v1/probe", &req, Duration::from_secs(150)).await
    }

    pub async fn thumbnail(&self, req: &ThumbnailRequest) -> TranscoderResult<Bytes> {
        of_its_kind(&req.path).await?;
        let resp = self.post("/v1/thumbnail", req, Duration::from_secs(90)).await?;
        self.whole(resp).await
    }

    pub async fn cover(&self, path: &str) -> TranscoderResult<(Bytes, String)> {
        of_its_kind(path).await?;
        let resp = self.post("/v1/cover", &CoverRequest { path: path.to_owned() }, Duration::from_secs(60)).await?;
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("image/jpeg")
            .to_owned();
        Ok((self.whole(resp).await?, content_type))
    }

    /// A subtitle track as WebVTT, whole: a subtitle file (`stream_index`
    /// `None`), converted in seconds, or a track of the file. A Matroska
    /// file's usually come in seconds too, read through its Cues; others may
    /// need a pass over the whole file, which the transcoder lets run as long
    /// as the file's size calls for (two hours for 70 GB on a slow share):
    /// the wait for those only ends for a transcoder that stopped answering.
    pub async fn subtitles(&self, path: &str, stream_index: Option<i64>) -> TranscoderResult<String> {
        of_its_kind(path).await?;
        let req = SubtitleRequest { path: path.to_owned(), stream_index, ..Default::default() };
        // A file's conversion ends within the 30 minutes the API gives a request.
        let wait = if stream_index.is_some() { Duration::from_secs(12 * 3600) } else { Duration::from_secs(25 * 60) };
        let resp = self.post("/v1/subtitles", &req, wait).await?;
        self.whole_text(resp).await
    }

    /// A subtitle track (`stream_index`, or the subtitle file at `path`)
    /// copied into a Matroska file of its own, for players that show
    /// picture subtitles next to an HLS stream. Copying a track out reads
    /// the whole file: it may take as long as a text track's conversion.
    pub async fn subtitle_matroska(&self, path: &str, stream_index: Option<i64>) -> TranscoderResult<Vec<u8>> {
        of_its_kind(path).await?;
        let req = SubtitleRequest { path: path.to_owned(), stream_index, ..Default::default() };
        let resp = self.post("/v1/subtitles/mks", &req, Duration::from_secs(12 * 3600)).await?;
        Ok(self.whole(resp).await?.to_vec())
    }

    /// Whether the transcoder copies subtitle tracks into files of their
    /// own ([`Transcoder::subtitle_matroska`]); older ones don't.
    pub fn copies_subtitles(&self) -> bool {
        self.info().is_some_and(|info| info.capabilities.subtitle_matroska)
    }

    /// The version of the seek previews the transcoder makes
    /// ([`TrickplayInfo::version`]): 0 from older ones, or before it answered.
    pub fn trickplay_version(&self) -> u32 {
        self.info().map_or(0, |info| info.capabilities.trickplay_version)
    }

    /// The seek-preview sets the transcoder makes at once: 1 from older
    /// ones, or before it answered.
    pub fn trickplay_runs(&self) -> u32 {
        self.info().map_or(1, |info| info.capabilities.trickplay_runs.max(1))
    }

    /// Whether the transcoder answers for a picture track's Matroska with
    /// what it has copied so far ([`Transcoder::subtitle_matroska_so_far`]);
    /// older ones answer only once it is whole.
    pub fn copies_subtitles_partially(&self) -> bool {
        self.info().is_some_and(|info| info.capabilities.subtitle_matroska_partial)
    }

    /// A picture track's Matroska ([`Transcoder::subtitle_matroska`]) as far
    /// as it has been copied, and whether that is all of it: the transcoder
    /// goes on copying after answering, from around `from_ms` (where the
    /// player is) first when this request starts the copy; `media` (the
    /// file's, when the track is in it) spares it a probe. It answers within
    /// seconds (half a minute while the copy waits for a playback starting,
    /// or for a sleeping disk), always with a Matroska file players read.
    pub async fn subtitle_matroska_so_far(
        &self,
        path: &str,
        stream_index: Option<i64>,
        from_ms: Option<i64>,
        media: Option<MediaInfo>,
        rest: bool,
    ) -> TranscoderResult<(Bytes, bool)> {
        of_its_kind(path).await?;
        let req = SubtitleRequest { path: path.to_owned(), stream_index, partial: true, from_ms, media, rest };
        let resp = self.post("/v1/subtitles/mks", &req, Duration::from_secs(90)).await?;
        let complete = resp.headers().get(SUBTITLES_COMPLETE_HEADER).is_none_or(|v| v.as_bytes() != b"0");
        Ok((self.whole(resp).await?, complete))
    }

    /// An embedded track's subtitles as far as they have been pulled out of
    /// the file, and whether that is all of them (the transcoder goes on
    /// pulling them out after answering). The transcoder answers within a
    /// few seconds: with all of them when they are out by then (as a rule
    /// for a Matroska file, read through its Cues), else with those found so
    /// far.
    pub async fn subtitles_so_far(&self, path: &str, stream_index: i64) -> TranscoderResult<(String, bool)> {
        of_its_kind(path).await?;
        let req = SubtitleRequest {
            path: path.to_owned(),
            stream_index: Some(stream_index),
            partial: true,
            ..Default::default()
        };
        let resp = self.post("/v1/subtitles", &req, Duration::from_secs(60)).await?;
        // A transcoder from before partial answers only answers when done.
        let complete = resp.headers().get(SUBTITLES_COMPLETE_HEADER).is_none_or(|v| v.as_bytes() != b"0");
        Ok((self.whole_text(resp).await?, complete))
    }

    pub async fn request_keyframes(&self, path: &str) -> TranscoderResult<()> {
        of_its_kind(path).await?;
        self.post("/v1/keyframes", &KeyframesRequest { path: path.to_owned() }, Duration::from_secs(30)).await?;
        Ok(())
    }

    /// Read the parts of a file a playback starting at `start_ms` reads first,
    /// so they come from a cache when it does (see docs/TRANSCODER.md). The
    /// transcoder gives up after 10 s, and yields to playbacks.
    /// Keep the transcoder's background work (seek previews, fingerprints,
    /// keyframe scans, probes) waiting for `span`: a direct play is starting,
    /// which the transcoder doesn't see. Transcoders before `/v1/hold` answer
    /// `404`, which changes nothing.
    pub async fn hold_background(&self, span: Duration) -> TranscoderResult<()> {
        let req = HoldRequest { ms: span.as_millis() as u64 };
        self.post("/v1/hold", &req, Duration::from_secs(5)).await?;
        Ok(())
    }

    pub async fn prefetch(&self, path: &str, start_ms: i64) -> TranscoderResult<Prefetched> {
        of_its_kind(path).await?;
        let req = PrefetchRequest { path: path.to_owned(), start_ms: Some(start_ms.max(0)) };
        self.post_json("/v1/prefetch", &req, Duration::from_secs(20)).await
    }

    /// [`Transcoder::prefetch`] in the background, unless the file was read
    /// ahead in the last [`PREFETCH_EVERY`] (or the transcoder isn't there):
    /// for when someone looks like they are about to play it.
    pub fn prefetch_soon(self: &Arc<Self>, path: &str, start_ms: i64) {
        if !self.is_available() || !self.note_prefetch(path, Instant::now()) {
            return;
        }
        let (this, path) = (self.clone(), path.to_owned());
        tokio::spawn(async move {
            match this.prefetch(&path, start_ms).await {
                Ok(done) => tracing::debug!(
                    "read ahead {path} at {start_ms} ms: {} bytes in {} ms{}",
                    done.bytes,
                    done.elapsed_ms,
                    done.skipped.map(|why| format!(" (skipped: {why})")).unwrap_or_default()
                ),
                Err(err) => tracing::debug!("reading ahead {path}: {err}"),
            }
        });
    }

    /// Whether `path` is due a prefetch at `now`, noting it if so.
    fn note_prefetch(&self, path: &str, now: Instant) -> bool {
        let mut done = self.prefetched.lock();
        if done.get(path).is_some_and(|at| now.duration_since(*at) < PREFETCH_EVERY) {
            return false;
        }
        if done.len() >= PREFETCHES_KEPT {
            done.retain(|_, at| now.duration_since(*at) < PREFETCH_EVERY);
            if done.len() >= PREFETCHES_KEPT {
                done.clear();
            }
        }
        done.insert(path.to_owned(), now);
        true
    }

    /// Chromaprint fingerprint of part of a file (intro/credits detection).
    pub async fn fingerprint(&self, req: &FingerprintRequest) -> TranscoderResult<Fingerprint> {
        of_its_kind(&req.path).await?;
        self.post_json("/v1/fingerprint", req, Duration::from_secs(15 * 60)).await
    }

    /// Darkness and contrast of the key frames of part of a video (credits detection).
    pub async fn frames(&self, req: &FramesRequest) -> TranscoderResult<Frames> {
        of_its_kind(&req.path).await?;
        self.post_json("/v1/frames", req, Duration::from_secs(15 * 60)).await
    }

    /// Make (or look up) the seek previews of a video; can take minutes, and
    /// hours paused while something is transcoded. Transcoders that make
    /// several at once bound a set by its file's size and keep a paused
    /// one's work; older ones give a set up after an hour, and lose a paused
    /// one's folder to their clean-up after three.
    pub async fn trickplay(&self, path: &str) -> TranscoderResult<TrickplayInfo> {
        of_its_kind(path).await?;
        let req = TrickplayRequest { path: path.to_owned(), ..Default::default() };
        let bounded = self.info().is_some_and(|info| info.capabilities.trickplay_runs > 0);
        let wait = Duration::from_secs(if bounded { 12 * 3600 } else { 3600 });
        self.post_json("/v1/trickplay", &req, wait).await
    }

    pub async fn trickplay_sheet(&self, id: &str, n: u32) -> TranscoderResult<Bytes> {
        let base = self.base()?;
        let resp = self
            .request(Method::GET, &base, &format!("/v1/trickplay/{id}/{n}.jpg"), None)
            .timeout(Duration::from_secs(60))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(self.api_error(resp).await);
        }
        self.whole(resp).await
    }

    /// A new job. The transcoder may probe the file first, and pull a text
    /// track out of it to burn in, which it gives up on after 20 minutes:
    /// the wait here is longer, so its answer comes through.
    pub async fn create_job(&self, req: &JobRequest) -> TranscoderResult<JobCreated> {
        job_of_its_kind(req).await?;
        let theirs = self.theirs(req).await;
        let created: JobCreated =
            self.while_it_answers(self.post_json("/v1/jobs", &*theirs, Duration::from_secs(25 * 60))).await?;
        if !plain_id(&created.id) {
            return Err(bad_answer("names its job as no transcoder of Pley's does"));
        }
        Ok(created)
    }

    /// `asked` of it, given up once it stops answering when it is a
    /// transcoder on another computer (it is looked at every few seconds,
    /// [`Transcoder::is_available`]): a stream doesn't wait minutes for a
    /// computer that froze or left the network before it goes to the next.
    async fn while_it_answers<T>(&self, asked: impl Future<Output = TranscoderResult<T>>) -> TranscoderResult<T> {
        if self.remote.is_none() {
            return asked.await;
        }
        tokio::pin!(asked);
        let mut looked = tokio::time::interval(Duration::from_secs(3));
        looked.tick().await;
        loop {
            tokio::select! {
                answer = &mut asked => return answer,
                _ = looked.tick() => {
                    if !self.is_available() {
                        return Err(TranscoderError::Unavailable(self.last_error()));
                    }
                }
            }
        }
    }

    /// Starts making `req` into one file (a converted download), or finds
    /// the conversion made of it: transcoders with `conversions`.
    pub async fn create_conversion(&self, req: &JobRequest) -> TranscoderResult<ConversionStatus> {
        job_of_its_kind(req).await?;
        let theirs = self.theirs(req).await;
        let status: ConversionStatus =
            self.while_it_answers(self.post_json("/v1/conversions", &*theirs, Duration::from_secs(10 * 60))).await?;
        if !plain_id(&status.id) {
            return Err(bad_answer("names its file as no transcoder of Pley's does"));
        }
        Ok(status)
    }

    pub async fn conversion(&self, id: &str) -> TranscoderResult<ConversionStatus> {
        self.get_json(&format!("/v1/conversions/{id}"), Duration::from_secs(10)).await
    }

    /// A conversion's file, from the `range` a download asks for when it
    /// goes on (the caller forwards the body). A range past its end answers
    /// as the transcoder does (416).
    pub async fn conversion_file(&self, id: &str, range: Option<&HeaderValue>) -> TranscoderResult<reqwest::Response> {
        let base = self.base()?;
        let mut req = self.request(Method::GET, &base, &format!("/v1/conversions/{id}/file"), None);
        if let Some(range) = range {
            req = req.header(reqwest::header::RANGE, range.as_bytes());
        }
        // No overall limit: the file comes as fast as the network takes it.
        let resp = req.send().await?;
        if resp.status().is_success() || resp.status().as_u16() == 416 {
            Ok(resp)
        } else {
            Err(self.api_error(resp).await)
        }
    }

    /// Stops a conversion and deletes what it made (gone already is fine).
    pub async fn delete_conversion(&self, id: &str) -> TranscoderResult<()> {
        let base = self.base()?;
        let resp = self
            .request(Method::DELETE, &base, &format!("/v1/conversions/{id}"), None)
            .timeout(Duration::from_secs(20))
            .send()
            .await?;
        if resp.status().is_success() || resp.status().as_u16() == 404 {
            Ok(())
        } else {
            Err(self.api_error(resp).await)
        }
    }

    pub async fn delete_job(&self, id: &str) -> TranscoderResult<()> {
        let base = self.base()?;
        let resp = self
            .request(Method::DELETE, &base, &format!("/v1/jobs/{id}"), None)
            .timeout(Duration::from_secs(20))
            .send()
            .await?;
        if resp.status().is_success() || resp.status().as_u16() == 404 {
            Ok(())
        } else {
            Err(self.api_error(resp).await)
        }
    }

    pub async fn touch_job(&self, id: &str) -> TranscoderResult<()> {
        self.post(&format!("/v1/jobs/{id}/touch"), &serde_json::json!({}), Duration::from_secs(10)).await?;
        Ok(())
    }

    /// Changes a job's video bitrate as it is sent: the bitrate it goes on at.
    pub async fn set_bitrate(&self, id: &str, kbps: u32) -> TranscoderResult<u32> {
        let changed: BitrateChanged = self
            .post_json(
                &format!("/v1/jobs/{id}/bitrate"),
                &BitrateRequest { max_bitrate_kbps: kbps },
                Duration::from_secs(30),
            )
            .await?;
        Ok(changed.bitrate_kbps)
    }

    /// Whether its jobs' bitrate can change as they are sent.
    pub fn live_bitrate(&self) -> bool {
        self.info().is_some_and(|info| info.capabilities.live_bitrate)
    }

    pub async fn job_status(&self, id: &str) -> TranscoderResult<JobStatus> {
        self.get_json(&format!("/v1/jobs/{id}"), Duration::from_secs(10)).await
    }

    pub async fn status(&self) -> TranscoderResult<TranscoderStatus> {
        self.get_json("/v1/status", Duration::from_secs(10)).await
    }

    /// Whether the transcoder is transcoding now: a playback's FFmpeg or a
    /// download being converted. Background work waits until it isn't (the
    /// transcoder pauses its own meanwhile). `false` when it can't say.
    pub async fn transcoding(&self) -> bool {
        self.is_available() && self.status().await.is_ok_and(|s| s.running_processes > 0)
    }

    /// Resolves once the transcoder isn't transcoding (see [`Transcoder::transcoding`]).
    pub async fn not_transcoding(&self) {
        while self.transcoding().await {
            tokio::time::sleep(TRANSCODING_LOOK).await;
        }
    }

    /// The job's media playlist (`index.m3u8`).
    pub async fn playlist(&self, job_id: &str) -> TranscoderResult<String> {
        self.playlist_file(job_id, "index.m3u8").await
    }

    /// The job's `index.m3u8`, or its `master.m3u8` (multivariant, naming
    /// the codecs; transcoders with `hls_master_playlist`).
    pub async fn playlist_file(&self, job_id: &str, name: &str) -> TranscoderResult<String> {
        let base = self.base()?;
        let asked = self
            .request(Method::GET, &base, &format!("/v1/jobs/{job_id}/{name}"), None)
            .timeout(Duration::from_secs(30));
        let resp = self.while_it_answers(async { Ok(asked.send().await?) }).await?;
        if !resp.status().is_success() {
            return Err(self.api_error(resp).await);
        }
        self.whole_text(resp).await
    }

    /// Streaming response of MPEG-TS segment `n` (the caller forwards the
    /// body).
    pub async fn segment(&self, job_id: &str, n: u32) -> TranscoderResult<reqwest::Response> {
        self.segment_file(job_id, &format!("{n}.ts")).await
    }

    /// A segment by its name: `12.ts`, or a lower rendition's `v1-12.ts`;
    /// in an fMP4 job `12.m4s`, `v1-12.m4s` and the init segments
    /// `init.mp4`, `v1-init.mp4`. A name in the other format than the job's
    /// answers 404.
    pub async fn segment_file(&self, job_id: &str, name: &str) -> TranscoderResult<reqwest::Response> {
        let base = self.base()?;
        let asked = self
            .request(Method::GET, &base, &format!("/v1/jobs/{job_id}/{name}"), None)
            .timeout(Duration::from_secs(120));
        let resp = self.while_it_answers(async { Ok(asked.send().await?) }).await?;
        if !resp.status().is_success() {
            return Err(self.api_error(resp).await);
        }
        Ok(resp)
    }

    /// Whether it makes live channels (`/v1/live`).
    pub fn makes_live(&self) -> bool {
        self.info().is_some_and(|info| info.capabilities.live)
    }

    pub async fn create_live(&self, req: &LiveRequest) -> TranscoderResult<LiveCreated> {
        self.post_json("/v1/live", req, Duration::from_secs(20)).await
    }

    /// Sends a live channel's MPEG-TS, `input`, as it comes: answered when
    /// it ends (or the channel is stopped, or fails).
    pub async fn feed_live<S>(&self, id: &str, input: S) -> TranscoderResult<()>
    where
        S: futures::Stream<Item = Result<Bytes, std::io::Error>> + Send + 'static,
    {
        // A channel's stream has no end to sign: live channels are the
        // server's own transcoder's.
        if self.remote.is_some() {
            return Err(TranscoderError::Unavailable(None));
        }
        let base = self.base()?;
        // No overall limit: it lasts as long as the channel is watched.
        let resp = self
            .request(Method::PUT, &base, &format!("/v1/live/{id}/input"), None)
            .header(reqwest::header::CONTENT_TYPE, "video/mp2t")
            .body(reqwest::Body::wrap_stream(input))
            .send()
            .await?;
        if resp.status().is_success() { Ok(()) } else { Err(self.api_error(resp).await) }
    }

    pub async fn live_status(&self, id: &str) -> TranscoderResult<LiveStatus> {
        self.get_json(&format!("/v1/live/{id}"), Duration::from_secs(10)).await
    }

    /// Stops a live channel (gone already is fine).
    pub async fn delete_live(&self, id: &str) -> TranscoderResult<()> {
        let base = self.base()?;
        let resp = self
            .request(Method::DELETE, &base, &format!("/v1/live/{id}"), None)
            .timeout(Duration::from_secs(10))
            .send()
            .await?;
        if resp.status().is_success() || resp.status().as_u16() == 404 {
            Ok(())
        } else {
            Err(self.api_error(resp).await)
        }
    }

    /// A live channel's playlist, which waits for its first segments.
    pub async fn live_playlist(&self, id: &str) -> TranscoderResult<String> {
        let base = self.base()?;
        let resp = self
            .request(Method::GET, &base, &format!("/v1/live/{id}/index.m3u8"), None)
            .timeout(Duration::from_secs(40))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(self.api_error(resp).await);
        }
        self.whole_text(resp).await
    }

    /// Streaming response of a live channel's segment (`s12.ts`).
    pub async fn live_segment(&self, id: &str, name: &str) -> TranscoderResult<reqwest::Response> {
        let base = self.base()?;
        let resp = self
            .request(Method::GET, &base, &format!("/v1/live/{id}/{name}"), None)
            .timeout(Duration::from_secs(30))
            .send()
            .await?;
        if resp.status().is_success() { Ok(resp) } else { Err(self.api_error(resp).await) }
    }

    fn base(&self) -> TranscoderResult<String> {
        let node = self.node.read();
        node.base.clone().ok_or_else(|| TranscoderError::Unavailable(node.error.clone()))
    }

    /// A request for `target` (a path of the transcoder's API, with its
    /// query) at `base`, with the JSON `body` it sends.
    ///
    /// The server's own transcoder is sent its token, on this computer or
    /// as its configuration names it. One an administrator added is across
    /// the network, where a token sent could be read and used: its
    /// requests are signed with the token instead
    /// ([`pley_transcoder_api::sign`]), each with a time and a nonce of its
    /// own, so one read on the way can't be sent again.
    fn request(&self, method: Method, base: &str, target: &str, body: Option<Vec<u8>>) -> reqwest::RequestBuilder {
        let address = format!("{base}{target}");
        let mut req = self.http.request(method.clone(), &address);
        if self.remote.is_some() {
            // Signed as it is sent: the address as the client writes it.
            let sent = reqwest::Url::parse(&address).ok().map(|url| match url.query() {
                Some(query) => format!("{}?{query}", url.path()),
                None => url.path().to_owned(),
            });
            let mut nonce = [0u8; 16];
            getrandom::fill(&mut nonce).expect("the system's random numbers");
            let now = u64::try_from(crate::util::now()).unwrap_or(0);
            let signed = sign::header(
                &self.token,
                now,
                nonce,
                method.as_str(),
                sent.as_deref().unwrap_or(target),
                body.as_deref().unwrap_or_default(),
            );
            req = req.header(reqwest::header::AUTHORIZATION, signed);
        } else if !self.token.is_empty() {
            req = req.bearer_auth(&self.token);
        }
        match body {
            Some(body) => req.header(reqwest::header::CONTENT_TYPE, "application/json").body(body),
            None => req,
        }
    }

    async fn post<B: Serialize + ?Sized>(
        &self,
        path: &str,
        body: &B,
        timeout: Duration,
    ) -> TranscoderResult<reqwest::Response> {
        let base = self.base()?;
        let body = serde_json::to_vec(body).map_err(|err| bad_answer(format_args!("couldn't be asked for: {err}")))?;
        let resp = self.request(Method::POST, &base, path, Some(body)).timeout(timeout).send().await?;
        if resp.status().is_success() { Ok(resp) } else { Err(self.api_error(resp).await) }
    }

    async fn post_json<B: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
        timeout: Duration,
    ) -> TranscoderResult<T> {
        self.whole_json(self.post(path, body, timeout).await?).await
    }

    async fn get_json<T: DeserializeOwned>(&self, path: &str, timeout: Duration) -> TranscoderResult<T> {
        let base = self.base()?;
        let resp = self.request(Method::GET, &base, path, None).timeout(timeout).send().await?;
        if !resp.status().is_success() {
            return Err(self.api_error(resp).await);
        }
        self.whole_json(resp).await
    }

    async fn fetch_info(&self, base: &str) -> TranscoderResult<TranscoderInfo> {
        let resp = self.request(Method::GET, base, "/v1/info", None).timeout(Duration::from_secs(10)).send().await?;
        if !resp.status().is_success() {
            return Err(self.api_error(resp).await);
        }
        self.whole_json(resp).await
    }

    fn set_available(&self, base: String, info: TranscoderInfo) {
        let mut node = self.node.write();
        node.base = Some(base);
        node.info = Some(info);
        node.error = None;
        node.why = None;
        drop(node);
        self.ready.notify_waiters();
    }

    fn set_unavailable(&self, error: String) {
        let mut node = self.node.write();
        if self.managed.is_some() {
            node.base = None;
        }
        node.info = None;
        node.error = Some(error);
        node.why = None;
    }

    /// [`Transcoder::set_unavailable`] for a transcoder at an address,
    /// which says what kind of trouble it is.
    fn set_failed(&self, err: &TranscoderError) {
        let mut node = self.node.write();
        node.info = None;
        node.error = Some(crate::transcoders::without_address(err));
        node.why = Some(Why::of(err));
    }

    // ---------------------------------------------------------- supervision

    async fn watch_external(self: Arc<Self>) {
        let Some(base) = self.base_url() else { return };
        loop {
            match self.fetch_info(&base).await {
                Ok(info) => {
                    if !self.is_available() {
                        tracing::info!("{} ({}) at {base} is available", self.called(), info.version);
                    }
                    self.set_available(base.clone(), info);
                }
                Err(err) => {
                    if self.is_available() || self.last_error().is_none() {
                        tracing::warn!("{} at {base} unavailable: {err}", self.called());
                    }
                    self.set_failed(&err);
                }
            }
            if !self.sleep_unless_stopped(Duration::from_secs(15)).await {
                return;
            }
        }
    }

    async fn supervise(self: Arc<Self>, spec: ManagedSpec) {
        let mut backoff = Duration::from_secs(1);
        while !self.stopping.load(Ordering::SeqCst) {
            if !spec.binary.is_file() {
                let message = format!("transcoder binary not found at {}", spec.binary.display());
                if self.last_error().as_deref() != Some(message.as_str()) {
                    tracing::error!("{message}; transcoding, probing and thumbnails are unavailable");
                }
                self.set_unavailable(message);
                if !self.sleep_unless_stopped(Duration::from_secs(30)).await {
                    return;
                }
                continue;
            }
            let started = Instant::now();
            match self.run_once(&spec).await {
                Ok(()) => return,
                Err(message) => {
                    tracing::warn!("transcoder stopped: {message}");
                    self.set_unavailable(message);
                }
            }
            if self.stopping.load(Ordering::SeqCst) {
                return;
            }
            if started.elapsed() > Duration::from_secs(60) {
                backoff = Duration::from_secs(1);
            }
            tracing::info!("restarting transcoder in {}s", backoff.as_secs());
            if !self.sleep_unless_stopped(backoff).await {
                return;
            }
            backoff = (backoff * 2).min(Duration::from_secs(30));
        }
    }

    /// Sleep for `duration`; `false` when shutdown started (before or during).
    async fn sleep_unless_stopped(&self, duration: Duration) -> bool {
        let stop = self.stop.notified();
        tokio::pin!(stop);
        stop.as_mut().enable();
        if self.stopping.load(Ordering::SeqCst) {
            return false;
        }
        tokio::select! {
            _ = tokio::time::sleep(duration) => true,
            _ = stop => false,
        }
    }

    /// Run the transcoder until it exits (`Err`) or we are shutting down (`Ok`).
    async fn run_once(&self, spec: &ManagedSpec) -> Result<(), String> {
        let mut cmd = tokio::process::Command::new(&spec.binary);
        cmd.args(&spec.args)
            .env(TOKEN_ENV, &self.token)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000);
        let mut child = cmd.spawn().map_err(|e| format!("failed to start {}: {e}", spec.binary.display()))?;
        // Keep stdin open: the transcoder shuts down cleanly when it closes
        // (we stopped it, or died).
        let mut stdin = child.stdin.take();
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let stderr = child.stderr.take().ok_or("no stderr")?;

        let said = Arc::new(Mutex::new(VecDeque::new()));
        let reader = tokio::spawn({
            let said = said.clone();
            async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    forward_log(&line);
                    let mut said = said.lock();
                    if said.len() == LAST_WORDS {
                        said.pop_front();
                    }
                    said.push_back(line);
                }
            }
        });
        // What it said last, once it has all been read (it went).
        let why_gone = |reader: tokio::task::JoinHandle<()>| {
            let said = said.clone();
            async move {
                let _ = tokio::time::timeout(Duration::from_secs(2), reader).await;
                last_words(&said.lock())
            }
        };

        let mut stdout_lines = BufReader::new(stdout).lines();
        // Stopping while it starts (probing ffmpeg and the GPU takes seconds)
        // ends it at once: it has nothing to finish yet.
        let stop = self.stop.notified();
        tokio::pin!(stop);
        stop.as_mut().enable();
        if self.stopping.load(Ordering::SeqCst) {
            return stop_starting(&mut child).await;
        }
        let announce = tokio::select! {
            announce = tokio::time::timeout(Duration::from_secs(120), async {
                while let Ok(Some(line)) = stdout_lines.next_line().await {
                    if let Ok(a) = serde_json::from_str::<Announce>(&line)
                        && a.event == "listening" {
                            return Some(a.addr);
                        }
                }
                None
            }) => announce,
            () = &mut stop => return stop_starting(&mut child).await,
        };
        let addr = match announce {
            Ok(Some(addr)) => addr,
            Ok(None) => {
                let status = child.wait().await.map(|s| s.to_string()).unwrap_or_default();
                let why = why_gone(reader).await;
                return Err(format!("transcoder exited before announcing its address ({status}){why}"));
            }
            Err(_) => return Err("transcoder did not start within 120s".into()),
        };
        let base = format!("http://{addr}");
        let info = tokio::select! {
            info = self.fetch_info(&base) => info,
            () = &mut stop => return stop_starting(&mut child).await,
        };
        match info {
            Ok(info) => {
                tracing::info!(
                    "transcoder {} ({}) ready at {base}: ffmpeg {}, encoders [{}]",
                    info.version,
                    info.license,
                    info.capabilities.ffmpeg_version.as_deref().unwrap_or("not found"),
                    info.capabilities.encoders.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join(", ")
                );
                self.set_available(base, info);
            }
            Err(err) => return Err(format!("transcoder at {base} did not answer: {err}")),
        }
        tokio::spawn(async move { while let Ok(Some(_)) = stdout_lines.next_line().await {} });

        if self.stopping.load(Ordering::SeqCst) {
            return self.stop_child(&mut child, &mut stdin).await;
        }
        tokio::select! {
            status = child.wait() => {
                let status = status.map(|s| s.to_string()).unwrap_or_default();
                Err(format!("transcoder exited ({status}){}", why_gone(reader).await))
            }
            _ = stop => self.stop_child(&mut child, &mut stdin).await,
        }
    }

    /// Close the transcoder's stdin so it stops its jobs and exits; kill it if
    /// it is still running after a grace period.
    async fn stop_child(
        &self,
        child: &mut tokio::process::Child,
        stdin: &mut Option<tokio::process::ChildStdin>,
    ) -> Result<(), String> {
        drop(stdin.take());
        if tokio::time::timeout(Duration::from_secs(10), child.wait()).await.is_err() {
            tracing::warn!("transcoder did not exit within 10s; killing it");
            let _ = child.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
        }
        Ok(())
    }
}

/// Ends a transcoder that hasn't started serving.
async fn stop_starting(child: &mut tokio::process::Child) -> Result<(), String> {
    let _ = child.start_kill();
    let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
    Ok(())
}

fn default_transcoder_path() -> PathBuf {
    let name = if cfg!(windows) { "pley-transcoder.exe" } else { "pley-transcoder" };
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(name)))
        .unwrap_or_else(|| PathBuf::from(name))
}

/// Re-emit a transcoder log line through our own logger at its level.
fn forward_log(line: &str) {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return;
    }
    let body =
        trimmed.split_once(" INFO ").or_else(|| trimmed.split_once(" WARN ")).or_else(|| trimmed.split_once(" ERROR "));
    let message = body.map(|(_, m)| m.trim()).unwrap_or(trimmed);
    // `Error: …`: why it couldn't start (or went), as `main` reports it.
    if trimmed.contains(" ERROR ") || trimmed.starts_with("Error:") {
        tracing::error!("[transcoder] {message}");
    } else if trimmed.contains(" WARN ") {
        tracing::warn!("[transcoder] {message}");
    } else if trimmed.contains(" DEBUG ") || trimmed.contains(" TRACE ") {
        tracing::debug!("[transcoder] {message}");
    } else {
        tracing::info!("[transcoder] {message}");
    }
}

/// Why a transcoder that went did, from its last lines on its error
/// output, for the error the admin sees: its `Error:` report (with its
/// causes) when it gave one, else its last lines; `""` when it said nothing.
fn last_words(said: &VecDeque<String>) -> String {
    let lines: Vec<&str> = said.iter().map(|line| line.trim()).filter(|line| !line.is_empty()).collect();
    let from = match lines.iter().rposition(|line| line.starts_with("Error:")) {
        Some(report) => report,
        None => lines.len().saturating_sub(3),
    };
    let words = lines[from..].join(" ");
    let words = words.strip_prefix("Error:").map_or(words.as_str(), str::trim_start);
    if words.is_empty() { String::new() } else { format!(": {words}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_transcoder_reads_no_link_to_another_kind_of_file() {
        let dir = tempfile::tempdir().unwrap();
        let film = dir.path().join("Film (2020).mkv");
        std::fs::write(&film, b"film").unwrap();
        let path = |p: &std::path::Path| p.to_string_lossy().into_owned();
        assert!(of_its_kind(&path(&film)).await.is_ok());
        // Gone: the transcoder says so, its own way.
        assert!(of_its_kind(&path(&dir.path().join("gone.mkv"))).await.is_ok());
        #[cfg(unix)]
        {
            std::fs::write(dir.path().join("secrets.db"), b"x").unwrap();
            std::fs::write(dir.path().join("other.mkv"), b"film").unwrap();
            let link = dir.path().join("Link (2020).mkv");
            std::os::unix::fs::symlink(dir.path().join("other.mkv"), &link).unwrap();
            assert!(of_its_kind(&path(&link)).await.is_ok(), "a film's link to a film");
            std::fs::remove_file(&link).unwrap();
            std::os::unix::fs::symlink(dir.path().join("secrets.db"), &link).unwrap();
            let refused = of_its_kind(&path(&link)).await.unwrap_err();
            assert!(matches!(AppError::from(refused), AppError::NotFound(_)));
            let job = JobRequest { input: path(&film), ..Default::default() };
            assert!(job_of_its_kind(&job).await.is_ok());
            let burn =
                pley_transcoder_api::SubtitleBurnRequest { external_path: Some(path(&link)), ..Default::default() };
            let job = JobRequest { input: path(&film), subtitle: Some(burn), ..Default::default() };
            assert!(job_of_its_kind(&job).await.is_err(), "a subtitle file to burn in too");
        }
    }

    #[tokio::test]
    async fn an_unreachable_transcoder_is_unavailable_not_an_internal_error() {
        // Nothing listens on a port just freed.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let err = reqwest::get(format!("http://127.0.0.1:{port}/v1/jobs")).await.unwrap_err();
        match AppError::from(TranscoderError::Http(err)) {
            AppError::Unavailable(message) => assert!(!message.contains("127.0.0.1"), "{message}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_transcoder_that_goes_says_why() {
        let said = |lines: &[&str]| last_words(&lines.iter().map(|l| (*l).to_owned()).collect());
        assert_eq!(
            said(&[
                "2026-10-27T03:00:00Z  INFO pley-transcoder 1.0 starting",
                "Error: the token must be a secret of at least 16 characters, not an example",
                "",
            ]),
            ": the token must be a secret of at least 16 characters, not an example"
        );
        // With its causes.
        assert_eq!(
            said(&["Error: cannot listen", "", "Caused by:", "    Address in use"]),
            ": cannot listen Caused by: Address in use"
        );
        // No report (a crash): its last lines.
        assert_eq!(said(&["one", "two", "three", "four"]), ": two three four");
        assert_eq!(said(&[]), "");
    }

    #[test]
    fn files_are_read_ahead_at_most_every_two_minutes() {
        let transcoder = Transcoder::new(&Config::for_data_dir(std::path::Path::new("unused")));
        let now = Instant::now();
        assert!(transcoder.note_prefetch("a.mkv", now));
        assert!(!transcoder.note_prefetch("a.mkv", now + Duration::from_secs(60)), "read a minute ago");
        assert!(transcoder.note_prefetch("b.mkv", now + Duration::from_secs(60)), "another file");
        assert!(transcoder.note_prefetch("a.mkv", now + PREFETCH_EVERY));
        // Only so many are remembered.
        for n in 0..PREFETCHES_KEPT * 2 {
            assert!(transcoder.note_prefetch(&format!("{n}.mkv"), now));
        }
        assert!(transcoder.prefetched.lock().len() <= PREFETCHES_KEPT);
    }

    #[test]
    fn a_transcoder_that_isnt_running_says_nothing_of_why() {
        let gone = "transcoder exited (exit code: 1): ffmpeg failed at segment 12: /mnt/media/Film (2020).mkv";
        match AppError::from(TranscoderError::Unavailable(Some(gone.into()))) {
            AppError::Unavailable(message) => assert!(!message.contains("/mnt"), "{message}"),
            other => panic!("{other:?}"),
        }
    }
}
