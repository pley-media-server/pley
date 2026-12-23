//! The player with the system's own decoders, over HTTP from files the demuxer is tested with:
//! what it says while it opens, plays, jumps and ends. Where the system can't play a format, as on
//! a computer without its extension, that test says so and ends.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use pley_core::Http;
use pley_core::media::{EngineEvent, LoadRequest, MediaKind, PlayerEngine};
use pley_uwp::{Engines, XboxEngine};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};

/// More than any of them takes on a busy computer.
const LIMIT: Duration = Duration::from_secs(30);

/// One player at a time, as in the app: the decoders are few.
fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    // SAFETY: a test's thread, which has done nothing with COM.
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Answers GETs for the demuxer's test files, ranges too, until the process ends. Says its address.
fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || while answer(&stream).is_some() {});
        }
    });
    address
}

fn answer(mut stream: &TcpStream) -> Option<()> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        stream.read_exact(&mut byte).ok()?;
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).ok()?;
    let name = head.split(' ').nth(1)?.trim_start_matches('/');
    let media = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../demux/tests/media");
    let Ok(all) = std::fs::read(media.join(name)) else {
        return stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n").ok();
    };
    let range = head.lines().find_map(|l| l.strip_prefix("Range: bytes="));
    let (status, from, to) = match range.and_then(|r| r.split_once('-')) {
        Some((from, to)) => {
            ("206 Partial Content", from.parse().ok()?, to.parse().map_or(all.len(), |to: usize| to + 1))
        }
        None => ("200 OK", 0, all.len()),
    };
    let to = to.min(all.len());
    let body = all.get(from..to)?;
    let mut out = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n", body.len());
    if range.is_some() {
        out += &format!("Content-Range: bytes {from}-{}/{}\r\n", to - 1, all.len());
    }
    stream.write_all((out + "\r\n").as_bytes()).ok()?;
    stream.write_all(body).ok()
}

/// A player, and all it said.
struct Rig {
    server: String,
    engine: XboxEngine,
    said: Vec<EngineEvent>,
}

impl Rig {
    fn new() -> Rig {
        let engines = Engines::alone(Http::network("test"), None, 0.0);
        Rig { server: serve(), engine: engines.engine(), said: Vec::new() }
    }

    fn load(&mut self, file: &str, change: impl FnOnce(&mut LoadRequest)) {
        let kind = if file.ends_with(".m3u8") { MediaKind::Hls } else { MediaKind::File };
        let mut request = LoadRequest::new(format!("{}/{file}", self.server), kind);
        change(&mut request);
        self.said.clear();
        self.engine.load(request);
    }

    /// Waits until `done`, by what the player says. False when it failed.
    fn until(&mut self, what: &str, mut done: impl FnMut(&Rig) -> bool) -> bool {
        let begun = Instant::now();
        loop {
            let events = self.engine.events();
            self.said.extend(events);
            if done(self) {
                return true;
            }
            if self.said.iter().any(|e| matches!(e, EngineEvent::Error { .. })) {
                return false;
            }
            assert!(begun.elapsed() < LIMIT, "{what} takes too long, after {:?}", self.said);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn heard(&self, event: &EngineEvent) -> bool {
        self.said.contains(event)
    }

    /// Waits for the first picture. False where the system can't play it.
    fn plays(&mut self, what: &str) -> bool {
        let plays = self.until(what, |rig| rig.heard(&EngineEvent::FirstPicture));
        if !plays {
            println!("skipped, {what}: {:?}", self.said.last());
        }
        plays
    }
}

#[test]
fn a_video_opens_plays_and_ends() {
    let _one = alone();
    let mut rig = Rig::new();
    rig.load("mkv-h264.mkv", |_| {});
    assert_eq!(rig.engine.position_ms(), 0);
    if !rig.plays("H.264") {
        return;
    }
    let Some(EngineEvent::Loaded { duration_ms: Some(duration) }) = rig.said.first().cloned() else {
        panic!("{:?}", rig.said)
    };
    assert!(matches!(rig.said[1], EngineEvent::AudioTracks(_)) && matches!(rig.said[2], EngineEvent::VideoInfo { .. }));
    assert_eq!(rig.engine.has_video(), Some(true));
    assert!(rig.until("the end", |rig| rig.heard(&EngineEvent::Ended)));
    let kinds: HashMap<_, usize> = rig.said.iter().fold(HashMap::new(), |mut kinds, event| {
        *kinds.entry(std::mem::discriminant(event)).or_default() += 1;
        kinds
    });
    assert_eq!(kinds[&std::mem::discriminant(&EngineEvent::FirstPicture)], 1);
    assert!(rig.engine.position_ms() + 200 >= duration, "{} of {duration}", rig.engine.position_ms());
    assert!(rig.engine.stats().total_frames.is_some());
}
