//! The face models and ONNX Runtime, downloaded into `<data>/models/faces`
//! the first time a film is scanned: each from a fixed address, checked
//! against its size and SHA-256 before it is kept. ONNX Runtime comes from
//! Microsoft's own packages on NuGet; only its library is read out of them,
//! by range requests, so a 125 MB package costs the 8 MB of the file Pley
//! needs.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use futures::StreamExt;
use reqwest::header::{CONTENT_RANGE, RANGE};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

/// A file to download: where it comes from, its size and SHA-256, and,
/// when it is inside a zip archive (a NuGet package), its name there.
struct Download {
    file: &'static str,
    url: &'static str,
    size: u64,
    sha256: &'static str,
    entry: Option<&'static str>,
}

/// YuNet, the face detector (BSD-3-Clause), as libfacedetection.train exports it
/// with its input size open.
const DETECTOR: Download = Download {
    file: "yunet_n_dynamic.onnx",
    url: "https://raw.githubusercontent.com/ShiqiYu/libfacedetection.train/dca340aa082c71081a68d17db8e58b33a58a914b/onnx/yunet_n_dynamic.onnx",
    size: 322_906,
    sha256: "104ee26c71d5c270ce79a6b3dced91c91013260d29a6bf18f9296c5b8c4c2b12",
    entry: None,
};

/// SFace, the face recognizer (Apache-2.0), from OpenCV's model zoo.
const RECOGNIZER: Download = Download {
    file: "face_recognition_sface_2021dec.onnx",
    url: "https://media.githubusercontent.com/media/opencv/opencv_zoo/48b10fa505aeb51fbd127fc60a5c660040e823b7/models/face_recognition_sface/face_recognition_sface_2021dec.onnx",
    size: 38_696_353,
    sha256: "0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79",
    entry: None,
};

/// ONNX Runtime's version: the ort crate needs at least its API.
const RUNTIME_VERSION: &str = "1.24.4";

/// Windows: the DirectML build, which runs the models on any DirectX 12
/// graphics card. DirectML itself is Windows' own.
#[cfg(all(windows, target_arch = "x86_64"))]
const RUNTIME: Option<Download> = Some(Download {
    file: "onnxruntime.dll",
    url: "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime.directml/1.24.4/microsoft.ml.onnxruntime.directml.1.24.4.nupkg",
    size: 17_328_152,
    sha256: "e7eedec6a6f26dc39dc948276a75ef6d2bee3fff944d874ceed0bbd3b97bff40",
    entry: Some("runtimes/win-x64/native/onnxruntime.dll"),
});
#[cfg(all(windows, target_arch = "aarch64"))]
const RUNTIME: Option<Download> = Some(Download {
    file: "onnxruntime.dll",
    url: "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime.directml/1.24.4/microsoft.ml.onnxruntime.directml.1.24.4.nupkg",
    size: 17_546_784,
    sha256: "939fa0be435d253eadd9e394ee94ad6b6ac1878c83b64118bb4bda669eb0e28c",
    entry: Some("runtimes/win-arm64/native/onnxruntime.dll"),
});
/// Linux: the processor build (glibc; a static musl build can't load it).
#[cfg(all(target_os = "linux", target_env = "gnu", target_arch = "x86_64"))]
const RUNTIME: Option<Download> = Some(Download {
    file: "libonnxruntime.so",
    url: "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.24.4/microsoft.ml.onnxruntime.1.24.4.nupkg",
    size: 22_159_232,
    sha256: "d132535d051344ff5c64c9c200004150559049a81ed330eb4422c1962fb6b7e4",
    entry: Some("runtimes/linux-x64/native/libonnxruntime.so"),
});
#[cfg(all(target_os = "linux", target_env = "gnu", target_arch = "aarch64"))]
const RUNTIME: Option<Download> = Some(Download {
    file: "libonnxruntime.so",
    url: "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.24.4/microsoft.ml.onnxruntime.1.24.4.nupkg",
    size: 18_625_376,
    sha256: "52b2a0e75e79468404284fec38ad5ee1a7a996232274f5e1b84f3e793fb07554",
    entry: Some("runtimes/linux-arm64/native/libonnxruntime.so"),
});
/// Apple silicon: with Core ML, which runs the models on its graphics.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const RUNTIME: Option<Download> = Some(Download {
    file: "libonnxruntime.dylib",
    url: "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.24.4/microsoft.ml.onnxruntime.1.24.4.nupkg",
    size: 35_451_632,
    sha256: "0db33e160224e480c17932799d1dfaea59853b8e722b57bf61932c87e03586f0",
    entry: Some("runtimes/osx-arm64/native/libonnxruntime.dylib"),
});
/// Elsewhere (Intel Macs, musl builds) Microsoft publishes no build to load.
#[cfg(not(any(
    all(windows, any(target_arch = "x86_64", target_arch = "aarch64")),
    all(target_os = "linux", target_env = "gnu", any(target_arch = "x86_64", target_arch = "aarch64")),
    all(target_os = "macos", target_arch = "aarch64"),
)))]
const RUNTIME: Option<Download> = None;

/// The end of a zip archive read to find its directory: the end record and
/// the longest comment it can have.
const ZIP_TAIL: u64 = 22 + 65_535;
/// The largest directory of an archive read.
const ZIP_DIRECTORY_MAX: u64 = 4 << 20;

/// Where the downloaded files are.
pub struct Files {
    pub runtime: PathBuf,
    pub detector: PathBuf,
    pub recognizer: PathBuf,
}

/// Whether this build of Pley can scan faces: whether there is an ONNX
/// Runtime for it to download.
pub fn available() -> bool {
    RUNTIME.is_some()
}

/// The names of the models, kept with each film's scan.
pub fn names() -> String {
    format!("{} + {}", DETECTOR.file, RECOGNIZER.file)
}

/// The files, downloaded into `dir` where they aren't there yet.
pub async fn ensure(http: &reqwest::Client, dir: &Path) -> Result<Files> {
    let runtime = RUNTIME.as_ref().context("this build of Pley can't scan faces")?;
    let runtime_dir = dir.join(format!("onnxruntime-{RUNTIME_VERSION}"));
    Ok(Files {
        runtime: fetch(http, &runtime_dir, runtime).await?,
        detector: fetch(http, dir, &DETECTOR).await?,
        recognizer: fetch(http, dir, &RECOGNIZER).await?,
    })
}

/// The file in `dir`, downloaded unless it is there and whole.
async fn fetch(http: &reqwest::Client, dir: &Path, download: &Download) -> Result<PathBuf> {
    let path = dir.join(download.file);
    if whole(&path, download).await {
        return Ok(path);
    }
    tokio::fs::create_dir_all(dir).await?;
    tracing::info!("downloading {} for face scans", download.file);
    let part = dir.join(format!("{}.part", download.file));
    let fetched = async {
        match download.entry {
            Some(entry) => {
                let bytes = zip_entry(http, download.url, entry, download.size).await?;
                ensure!(hex::encode(Sha256::digest(&bytes)) == download.sha256, "{} isn't the file expected", entry);
                tokio::fs::write(&part, &bytes).await?;
            }
            None => stream_to(http, download, &part).await?,
        }
        tokio::fs::rename(&part, &path).await?;
        Ok(())
    }
    .await;
    if fetched.is_err() {
        let _ = tokio::fs::remove_file(&part).await;
    }
    fetched.with_context(|| format!("{} couldn't be downloaded", download.file))?;
    Ok(path)
}

/// Whether the file is there with the size and SHA-256 expected.
async fn whole(path: &Path, download: &Download) -> bool {
    match tokio::fs::metadata(path).await {
        Ok(meta) if meta.len() == download.size => {}
        _ => return false,
    }
    let (path, sha256) = (path.to_path_buf(), download.sha256);
    tokio::task::spawn_blocking(move || -> std::io::Result<bool> {
        let mut file = std::fs::File::open(path)?;
        let (mut hasher, mut buf) = (Sha256::new(), vec![0; 1 << 16]);
        loop {
            match file.read(&mut buf)? {
                0 => return Ok(hex::encode(hasher.finalize()) == sha256),
                n => hasher.update(&buf[..n]),
            }
        }
    })
    .await
    .is_ok_and(|r| r.unwrap_or(false))
}

/// A whole file, written to `part` as it comes and checked as it is.
async fn stream_to(http: &reqwest::Client, download: &Download, part: &Path) -> Result<()> {
    let resp = http.get(download.url).send().await?.error_for_status()?;
    let mut out = tokio::fs::File::create(part).await?;
    let mut hasher = Sha256::new();
    let mut got = 0u64;
    let mut body = resp.bytes_stream();
    while let Some(chunk) = body.next().await {
        let chunk = chunk?;
        got += chunk.len() as u64;
        ensure!(got <= download.size, "more than the {} bytes expected", download.size);
        hasher.update(&chunk);
        out.write_all(&chunk).await?;
    }
    out.flush().await?;
    ensure!(got == download.size, "{got} bytes, not the {} expected", download.size);
    ensure!(hex::encode(hasher.finalize()) == download.sha256, "not the file expected");
    Ok(())
}

/// One file out of the zip archive at `url`, read with range requests: the
/// archive's end, its directory, the file's header and its data.
async fn zip_entry(http: &reqwest::Client, url: &str, name: &str, size: u64) -> Result<Vec<u8>> {
    let (tail, total) = range(http, url, &format!("bytes=-{ZIP_TAIL}"), ZIP_TAIL).await?;
    let tail_start = total.checked_sub(tail.len() as u64).context("a broken archive")?;
    let end = find_end(&tail).context("not a zip archive")?;
    let (count, dir_size, dir_offset) =
        (u16_at(&tail, end + 10) as usize, u64::from(u32_at(&tail, end + 12)), u64::from(u32_at(&tail, end + 16)));
    ensure!(dir_size > 0, "an empty archive");
    ensure!(dir_size <= ZIP_DIRECTORY_MAX && dir_offset + dir_size <= total, "an archive this big isn't read");
    let directory = if dir_offset >= tail_start {
        let from = (dir_offset - tail_start) as usize;
        tail.get(from..from + dir_size as usize).context("a broken archive")?.to_vec()
    } else {
        range(http, url, &format!("bytes={dir_offset}-{}", dir_offset + dir_size - 1), dir_size).await?.0
    };
    let entry = find_entry(&directory, count, name)?.with_context(|| format!("no {name} in the archive"))?;
    ensure!(entry.size == size, "{name} is {} bytes, not the {size} expected", entry.size);
    let head = entry.offset;
    let (local, _) = range(http, url, &format!("bytes={head}-{}", head + 29), 30).await?;
    ensure!(local.len() == 30 && u32_at(&local, 0) == 0x0403_4b50, "a broken archive");
    let start = head + 30 + u64::from(u16_at(&local, 26)) + u64::from(u16_at(&local, 28));
    ensure!(entry.compressed > 0 && start + entry.compressed <= total, "a broken archive");
    let (data, _) =
        range(http, url, &format!("bytes={start}-{}", start + entry.compressed - 1), entry.compressed).await?;
    let bytes = match entry.method {
        0 => data,
        8 => {
            let mut out = Vec::with_capacity(size as usize);
            flate2::read::DeflateDecoder::new(data.as_slice()).take(size + 1).read_to_end(&mut out)?;
            out
        }
        method => bail!("{name} is compressed in a way Pley doesn't read ({method})"),
    };
    ensure!(bytes.len() as u64 == size, "{name} came out {} bytes, not {size}", bytes.len());
    Ok(bytes)
}

/// The bytes of a range of `url`, at most `max`, and the whole file's size.
async fn range(http: &reqwest::Client, url: &str, range: &str, max: u64) -> Result<(Vec<u8>, u64)> {
    let resp = http.get(url).header(RANGE, range).send().await?.error_for_status()?;
    ensure!(resp.status() == reqwest::StatusCode::PARTIAL_CONTENT, "the server doesn't send parts of files");
    let total = resp
        .headers()
        .get(CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit('/').next()?.parse::<u64>().ok())
        .context("no size in the answer")?;
    ensure!(resp.content_length().is_none_or(|n| n <= max), "a larger part than asked for");
    let mut out = Vec::new();
    let mut body = resp.bytes_stream();
    while let Some(chunk) = body.next().await {
        out.extend_from_slice(&chunk?);
        ensure!(out.len() as u64 <= max, "a larger part than asked for");
    }
    Ok((out, total))
}

/// Where a file is in an archive, from its directory.
#[derive(Debug, PartialEq)]
struct Entry {
    method: u16,
    compressed: u64,
    size: u64,
    offset: u64,
}

/// The end record's place in the archive's last bytes.
fn find_end(tail: &[u8]) -> Option<usize> {
    (0..tail.len().checked_sub(21)?).rev().find(|&i| tail[i..i + 4] == [0x50, 0x4b, 0x05, 0x06])
}

/// The file called `name` in an archive's directory of `count` files.
fn find_entry(directory: &[u8], count: usize, name: &str) -> Result<Option<Entry>> {
    let mut p = 0;
    for _ in 0..count {
        ensure!(p + 46 <= directory.len() && u32_at(directory, p) == 0x0201_4b50, "a broken archive directory");
        let (name_len, extra_len, comment_len) = (
            u16_at(directory, p + 28) as usize,
            u16_at(directory, p + 30) as usize,
            u16_at(directory, p + 32) as usize,
        );
        let this = directory.get(p + 46..p + 46 + name_len).context("a broken archive directory")?;
        if this == name.as_bytes() {
            let (compressed, size, offset) =
                (u32_at(directory, p + 20), u32_at(directory, p + 24), u32_at(directory, p + 42));
            // Larger files (ZIP64) keep their sizes elsewhere; no package Pley reads has them.
            ensure!([compressed, size, offset].iter().all(|&v| v != u32::MAX), "{name} is too big an entry");
            return Ok(Some(Entry {
                method: u16_at(directory, p + 10),
                compressed: compressed.into(),
                size: size.into(),
                offset: offset.into(),
            }));
        }
        p += 46 + name_len + extra_len + comment_len;
    }
    Ok(None)
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// The client downloads go through: patient, since the recognizer is 39 MB.
pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(concat!("pley/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        // Parts of files are counted in the bytes as stored.
        .no_gzip()
        .build()
        .expect("http client")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A zip archive holding `files` stored as they are, as `zip -0` makes it.
    fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
        let (mut out, mut directory) = (Vec::new(), Vec::new());
        for (name, data) in files {
            let offset = out.len() as u32;
            let mut head = vec![0x50, 0x4b, 0x03, 0x04];
            head.extend_from_slice(&[0; 22]);
            head.extend_from_slice(&(name.len() as u16).to_le_bytes());
            head.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&head);
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);
            let mut entry = vec![0x50, 0x4b, 0x01, 0x02];
            entry.extend_from_slice(&[0; 6]);
            entry.extend_from_slice(&0u16.to_le_bytes()); // stored
            entry.extend_from_slice(&[0; 8]);
            entry.extend_from_slice(&(data.len() as u32).to_le_bytes());
            entry.extend_from_slice(&(data.len() as u32).to_le_bytes());
            entry.extend_from_slice(&(name.len() as u16).to_le_bytes());
            entry.extend_from_slice(&[0; 12]);
            entry.extend_from_slice(&offset.to_le_bytes());
            entry.extend_from_slice(name.as_bytes());
            directory.extend_from_slice(&entry);
        }
        let dir_offset = out.len() as u32;
        out.extend_from_slice(&directory);
        out.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0]);
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(directory.len() as u32).to_le_bytes());
        out.extend_from_slice(&dir_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn finds_a_file_in_an_archive_directory() {
        let zip = archive(&[("a.txt", b"hello"), ("runtimes/lib.so", b"library")]);
        let end = find_end(&zip).unwrap();
        let (count, size, offset) = (u16_at(&zip, end + 10), u32_at(&zip, end + 12), u32_at(&zip, end + 16));
        let directory = &zip[offset as usize..(offset + size) as usize];
        let entry = find_entry(directory, count.into(), "runtimes/lib.so").unwrap().unwrap();
        assert_eq!(entry, Entry { method: 0, compressed: 7, size: 7, offset: 40 });
        assert_eq!(&zip[entry.offset as usize + 30 + 15..][..7], b"library");
        assert!(find_entry(directory, count.into(), "missing").unwrap().is_none());
    }

    #[test]
    fn a_broken_directory_is_an_error() {
        assert!(find_entry(&[0x50, 0x4b, 0x01, 0x02, 0, 0], 1, "a").is_err());
        assert!(find_end(b"PK").is_none());
    }

    #[test]
    fn every_supported_build_has_a_runtime() {
        if let Some(runtime) = RUNTIME {
            assert_eq!(runtime.sha256.len(), 64);
            assert!(runtime.url.contains(RUNTIME_VERSION));
        }
    }
}
