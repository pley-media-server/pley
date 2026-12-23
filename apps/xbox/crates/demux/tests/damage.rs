//! Files as damage, broken downloads and malice leave them: whatever is in them, reading ends, asks
//! for no more than the file, and takes no memory the file only claims to need.

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;

use common::dual::*;
use common::*;
use pley_demux::*;

/// Counts what each thread holds.
struct Counting;

thread_local! {
    static HELD: Cell<isize> = const { Cell::new(0) };
    static MOST: Cell<isize> = const { Cell::new(0) };
}

fn count(by: isize) {
    let _ = HELD.try_with(|held| {
        held.set(held.get() + by);
        let _ = MOST.try_with(|most| most.set(most.get().max(held.get())));
    });
}

// SAFETY: the system's allocator does it all; only sizes are counted.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size() as isize);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        count(-(layout.size() as isize));
        unsafe { System.dealloc(at, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// Numbers that look random and are the same every time (xorshift).
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, most: usize) -> usize {
        (self.next() >> 16) as usize % most.max(1)
    }

    /// A place in a file: as often as not where its headers are.
    fn place(&mut self, length: usize) -> usize {
        match self.below(4) {
            0 => self.below(length.min(800)),
            1 => self.below(length.min(6000)),
            2 => length - 1 - self.below(length.min(3000)),
            _ => self.below(length),
        }
    }
}

fn mangle(data: &mut Vec<u8>, dice: &mut Dice) {
    for _ in 0..1 + dice.below(4) {
        if data.len() < 16 {
            return;
        }
        let at = dice.place(data.len());
        let some = (1 + dice.below(400)).min(data.len() - at);
        match dice.below(9) {
            0 => data.truncate(at.max(16)),
            1 => data[at] ^= 1 << dice.below(8),
            2 => (0..20).for_each(|_| {
                let at = dice.place(data.len());
                data[at] = dice.next() as u8;
            }),
            3 => data[at..at + some].fill(0xFF),
            4 => data[at..at + some].fill(0),
            5 => drop(data.drain(at..at + some)),
            6 => {
                let again = data[at..at + some].to_vec();
                let to = dice.place(data.len());
                data.splice(to..to, again);
            }
            // Lengths and counts, as large as they get and next to nothing.
            7 => data[at..].iter_mut().take(4).for_each(|b| *b = 0xFF),
            _ => data[at..].iter_mut().take(4).zip([0, 0, 0, 1]).for_each(|(b, new)| *b = new),
        }
    }
}

/// Plays, jumps about and plays on, as long as there is anything.
fn exercise(server: &Arc<Server>, name: &str, kind: Kind, dice: &mut Dice) {
    let options = Options { start: [0, 0, ticks(1.5), ticks(1e9)][dice.below(4)], ..Options::default() };
    let Ok(mut demuxer) = open_with(server, name, kind, options) else { return };
    let ids: Vec<u32> = demuxer.info().tracks.iter().map(|(id, _)| *id).collect();
    for round in 0..4 {
        let mut failed = 0;
        for n in 0.. {
            assert!(n < 50_000, "it never ends");
            match demuxer.next() {
                Ok(None) => break,
                Ok(Some(_)) if round > 0 && n > 30 => break,
                Ok(Some(_)) => failed = 0,
                Err(_) if failed > 3 => break,
                Err(_) => failed += 1,
            }
            demuxer.changed();
        }
        if dice.below(3) == 0 && !ids.is_empty() {
            let id = ids[dice.below(ids.len())];
            demuxer.select(Some(ids[0]), Some(id));
        }
        let _ = demuxer.seek([ticks(0.9), 0, ticks(2.4), Ticks::MAX, -5][dice.below(5)]);
    }
}

fn rounds() -> u64 {
    std::env::var("PLEY_DAMAGE_ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(12)
}

fn check(name: &str, kind: Kind) {
    let folder = name.split_once('/').map(|(folder, _)| folder);
    let files: Vec<String> = match folder {
        Some(folder) => std::fs::read_dir(media(folder))
            .unwrap()
            .map(|file| format!("{folder}/{}", file.unwrap().file_name().to_str().unwrap()))
            .filter(|file| !file.ends_with(".txt"))
            .collect(),
        None => vec![name.to_owned()],
    };
    let only = std::env::var("PLEY_DAMAGE_SEED").ok().and_then(|n| n.parse().ok());
    for seed in only.map_or(1..=rounds(), |seed| seed..=seed) {
        let case = format!("{name}, {kind:?}, seed {seed}");
        let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ name.len() as u64);
        let server = Arc::new(Server::new());
        let mut length = 0;
        for file in &files {
            let mut data = read(file);
            if files.len() == 1 || dice.below(3) == 0 {
                mangle(&mut data, &mut dice);
            }
            length += data.len() as u64;
            server.put(file, data);
        }
        let _named = Named(case.clone());
        let before = HELD.get();
        MOST.set(before);
        exercise(&server, name, kind, &mut dice);
        let most = MOST.get() - before;
        assert!(most < 48 << 20, "{case}: {} MB held", most >> 20);
        let sent = *server.sent.lock().unwrap();
        if only.is_some() {
            println!("{case}: {sent} of {length}, {:?}", server.requests.lock().unwrap());
        }
        // Several jumps, each of which may look around; what is asked for comes in large pieces.
        assert!(sent < 400 * length + (1 << 20), "{case}: {sent} bytes read of {length}");
    }
}

/// Dolby Vision metadata that is wrong, and says of itself that it is right.
#[test]
fn metadata() {
    let sound = [false, true].map(dual_layer);
    for seed in 1..=rounds() {
        let _named = Named(format!("metadata, seed {seed}"));
        let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut pictures = sound[dice.below(2)].clone();
        for (_, units) in &mut pictures {
            let metadata = units.last_mut().unwrap();
            let body = metadata.len() - 5;
            for _ in 0..1 + dice.below(3) {
                let among = [12, 60, body - 3][dice.below(3)];
                let at = 3 + dice.below(among);
                match dice.below(3) {
                    0 => metadata[at] ^= 1 << dice.below(8),
                    1 => metadata[at] = 0,
                    _ => metadata[at] = dice.next() as u8,
                }
            }
            // As it is read: without the bytes that keep start codes out.
            let mut read = Vec::new();
            for byte in &metadata[2..body] {
                if !(*byte == 3 && read.ends_with(&[0, 0])) {
                    read.push(*byte);
                }
            }
            let sum = crc32(&read[1..]).to_be_bytes();
            metadata.splice(body..body + 4, sum);
        }
        let data = in_matroska(&pictures);
        let before = HELD.get();
        MOST.set(before);
        let samples =
            all(&mut *open_with(&Arc::new(Server::with("a", data)), "a", Kind::File, Options::default()).unwrap());
        assert_eq!(samples.len(), pictures.len());
        assert!(MOST.get() - before < 4 << 20, "{} KB held", (MOST.get() - before) >> 10);
    }
}

/// Says which case it was when one panics.
struct Named(String);

impl Drop for Named {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("it was {}", self.0);
        }
    }
}

#[test]
fn matroska() {
    for name in ["mkv-h264.mkv", "mkv-live.mkv", "mkv-front.mkv", "mkv-hdr10.mkv", "mkv-videos.mkv", "mkv-sounds.mka"] {
        check(name, Kind::File);
    }
}

#[test]
fn mp4() {
    for name in ["mp4-h264.mp4", "mp4-hdr10.mp4", "mp4-videos.mp4", "mp4-sounds.mp4", "mov-sounds.mov"] {
        check(name, Kind::File);
    }
}

#[test]
fn fragmented_mp4() {
    for name in ["fmp4-bare.mp4", "fmp4-mfra.mp4", "fmp4-sidx.mp4"] {
        check(name, Kind::File);
    }
}

#[test]
fn mpeg_ts() {
    for name in ["ts-h264.ts", "ts-hevc.ts", "ts-mpeg2.ts", "ts-sounds.ts", "ts-latm.ts", "bluray.m2ts"] {
        check(name, Kind::File);
        check(name, Kind::LiveTs);
    }
}

#[test]
fn hls() {
    for folder in ["hls-ts", "hls-fmp4"] {
        for name in std::fs::read_dir(media(folder)).unwrap() {
            let name = name.unwrap().file_name().into_string().unwrap();
            if name.ends_with(".m3u8") {
                check(&format!("{folder}/{name}"), Kind::Hls);
                check(&format!("{folder}/{name}"), Kind::LiveHls);
            }
        }
    }
}

#[test]
fn songs() {
    for name in ["song.mp3", "song-bare.mp3", "song-uneven.mp3", "song.aac", "song.flac", "song.wav"] {
        check(name, Kind::File);
    }
    for name in ["song.ogg", "song.opus", "song.oga"] {
        check(name, Kind::File);
    }
}
