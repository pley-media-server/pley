//! The transcoders video is converted on: the server's own, and those on
//! other computers that an administrator added in Settings → Transcoder
//! (docs/TRANSCODER.md, "Remote transcoders").
//!
//! * **What goes where.** A remote transcoder converts video: a playback's
//!   transcode, or a download's. Everything else stays with the server's
//!   own ([`Transcoders::own`]), which is next to the files: remuxes and
//!   sound, probes, subtitles, seek previews, intro detection, Live TV.
//! * **Which one.** The first in the administrator's order that is on,
//!   answers, is recent enough, and has room ([`Transcoders::for_video`]);
//!   the server's own after them, so a stream plays whatever happens to the
//!   others. A stream stays on the transcoder that made its job
//!   ([`crate::playback::Job::on`]).
//! * **Its token** never leaves the server once saved: no answer of the API
//!   carries it, the database holds it sealed with a key derived from
//!   `secret.key` (a copy of the database or of a backup opens no
//!   transcoder), and requests are signed with it rather than carry it
//!   ([`pley_transcoder_api::sign`]).
//! * **Its files.** It reads the server's folders through mounts of its
//!   own, at the same paths or as [`PathMap`]s say. A file it can't read
//!   there is converted by the next transcoder instead.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use base64::Engine;
use parking_lot::RwLock;
use pley_transcoder_api::{API_VERSION, HwAccel, JobRequest, JobStatus, TranscoderInfo};
use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::hmac;
use serde::{Deserialize, Serialize};

use crate::db::Db;
use crate::error::AppError;
use crate::playback::Job;
use crate::transcoder::{PathMap, Remote, Transcoder, TranscoderError, Why};

/// Remote transcoders a server has at most: each is asked how it is four
/// times a minute.
pub const MOST: usize = 16;
/// A remote transcoder's folders at most.
const MOST_PATHS: usize = 32;
/// The shortest token a transcoder takes when it listens on the network
/// (docs/TRANSCODER.md, "Running").
const TOKEN_MIN: usize = 16;
const TOKEN_MAX: usize = 256;
const NAME_MAX: usize = 64;
const PATH_MAX: usize = 1024;
/// Streams one transcoder is given at most, whatever it says it takes.
pub const STREAMS_MAX: u32 = 64;

/// A remote transcoder as saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub id: i64,
    pub name: String,
    /// `http://host:7540`: its scheme, host and port, nothing else.
    pub url: String,
    /// New video conversions go to it. Off, it finishes those it has.
    pub enabled: bool,
    /// The video conversions it is given at once; 0 for as many as it
    /// takes itself (`--max-jobs`).
    pub max_streams: u32,
    pub hwaccel: HwAccel,
    pub paths: Vec<PathMap>,
}

impl Saved {
    fn remote(&self) -> Remote {
        Remote { id: self.id, name: self.name.clone(), hwaccel: self.hwaccel, paths: self.paths.clone() }
    }
}

/// A remote transcoder: what is saved of it, and the client that talks to it.
#[derive(Clone)]
pub struct Entry {
    pub saved: Saved,
    pub client: Arc<Transcoder>,
}

/// What an administrator sets of a remote transcoder. It holds the token
/// as typed: never printed, so it has no `Debug`.
#[derive(Clone, Deserialize)]
pub struct Input {
    pub name: String,
    pub url: String,
    /// The token it was started with. Left out when changing one, the
    /// saved token stays, unless the address changes too.
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub max_streams: u32,
    #[serde(default)]
    pub hwaccel: HwAccel,
    #[serde(default)]
    pub paths: Vec<PathMap>,
}

fn yes() -> bool {
    true
}

/// [`Input`], checked: a name, an address of the transcoder alone, and
/// folders that are folders.
struct Checked {
    name: String,
    url: String,
    token: Option<String>,
    enabled: bool,
    max_streams: u32,
    hwaccel: HwAccel,
    paths: Vec<PathMap>,
}

/// A transcoder's address as it is saved and asked: `http` or `https`, a
/// host and a port, and nothing more. No user name or password (they would
/// be shown and logged with it), and no path or query: requests are signed
/// for the paths of the transcoder's own API.
pub fn address(typed: &str) -> Result<String, AppError> {
    let typed = typed.trim();
    let bad = |why: &str| AppError::bad_request(format!("the address {why}: use one like http://192.168.1.20:7540"));
    if typed.is_empty() || typed.len() > 255 {
        return Err(bad("is missing or too long"));
    }
    let url = url::Url::parse(typed).map_err(|_| bad("isn't an address"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(bad("must start with http:// or https://"));
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err(bad("names no computer"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(bad("can't carry a user name or a password"));
    }
    if !matches!(url.path(), "" | "/") || url.query().is_some() || url.fragment().is_some() {
        return Err(bad("can't carry a path: the transcoder answers at its host and port"));
    }
    Ok(url.origin().ascii_serialization())
}

/// A token as a transcoder takes one: 16 characters or more, which a
/// header carries as they are.
pub fn token(typed: &str) -> Result<String, AppError> {
    let typed = typed.trim();
    if typed.len() < TOKEN_MIN {
        return Err(AppError::bad_request(format!(
            "the token must have at least {TOKEN_MIN} characters, as the transcoder asks of it"
        )));
    }
    if typed.len() > TOKEN_MAX || !typed.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(AppError::bad_request(format!(
            "the token must be letters, digits and signs without spaces, {TOKEN_MAX} at most"
        )));
    }
    Ok(typed.to_owned())
}

/// Whether `path` names a folder from its root, on Unix (`/mnt/media`) or
/// Windows (`D:\Media`, `\\nas\media`), with no part that leads back up.
fn is_folder(path: &str) -> bool {
    let bytes = path.as_bytes();
    let rooted = path.starts_with('/')
        || path.starts_with("\\\\")
        || (bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && matches!(bytes[2], b'\\' | b'/'));
    rooted
        && path.len() <= PATH_MAX
        && !path.chars().any(char::is_control)
        && !path.split(['/', '\\']).any(|part| part == "..")
}

/// A transcoder's folders as they are saved and used: each named from its
/// root on both computers, and a folder of the server's once.
pub fn folders(typed: Vec<PathMap>) -> Result<Vec<PathMap>, AppError> {
    if typed.len() > MOST_PATHS {
        return Err(AppError::bad_request(format!("a transcoder has {MOST_PATHS} folders at most")));
    }
    let mut paths = Vec::new();
    for map in typed {
        let map = PathMap { from: map.from.trim().to_owned(), to: map.to.trim().to_owned() };
        if !is_folder(&map.from) || !is_folder(&map.to) {
            return Err(AppError::bad_request(
                "a folder is named from its root on both computers, like /mnt/media or D:\\Media",
            ));
        }
        if paths.iter().any(|known: &PathMap| known.from == map.from) {
            return Err(AppError::bad_request(format!("{} is listed twice", map.from)));
        }
        paths.push(map);
    }
    Ok(paths)
}

impl Input {
    fn checked(self) -> Result<Checked, AppError> {
        let name = self.name.trim().to_owned();
        if name.is_empty() || name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
            return Err(AppError::bad_request(format!("give it a name of {NAME_MAX} characters at most")));
        }
        if self.max_streams > STREAMS_MAX {
            return Err(AppError::bad_request(format!("a transcoder is given {STREAMS_MAX} streams at most")));
        }
        let paths = folders(self.paths)?;
        Ok(Checked {
            name,
            url: address(&self.url)?,
            token: self.token.filter(|t| !t.trim().is_empty()).map(|t| token(&t)).transpose()?,
            enabled: self.enabled,
            max_streams: self.max_streams,
            hwaccel: self.hwaccel,
            paths,
        })
    }
}

/// Why a transcoder that answers isn't given streams: what Settings tells
/// whoever set it up, in their language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unfit {
    /// It speaks another version of the transcoder's protocol.
    Protocol,
    /// It found no FFmpeg on its computer.
    Ffmpeg,
    /// It is older than this server asks of one.
    Old,
    /// None of its FFmpeg's video encoders works.
    Encoders,
}

/// Why `info`'s transcoder isn't given streams, when it isn't: the server
/// decides what a player gets from what its own transcoder does, so one
/// beside it does as much.
pub fn unfit(info: &TranscoderInfo) -> Option<Unfit> {
    let caps = &info.capabilities;
    if info.api_version != API_VERSION {
        return Some(Unfit::Protocol);
    }
    if !caps.ffmpeg_available {
        return Some(Unfit::Ffmpeg);
    }
    let current =
        caps.hls_master_playlist && caps.fmp4_segments && caps.hls_variants && caps.live_bitrate && caps.conversions;
    if !current {
        return Some(Unfit::Old);
    }
    if caps.encoders.is_empty() {
        return Some(Unfit::Encoders);
    }
    None
}

/// Seals what the database keeps of the transcoders' tokens.
struct Seal(LessSafeKey);

impl Seal {
    /// From the server's `secret.key`; `None` while the server can't use it.
    fn load(data_dir: &Path) -> Option<Self> {
        let secret = crate::two_step::load_key(&data_dir.join(crate::two_step::KEY_FILE)).ok()?;
        let derived = hmac::sign(&crate::two_step::derived_key(&secret, b"pley remote transcoders"), b"tokens");
        UnboundKey::new(&aead::CHACHA20_POLY1305, derived.as_ref()).ok().map(|key| Seal(LessSafeKey::new(key)))
    }

    /// Bound to its transcoder: a sealed token copied to another row opens nothing.
    fn aad(id: i64) -> [u8; 25] {
        let mut aad = *b"remote transcoder\0\0\0\0\0\0\0\0";
        aad[17..].copy_from_slice(&id.to_be_bytes());
        aad
    }

    fn seal(&self, id: i64, token: &str) -> Result<String, AppError> {
        let mut nonce = [0u8; aead::NONCE_LEN];
        getrandom::fill(&mut nonce).expect("the system's random numbers");
        let mut sealed = token.as_bytes().to_vec();
        self.0
            .seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(Self::aad(id)), &mut sealed)
            .map_err(|_| AppError::Internal(anyhow::anyhow!("sealing a transcoder's token failed")))?;
        let mut out = nonce.to_vec();
        out.extend_from_slice(&sealed);
        Ok(base64::engine::general_purpose::STANDARD.encode(out))
    }

    fn open(&self, id: i64, sealed: &str) -> Option<String> {
        let mut nonce = base64::engine::general_purpose::STANDARD.decode(sealed).ok()?;
        if nonce.len() <= aead::NONCE_LEN {
            return None;
        }
        let mut data = nonce.split_off(aead::NONCE_LEN);
        let nonce = Nonce::try_assume_unique_for_key(&nonce).ok()?;
        let plain = self.0.open_in_place(nonce, Aad::from(Self::aad(id)), &mut data).ok()?;
        String::from_utf8(plain.to_vec()).ok()
    }
}

#[derive(sqlx::FromRow)]
struct Row {
    id: i64,
    name: String,
    url: String,
    token: String,
    enabled: bool,
    max_streams: i64,
    hwaccel: String,
    paths: String,
}

impl Row {
    fn saved(&self) -> Saved {
        Saved {
            id: self.id,
            name: self.name.clone(),
            url: self.url.clone(),
            enabled: self.enabled,
            max_streams: u32::try_from(self.max_streams).unwrap_or(0).min(STREAMS_MAX),
            hwaccel: serde_json::from_value(serde_json::Value::String(self.hwaccel.clone())).unwrap_or_default(),
            paths: serde_json::from_str(&self.paths).unwrap_or_default(),
        }
    }
}

fn hwaccel_name(hwaccel: HwAccel) -> String {
    serde_json::to_value(hwaccel).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_else(|| "auto".into())
}

pub struct Transcoders {
    db: Db,
    own: Arc<Transcoder>,
    /// The server's data folder: what is in it is the server's alone to read.
    data_dir: PathBuf,
    /// The remote transcoders, in the order streams go to them.
    remotes: RwLock<Vec<Entry>>,
    seal: Option<Seal>,
    started: AtomicBool,
    /// One change at a time.
    changing: tokio::sync::Mutex<()>,
}

impl Transcoders {
    /// The server's `own` transcoder, and those saved in `db`.
    pub async fn load(db: Db, own: Arc<Transcoder>, data_dir: &Path) -> sqlx::Result<Arc<Self>> {
        let seal = Seal::load(data_dir);
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT id, name, url, token, enabled, max_streams, hwaccel, paths FROM transcoders ORDER BY position, id",
        )
        .fetch_all(&db.read)
        .await?;
        let mut remotes = Vec::new();
        for row in rows {
            let saved = row.saved();
            // A token that doesn't open (another `secret.key`, a database
            // brought over without it) signs nothing the transcoder takes:
            // it shows as refused until its token is entered again.
            let token = seal.as_ref().and_then(|seal| seal.open(row.id, &row.token));
            if token.is_none() {
                tracing::warn!(
                    "the token of remote transcoder '{}' can't be read with this server's {}: enter it again in \
                     Settings",
                    saved.name,
                    crate::two_step::KEY_FILE
                );
            }
            let client = Transcoder::remote(&saved.url, token.unwrap_or_default(), saved.remote());
            remotes.push(Entry { saved, client });
        }
        Ok(Arc::new(Self {
            db,
            own,
            data_dir: data_dir.to_path_buf(),
            remotes: RwLock::new(remotes),
            seal,
            started: AtomicBool::new(false),
            changing: tokio::sync::Mutex::new(()),
        }))
    }

    /// Starts asking each remote transcoder how it is (the server's own is
    /// started by itself).
    pub fn start(&self) {
        self.started.store(true, Ordering::SeqCst);
        for entry in self.remotes.read().iter() {
            entry.client.start();
        }
    }

    pub async fn shutdown(&self) {
        let clients: Vec<_> = self.remotes.read().iter().map(|entry| entry.client.clone()).collect();
        futures::future::join_all(clients.iter().map(|client| client.shutdown())).await;
    }

    /// The server's own transcoder.
    pub fn own(&self) -> &Arc<Transcoder> {
        &self.own
    }

    /// The remote transcoders, in the order streams go to them.
    pub fn remotes(&self) -> Vec<Entry> {
        self.remotes.read().clone()
    }

    /// The transcoder a job is `on` ([`crate::playback::Job::on`]): the
    /// server's own for `None`, and for a remote one taken away since
    /// (which answers that it has no such job: the stream goes on elsewhere).
    pub fn of(&self, on: Option<i64>) -> Arc<Transcoder> {
        on.and_then(|id| self.remote(id)).map_or_else(|| self.own.clone(), |entry| entry.client)
    }

    pub fn remote(&self, id: i64) -> Option<Entry> {
        self.remotes.read().iter().find(|entry| entry.saved.id == id).cloned()
    }

    /// The name of the remote transcoder a job is `on`; `None` for the server's own.
    pub fn name_of(&self, on: Option<i64>) -> Option<String> {
        self.remote(on?).map(|entry| entry.saved.name)
    }

    /// How each of `jobs` is doing, asked of the transcoders that make
    /// them, at once. One that doesn't answer in [`STATUS_TIMEOUT`] leaves
    /// its jobs out: a dashboard doesn't wait for a computer that is off.
    pub async fn job_statuses(&self, jobs: impl IntoIterator<Item = Job>) -> HashMap<Job, JobStatus> {
        let on: HashSet<Option<i64>> = jobs.into_iter().map(|job| job.on).collect();
        let asked = on.into_iter().map(|on| async move {
            let transcoder = self.of(on);
            // A remote one taken away since: its jobs went with it.
            if transcoder.remote_id() != on {
                return Vec::new();
            }
            match tokio::time::timeout(STATUS_TIMEOUT, transcoder.status()).await {
                Ok(Ok(status)) => status.jobs.into_iter().map(|job| (Job { id: job.id.clone(), on }, job)).collect(),
                _ => Vec::new(),
            }
        });
        futures::future::join_all(asked).await.into_iter().flatten().collect()
    }

    /// Tells `job`'s transcoder its stream still plays, without waiting for it.
    pub fn touch(&self, job: Job) {
        let transcoder = self.of(job.on);
        tokio::spawn(async move {
            let _ = transcoder.touch_job(&job.id).await;
        });
    }

    /// Ends `jobs` on their transcoders, without waiting for them.
    pub fn end(&self, jobs: Vec<Job>) {
        if jobs.is_empty() {
            return;
        }
        let jobs: Vec<_> = jobs.into_iter().map(|job| (self.of(job.on), job.id)).collect();
        tokio::spawn(async move {
            for (transcoder, job) in jobs {
                let _ = transcoder.delete_job(&job).await;
            }
        });
    }

    /// Whether a transcoder on another computer can read what `req` names:
    /// files of the libraries, which it mounts. Not an address (a `.strm`
    /// file's media, which the server relays to its own transcoder alone),
    /// and not a subtitle file added to a title, which is in the server's
    /// data folder.
    pub fn elsewhere_readable(&self, req: &JobRequest) -> bool {
        let address = req.input.starts_with("http://") || req.input.starts_with("https://");
        let subtitle = req.subtitle.as_ref().and_then(|subtitle| subtitle.external_path.as_deref());
        let own_file = subtitle.is_some_and(|path| Path::new(path).starts_with(&self.data_dir));
        // A `\` in a name is a letter here and parts folders on Windows: said
        // to a transcoder there, `a\..\b` would name another file.
        let unsayable =
            !cfg!(windows) && (req.input.contains('\\') || subtitle.is_some_and(|path| path.contains('\\')));
        !address && !own_file && !unsayable
    }

    /// The transcoders a new video conversion is offered to, first choice
    /// first: each remote one that is on, answers, does what this server
    /// asks of one ([`unfit`]) and has fewer streams than it takes
    /// (`streams_on` says how many each has), in the administrator's order;
    /// then the server's own, always.
    pub fn for_video(&self, streams_on: impl Fn(i64) -> usize) -> Vec<Arc<Transcoder>> {
        let mut offered: Vec<_> = self
            .remotes
            .read()
            .iter()
            .filter(|entry| entry.saved.enabled)
            .filter(|entry| {
                let Some(info) = entry.client.info() else { return false };
                unfit(&info).is_none() && streams_on(entry.saved.id) < room(&entry.saved, &info)
            })
            .map(|entry| entry.client.clone())
            .collect();
        offered.push(self.own.clone());
        offered
    }

    /// The transcoders anything else is offered to (a remux, a stream of
    /// sound alone): the server's own, which is next to the files. While it
    /// isn't running, those of [`Transcoders::for_video`], so that playback
    /// goes on.
    pub fn for_light(&self, streams_on: impl Fn(i64) -> usize) -> Vec<Arc<Transcoder>> {
        if self.own.is_available() { vec![self.own.clone()] } else { self.for_video(streams_on) }
    }

    /// Looks at the transcoder at `url` with `token` and these folders, as
    /// typed in Settings before it is saved: one request for what it is.
    /// The client that asked comes with the answer, to ask it for more
    /// (which of the server's files it reads).
    pub async fn check(
        url: &str,
        token: &str,
        paths: Vec<PathMap>,
    ) -> Result<(Arc<Transcoder>, TranscoderInfo), (Why, String)> {
        let remote = Remote { id: 0, name: String::new(), hwaccel: HwAccel::Auto, paths };
        let client = Transcoder::remote(url, token.to_owned(), remote);
        match tokio::time::timeout(CHECK_TIMEOUT, client.info_now()).await {
            Ok(Ok(info)) if info.name == "pley-transcoder" => Ok((client, info)),
            Ok(Ok(_)) => Err((Why::NotPley, String::new())),
            Ok(Err(err)) => Err((Why::of(&err), without_address(&err))),
            Err(_) => Err((Why::Timeout, String::new())),
        }
    }

    /// The token saved for transcoder `id`, to look at it again as it is
    /// typed in Settings (only at the address it was saved for: see
    /// [`Transcoders::update`]).
    pub async fn saved_token(&self, id: i64, url: &str) -> Result<String, AppError> {
        let entry = self.remote(id).ok_or_else(|| AppError::not_found("no such transcoder"))?;
        if entry.saved.url != url {
            return Err(AppError::bad_request("enter the token again: the address changed"));
        }
        self.token_of(id).await
    }

    async fn token_of(&self, id: i64) -> Result<String, AppError> {
        let sealed: String =
            sqlx::query_scalar("SELECT token FROM transcoders WHERE id = ?").bind(id).fetch_one(&self.db.read).await?;
        self.seal()?
            .open(id, &sealed)
            .ok_or_else(|| AppError::bad_request("enter the token again: the one saved can't be read any more"))
    }

    fn seal(&self) -> Result<&Seal, AppError> {
        self.seal.as_ref().ok_or_else(|| {
            AppError::Unavailable(format!(
                "remote transcoders are unavailable: the server can't use its {} (its log says why)",
                crate::two_step::KEY_FILE
            ))
        })
    }

    /// Adds a remote transcoder, last in the order.
    pub async fn add(&self, input: Input) -> Result<Saved, AppError> {
        let checked = input.checked()?;
        let token = checked.token.clone().ok_or_else(|| AppError::bad_request("enter the transcoder's token"))?;
        let seal = self.seal()?;
        let _changing = self.changing.lock().await;
        self.unlike_others(None, &checked)?;
        if self.remotes.read().len() >= MOST {
            return Err(AppError::bad_request(format!("a server has {MOST} remote transcoders at most")));
        }
        let mut tx = self.db.write.begin().await?;
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO transcoders (name, url, token, enabled, position, max_streams, hwaccel, paths, created_at)
             VALUES (?, ?, '', ?, (SELECT COALESCE(MAX(position), 0) + 1 FROM transcoders), ?, ?, ?, ?)
             RETURNING id",
        )
        .bind(&checked.name)
        .bind(&checked.url)
        .bind(checked.enabled)
        .bind(checked.max_streams)
        .bind(hwaccel_name(checked.hwaccel))
        .bind(serde_json::to_string(&checked.paths).unwrap_or_else(|_| "[]".into()))
        .bind(crate::util::now())
        .fetch_one(&mut *tx)
        .await?;
        // Sealed for its row, which has its id only now.
        sqlx::query("UPDATE transcoders SET token = ? WHERE id = ?")
            .bind(seal.seal(id, &token)?)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        let saved = checked.saved(id);
        let client = Transcoder::remote(&saved.url, token, saved.remote());
        if self.started.load(Ordering::SeqCst) {
            client.start();
        }
        self.remotes.write().push(Entry { saved: saved.clone(), client });
        Ok(saved)
    }

    /// Changes remote transcoder `id`. Its token stays when none is given,
    /// unless its address changes: a saved token is never sent to an
    /// address it wasn't entered for.
    pub async fn update(&self, id: i64, input: Input) -> Result<Saved, AppError> {
        let checked = input.checked()?;
        let _changing = self.changing.lock().await;
        let before = self.remote(id).ok_or_else(|| AppError::not_found("no such transcoder"))?;
        self.unlike_others(Some(id), &checked)?;
        let token = match &checked.token {
            Some(token) => token.clone(),
            None if checked.url == before.saved.url => self.token_of(id).await?,
            None => return Err(AppError::bad_request("enter the token again: the address changed")),
        };
        let sealed = match &checked.token {
            Some(token) => Some(self.seal()?.seal(id, token)?),
            None => None,
        };
        sqlx::query(
            "UPDATE transcoders SET name = ?, url = ?, token = COALESCE(?, token), enabled = ?, max_streams = ?,
             hwaccel = ?, paths = ? WHERE id = ?",
        )
        .bind(&checked.name)
        .bind(&checked.url)
        .bind(sealed)
        .bind(checked.enabled)
        .bind(checked.max_streams)
        .bind(hwaccel_name(checked.hwaccel))
        .bind(serde_json::to_string(&checked.paths).unwrap_or_else(|_| "[]".into()))
        .bind(id)
        .execute(&self.db.write)
        .await?;
        let saved = checked.saved(id);
        // The client holds what it is asked with: a new one when that
        // changed, the same otherwise (it knows how the transcoder is).
        let same = saved.url == before.saved.url
            && checked.token.is_none()
            && Some(&saved.remote()) == before.client.as_remote();
        let client = if same {
            before.client.clone()
        } else {
            let client = Transcoder::remote(&saved.url, token, saved.remote());
            if self.started.load(Ordering::SeqCst) {
                client.start();
            }
            client
        };
        if let Some(entry) = self.remotes.write().iter_mut().find(|entry| entry.saved.id == id) {
            *entry = Entry { saved: saved.clone(), client };
        }
        if !same {
            before.client.shutdown().await;
        }
        Ok(saved)
    }

    /// Takes remote transcoder `id` away: what it was, to end what it makes.
    pub async fn remove(&self, id: i64) -> Result<Entry, AppError> {
        let _changing = self.changing.lock().await;
        let entry = self.remote(id).ok_or_else(|| AppError::not_found("no such transcoder"))?;
        sqlx::query("DELETE FROM transcoders WHERE id = ?").bind(id).execute(&self.db.write).await?;
        self.remotes.write().retain(|entry| entry.saved.id != id);
        Ok(entry)
    }

    /// Puts the remote transcoders in the order of `ids`: every one, once.
    pub async fn reorder(&self, ids: &[i64]) -> Result<(), AppError> {
        let _changing = self.changing.lock().await;
        let mut known: Vec<i64> = self.remotes.read().iter().map(|entry| entry.saved.id).collect();
        let mut asked = ids.to_vec();
        known.sort_unstable();
        asked.sort_unstable();
        if known != asked {
            return Err(AppError::bad_request("name every remote transcoder once"));
        }
        let mut tx = self.db.write.begin().await?;
        for (position, id) in ids.iter().enumerate() {
            sqlx::query("UPDATE transcoders SET position = ? WHERE id = ?")
                .bind(position as i64 + 1)
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        self.remotes.write().sort_by_key(|entry| ids.iter().position(|id| *id == entry.saved.id).unwrap_or(usize::MAX));
        Ok(())
    }

    /// Refuses a name or an address another remote transcoder has: one
    /// transcoder listed twice would be given twice the streams it takes.
    fn unlike_others(&self, id: Option<i64>, checked: &Checked) -> Result<(), AppError> {
        for entry in self.remotes.read().iter().filter(|entry| Some(entry.saved.id) != id) {
            if entry.saved.url == checked.url {
                return Err(AppError::conflict(format!("'{}' is the transcoder at this address", entry.saved.name)));
            }
            if entry.saved.name.to_lowercase() == checked.name.to_lowercase() {
                return Err(AppError::conflict("another transcoder has this name"));
            }
        }
        Ok(())
    }
}

impl Checked {
    fn saved(&self, id: i64) -> Saved {
        Saved {
            id,
            name: self.name.clone(),
            url: self.url.clone(),
            enabled: self.enabled,
            max_streams: self.max_streams,
            hwaccel: self.hwaccel,
            paths: self.paths.clone(),
        }
    }
}

/// The video conversions a transcoder is given at once: as many as it
/// takes itself, or fewer when the administrator says so.
pub fn room(saved: &Saved, info: &TranscoderInfo) -> usize {
    let takes = info.limits.max_jobs.max(1);
    (if saved.max_streams > 0 { saved.max_streams.min(takes) } else { takes }) as usize
}

/// `err` for an administrator, without the address it was asked at (shown
/// beside it already).
pub fn without_address(err: &TranscoderError) -> String {
    let why = match err {
        TranscoderError::Http(err) => {
            let mut why = err.to_string();
            let mut source = std::error::Error::source(err);
            while let Some(cause) = source {
                why = cause.to_string();
                source = cause.source();
            }
            why
        }
        other => other.to_string(),
    };
    // What answers at an address says what it likes: a line of it is shown.
    why.chars().filter(|c| !c.is_control()).take(DETAIL_MAX).collect()
}

/// The most that is shown of what went wrong asking a transcoder.
const DETAIL_MAX: usize = 300;

/// How long a look at a transcoder from Settings waits.
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(12);
/// How long a dashboard waits for a transcoder to say what it is making.
const STATUS_TIMEOUT: Duration = Duration::from_secs(4);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_a_transcoders_host_and_port_alone() {
        assert_eq!(address(" http://192.168.1.20:7540/ ").unwrap(), "http://192.168.1.20:7540");
        assert_eq!(address("https://gpu.example.org").unwrap(), "https://gpu.example.org");
        assert_eq!(address("http://[fd00::2]:7540").unwrap(), "http://[fd00::2]:7540");
        // The same transcoder, however it is typed.
        assert_eq!(address("HTTP://GPU.lan:80").unwrap(), "http://gpu.lan");
        for bad in [
            "",
            "gpu.lan:7540",
            "ftp://gpu.lan",
            "file:///etc/passwd",
            "http://",
            "http://user:secret@gpu.lan:7540",
            "http://user@gpu.lan:7540",
            "http://gpu.lan:7540/v1",
            "http://gpu.lan:7540/?x=1",
            "http://gpu.lan:7540/#x",
        ] {
            assert!(address(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_token_is_one_a_transcoder_takes() {
        assert_eq!(token(" 0123456789abcdef ").unwrap(), "0123456789abcdef");
        assert!(token("short").is_err());
        assert!(token("0123456789 abcdef").is_err(), "a space");
        assert!(token("0123456789abcd\u{e9}f").is_err(), "not ASCII");
        assert!(token(&"x".repeat(TOKEN_MAX + 1)).is_err());
    }

    #[test]
    fn folders_are_named_from_their_root() {
        for good in ["/mnt/media", "/", "D:\\Media", "d:/media", "\\\\nas\\media"] {
            assert!(is_folder(good), "{good}");
        }
        for bad in ["", "media", "./media", "D:", "/mnt/../etc", "D:\\Media\\..\\Windows", "/mnt/me\ndia"] {
            assert!(!is_folder(bad), "{bad}");
        }
    }

    fn input() -> Input {
        Input {
            name: " GPU box ".into(),
            url: "http://gpu.lan:7540".into(),
            token: Some("0123456789abcdef".into()),
            enabled: true,
            max_streams: 3,
            hwaccel: HwAccel::Nvenc,
            paths: vec![PathMap { from: "/mnt/media ".into(), to: "Z:\\Media".into() }],
        }
    }

    #[test]
    fn what_an_administrator_sets_is_checked() {
        let checked = input().checked().unwrap();
        assert_eq!((checked.name.as_str(), checked.url.as_str()), ("GPU box", "http://gpu.lan:7540"));
        assert_eq!(checked.paths, [PathMap { from: "/mnt/media".into(), to: "Z:\\Media".into() }]);
        let refused = |change: fn(&mut Input)| {
            let mut input = input();
            change(&mut input);
            input.checked().is_err()
        };
        assert!(refused(|i| i.name = "  ".into()));
        assert!(refused(|i| i.name = "x".repeat(NAME_MAX + 1)));
        assert!(refused(|i| i.max_streams = STREAMS_MAX + 1));
        assert!(refused(|i| i.token = Some("short".into())));
        assert!(refused(|i| i.paths[0].to = "Media".into()));
        assert!(refused(|i| i.paths.push(i.paths[0].clone())), "a folder twice");
        assert!(refused(|i| i.paths = vec![i.paths[0].clone(); MOST_PATHS + 1]));
        // No token typed: the saved one stays (an empty field isn't a token).
        let mut kept = input();
        kept.token = Some("  ".into());
        assert!(kept.checked().unwrap().token.is_none());
    }

    #[test]
    fn a_token_is_sealed_for_its_transcoder() {
        let dir = tempfile::tempdir().unwrap();
        let seal = Seal::load(dir.path()).expect("a key made on first use");
        let sealed = seal.seal(7, "0123456789abcdef").unwrap();
        assert!(!sealed.contains("0123456789abcdef"));
        assert_eq!(seal.open(7, &sealed).as_deref(), Some("0123456789abcdef"));
        assert_eq!(seal.open(8, &sealed), None, "copied to another transcoder's row");
        assert_ne!(seal.seal(7, "0123456789abcdef").unwrap(), sealed, "sealed anew each time");
        // Another server's key opens nothing.
        let other = tempfile::tempdir().unwrap();
        assert_eq!(Seal::load(other.path()).unwrap().open(7, &sealed), None);
        assert_eq!(seal.open(7, "not sealed"), None);
    }

    #[test]
    fn a_transcoder_is_given_no_more_than_it_takes() {
        let saved = |max_streams| Saved {
            id: 1,
            name: "x".into(),
            url: "http://x".into(),
            enabled: true,
            max_streams,
            hwaccel: HwAccel::Auto,
            paths: Vec::new(),
        };
        let info = TranscoderInfo {
            limits: pley_transcoder_api::Limits { max_jobs: 4, max_hw_jobs: 2 },
            ..Default::default()
        };
        assert_eq!(room(&saved(0), &info), 4);
        assert_eq!(room(&saved(2), &info), 2);
        assert_eq!(room(&saved(9), &info), 4);
    }
}
