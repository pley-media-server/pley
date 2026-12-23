//! A server for the tests: files held in memory, answered as HTTP would, with its faults.
#![allow(dead_code)]

use std::collections::{HashMap, VecDeque};
use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pley_demux::{
    AudioTrack, Body, Demuxer, Error, Fetch, Kind, MediaInfo, Options, Result, SECOND, Sample, Ticks, Track, VideoTrack,
};

#[derive(Default)]
pub struct Server {
    files: Mutex<HashMap<String, Arc<[u8]>>>,
    /// Every request: address, first byte, length asked for.
    pub requests: Mutex<Vec<(String, u64, Option<u64>)>>,
    /// Bytes sent in all.
    pub sent: Arc<Mutex<u64>>,
    /// How many bytes each of the next answers gives before its connection breaks.
    pub breaks: Mutex<VecDeque<u64>>,
    /// Statuses the next requests of an address get instead of an answer.
    pub refusals: Mutex<HashMap<String, VecDeque<u16>>>,
    pub without_ranges: bool,
    /// Time waited, which no test waits for.
    pub waited: Mutex<Duration>,
    /// Called at every wait: a live playlist's time goes by.
    #[allow(clippy::type_complexity)]
    pub on_wait: Mutex<Option<Box<dyn FnMut(&Server, Duration) -> Result<()> + Send>>>,
}

pub fn media(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/media").join(name)
}

pub fn read(name: &str) -> Vec<u8> {
    std::fs::read(media(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

impl Server {
    pub fn new() -> Server {
        Server::default()
    }

    pub fn with(url: &str, data: Vec<u8>) -> Server {
        let server = Server::new();
        server.put(url, data);
        server
    }

    pub fn put(&self, url: &str, data: Vec<u8>) {
        self.files.lock().unwrap().insert(url.to_owned(), data.into());
    }

    pub fn remove(&self, url: &str) {
        self.files.lock().unwrap().remove(url);
    }

    pub fn request_count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
}

struct Answer {
    data: Arc<[u8]>,
    at: usize,
    end: usize,
    breaks: Option<u64>,
    sent: Arc<Mutex<u64>>,
}

impl Read for Answer {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let mut n = into.len().min(self.end - self.at).min(64 << 10);
        if let Some(left) = &mut self.breaks {
            if *left == 0 {
                return Err(io::Error::new(io::ErrorKind::ConnectionReset, "the connection broke"));
            }
            n = n.min(*left as usize);
            *left -= n as u64;
        }
        into[..n].copy_from_slice(&self.data[self.at..self.at + n]);
        self.at += n;
        *self.sent.lock().unwrap() += n as u64;
        Ok(n)
    }
}

impl Fetch for Server {
    fn get(&self, url: &str, from: u64, len: Option<u64>) -> Result<Body> {
        self.requests.lock().unwrap().push((url.to_owned(), from, len));
        if let Some(status) = self.refusals.lock().unwrap().get_mut(url).and_then(VecDeque::pop_front) {
            return Err(if status == 0 { Error::Network("no answer".into()) } else { Error::Status(status) });
        }
        let name = url.split('?').next().unwrap();
        let data = self.files.lock().unwrap().get(name).cloned().ok_or(Error::Status(404))?;
        let total = data.len();
        let from = if self.without_ranges { 0 } else { from as usize };
        if from > 0 && from >= total {
            return Err(Error::Status(416));
        }
        let end = match len {
            Some(len) if !self.without_ranges => total.min(from.saturating_add(len as usize)),
            _ => total,
        };
        let breaks = self.breaks.lock().unwrap().pop_front();
        let sent = self.sent.clone();
        Ok(Body {
            read: Box::new(Answer { data, at: from, end, breaks, sent }),
            from: from as u64,
            total: Some(total as u64),
            content_type: None,
            url: url.to_owned(),
        })
    }

    fn wait(&self, time: Duration) -> Result<()> {
        *self.waited.lock().unwrap() += time;
        let mut on_wait = self.on_wait.lock().unwrap().take();
        if let Some(on_wait) = &mut on_wait {
            on_wait(self, time)?;
        }
        let mut slot = self.on_wait.lock().unwrap();
        if slot.is_none() {
            *slot = on_wait;
        }
        Ok(())
    }
}

pub fn open_with(server: &Arc<Server>, url: &str, kind: Kind, options: Options) -> Result<Box<dyn Demuxer>> {
    pley_demux::open(server.clone(), url, kind, options)
}

pub fn play(name: &str) -> Box<dyn Demuxer> {
    let server = Arc::new(Server::with(name, read(name)));
    open_with(&server, name, Kind::File, Options::default()).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// A packet as ffprobe tells it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Packet {
    pub stream: usize,
    pub time: f64,
    pub size: usize,
    pub keyframe: bool,
}

/// What ffprobe says of a clip's packets, those of one stream in the order of the file.
pub fn packets(name: &str, stream: usize) -> Vec<Packet> {
    let text = String::from_utf8(read(&format!("{name}.txt"))).unwrap();
    let packets = text.lines().filter_map(|line| {
        let mut fields = line.split(',');
        Some(Packet {
            stream: fields.next()?.parse().ok()?,
            time: fields.next()?.parse().ok()?,
            size: fields.next()?.parse().ok()?,
            keyframe: fields.next()?.starts_with('K'),
        })
    });
    packets.filter(|p| p.stream == stream).collect()
}

pub fn ticks(seconds: f64) -> Ticks {
    (seconds * SECOND as f64).round() as Ticks
}

pub fn seconds(ticks: Ticks) -> f64 {
    ticks as f64 / SECOND as f64
}

/// Everything the chosen tracks hold, to the end.
pub fn all(demuxer: &mut dyn Demuxer) -> Vec<Sample> {
    let mut samples = Vec::new();
    while let Some(sample) = demuxer.next().unwrap() {
        samples.push(sample);
    }
    samples
}

pub fn of(samples: &[Sample], track: u32) -> Vec<&Sample> {
    samples.iter().filter(|s| s.track == track).collect()
}

pub fn videos(info: &MediaInfo) -> Vec<(u32, &VideoTrack)> {
    let videos = info.tracks.iter().filter_map(|(id, track)| match track {
        Track::Video(video) => Some((*id, video)),
        Track::Audio(_) => None,
    });
    videos.collect()
}

pub fn audios(info: &MediaInfo) -> Vec<(u32, &AudioTrack)> {
    let audios = info.tracks.iter().filter_map(|(id, track)| match track {
        Track::Audio(audio) => Some((*id, audio)),
        Track::Video(_) => None,
    });
    audios.collect()
}

/// Samples against the packets ffprobe found: as many, at the same times (to a millisecond, as
/// Matroska keeps them), of the same size. A keyframe may be larger by the track's header, and
/// every sample smaller by what its container puts before it (`less`).
pub fn same(what: &str, samples: &[&Sample], packets: &[Packet], header: usize, less: usize) {
    for (n, (sample, packet)) in samples.iter().zip(packets).enumerate() {
        let time = seconds(sample.pts);
        assert!((time - packet.time).abs() < 0.0011, "{what}, sample {n}: at {time}, not {}", packet.time);
        let (size, expected) = (sample.data.len(), packet.size - less);
        let with_header = sample.keyframe && size == expected + header;
        assert!(size == expected || with_header, "{what}, sample {n} at {time}: {size}, not {expected}");
        assert_eq!(sample.keyframe, packet.keyframe, "{what}, sample {n} at {time}");
    }
    assert_eq!(samples.len(), packets.len(), "{what}");
}

/// The last keyframe at or before a time.
pub fn keyframe_before(packets: &[Packet], time: f64) -> f64 {
    let keys = packets.iter().filter(|p| p.keyframe && p.time <= time + 0.000_501).map(|p| p.time);
    keys.fold(packets[0].time, f64::max)
}
