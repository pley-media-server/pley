//! "In this scene": who is on screen at a moment of a film, shown when it is
//! paused. An administrator asks for a film to be scanned; its frames, one
//! every [`STEP_MS`], are looked at for faces, which are matched against
//! the photos of the film's own cast, never against anyone else
//! ([`matching`]). What comes out (who, from when to when) is kept in the
//! file's media folder as `faces.json` ([`crate::store`]), so it follows the
//! file when it is moved or renamed. No face, signature or frame is kept.
//!
//! The models run through ONNX Runtime, on the graphics card where it can use
//! one ([`engine`]). Both, and ONNX Runtime itself, are downloaded the first
//! time a film is scanned ([`models`]). Scans go one at a time, in the order
//! they were asked for.

mod engine;
mod matching;
mod models;
mod vision;

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use futures::StreamExt;
use image::RgbImage;
use parking_lot::Mutex;
use pley_transcoder_api::ThumbnailRequest;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::catalog;
use crate::db::Db;
use crate::metadata::MetadataAgent;
use crate::people::{self, Role};
use crate::store::Store;
use crate::transcoder::Transcoder;
use crate::util::now;
use engine::Engine;
use matching::{Face, Frame};

/// How far apart the frames looked at are.
const STEP_MS: i64 = 4_000;
/// How wide the frames are looked at: faces a few percent of the picture's
/// height are still big enough to recognize.
const FRAME_WIDTH: u32 = 960;
/// Frames asked of the transcoder at once: one is decoded while the last is
/// looked at.
const GRABS_AT_ONCE: usize = 2;
/// Cast members looked for, in billing order: further down, the photos are
/// rarer and the parts small.
const CAST_MAX: usize = 40;
/// Faces in a frame given a signature, the biggest first.
const FACES_PER_FRAME: usize = 12;
/// Faces shorter than this (pixels) can't be recognized.
const FACE_MIN_PX: f32 = 16.0;
/// The share of frames that may fail to be grabbed before a scan gives up.
const GRABS_MAY_FAIL: f32 = 0.2;
/// The version of `faces.json`: an older one is read as no scan at all.
const VERSION: u32 = 1;

/// A film's scan, as kept in `faces.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Timeline {
    pub version: u32,
    /// When it was scanned (Unix seconds).
    pub scanned_at: i64,
    pub step_ms: i64,
    /// Where the models ran.
    pub device: String,
    pub models: String,
    /// Frames looked at, and faces found in them.
    pub frames: usize,
    pub faces: usize,
    /// How sure the matches were on the whole (0-1), when faces were clear
    /// enough to judge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<f32>,
    /// The cast members looked for: those with a photo showing a face.
    pub people: Vec<i64>,
    pub spans: Vec<Span>,
}

/// A cast member on screen, from `start_ms` to `end_ms`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Span {
    pub start_ms: i64,
    pub end_ms: i64,
    pub person_id: i64,
    /// How sure the match is (0-1); spans are kept from
    /// [`matching::NAME_AT`].
    pub confidence: f32,
}

/// A scan waiting or under way, or why the last one failed.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Job {
    Queued,
    /// The models are being downloaded or loaded.
    Preparing,
    /// The share of frames looked at (0-1).
    Scanning {
        progress: f32,
    },
    Failed {
        reason: Failure,
    },
}

/// Why a scan failed, for the people who asked for it.
#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    /// No cast member has a photo showing a face.
    NoCast,
    /// The film's file can't be read (missing, or a `.strm` link).
    NoFile,
    /// The models or ONNX Runtime couldn't be downloaded.
    Download,
    /// ONNX Runtime or the models couldn't be loaded.
    Engine,
    /// Too many frames couldn't be grabbed.
    Frames,
    /// The server stopped, or something else went wrong.
    Stopped,
}

struct Failed(Failure, anyhow::Error);

trait Because<T> {
    fn because(self, failure: Failure) -> Result<T, Failed>;
}

impl<T, E: Into<anyhow::Error>> Because<T> for Result<T, E> {
    fn because(self, failure: Failure) -> Result<T, Failed> {
        self.map_err(|e| Failed(failure, e.into()))
    }
}

pub struct FaceService {
    db: Db,
    store: Arc<Store>,
    transcoder: Arc<Transcoder>,
    metadata: Arc<MetadataAgent>,
    /// `<data>/models/faces`.
    dir: PathBuf,
    http: reqwest::Client,
    /// Scans waiting, under way or failed, by item.
    jobs: Mutex<HashMap<i64, Job>>,
    /// Items waiting, in the order they were asked for.
    queue: Mutex<VecDeque<i64>>,
    queued: tokio::sync::Notify,
    stopping: CancellationToken,
}

impl FaceService {
    pub fn new(
        db: Db,
        store: Arc<Store>,
        transcoder: Arc<Transcoder>,
        metadata: Arc<MetadataAgent>,
        data_dir: PathBuf,
        stopping: CancellationToken,
    ) -> Arc<Self> {
        let service = Arc::new(Self {
            db,
            store,
            transcoder,
            metadata,
            dir: data_dir.join("models").join("faces"),
            http: models::client(),
            jobs: Mutex::default(),
            queue: Mutex::default(),
            queued: tokio::sync::Notify::new(),
            stopping,
        });
        if models::available() {
            tokio::spawn(service.clone().worker());
        }
        service
    }

    /// Whether this build of Pley can scan faces.
    pub fn available(&self) -> bool {
        models::available()
    }

    /// The scan of an item waiting, under way or failed.
    pub fn job(&self, item_id: i64) -> Option<Job> {
        self.jobs.lock().get(&item_id).cloned()
    }

    /// Puts a film in line to be scanned (again); false when it already is.
    pub fn queue(&self, item_id: i64) -> bool {
        let mut jobs = self.jobs.lock();
        if jobs.get(&item_id).is_some_and(|job| !matches!(job, Job::Failed { .. })) {
            return false;
        }
        jobs.insert(item_id, Job::Queued);
        self.queue.lock().push_back(item_id);
        self.queued.notify_one();
        true
    }

    /// The scan kept for the file with this fingerprint, if there is one.
    pub async fn timeline(&self, fingerprint: &str) -> Option<Timeline> {
        let path = self.store.media_dir(fingerprint)?.join("faces.json");
        let bytes = tokio::fs::read(path).await.ok()?;
        serde_json::from_slice::<Timeline>(&bytes).ok().filter(|t| t.version == VERSION)
    }

    async fn worker(self: Arc<Self>) {
        // Kept while films wait, let go between them: it holds the graphics
        // card's memory.
        let mut engine: Option<Engine> = None;
        loop {
            let next = self.queue.lock().pop_front();
            let Some(item_id) = next else {
                engine = None;
                tokio::select! {
                    () = self.queued.notified() => continue,
                    () = self.stopping.cancelled() => return,
                }
            };
            let outcome = self.scan(item_id, &mut engine).await;
            let mut jobs = self.jobs.lock();
            match outcome {
                Ok(()) => {
                    jobs.remove(&item_id);
                }
                Err(Failed(reason, err)) => {
                    tracing::warn!("face scan of item {item_id} failed: {err:#}");
                    jobs.insert(item_id, Job::Failed { reason });
                }
            }
        }
    }

    fn set(&self, item_id: i64, job: Job) {
        self.jobs.lock().insert(item_id, job);
    }

    async fn scan(&self, item_id: i64, engine: &mut Option<Engine>) -> Result<(), Failed> {
        let file = catalog::files_for_item(&self.db, item_id)
            .await
            .because(Failure::Stopped)?
            .into_iter()
            .next()
            .filter(|f| !f.is_strm())
            .context("no media file to read")
            .because(Failure::NoFile)?;
        let duration =
            file.duration_ms.filter(|&d| d > 0).context("the file's length isn't known").because(Failure::NoFile)?;
        let fingerprint = self
            .store
            .fingerprint_of(file.id, &file.path, file.fingerprint.as_deref())
            .await
            .because(Failure::NoFile)?;
        let dir = self.store.media_dir(&fingerprint).context("no media folder").because(Failure::NoFile)?;

        self.set(item_id, Job::Preparing);
        let (people, photos) = self.cast_photos(item_id).await;
        if people.is_empty() {
            return Err(Failed(Failure::NoCast, anyhow::anyhow!("no cast member has a photo")));
        }
        let files = models::ensure(&self.http, &self.dir).await.because(Failure::Download)?;
        if engine.is_none() {
            let loaded = tokio::task::spawn_blocking(move || {
                Engine::load(&files.runtime, &files.detector, &files.recognizer, false)
            })
            .await
            .because(Failure::Engine)?
            .because(Failure::Engine)?;
            tracing::info!("face models loaded on the {}", loaded.device());
            *engine = Some(loaded);
        }
        let device = engine.as_ref().map(|e| e.device().to_owned()).unwrap_or_default();

        // The cast's signatures, from their photos.
        let signatures = on_engine(engine, move |engine| {
            photos.iter().map(|photo| engine.headshot(photo)).collect::<Result<Vec<_>>>()
        })
        .await
        .because(Failure::Engine)?;
        let (people, refs): (Vec<i64>, Vec<Vec<matching::Signature>>) = people
            .into_iter()
            .zip(signatures)
            .filter_map(|(person, signature)| Some((person, vec![signature?])))
            .unzip();
        if people.is_empty() {
            return Err(Failed(Failure::NoCast, anyhow::anyhow!("no cast photo shows a face")));
        }

        // The frames, grabbed by the transcoder while the last is looked at.
        let hdr = file.media_info().and_then(|m| m.video().map(|v| v.dynamic_range().is_hdr())).unwrap_or(false);
        let times: Vec<i64> = (0..).map(|i| STEP_MS / 2 + i * STEP_MS).take_while(|&ms| ms < duration).collect();
        let total = times.len();
        let path = file.path.clone();
        let mut grabs = futures::stream::iter(times)
            .map(|ms| {
                let req = ThumbnailRequest {
                    path: path.clone(),
                    time_ms: Some(ms),
                    width: Some(FRAME_WIDTH),
                    duration_ms: Some(duration),
                    hdr,
                };
                async move { (ms, self.transcoder.thumbnail(&req).await) }
            })
            .buffered(GRABS_AT_ONCE);
        let (mut frames, mut failed) = (Vec::with_capacity(total), 0usize);
        self.set(item_id, Job::Scanning { progress: 0.0 });
        while let Some((ms, grabbed)) = grabs.next().await {
            if self.stopping.is_cancelled() {
                return Err(Failed(Failure::Stopped, anyhow::anyhow!("the server is stopping")));
            }
            let faces = match grabbed {
                Ok(jpeg) => on_engine(engine, move |engine| look(engine, &jpeg)).await,
                Err(err) => Err(err.into()),
            };
            match faces {
                Ok(faces) => frames.push(Frame { ms, faces }),
                Err(err) => {
                    tracing::debug!("face scan of item {item_id}: the frame at {ms} ms: {err:#}");
                    failed += 1;
                    if failed as f32 > total as f32 * GRABS_MAY_FAIL + 2.0 {
                        return Err(Failed(Failure::Frames, err));
                    }
                }
            }
            let done = frames.len() + failed;
            self.set(item_id, Job::Scanning { progress: done as f32 / total.max(1) as f32 });
        }
        drop(grabs);

        let found = frames.iter().map(|f| f.faces.len()).sum();
        let count = people.len();
        let (spans, quality) = tokio::task::spawn_blocking(move || {
            matching::assign(&mut frames, &refs);
            let learned = matching::learn_look(&frames, &refs);
            matching::assign(&mut frames, &learned);
            (matching::spans(&frames, count, STEP_MS), matching::quality(&frames))
        })
        .await
        .because(Failure::Stopped)?;
        let timeline = Timeline {
            version: VERSION,
            scanned_at: now(),
            step_ms: STEP_MS,
            device,
            models: models::names(),
            frames: total - failed,
            faces: found,
            quality,
            spans: spans
                .into_iter()
                .map(|s| Span {
                    start_ms: s.start_ms,
                    end_ms: s.end_ms.min(duration),
                    person_id: people[s.person],
                    confidence: s.confidence,
                })
                .collect(),
            people,
        };
        save(&dir, &timeline).await.because(Failure::Stopped)?;
        tracing::info!(
            "face scan of item {item_id}: {} spans from {} frames on the {}",
            timeline.spans.len(),
            timeline.frames,
            timeline.device
        );
        Ok(())
    }

    /// The billed cast members with a photo, and their photos.
    async fn cast_photos(&self, item_id: i64) -> (Vec<i64>, Vec<RgbImage>) {
        let credits = people::for_item(&self.db, item_id).await.unwrap_or_default();
        let (mut people, mut photos) = (Vec::new(), Vec::new());
        for credit in credits.into_iter().filter(|c| c.role == Role::Actor).take(CAST_MAX) {
            let Some(source) = credit.photo_source.as_deref() else { continue };
            let Ok(path) = self.metadata.person_photo(source).await else { continue };
            let decoded = tokio::task::spawn_blocking(move || -> Result<RgbImage> {
                Ok(image::ImageReader::open(path)?.with_guessed_format()?.decode()?.to_rgb8())
            })
            .await;
            if let Ok(Ok(photo)) = decoded {
                people.push(credit.id);
                photos.push(photo);
            }
        }
        (people, photos)
    }
}

/// Runs `work` with the engine on a thread of its own, where the models
/// may take the time they need.
async fn on_engine<T: Send + 'static>(
    engine: &mut Option<Engine>,
    work: impl FnOnce(&mut Engine) -> Result<T> + Send + 'static,
) -> Result<T> {
    let mut taken = engine.take().context("the face models aren't loaded")?;
    let (taken, out) = tokio::task::spawn_blocking(move || {
        let out = work(&mut taken);
        (taken, out)
    })
    .await?;
    *engine = Some(taken);
    out
}

/// The faces in a frame the transcoder grabbed, with their signatures.
fn look(engine: &mut Engine, jpeg: &[u8]) -> Result<Vec<Face>> {
    let frame = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)?.to_rgb8();
    let mut found = engine.detect(&frame)?;
    found.retain(|f| f.height() >= FACE_MIN_PX);
    found.sort_by(|a, b| b.area().total_cmp(&a.area()));
    found.truncate(FACES_PER_FRAME);
    found.iter().map(|f| Ok(Face::new(engine.signature(&frame, f)?, f.height(), f.score))).collect()
}

async fn save(dir: &std::path::Path, timeline: &Timeline) -> Result<()> {
    tokio::fs::create_dir_all(dir).await?;
    let tmp = dir.join("faces.json.tmp");
    tokio::fs::write(&tmp, serde_json::to_vec(timeline)?).await?;
    tokio::fs::rename(&tmp, dir.join("faces.json")).await?;
    Ok(())
}
