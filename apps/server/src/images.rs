//! Artwork delivery: resizes images to a few width buckets (cached on disk so
//! each size is only computed once) and generates missing artwork on demand
//! through the transcoder (video frame grabs, embedded cover art).

use std::io::{BufRead, BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use dashmap::DashMap;
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageReader, ImageResult, Limits};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;

use crate::error::AppError;

/// Pictures come from users and the internet, and a small file can claim
/// huge dimensions: decoding stops at these limits instead of allocating.
const MAX_DIMENSION: u32 = 12_000;
const MAX_DECODE_BYTES: u64 = 256 * 1024 * 1024;

/// Uploaded pictures decoded at the same time (each can take a few hundred MB).
pub static UPLOAD_DECODES: Semaphore = Semaphore::const_new(2);

fn limited<R: BufRead + Seek>(mut reader: ImageReader<R>, dimension: u32, bytes: u64) -> ImageResult<DynamicImage> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(dimension);
    limits.max_image_height = Some(dimension);
    limits.max_alloc = Some(bytes);
    reader.limits(limits);
    reader.decode()
}

/// Decode a picture (any supported format) within the size limits.
pub fn decode(bytes: &[u8]) -> ImageResult<DynamicImage> {
    limited(ImageReader::new(Cursor::new(bytes)).with_guessed_format()?, MAX_DIMENSION, MAX_DECODE_BYTES)
}

/// Decode a profile picture, which ends up 256 pixels wide: anyone signed in
/// may upload one, so it may take a fraction of what artwork may.
pub fn decode_avatar(bytes: &[u8]) -> ImageResult<DynamicImage> {
    limited(ImageReader::new(Cursor::new(bytes)).with_guessed_format()?, 4096, 96 << 20)
}

/// The EXIF tag Kometa marks a poster with once it has drawn its overlay on
/// it (`"overlay"`): that poster is never taken for an original again.
const OVERLAY_TAG: u16 = 0x04BC;
const OVERLAY: &[u8] = b"overlay";

/// Whether a picture carries Kometa's overlay mark.
pub fn has_overlay_mark(bytes: &[u8]) -> bool {
    use image::ImageDecoder;
    let exif = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()
        .and_then(|reader| reader.into_decoder().ok())
        .and_then(|mut decoder| decoder.exif_metadata().ok().flatten());
    exif.is_some_and(|chunk| exif_text(&chunk, OVERLAY_TAG).is_some_and(|text| text == OVERLAY))
}

/// An EXIF chunk with Kometa's overlay mark alone, for a picture that had it.
pub fn overlay_exif() -> Vec<u8> {
    let value = [OVERLAY, b"\0"].concat();
    let mut chunk = Vec::with_capacity(26 + value.len());
    chunk.extend_from_slice(b"II*\0");
    chunk.extend_from_slice(&8u32.to_le_bytes()); // the first directory, right after
    chunk.extend_from_slice(&1u16.to_le_bytes()); // of one entry:
    chunk.extend_from_slice(&OVERLAY_TAG.to_le_bytes());
    chunk.extend_from_slice(&2u16.to_le_bytes()); // text
    chunk.extend_from_slice(&(value.len() as u32).to_le_bytes());
    chunk.extend_from_slice(&26u32.to_le_bytes()); // after the directory
    chunk.extend_from_slice(&0u32.to_le_bytes()); // and no other directory
    chunk.extend_from_slice(&value);
    chunk
}

/// The text (or bytes) of `tag` in the first directory of an EXIF chunk,
/// without its trailing NULs.
fn exif_text(chunk: &[u8], tag: u16) -> Option<&[u8]> {
    let chunk = chunk.strip_prefix(b"Exif\0\0").unwrap_or(chunk);
    let little = match chunk.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let u16_at = |at: usize| -> Option<u16> {
        let b: [u8; 2] = chunk.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if little { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) })
    };
    let u32_at = |at: usize| -> Option<usize> {
        let b: [u8; 4] = chunk.get(at..at.checked_add(4)?)?.try_into().ok()?;
        usize::try_from(if little { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) }).ok()
    };
    let directory = u32_at(4)?;
    for n in 0..usize::from(u16_at(directory)?) {
        let entry = directory.checked_add(2 + n * 12)?;
        if u16_at(entry)? != tag {
            continue;
        }
        // One byte a value: bytes, text or undefined.
        if !matches!(u16_at(entry + 2)?, 1 | 2 | 7) {
            return None;
        }
        let count = u32_at(entry + 4)?;
        let at = if count <= 4 { entry + 8 } else { u32_at(entry + 8)? };
        let value = chunk.get(at..at.checked_add(count)?)?;
        let end = value.iter().rposition(|b| *b != 0).map_or(0, |last| last + 1);
        return Some(&value[..end]);
    }
    None
}

const BUCKETS: [u32; 8] = [160, 240, 320, 480, 640, 960, 1280, 1920];
const JPEG_QUALITY: u8 = 82;

pub struct Images {
    cache_dir: PathBuf,
    limiter: Semaphore,
    /// Per-item locks so concurrent requests don't generate the same artwork twice.
    generating: DashMap<i64, Arc<tokio::sync::Mutex<()>>>,
    /// Frame grabs that failed lately, by file and version: not run again
    /// on every request for the picture.
    failed_grabs: DashMap<(i64, String), Instant>,
}

/// How long a failed frame grab is not tried again.
const GRAB_RETRY: Duration = Duration::from_secs(60 * 60);

pub struct ImageBytes {
    pub bytes: Bytes,
    pub content_type: &'static str,
    pub etag: String,
}

impl Images {
    pub fn new(cache_dir: PathBuf) -> Self {
        let workers = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8);
        Self { cache_dir, limiter: Semaphore::new(workers), generating: DashMap::new(), failed_grabs: DashMap::new() }
    }

    /// Whether the frame grab of this file version failed within the hour.
    pub fn grab_failed_lately(&self, file_id: i64, fingerprint: &str) -> bool {
        self.failed_grabs.get(&(file_id, fingerprint.to_owned())).is_some_and(|at| at.elapsed() < GRAB_RETRY)
    }

    pub fn grab_failed(&self, file_id: i64, fingerprint: &str) {
        if self.failed_grabs.len() > 10_000 {
            self.failed_grabs.retain(|_, at| at.elapsed() < GRAB_RETRY);
        }
        self.failed_grabs.insert((file_id, fingerprint.to_owned()), Instant::now());
    }

    pub fn generation_lock(&self, item_id: i64) -> Arc<tokio::sync::Mutex<()>> {
        self.generating.entry(item_id).or_default().clone()
    }

    pub fn release_generation_lock(&self, item_id: i64) {
        self.generating.remove_if(&item_id, |_, lock| Arc::strong_count(lock) <= 1);
    }

    /// Serve `source`, resized to the bucket at or above `width` when smaller
    /// than the original. Read from the file opened and checked
    /// ([`crate::library::walk::open_of_its_kind`]), not by its name again:
    /// a library's `poster.jpg` swapped for a link meanwhile hands out no
    /// other file.
    pub async fn load(&self, source: &Path, width: Option<u32>) -> Result<ImageBytes, AppError> {
        let named = source.to_path_buf();
        let (file, meta) = tokio::task::spawn_blocking(move || crate::library::walk::open_of_its_kind(&named))
            .await
            .map_err(|e| AppError::Internal(e.into()))?
            .ok_or_else(|| AppError::not_found("image not found"))?;
        if meta.len() > MAX_PICTURE_BYTES {
            return Err(AppError::not_found("image not found"));
        }
        let mtime = meta.modified().ok().map(crate::util::system_time_secs).unwrap_or(0);
        let bucket = width.map(|w| *BUCKETS.iter().find(|b| **b >= w).unwrap_or(&BUCKETS[BUCKETS.len() - 1]));
        let mut hasher = Sha256::new();
        hasher.update(source.to_string_lossy().as_bytes());
        hasher.update(meta.len().to_le_bytes());
        hasher.update(mtime.to_le_bytes());
        hasher.update(bucket.unwrap_or(0).to_le_bytes());
        let key = hex::encode(&hasher.finalize()[..16]);
        let etag = format!("\"{key}\"");

        let Some(bucket) = bucket else {
            let bytes = crate::util::blocking(move || Ok(whole(file)?)).await.map_err(AppError::Internal)?;
            return Ok(ImageBytes { content_type: content_type_of(source, &bytes), bytes: bytes.into(), etag });
        };

        // A see-through picture (a channel's logo) stays see-through: PNG.
        let dir = self.cache_dir.join(&key[..2]);
        let kinds = [("jpg", "image/jpeg"), ("png", "image/png")];
        if let Some((bytes, content_type)) = cached(&dir, &key, &kinds).await {
            return Ok(ImageBytes { bytes: bytes.into(), content_type, etag });
        }
        let _permit = self.limiter.acquire().await.map_err(|e| AppError::Internal(e.into()))?;
        // Made by another request while this one waited.
        if let Some((bytes, content_type)) = cached(&dir, &key, &kinds).await {
            return Ok(ImageBytes { bytes: bytes.into(), content_type, etag });
        }
        let out = dir.join(&key);
        let (bytes, made) =
            crate::util::blocking(move || resized_or_whole(file, bucket, &out)).await.map_err(AppError::Internal)?;
        // Already small enough (or not decodable): the original.
        let content_type = made.unwrap_or_else(|| content_type_of(source, &bytes));
        Ok(ImageBytes { bytes: bytes.into(), content_type, etag })
    }

    /// A title logo, as [`Self::load`] serves a picture, made to show on a
    /// screen of tone `on` ([`toned`]). Always made here (an unchanged one
    /// too, at its own size without `width`), and cached by its tone.
    pub async fn load_toned(&self, source: &Path, width: Option<u32>, on: On) -> Result<ImageBytes, AppError> {
        let named = source.to_path_buf();
        let (file, meta) = tokio::task::spawn_blocking(move || crate::library::walk::open_of_its_kind(&named))
            .await
            .map_err(|e| AppError::Internal(e.into()))?
            .ok_or_else(|| AppError::not_found("image not found"))?;
        if meta.len() > MAX_PICTURE_BYTES {
            return Err(AppError::not_found("image not found"));
        }
        let mtime = meta.modified().ok().map(crate::util::system_time_secs).unwrap_or(0);
        let bucket = width.map(|w| *BUCKETS.iter().find(|b| **b >= w).unwrap_or(&BUCKETS[BUCKETS.len() - 1]));
        let mut hasher = Sha256::new();
        hasher.update(source.to_string_lossy().as_bytes());
        hasher.update(meta.len().to_le_bytes());
        hasher.update(mtime.to_le_bytes());
        hasher.update(bucket.unwrap_or(0).to_le_bytes());
        hasher.update(match on {
            On::Dark => b"on dark",
            On::Light => b"on lite",
        });
        let key = hex::encode(&hasher.finalize()[..16]);
        let etag = format!("\"{key}\"");
        let dir = self.cache_dir.join(&key[..2]);
        let kinds = [("png", "image/png"), ("jpg", "image/jpeg")];
        if let Some((bytes, content_type)) = cached(&dir, &key, &kinds).await {
            return Ok(ImageBytes { bytes: bytes.into(), content_type, etag });
        }
        let _permit = self.limiter.acquire().await.map_err(|e| AppError::Internal(e.into()))?;
        // Made by another request while this one waited.
        if let Some((bytes, content_type)) = cached(&dir, &key, &kinds).await {
            return Ok(ImageBytes { bytes: bytes.into(), content_type, etag });
        }
        let out = dir.join(&key);
        match crate::util::blocking(move || toned_to_file(file, bucket, on, &out)).await.map_err(AppError::Internal)? {
            Some((bytes, content_type)) => Ok(ImageBytes { bytes: bytes.into(), content_type, etag }),
            // Not a picture that decodes: none.
            None => Err(AppError::not_found("image not found")),
        }
    }
}

/// The picture cached as `key` in `dir`, of the first of `kinds` (extension,
/// content type) there is.
async fn cached(dir: &Path, key: &str, kinds: &[(&str, &'static str)]) -> Option<(Vec<u8>, &'static str)> {
    for (ext, content_type) in kinds {
        if let Ok(bytes) = tokio::fs::read(dir.join(format!("{key}.{ext}"))).await {
            return Some((bytes, content_type));
        }
    }
    None
}

/// Keeps `bytes` as `out` with extension `ext`, written to a file of its own
/// first: two requests making the same picture at once each rename a whole
/// one into place.
fn keep(out: &Path, ext: &str, bytes: &[u8]) -> std::io::Result<()> {
    let Some(dir) = out.parent() else { return Ok(()) };
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{}.tmp", uuid::Uuid::new_v4().simple()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, out.with_extension(ext)).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// A picture made to show on a screen of tone `on` ([`toned`]), resized to
/// `width` when wider, and kept beside `out` as [`resize_to_file`] does;
/// `None` when the file isn't a picture that decodes. One that can't be kept
/// is served all the same.
fn toned_to_file(
    mut file: std::fs::File,
    width: Option<u32>,
    on: On,
    out: &Path,
) -> anyhow::Result<Option<(Vec<u8>, &'static str)>> {
    file.seek(SeekFrom::Start(0))?;
    let reader = ImageReader::new(BufReader::new(&mut file)).with_guessed_format()?;
    let Ok(img) = limited(reader, MAX_DIMENSION, MAX_DECODE_BYTES) else { return Ok(None) };
    // Judged before it is resized: one answer for a logo, whatever its width.
    let lost = lost_on(&img, on);
    let img = match width {
        Some(width) if img.width() > width => {
            let height = (f64::from(img.height()) * f64::from(width) / f64::from(img.width())).round().max(1.0) as u32;
            img.resize_exact(width, height, image::imageops::FilterType::Triangle)
        }
        _ => img,
    };
    let img = if lost { DynamicImage::ImageRgba8(turned_around(&img)) } else { img };
    let mut buf = Vec::new();
    let (ext, content_type) = if see_through(&img) {
        img.to_rgba8().write_to(&mut Cursor::new(&mut buf), image::ImageFormat::Png)?;
        ("png", "image/png")
    } else {
        JpegEncoder::new_with_quality(&mut buf, JPEG_QUALITY).encode_image(&img.to_rgb8())?;
        ("jpg", "image/jpeg")
    };
    if let Err(err) = keep(out, ext, &buf) {
        tracing::warn!("caching a title logo failed: {err}");
    }
    Ok(Some((buf, content_type)))
}

/// The largest picture file read here (artwork is a few MB): a file of a
/// library named like a picture is read into memory whole only up to this.
const MAX_PICTURE_BYTES: u64 = 64 << 20;

/// The bytes of the picture at `path`, opened and checked as
/// [`Images::load`] opens it; `None` when it can't be read, or is larger than
/// a picture is.
pub fn read(path: &Path) -> Option<Vec<u8>> {
    let (file, meta) = crate::library::walk::open_of_its_kind(path)?;
    if meta.len() > MAX_PICTURE_BYTES {
        return None;
    }
    whole(file).ok()
}

/// All of `file`, from its start, up to [`MAX_PICTURE_BYTES`].
fn whole(mut file: std::fs::File) -> std::io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(0))?;
    let mut bytes = Vec::new();
    file.take(MAX_PICTURE_BYTES).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// `file` resized to `width` and kept beside `out` ([`resize_to_file`]), or
/// all of it as it is when it isn't wider or can't be decoded: its bytes,
/// and their type when they were made here.
fn resized_or_whole(
    mut file: std::fs::File,
    width: u32,
    out: &Path,
) -> anyhow::Result<(Vec<u8>, Option<&'static str>)> {
    if let Ok(Some((bytes, content_type))) = resize_to_file(&mut file, width, out) {
        return Ok((bytes, Some(content_type)));
    }
    Ok((whole(file)?, None))
}

/// Resize `file`, a picture, to `width` (keeping aspect ratio) and write it
/// beside `out` (its extension added): a JPEG, or a PNG when the picture is
/// see-through. Returns `None` when the picture is not wider than the target.
fn resize_to_file(file: &mut std::fs::File, width: u32, out: &Path) -> anyhow::Result<Option<(Vec<u8>, &'static str)>> {
    let (w, h) = ImageReader::new(BufReader::new(&mut *file)).with_guessed_format()?.into_dimensions()?;
    if w <= width {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(0))?;
    let img =
        limited(ImageReader::new(BufReader::new(&mut *file)).with_guessed_format()?, MAX_DIMENSION, MAX_DECODE_BYTES)?;
    let height = ((h as f64) * (width as f64) / (w as f64)).round().max(1.0) as u32;
    let resized = img.resize_exact(width, height, image::imageops::FilterType::Triangle);
    let mut buf = Vec::with_capacity((width * height / 4) as usize);
    let (ext, content_type) = if see_through(&resized) {
        resized.to_rgba8().write_to(&mut Cursor::new(&mut buf), image::ImageFormat::Png)?;
        ("png", "image/png")
    } else {
        JpegEncoder::new_with_quality(&mut buf, JPEG_QUALITY).encode_image(&resized.to_rgb8())?;
        ("jpg", "image/jpeg")
    };
    keep(out, ext, &buf)?;
    Ok(Some((buf, content_type)))
}

/// The tone of the screen a logo is shown on: the app's theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum On {
    Dark,
    Light,
}

impl On {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            _ => None,
        }
    }
}

/// A logo that is lost on the screen it is shown on ([`lost_on`]) with its
/// lightness turned around; `None` for any other, which already shows.
pub fn toned(img: &DynamicImage, on: On) -> Option<image::RgbaImage> {
    lost_on(img, on).then(|| turned_around(img))
}

/// Whether a logo is drawn on nothing in the tone of the screen it is shown
/// on, and so is lost there: black lettering or a navy badge on a dark
/// screen, white lettering on a light one. Not a colorful one, nor one on a
/// background of its own.
fn lost_on(img: &DynamicImage, on: On) -> bool {
    if !img.color().has_alpha() {
        return false;
    }
    let sample = small_copy(&img.to_rgba8());
    let (mut clear, mut solid, mut lost) = (0usize, 0usize, 0usize);
    for p in sample.pixels() {
        match p[3] {
            0..32 => clear += 1,
            32..160 => {}
            _ => {
                solid += 1;
                let luma = 0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2]);
                // Dim with no bright channel (a strong red isn't dark on
                // black), or pale with no deep one (a strong yellow isn't
                // white on white).
                let like_the_screen = match on {
                    On::Dark => luma < 0.3 * 255.0 && p[0].max(p[1]).max(p[2]) < 140,
                    On::Light => luma > 0.8 * 255.0 && p[0].min(p[1]).min(p[2]) > 170,
                };
                if like_the_screen {
                    lost += 1;
                }
            }
        }
    }
    let total = sample.pixels().len();
    // A tenth of it see-through, and most of what shows in the screen's tone.
    clear * 10 >= total && solid > 0 && lost * 10 >= solid * 7
}

/// `rgba` averaged down to 64 by 64 at most, each color weighed by how solid
/// it is: the black that see-through pixels mostly hold doesn't dim the thin
/// strokes beside them, which `imageops::thumbnail` would let it do.
fn small_copy(rgba: &image::RgbaImage) -> image::RgbaImage {
    let (width, height) = rgba.dimensions();
    let (columns, rows) = (width.min(64), height.min(64));
    let cell = |at: u32, of: u32, cells: u32| (u64::from(at) * u64::from(cells) / u64::from(of)) as usize;
    // Red, green and blue times alpha, alpha, and how many pixels.
    let mut sums = vec![[0u64; 5]; columns as usize * rows as usize];
    for (x, y, p) in rgba.enumerate_pixels() {
        let sum = &mut sums[cell(y, height, rows) * columns as usize + cell(x, width, columns)];
        let alpha = u64::from(p[3]);
        for c in 0..3 {
            sum[c] += u64::from(p[c]) * alpha;
        }
        sum[3] += alpha;
        sum[4] += 1;
    }
    image::RgbaImage::from_fn(columns, rows, |x, y| {
        let [red, green, blue, alpha, pixels] = sums[(y * columns + x) as usize];
        let color = |sum: u64| sum.checked_div(alpha).unwrap_or(0) as u8;
        image::Rgba([color(red), color(green), color(blue), (alpha / pixels) as u8])
    })
}

/// A logo with its lightness turned around, black becoming white and navy
/// light blue, or white black, colors keeping their hue.
fn turned_around(img: &DynamicImage) -> image::RgbaImage {
    let mut rgba = img.to_rgba8();
    for p in rgba.pixels_mut() {
        // Hue and saturation kept: each channel moves by 255 − max − min
        // (HSL keeps its chroma).
        let (max, min) = (p[0].max(p[1]).max(p[2]), p[0].min(p[1]).min(p[2]));
        let shift = 255 - i16::from(max) - i16::from(min);
        for c in &mut p.0[..3] {
            *c = (i16::from(*c) + shift).clamp(0, 255) as u8;
        }
    }
    rgba
}

/// Whether any of a picture is see-through.
pub fn see_through(img: &DynamicImage) -> bool {
    img.color().has_alpha() && img.to_rgba8().pixels().any(|p| p[3] < 255)
}

pub fn content_type_of(path: &Path, bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        return "image/png";
    }
    if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return "image/webp";
    }
    if bytes.starts_with(&[0xFF, 0xD8]) {
        return "image/jpeg";
    }
    match path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).as_deref() {
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        _ => "image/jpeg",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn resizes_and_caches() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("poster.png");
        image::RgbImage::from_pixel(1000, 1500, image::Rgb([200, 100, 50])).save(&src).unwrap();
        let images = Images::new(dir.path().join("cache"));

        let small = images.load(&src, Some(300)).await.unwrap();
        assert_eq!(small.content_type, "image/jpeg");
        let decoded = image::load_from_memory(&small.bytes).unwrap();
        assert_eq!(decoded.width(), 320);
        assert_eq!(decoded.height(), 480);

        // Second call is served from the cache with the same ETag.
        let again = images.load(&src, Some(300)).await.unwrap();
        assert_eq!(again.etag, small.etag);

        // Wider than the source: original bytes.
        let original = images.load(&src, Some(1920)).await.unwrap();
        assert_eq!(original.content_type, "image/png");
    }

    #[tokio::test]
    async fn see_through_pictures_stay_see_through() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("logo.png");
        let mut logo = image::RgbaImage::from_pixel(800, 400, image::Rgba([0, 0, 0, 0]));
        for x in 200..600 {
            logo.put_pixel(x, 200, image::Rgba([10, 10, 10, 255]));
        }
        logo.save(&src).unwrap();
        let images = Images::new(dir.path().join("cache"));
        for _ in 0..2 {
            let small = images.load(&src, Some(240)).await.unwrap();
            assert_eq!(small.content_type, "image/png");
            let decoded = image::load_from_memory(&small.bytes).unwrap().to_rgba8();
            assert_eq!((decoded.width(), decoded[(0, 0)][3]), (240, 0), "no black box behind it");
        }
    }

    /// A logo of `color` lettering on nothing.
    fn lettering(color: [u8; 3], width: u32) -> image::RgbaImage {
        let mut logo = image::RgbaImage::from_pixel(width, width / 4, image::Rgba([0, 0, 0, 0]));
        for x in width / 4..width * 3 / 4 {
            for y in width / 16..width * 3 / 16 {
                logo.put_pixel(x, y, image::Rgba([color[0], color[1], color[2], 255]));
            }
        }
        logo
    }

    fn middle(bytes: &[u8]) -> image::Rgba<u8> {
        let img = image::load_from_memory(bytes).unwrap().to_rgba8();
        img[(img.width() / 2, img.height() / 2)]
    }

    #[tokio::test]
    async fn logos_show_on_either_screen_and_are_cached_by_it() {
        let dir = tempfile::tempdir().unwrap();
        let images = Images::new(dir.path().join("cache"));
        let black = dir.path().join("black.png");
        lettering([0, 0, 0], 400).save(&black).unwrap();
        let white = dir.path().join("white.png");
        lettering([250, 250, 250], 400).save(&white).unwrap();
        let red = dir.path().join("red.png");
        lettering([200, 30, 30], 400).save(&red).unwrap();

        for _ in 0..2 {
            // Black lettering turns white on a dark screen and stays black on a light one.
            let dark = images.load_toned(&black, Some(240), On::Dark).await.unwrap();
            assert_eq!(dark.content_type, "image/png");
            assert_eq!(middle(&dark.bytes), image::Rgba([255, 255, 255, 255]));
            let light = images.load_toned(&black, Some(240), On::Light).await.unwrap();
            assert_eq!(middle(&light.bytes), image::Rgba([0, 0, 0, 255]));
            assert_ne!(dark.etag, light.etag, "cached apart");
        }
        // White turns black on a light screen; a strong red is left as it is.
        let light = images.load_toned(&white, None, On::Light).await.unwrap();
        assert_eq!(middle(&light.bytes), image::Rgba([5, 5, 5, 255]));
        assert_eq!(image::load_from_memory(&light.bytes).unwrap().width(), 400, "its own size without a width");
        let red = images.load_toned(&red, Some(240), On::Light).await.unwrap();
        assert_eq!(middle(&red.bytes), image::Rgba([200, 30, 30, 255]));
        // A logo narrower than the width asked for is toned too.
        let small = images.load_toned(&black, Some(960), On::Dark).await.unwrap();
        assert_eq!(middle(&small.bytes), image::Rgba([255, 255, 255, 255]));
    }

    /// White lettering of thin strokes, `stroke` pixels wide every `every`,
    /// on nothing (transparent black, as PNGs mostly have it).
    fn strokes(width: u32, stroke: u32, every: u32) -> image::RgbaImage {
        image::RgbaImage::from_fn(width, width / 4, |x, y| {
            let drawn = x % every < stroke && y > width / 40 && y < width / 4 - width / 40;
            if drawn { image::Rgba([255, 255, 255, 255]) } else { image::Rgba([0, 0, 0, 0]) }
        })
    }

    #[tokio::test]
    async fn thin_white_lettering_shows_on_a_light_screen_at_every_size() {
        let dir = tempfile::tempdir().unwrap();
        let images = Images::new(dir.path().join("cache"));
        for (width, stroke, every) in [(1000, 13, 60), (1000, 14, 200), (2000, 27, 150)] {
            let path = dir.path().join(format!("{width}-{stroke}-{every}.png"));
            strokes(width, stroke, every).save(&path).unwrap();
            for asked in [None, Some(480), Some(240)] {
                let shown = images.load_toned(&path, asked, On::Light).await.unwrap();
                let shown = image::load_from_memory(&shown.bytes).unwrap().to_rgba8();
                let brightest = shown.pixels().filter(|p| p[3] > 200).map(|p| p[0]).max().unwrap();
                assert!(brightest < 80, "{stroke} of {every} px at {asked:?}: {brightest}");
            }
        }
    }

    #[test]
    fn colorful_or_backed_logos_keep_their_tone() {
        let lost = |color, on| lost_on(&DynamicImage::ImageRgba8(lettering(color, 200)), on);
        assert!(lost([0, 0, 128], On::Dark), "navy on dark");
        assert!(!lost([255, 220, 0], On::Light), "a strong yellow shows on white");
        assert!(!lost([20, 20, 20], On::Light), "dark on light already");
        let opaque = DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(200, 50, image::Rgba([255, 255, 255, 255])));
        assert!(!lost_on(&opaque, On::Light), "a background of its own");
    }

    fn jpeg(exif: Option<Vec<u8>>) -> Vec<u8> {
        use image::ImageEncoder;
        let mut out = Vec::new();
        let mut encoder = JpegEncoder::new_with_quality(&mut out, 80);
        if let Some(exif) = exif {
            encoder.set_exif_metadata(exif).unwrap();
        }
        encoder.encode_image(&image::RgbImage::from_pixel(8, 8, image::Rgb([1, 2, 3]))).unwrap();
        out
    }

    #[test]
    fn kometas_overlay_mark_is_read() {
        assert!(has_overlay_mark(&jpeg(Some(overlay_exif()))));
        assert!(!has_overlay_mark(&jpeg(None)));
        // Big-endian, as other writers make it, and another tag.
        let mut chunk = b"MM\0*\0\0\0\x08\0\x01\x04\xBC\0\x02\0\0\0\x04ovl\0\0\0\0\0".to_vec();
        assert_eq!(exif_text(&chunk, OVERLAY_TAG), Some(&b"ovl"[..]));
        chunk[11] = 0xBD;
        assert_eq!(exif_text(&chunk, OVERLAY_TAG), None);
        assert_eq!(exif_text(b"II*\0\xff\xff\xff\xff", OVERLAY_TAG), None, "a directory past the end");
    }
}
