// SPDX-License-Identifier: AGPL-3.0-only
//! Matroska and WebM, as mkvmerge and FFmpeg write them (RFC 9559): the
//! tracks, tags and chapters, the packets a file starts with, and those it
//! ends with.

pub(super) mod headers;

use std::collections::{HashMap, VecDeque};

use super::bits::Window;
use super::nal::{Colors, UNSPECIFIED, matrix_name, primaries_name, transfer_name};
use super::{
    Audio, ENOUGH_SOUND, ENOUGH_VIDEO, FIRST_PACKETS, MOST_READ, MOST_SAMPLES, MOST_SOUND, Pcm, SURELY_READ,
    SURELY_UNREAD, Shown, Sure, Tags, Unsure, Video, all_differ, milliseconds, once, reduce, rescale, seconds, text,
    truehd, written,
};
use crate::matroska::*;
use crate::plan::MAX_DURATION_MS;
use crate::probe::{RawChapter, RawFormat, RawOutput, RawStream};

/// Longest list of elements read at once (the tags, the chapters, the cues).
const MOST_LIST: u64 = 8 * 1024 * 1024;
/// Longest stretch at the file's end, from its last list on, that is looked
/// through where something follows the segment.
const MOST_TAIL: u64 = 1024 * 1024;
const MOST_TRACKS: usize = 100;
/// Most files attached to one (fonts, as a rule), chapters, and tags.
const MOST_ATTACHED: usize = 500;
const MOST_CHAPTERS: usize = 1000;
const MOST_TAGS: usize = 4000;
/// Longest list of tags or chapters.
const MOST_SAID: u64 = 1024 * 1024;
/// Longest packet, or file attached: FFmpeg gives up a longer one.
const MOST_DATA: u64 = 256 * 1024 * 1024;
/// Longest delay a sound starts with (ns).
const MOST_DELAY: u64 = 10_000_000_000;
/// Most elements looked at in a row without an answer.
const MOST_STEPS: usize = 1_000_000;

const CRC_32: u32 = 0xBF;
const VOID: u32 = 0xEC;
const CHAPTERS: u32 = 0x1043_A770;

/// Video of which no frame is shown before those it follows has this many
/// packets looked at for one that is.
const LOOKS_FOR_REORDER: u64 = 7;
/// Most packets of a sound that are looked at again after the last one.
const MOST_KEPT: usize = 1 << 18;
/// FFmpeg thins out an index longer than this.
const MOST_INDEXED: usize = 40_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Video,
    Audio,
    Subtitle,
}

/// What is read of a track's entry.
#[derive(Default)]
struct Entry {
    number: Option<u64>,
    uid: Option<u64>,
    kind: Option<u64>,
    codec: Option<String>,
    private: Option<Vec<u8>>,
    name: Option<String>,
    language: Option<String>,
    default: Option<u64>,
    forced: Option<u64>,
    /// In ns.
    lasts: Option<u64>,
    delay: Option<u64>,
    video: Option<Shown>,
    sound: Option<Sound>,
    encoding: Option<Encoding>,
    dovi: Option<[u8; 3]>,
}

/// How a track's packets are packed.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Encoding {
    /// Without the bytes that each of them starts with.
    Stripped(Vec<u8>),
    Compressed,
}

/// A track that FFmpeg makes a stream of.
struct Track {
    kind: Kind,
    number: u64,
    uid: u64,
    codec: &'static str,
    entry: Entry,
    /// How long a packet lasts and how much earlier it is, in ticks.
    lasts: u64,
    delay: i64,
    /// What its packets start with that isn't in the file.
    stripped: Vec<u8>,
    video: Option<Video>,
    audio: Option<Audio>,
    /// The first frame of HE-AAC ([`super::Reader::unheard`]).
    unheard: Option<Vec<u8>>,
    /// How long a packet lasts where the file doesn't say, once known.
    unsaid: u64,
    tags: Tags,
}

/// A packet: where it is in the file, and when it is shown (ticks).
#[derive(Clone, Copy, Debug)]
struct Packet {
    /// The track's place among the streams.
    stream: usize,
    time: i64,
    /// When the first packet in its block is.
    block: i64,
    lasts: u64,
    key: bool,
    at: u64,
    size: u64,
    cluster: u64,
}

/// A key frame that the cues list, and where its cluster is.
#[derive(Clone, Copy)]
struct Cue {
    /// The track's number.
    track: u64,
    time: i64,
    cluster: u64,
}

/// Where a walk through the clusters is.
struct Walk {
    at: u64,
    /// Where the last list, cluster or block was.
    last: u64,
    cluster: Option<Cluster>,
    ready: VecDeque<Packet>,
    steps: usize,
}

#[derive(Clone, Copy)]
struct Cluster {
    at: u64,
    end: u64,
    time: Option<u64>,
}

pub struct Mkv {
    window: Window,
    /// The segment's first byte, and its end.
    start: u64,
    end: u64,
    /// How long a tick is, in seconds.
    tick: (u64, u64),
    duration: f64,
    scale: u64,
    clusters: u64,
    tracks: Vec<Track>,
    /// Blocks of these tracks are no stream's.
    unused: Vec<u64>,
    /// Which of the files attached to it are pictures, each a stream with one
    /// packet.
    pictures: Vec<usize>,
    /// The key frames its cues list: none where FFmpeg takes no notice of
    /// them.
    cues: Vec<Cue>,
    /// The first packets of its video, and the first track's key frames seen
    /// with them.
    first: Vec<(u64, u64)>,
    keys: Vec<i64>,
    /// When the file starts (µs).
    begins: i64,
}

impl Walk {
    fn from(at: u64) -> Self {
        Self { at, last: at, cluster: None, ready: VecDeque::new(), steps: 0 }
    }
}

impl Mkv {
    /// Reads the headers of the file in `window`.
    pub fn open(mut window: Window) -> Sure<Self> {
        let (id, at, size) = head(&mut window, 0)?;
        if id != EBML || size > 1024 {
            return Err(Unsure("not a Matroska file"));
        }
        let header = body(&mut window, at, size)?;
        let mut kind = None;
        for element in Elements::of(&header) {
            match element? {
                (0x4282, value) => once(&mut kind, text(value)?)?,
                // What reads it needs to know, and how long its elements'
                // ids and sizes are at most.
                (0x42F7, value) if uint(value)? == 1 => {}
                (0x42F2, value) if uint(value)? == 4 => {}
                (0x42F3, value) if uint(value)? == 8 => {}
                (0x4285, value) if (1..=2).contains(&uint(value)?) => {}
                (0x4286 | 0x4287, value) => passed(value)?,
                _ => return Err(Unsure("an unusual EBML header")),
            }
        }
        if !matches!(kind.as_deref(), Some("matroska" | "webm")) {
            return Err(Unsure("an unusual kind of EBML"));
        }
        let (id, start, size) = head(&mut window, at + size)?;
        let end = start.checked_add(size).filter(|end| id == SEGMENT && *end <= window.len());
        let end = end.ok_or(Unsure("a segment that isn't whole"))?;
        filled(&mut window, end)?;
        let mut file = Self {
            window,
            start,
            end,
            tick: (1, 1000),
            duration: 0.0,
            scale: 1_000_000,
            clusters: 0,
            tracks: Vec::new(),
            unused: Vec::new(),
            pictures: Vec::new(),
            cues: Vec::new(),
            first: Vec::new(),
            keys: Vec::new(),
            begins: 0,
        };
        file.clusters = end;
        Ok(file)
    }

    /// Reads all that ffprobe says of its streams, its format and its
    /// chapters.
    pub fn streams(&mut self) -> Sure<RawOutput> {
        let found = self.top_level()?;
        let mut tags = Tags::default();
        let mut info = Info::default();
        let mut entries = Vec::new();
        let mut chapters = Vec::new();
        let mut tagged = Vec::new();
        let mut cues = (Vec::new(), 0);
        for (id, at, size) in found {
            if id == ATTACHMENTS {
                self.attachments(at, size)?;
                continue;
            }
            if size > MOST_SAID && matches!(id, TAGS | CHAPTERS) {
                return Err(Unsure("a long list"));
            }
            let list = body(&mut self.window, at, size)?;
            match id {
                INFO => info = Info::read(&list)?,
                TRACKS => {
                    for element in Elements::of(&list) {
                        match element? {
                            (TRACK_ENTRY, entry) if entries.len() < MOST_TRACKS => entries.push(Entry::read(entry)?),
                            _ => return Err(Unsure("more than tracks among them")),
                        }
                    }
                }
                CHAPTERS => chapters = read_chapters(&list)?,
                TAGS => read_tags(&list, &mut tagged)?,
                CUES => cues = self.read_cues(&list)?,
                _ => {}
            }
        }
        self.scale = info.scale.unwrap_or(1_000_000);
        if !(1..=u64::from(u32::MAX)).contains(&self.scale) {
            return Err(Unsure("an unusual time scale"));
        }
        self.tick = reduce(self.scale, 1_000_000_000, i32::MAX as u64);
        // (FFmpeg takes no notice of a single one, nor of times that look
        // like they are in ns.)
        let (cues, second) = cues;
        self.cues = if second as f64 > 1e14 / self.scale as f64 { Vec::new() } else { cues };
        self.duration = info.duration.ok_or(Unsure("no duration"))?;
        // In µs, without the rest.
        let duration = self.duration * self.scale as f64 * 1000.0 / 1_000_000.0;
        if !(1.0..1e15).contains(&duration) {
            return Err(Unsure("an unusual duration"));
        }
        let duration = duration as i64;
        tags.set("title", info.title);
        tags.set("encoder", info.muxer);
        if let Some(date) = info.date {
            tags.set("creation_time", Some(date));
        }
        self.add_tracks(entries)?;
        let uids: Vec<u64> = self.tracks.iter().map(|t| t.uid).collect();
        // (A tag may take away what is said elsewhere, a track's name say.)
        for tag in &tagged {
            match tag.of {
                Of::Attachment => {}
                Of::Chapter(uid) => {
                    for chapter in chapters.iter_mut().filter(|c: &&mut Chapter| c.uid == uid) {
                        tag.add_to(&mut chapter.tags, None)?;
                    }
                }
                Of::Track(uid) => {
                    for (track, _) in self.tracks.iter_mut().zip(&uids).filter(|(_, its)| **its == uid) {
                        tag.add_to(&mut track.tags, None)?;
                    }
                }
                Of::File => tag.add_to(&mut tags, tag.level.as_deref())?,
            }
        }
        self.first_packets()?;
        let mut streams = Vec::new();
        for (index, track) in self.tracks.iter().enumerate() {
            streams.push(track.stream(index)?);
        }
        for picture in &self.pictures {
            streams.push(RawStream {
                index: (self.tracks.len() + picture) as i64,
                codec_type: Some("video".into()),
                codec_name: Some("mjpeg".into()),
                ..Default::default()
            });
        }
        let bit_rate = (self.window.len() as f64 * 8.0 * 1_000_000.0 / duration as f64) as i64;
        Ok(RawOutput {
            frames: Vec::new(),
            streams,
            format: Some(RawFormat {
                format_name: Some("matroska,webm".into()),
                duration: Some(seconds(duration, (1, 1_000_000))),
                start_time: Some(seconds(self.begins, (1, 1_000_000))),
                bit_rate: (bit_rate > 0).then(|| bit_rate.to_string()),
                size: Some(self.window.len().to_string()),
                tags: tags.into_map(),
            }),
            chapters: shown_chapters(chapters, duration + self.begins)?,
            packets: Vec::new(),
        })
    }

    /// The elements that say what is in the file, where they are, in the
    /// order FFmpeg comes to them: those before the first cluster, and then
    /// those that the seek head names after it.
    fn top_level(&mut self) -> Sure<Vec<(u32, u64, u64)>> {
        let mut found: Vec<(u32, u64, u64)> = Vec::new();
        let mut at = self.start;
        while at < self.end {
            let (id, data, size) = self.head_within(at, self.end)?;
            match id {
                CLUSTER => break,
                VOID | CRC_32 => {}
                SEEK_HEAD | INFO | TRACKS | TAGS | CHAPTERS | ATTACHMENTS | CUES => found.push((id, at, data + size)),
                _ => return Err(Unsure("an element that isn't known")),
            }
            if found.len() > 32 {
                return Err(Unsure("too many lists"));
            }
            at = data + size;
        }
        self.clusters = at;
        let mut read = 0;
        while let Some(&(id, at, end)) = found.get(read) {
            read += 1;
            if id != SEEK_HEAD {
                continue;
            }
            let (_, data, _) = self.head_within(at, end)?;
            let list = body(&mut self.window, data, end - data)?;
            for (named, place) in seek_entries(&list)? {
                let place = self.start.checked_add(place).filter(|at| *at < self.end);
                let place = place.ok_or(Unsure("a seek head that points past the file"))?;
                match named {
                    CLUSTER => continue,
                    SEEK_HEAD | INFO | TRACKS | TAGS | CHAPTERS | ATTACHMENTS | CUES => {}
                    _ => return Err(Unsure("a seek head that names something else")),
                }
                if found.iter().any(|(_, at, _)| *at == place) {
                    continue;
                }
                let (id, data, size) = self.head_within(place, self.end)?;
                if id != named || place < self.clusters || found.len() > 32 {
                    return Err(Unsure("a seek head that points elsewhere"));
                }
                found.push((id, place, data + size));
            }
        }
        // FFmpeg reads the first of each, and every list of tags.
        for id in [INFO, TRACKS, CHAPTERS, ATTACHMENTS, CUES] {
            let count = found.iter().filter(|(its, ..)| *its == id).count();
            if count > 1 || (count == 0 && matches!(id, INFO | TRACKS)) {
                return Err(Unsure("a list that isn't there once"));
            }
        }
        found.retain(|(id, ..)| *id != SEEK_HEAD);
        let mut lists = Vec::new();
        for (id, at, end) in found {
            let (_, data, _) = self.head_within(at, end)?;
            lists.push((id, data, end - data));
        }
        Ok(lists)
    }

    /// The id, the data and the size of the element at `at`, which ends
    /// before `end`.
    fn head_within(&mut self, at: u64, end: u64) -> Sure<(u32, u64, u64)> {
        let (id, data, size) = head(&mut self.window, at)?;
        if data.checked_add(size).is_none_or(|its| its > end) {
            return Err(Unsure("an element that goes past what it is in"));
        }
        Ok((id, data, size))
    }

    /// Counts the pictures attached to the file, without reading them.
    fn attachments(&mut self, mut at: u64, size: u64) -> Sure<()> {
        let end = at + size;
        let mut count = 0;
        while at < end {
            let (id, data, size) = self.head_within(at, end)?;
            at = data + size;
            match id {
                VOID | CRC_32 => continue,
                ATTACHED_FILE => {}
                _ => return Err(Unsure("more than files among the attachments")),
            }
            let (mut name, mut kind, mut there) = (None, None, None);
            let mut inner = data;
            while inner < at {
                let (id, data, size) = self.head_within(inner, at)?;
                inner = data + size;
                match id {
                    FILE_NAME => once(&mut name, size)?,
                    FILE_MIME_TYPE => once(&mut kind, text(&body(&mut self.window, data, size)?)?)?,
                    FILE_DATA if size <= MOST_DATA => once(&mut there, size > 0)?,
                    // Its id and its description.
                    0x46AE => number_of(size)?,
                    0x467E | VOID | CRC_32 => {}
                    _ => return Err(Unsure("an attachment's element that isn't known")),
                }
            }
            let (Some(_), Some(kind), Some(true)) = (name, kind, there) else {
                return Err(Unsure("an attachment that isn't whole"));
            };
            let pictures = ["image/gif", "image/jpeg", "image/png", "image/tiff"];
            if pictures.iter().any(|picture| kind.starts_with(picture)) {
                self.pictures.push(count);
            }
            count += 1;
            if count > MOST_ATTACHED {
                return Err(Unsure("too many files attached"));
            }
        }
        Ok(())
    }

    /// Makes the tracks FFmpeg makes of their entries.
    fn add_tracks(&mut self, entries: Vec<Entry>) -> Sure<()> {
        if !all_differ(entries.iter().filter_map(|e| e.number)) {
            return Err(Unsure("two tracks with the same number"));
        }
        for entry in entries {
            let number = entry.number.ok_or(Unsure("a track without a number"))?;
            let kind = match entry.kind {
                Some(1) => Kind::Video,
                Some(2) => Kind::Audio,
                Some(0x11) => Kind::Subtitle,
                // Buttons, logos and the like.
                Some(3 | 0x10 | 0x12 | 0x20) => {
                    self.unused.push(number);
                    continue;
                }
                _ => return Err(Unsure("a kind of track that isn't known")),
            };
            let track = Track::new(kind, number, entry, self.tick)?;
            self.tracks.push(track);
        }
        // (A tag of such an id is each one's, however many there are.)
        if !all_differ(self.tracks.iter().map(|t| t.uid).filter(|uid| *uid > 0)) {
            return Err(Unsure("two tracks with the same id"));
        }
        if self.tracks.iter().filter(|t| t.kind == Kind::Video).count() > 1 {
            return Err(Unsure("more than one video"));
        }
        if !self.tracks.iter().any(|t| t.kind != Kind::Subtitle) {
            return Err(Unsure("neither video nor sound"));
        }
        Ok(())
    }

    /// Goes through the packets FFmpeg reads to know the tracks, and maybe
    /// past them: each of what is known of a track from its packets is only
    /// known where it makes no difference how far FFmpeg reads.
    fn first_packets(&mut self) -> Sure<()> {
        let mut walk = Walk::from(self.clusters);
        let mut seen = vec![0usize; self.tracks.len()];
        let mut starts: Vec<Option<i64>> = vec![None; self.tracks.len()];
        let needs: Vec<usize> = self.tracks.iter().map(Track::needs).collect::<Sure<_>>()?;
        // It waits for a picture of these subtitles, which may not come.
        let waits = !self.pictures.is_empty() || self.tracks.iter().any(|t| t.codec == "hdmv_pgs_subtitle");
        let (mut bytes, mut latest, mut surely) = (0, 0, 0);
        let mut began = None;
        // How long each track's packets last, as they say, in ticks.
        let mut lasted = vec![0u64; self.tracks.len()];
        while let Some(packet) = self.next(&mut walk)? {
            let ms = |ticks: i64| rescale(ticks, 1000 * self.tick.0, self.tick.1);
            let track = &mut self.tracks[packet.stream];
            let nth = seen[packet.stream];
            seen[packet.stream] += 1;
            // FFmpeg counts a track's time by how long its packets say they
            // last, which may be another than what they span.
            let start = *starts[packet.stream].get_or_insert(packet.time);
            let (its, all) = (ms(packet.time - start)?, ms(packet.time - *began.get_or_insert(packet.time))?);
            latest = latest.max(all).max(ms(lasted[packet.stream] as i64)?);
            // (Pictures by the rate that the container says too.)
            if let (Kind::Video, Some(each)) = (track.kind, track.entry.lasts) {
                latest = latest.max(i64::try_from(each / 1_000_000).unwrap_or(i64::MAX).saturating_mul(nth as i64 + 1));
            }
            if track.kind == Kind::Subtitle {
                bytes += packet.size;
                continue;
            }
            if nth < needs[packet.stream] && (bytes >= SURELY_READ.0 || latest >= SURELY_READ.1) {
                return Err(Unsure("a track that starts late"));
            }
            let place = (packet.at, packet.size);
            match track.kind {
                Kind::Video => {
                    if packet.key {
                        self.keys.push(packet.time);
                    }
                    if self.first.len() < FIRST_PACKETS {
                        self.first.push(place);
                    }
                    let video = track.video.as_ref().ok_or(Unsure("no video"))?;
                    let picture = video.picture(&mut self.window, place)?;
                    if nth == 0 && !(packet.key && picture.key) {
                        return Err(Unsure("a video that doesn't start with a key frame"));
                    }
                    if picture.both_ways && video.reorder()? == 0 {
                        return Err(Unsure("frames shown in an order that isn't said"));
                    }
                }
                _ => track.hear(&mut self.window, place, nth == 0)?,
            }
            let unsaid = track.audio.as_ref().map(|audio| audio.ticks(self.tick));
            lasted[packet.stream] += if packet.lasts > 0 { packet.lasts } else { unsaid.unwrap_or(0) };
            surely = surely.max(match lasted[packet.stream] {
                0 => its,
                lasted => its.min(ms(lasted as i64)?),
            });
            bytes += packet.size;
            let enough = self.tracks.iter().zip(&seen).all(|(track, seen)| match track.kind {
                Kind::Video => *seen >= ENOUGH_VIDEO,
                Kind::Audio => *seen >= ENOUGH_SOUND,
                Kind::Subtitle => true,
            });
            if (enough && !waits) || bytes > SURELY_UNREAD.0 || surely > SURELY_UNREAD.1 {
                break;
            }
        }
        if self.tracks.iter().zip(seen.iter().zip(&needs)).any(|(t, (n, need))| t.kind != Kind::Subtitle && n < need) {
            return Err(Unsure("a track without packets"));
        }
        // The file starts with the first of its video and sounds, or with
        // subtitles a little before.
        let mut begins = i64::MAX;
        for (track, start) in self.tracks.iter().zip(&starts).filter(|(t, _)| t.kind != Kind::Subtitle) {
            let start = start.ok_or(Unsure("a track without packets"))?;
            begins = begins.min(rescale(start + track.skipped(self.tick)?, self.tick.0 * 1_000_000, self.tick.1)?);
        }
        for (_, start) in self.tracks.iter().zip(&starts).filter(|(t, _)| t.kind == Kind::Subtitle) {
            let start = start.map_or(Ok(begins), |start| rescale(start, self.tick.0 * 1_000_000, self.tick.1))?;
            if start < begins {
                return Err(Unsure("subtitles before everything else"));
            }
        }
        self.begins = begins;
        for track in &mut self.tracks {
            if let Some(audio) = track.audio.as_ref().filter(|a| !a.varies()) {
                track.unsaid = audio.ticks(self.tick);
            }
        }
        Ok(())
    }

    /// The first frame of each HE-AAC sound: [`super::Reader::unheard`].
    pub fn unheard(&mut self) -> Vec<Vec<u8>> {
        self.tracks.iter_mut().filter_map(|track| track.unheard.take()).collect()
    }

    /// What its first video frames carry, as ffprobe shows it.
    pub fn first_frames(&mut self) -> Sure<String> {
        self.window.allow(MOST_READ);
        let track = self.tracks.iter().find(|t| t.kind == Kind::Video).ok_or(Unsure("no video"))?;
        let (Some(video), Some(shown)) = (&track.video, &track.entry.video) else { return Err(Unsure("no video")) };
        video.first_frames(&mut self.window, &self.first, shown)
    }

    /// When the last packet of each stream ends (ms from `start`), as
    /// ffprobe's packets from `from` on say, to the file's end or a `part`.
    pub fn last_packets(&mut self, start: i64, from: i64, part: bool) -> Sure<HashMap<i64, i64>> {
        self.window.allow(MOST_READ);
        // (A time before 0 isn't asked for.)
        let target = (from + start).max(0).checked_mul(1000).ok_or(Unsure("a time past all times"))?;
        let video = self.tracks.iter().position(|t| t.kind == Kind::Video).ok_or(Unsure("no video"))?;
        let (cluster, key) = self.seek(video, rescale(target, self.tick.1, 1_000_000 * self.tick.0)?, target > 0)?;
        let parsed = matches!(self.tracks[video].video, Some(Video::H264(_)));
        let mut ends: HashMap<i64, i64> = HashMap::new();
        let mut sounds: Vec<Option<(u64, u64)>> = vec![None; self.tracks.len()];
        // Packets whose own data says how long they last.
        let mut unsaid: Vec<Vec<(i64, u64, u64)>> = vec![Vec::new(); self.tracks.len()];
        // Packets that are put together again, from one that can start a
        // stream on.
        let mut units: Vec<Vec<(u64, u64)>> = vec![Vec::new(); self.tracks.len()];
        // FFmpeg stops at the first packet from here on. That may be a
        // picture's, which has the key frame's time.
        let until = target.saturating_add(crate::probe::length_read(part) * 1000);
        if !self.pictures.is_empty() && rescale(key, self.tick.0 * 1_000_000, self.tick.1)? >= until {
            return Ok(ends);
        }
        for picture in &self.pictures {
            ends.insert((self.tracks.len() + picture) as i64, milliseconds(key, self.tick)? - start);
        }
        let (mut skips, mut waits) = (true, !parsed);
        let mut walk = Walk::from(cluster);
        while let Some(mut packet) = self.next(&mut walk)? {
            let track = &self.tracks[packet.stream];
            if skips && track.kind != Kind::Subtitle {
                if packet.block < key {
                    continue;
                }
                // (One of another track's that isn't a key frame has FFmpeg
                // give up waiting for one.)
                if packet.key || packet.stream != video {
                    skips = false;
                }
            }
            if packet.stream == video {
                waits &= !packet.key;
                if waits {
                    continue;
                }
            }
            if track.audio.as_ref().is_some_and(Audio::put_together) {
                let place = (packet.at, packet.size);
                let units = &mut units[packet.stream];
                if units.is_empty() && !truehd::starts(&track.sound(&mut self.window, place, false)?.0) {
                    continue;
                }
                units.push(place);
                packet.lasts = 0;
            }
            if rescale(packet.time, self.tick.0 * 1_000_000, self.tick.1)? >= until {
                break;
            }
            if track.audio.as_ref().is_some_and(Audio::says_in_packets) {
                sounds[packet.stream] = Some((packet.at, packet.size));
            }
            if packet.lasts == 0 && track.audio.as_ref().is_some_and(Audio::varies) {
                unsaid[packet.stream].push((packet.time, packet.at, packet.size));
            }
            if unsaid[packet.stream].len() + units[packet.stream].len() > MOST_KEPT {
                return Err(Unsure("too many packets"));
            }
            let lasts = if packet.lasts > 0 { packet.lasts } else { track.unsaid };
            let end = end_of(packet.time, lasts, self.tick, start)?;
            ends.entry(packet.stream as i64).and_modify(|last| *last = end.max(*last)).or_insert(end);
        }
        for (stream, mut packets) in unsaid.into_iter().enumerate() {
            let track = &self.tracks[stream];
            let (Some(audio), Some(last)) = (&track.audio, ends.get_mut(&(stream as i64))) else { continue };
            let most = MOST_SAMPLES * self.tick.1 / (audio.rate() * self.tick.0);
            packets.sort_unstable();
            for (time, at, size) in packets.into_iter().rev() {
                if milliseconds(time.saturating_add(most as i64), self.tick)? + 1 < *last + start {
                    break;
                }
                let (packet, size) = track.sound(&mut self.window, (at, size), false)?;
                let samples = audio.samples_of(&packet, size).ok_or(Unsure("sound that changes"))?;
                let lasts = samples * self.tick.1 / (audio.rate() * self.tick.0);
                *last = end_of(time, lasts, self.tick, start)?.max(*last);
            }
        }
        for (track, units) in self.tracks.iter().zip(units) {
            for unit in units.into_iter().rev() {
                let (packet, size) = track.sound(&mut self.window, unit, false)?;
                if !track.audio.as_ref().is_some_and(|audio| audio.goes_on(&packet, size)) {
                    return Err(Unsure("sound that changes"));
                }
                if truehd::starts(&packet) {
                    break;
                }
            }
        }
        // A sound whose packets say how long they last still says the same.
        for (track, last) in self.tracks.iter().zip(sounds) {
            if let (Some(last), Some(audio)) = (last, &track.audio) {
                let (packet, size) = track.sound(&mut self.window, last, false)?;
                if !audio.goes_on(&packet, size) {
                    return Err(Unsure("sound that changes"));
                }
            }
        }
        Ok(ends)
    }

    /// Where FFmpeg starts to read for `ticks`, a time in the file: a
    /// cluster, and the time of the key frame of the track `stream` in it
    /// that it waits for.
    fn seek(&mut self, stream: usize, ticks: i64, backward: bool) -> Sure<(u64, i64)> {
        let mut index = self.cue_points(stream)?;
        let listed = index.len();
        // Key frames the cues don't list may be known too, or not.
        if let (Some(first), Some(last)) = (index.first(), index.last()) {
            let (first, last) = (first.0, last.0);
            let landing = index.iter().rev().find(|(time, _)| *time <= ticks.max(first)).map(|(time, _)| *time);
            let other = |key: &&i64| !index.iter().any(|(time, _)| time == *key);
            let landing = landing.ok_or(Unsure("a cue that isn't there"))?;
            if self.keys.iter().filter(other).any(|key| *key < first || (landing < last && *key > landing)) {
                return Err(Unsure("key frames that aren't among the cues"));
            }
        }
        let after = |index: &[(i64, u64)]| {
            let wanted = ticks.max(index.first()?.0);
            let found = match index.binary_search_by_key(&wanted, |(time, _)| *time) {
                Ok(at) => Some(at),
                Err(0) if backward => None,
                Err(at) if backward => Some(at - 1),
                Err(at) => Some(at),
            };
            found.filter(|at| at + 1 < index.len())
        };
        if let Some(found) = after(&index) {
            let (time, cluster) = index[found];
            return Ok((cluster, time));
        }
        // From the last it knows on, it looks for the one after that time.
        let from = index.last().map_or(self.clusters, |(_, cluster)| *cluster);
        let mut walk = Walk::from(from);
        while let Some(packet) = self.next(&mut walk)? {
            if packet.stream != stream || !packet.key {
                continue;
            }
            match index.binary_search_by_key(&packet.time, |(time, _)| *time) {
                Ok(known) if index[known].1 != packet.cluster => return Err(Unsure("cues that point elsewhere")),
                Ok(_) => {}
                Err(at) if at < listed => {}
                Err(at) => index.insert(at, (packet.time, packet.cluster)),
            }
            if index.len() > MOST_INDEXED {
                return Err(Unsure("too many key frames"));
            }
            if let Some(found) = after(&index) {
                let (time, cluster) = index[found];
                return Ok((cluster, time));
            }
        }
        // The file ended: the last it found is the one.
        let wanted = ticks.max(index.first().ok_or(Unsure("no key frame"))?.0);
        let last = index.last().filter(|(time, _)| *time <= wanted || !backward);
        match last {
            Some((time, cluster)) if *time == wanted || backward => Ok((*cluster, *time)),
            _ => Err(Unsure("no key frame there")),
        }
    }

    /// The key frames the cues list for the track `stream`, and their
    /// clusters, in order.
    fn cue_points(&self, stream: usize) -> Sure<Vec<(i64, u64)>> {
        let number = self.tracks[stream].number;
        let its = self.cues.iter().filter(|cue| cue.track == number);
        let points: Vec<(i64, u64)> = its.map(|cue| (cue.time, cue.cluster)).collect();
        // Of two at one time, the last is kept.
        if points.len() > MOST_INDEXED || !points.is_sorted_by(|a, b| a.0 < b.0) {
            return Err(Unsure("cues out of order, or too many"));
        }
        Ok(points)
    }

    /// Every cue, and the time of the second point among them (0 where there
    /// is none).
    fn read_cues(&self, list: &[u8]) -> Sure<(Vec<Cue>, u64)> {
        let (mut cues, mut count, mut second) = (Vec::new(), 0, 0);
        for element in Elements::of(list) {
            let (CUE_POINT, point) = element? else { return Err(Unsure("more than points among the cues")) };
            count += 1;
            let mut time = None;
            let before = cues.len();
            for element in Elements::of(point) {
                match element? {
                    (CUE_TIME, value) => once(&mut time, uint(value)?)?,
                    (CUE_TRACK_POSITIONS, value) => {
                        let (mut track, mut cluster) = (None, None);
                        for element in Elements::of(value) {
                            match element? {
                                (CUE_TRACK, value) => once(&mut track, uint(value)?)?,
                                (CUE_CLUSTER_POSITION, value) => once(&mut cluster, uint(value)?)?,
                                (CUE_RELATIVE_POSITION | CUE_DURATION | 0x5378 | 0xEA, value) => passed(value)?,
                                _ => return Err(Unsure("a cue's element that isn't known")),
                            }
                        }
                        let cluster = cluster.and_then(|at| self.start.checked_add(at)).filter(|at| *at < self.end);
                        let cluster = cluster.ok_or(Unsure("a cue that points past the file"))?;
                        let track = track.ok_or(Unsure("a cue without a track"))?;
                        cues.push(Cue { track, time: 0, cluster });
                    }
                    _ => return Err(Unsure("a cue's element that isn't known")),
                }
            }
            let time = time.filter(|t| *t < 1 << 62).ok_or(Unsure("a cue without a time"))?;
            cues[before..].iter_mut().for_each(|cue| cue.time = time as i64);
            if count == 2 {
                second = time;
            }
        }
        Ok((if count < 2 { Vec::new() } else { cues }, second))
    }

    /// The next packet of a walk, `None` at the file's end.
    fn next(&mut self, walk: &mut Walk) -> Sure<Option<Packet>> {
        loop {
            if let Some(packet) = walk.ready.pop_front() {
                return Ok(Some(packet));
            }
            walk.steps += 1;
            if walk.steps > MOST_STEPS {
                return Err(Unsure("too much to go through"));
            }
            let Some(cluster) = walk.cluster else {
                if walk.at == self.end {
                    self.ends_there(walk.last)?;
                    return Ok(None);
                }
                walk.last = walk.at;
                let (id, data, size) = self.head_within(walk.at, self.end)?;
                match id {
                    CLUSTER => {
                        walk.cluster = Some(Cluster { at: walk.at, end: data + size, time: None });
                        walk.at = data;
                    }
                    VOID | CRC_32 | SEEK_HEAD | CUES | TAGS | INFO | TRACKS | CHAPTERS | ATTACHMENTS => {
                        walk.at = data + size;
                    }
                    _ => return Err(Unsure("an element that isn't known")),
                }
                continue;
            };
            if walk.at == cluster.end {
                walk.cluster = None;
                continue;
            }
            let at = walk.at;
            let (id, data, size) = self.head_within(at, cluster.end)?;
            walk.at = data + size;
            match id {
                CLUSTER_TIMESTAMP => {
                    let time = uint(&body(&mut self.window, data, size)?)?;
                    if time >= 1 << 62 {
                        return Err(Unsure("a time past all times"));
                    }
                    let cluster = walk.cluster.as_mut().ok_or(Unsure("no cluster"))?;
                    once(&mut cluster.time, time)?;
                }
                SIMPLE_BLOCK => {
                    walk.last = at;
                    self.block(walk, cluster, (data, size), None, 0)?;
                }
                BLOCK_GROUP => {
                    walk.last = at;
                    let (mut block, mut lasts) = (None, None);
                    let (mut alone, mut more) = (true, false);
                    let mut at = data;
                    while at < data + size {
                        let (id, inner, its) = self.head_within(at, data + size)?;
                        at = inner + its;
                        match id {
                            BLOCK => once(&mut block, (inner, its))?,
                            BLOCK_DURATION => once(&mut lasts, uint(&body(&mut self.window, inner, its)?)?)?,
                            REFERENCE_BLOCK => alone = false,
                            // What else is to be decoded with it.
                            0x75A1 => more = true,
                            // How much of a sound to drop, and a reference's
                            // priority.
                            0x75A2 | 0xFA => number_of(its)?,
                            // A codec's state.
                            0xA4 | VOID | CRC_32 => {}
                            _ => return Err(Unsure("a block's element that isn't known")),
                        }
                    }
                    let block = block.ok_or(Unsure("a group without a block"))?;
                    self.block(walk, cluster, block, Some(alone), lasts.unwrap_or(0))?;
                    if more && walk.ready.iter().any(|p| self.tracks[p.stream].kind != Kind::Subtitle) {
                        return Err(Unsure("a block with more to decode"));
                    }
                }
                // The cluster's place, and the size of the one before it.
                0xA7 | 0xAB => number_of(size)?,
                // Tracks that are silent in it.
                0x5854 | VOID | CRC_32 => {}
                _ => return Err(Unsure("a cluster's element that isn't known")),
            }
        }
    }

    /// Makes sure that the file ends with its segment for FFmpeg too, whose
    /// last element is at `last`. Where more follows, it goes back there and
    /// looks for the id of a list or a cluster, whatever it is in, and would
    /// go on from one.
    fn ends_there(&mut self, last: u64) -> Sure<()> {
        let len = self.window.len();
        if self.end == len {
            return Ok(());
        }
        let size = len.checked_sub(last + 1).filter(|size| *size <= MOST_TAIL);
        let rest = size.and_then(|size| self.window.bytes(last + 1, size as usize));
        let rest = rest.ok_or(Unsure("too much after the segment"))?;
        let known = [INFO, TRACKS, CUES, TAGS, SEEK_HEAD, ATTACHMENTS, CLUSTER, CHAPTERS].map(u32::to_be_bytes);
        if rest.windows(4).any(|id| known.iter().any(|known| known == id)) {
            return Err(Unsure("what looks like more after the segment"));
        }
        Ok(())
    }

    /// Takes the packets of the block at `at`, of `size` bytes.
    fn block(
        &mut self,
        walk: &mut Walk,
        cluster: Cluster,
        (at, size): (u64, u64),
        key: Option<bool>,
        lasts: u64,
    ) -> Sure<()> {
        let short = Unsure("a block that ends early");
        if size > MOST_DATA {
            return Err(Unsure("a block that is too long"));
        }
        let data = self.window.up_to(at, size.min(4096) as usize).ok_or(short)?;
        let (number, length) = number(data).ok_or(short)?;
        let rest = data.get(length..).ok_or(short)?;
        let (&[high, low, flags], rest) = rest.split_first_chunk::<3>().ok_or(short)?;
        let offset = i64::from(i16::from_be_bytes([high, low]));
        let Some(stream) = self.tracks.iter().position(|t| t.number == number) else {
            return if self.unused.contains(&number) { Ok(()) } else { Err(Unsure("a block of no track")) };
        };
        let sizes = lace_sizes(rest, size - length as u64 - 3, flags >> 1 & 3).ok_or(Unsure("a block's laces"))?;
        let track = &self.tracks[stream];
        let time = cluster.time.ok_or(Unsure("a block before its cluster's time"))?;
        let time = i64::try_from(time).ok().and_then(|time| time.checked_add(offset)).filter(|time| *time >= 0);
        let block = time.ok_or(Unsure("a block before the file's start"))? - track.delay;
        let mut time = block;
        let count = sizes.len() as u64;
        let lasts = if lasts == 0 && track.entry.lasts.is_some() {
            let all = i64::try_from(track.entry.lasts.unwrap_or(0)).ok().and_then(|ns| ns.checked_mul(count as i64));
            let all = all.ok_or(Unsure("a packet that lasts too long"))?;
            rescale(all, self.tick.1, self.tick.0 * 1_000_000_000)? as u64
        } else {
            lasts
        };
        if lasts > 1 << 40 {
            return Err(Unsure("a packet that lasts too long"));
        }
        if count > 1 && lasts < count {
            return Err(Unsure("laces without times"));
        }
        let mut at = at + size - sizes.iter().sum::<u64>();
        for (nth, size) in (0..).zip(sizes) {
            let its = lasts * (nth + 1) / count - lasts * nth / count;
            if size > 0 {
                walk.ready.push_back(Packet {
                    stream,
                    time,
                    block,
                    lasts: its,
                    key: key.unwrap_or(flags & KEYFRAME != 0),
                    at,
                    size,
                    cluster: cluster.at,
                });
            }
            time += its as i64;
            at += size;
        }
        Ok(())
    }
}

/// The sizes of the packets in a block: `data` is what follows its flags,
/// `size` how much there is of that, `lacing` how the sizes are written.
fn lace_sizes(data: &[u8], size: u64, lacing: u8) -> Option<Vec<u64>> {
    if lacing == 0 {
        return Some(vec![size]);
    }
    let (count, mut data) = data.split_first()?;
    let (count, whole) = (usize::from(*count) + 1, data.len());
    let mut sizes: Vec<u64> = Vec::with_capacity(count);
    match lacing {
        1 => {
            for _ in 1..count {
                let mut its = 0;
                loop {
                    let (byte, rest) = data.split_first()?;
                    data = rest;
                    its += u64::from(*byte);
                    if *byte != 255 {
                        break;
                    }
                }
                sizes.push(its);
            }
        }
        2 => {
            let all = size - 1;
            return all.is_multiple_of(count as u64).then(|| vec![all / count as u64; count]);
        }
        _ => {
            for nth in 1..count {
                let (value, length) = number(data)?;
                data = &data[length..];
                sizes.push(match sizes.last() {
                    _ if nth == 1 => value,
                    // The difference to the one before, around the middle.
                    Some(before) => {
                        let middle = (1i64 << (7 * length - 1)) - 1;
                        before.checked_add_signed(i64::try_from(value).ok()? - middle)?
                    }
                    None => return None,
                });
            }
        }
    }
    let head = (whole - data.len()) as u64 + 1;
    let known = sizes.iter().try_fold(head, |sum, its| sum.checked_add(*its))?;
    sizes.push(size.checked_sub(known)?);
    Some(sizes)
}

/// When a packet that `lasts` so long ends, in ms from `start`.
fn end_of(time: i64, lasts: u64, tick: (u64, u64), start: i64) -> Sure<i64> {
    let end = milliseconds(time, tick)?.saturating_add(milliseconds(lasts.min(1 << 62) as i64, tick)?);
    Ok(end.saturating_sub(start).clamp(-MAX_DURATION_MS, MAX_DURATION_MS))
}

impl Track {
    fn new(kind: Kind, number: u64, mut entry: Entry, tick: (u64, u64)) -> Sure<Self> {
        let codec = entry.codec.as_deref().ok_or(Unsure("a track without a codec"))?;
        let codec = match kind {
            Kind::Video => match codec {
                "V_MPEG4/ISO/AVC" => "h264",
                "V_MPEGH/ISO/HEVC" => "hevc",
                _ => return Err(Unsure("a video codec that isn't read")),
            },
            Kind::Audio => match codec {
                "A_AAC" => "aac",
                "A_AC3" => "ac3",
                "A_EAC3" => "eac3",
                "A_DTS" => "dts",
                "A_TRUEHD" => "truehd",
                "A_FLAC" => "flac",
                "A_OPUS" => "opus",
                codec if codec.starts_with("A_PCM/") => pcm(codec, entry.sound).ok_or(Unsure("PCM that isn't read"))?,
                _ => return Err(Unsure("a sound codec that isn't read")),
            },
            Kind::Subtitle => {
                let codec = subtitle_codec_name(codec.as_bytes()).ok_or(Unsure("subtitles of no known kind"))?;
                // WebVTT's blocks are taken apart before they're packets.
                if matches!(codec, "webvtt" | "arib_caption") {
                    return Err(Unsure("subtitles that aren't read"));
                }
                codec
            }
        };
        let stripped = match entry.encoding.take() {
            None => Vec::new(),
            Some(Encoding::Stripped(bytes)) if kind == Kind::Audio => bytes,
            Some(_) if kind == Kind::Subtitle => Vec::new(),
            Some(_) => return Err(Unsure("a track that is compressed")),
        };
        if let Some(shown) = &mut entry.video {
            shown.dovi = entry.dovi;
        } else if entry.dovi.is_some() || kind == Kind::Video {
            return Err(Unsure("a video without a size"));
        }
        // FFmpeg takes them for frames, and for how often they come.
        let lasts = entry.lasts.unwrap_or(0);
        if kind == Kind::Video && !(2_000_000..200_000_000).contains(&lasts) {
            return Err(Unsure("a video without a frame rate"));
        }
        // (It doesn't believe it of AC-3 at this rate, which is the one it
        // takes for a sound that says none.)
        if kind == Kind::Audio && entry.sound.is_none_or(|sound| sound.rate == 8000.0) {
            return Err(Unsure("a sound at 8 kHz"));
        }
        let private = entry.private.as_deref().unwrap_or_default();
        let video = if kind == Kind::Video { Some(Video::read(codec, private)?) } else { None };
        let mut tags = Tags::default();
        let language = entry.language.take().unwrap_or_else(|| "eng".into());
        tags.set("language", Some(language).filter(|language| language != "und"));
        tags.set("title", entry.name.take());
        let delay = i64::try_from(entry.delay.unwrap_or(0)).map_err(|_| Unsure("too long a delay"))?;
        Ok(Track {
            kind,
            number,
            uid: entry.uid.unwrap_or(0),
            codec,
            lasts,
            delay: rescale(delay, tick.1, tick.0 * 1_000_000_000)?,
            stripped,
            video,
            audio: None,
            unheard: None,
            unsaid: 0,
            tags,
            entry,
        })
    }

    /// How many of its packets FFmpeg needs to know it.
    fn needs(&self) -> Sure<usize> {
        Ok(match &self.video {
            Some(video) => match video.reorder()? {
                0 => LOOKS_FOR_REORDER as usize + 2,
                frames => frames as usize + 3,
            },
            None => 1,
        })
    }

    /// The packet of a sound at `at`, with what it starts with, as much of it
    /// as is looked at.
    fn sound(&self, window: &mut Window, (at, size): (u64, u64), first: bool) -> Sure<(Vec<u8>, u64)> {
        let whole = self.stripped.len() as u64 + size;
        let size = Audio::head(self.codec, first).map_or(size, |head| head.min(size));
        if size > MOST_SOUND || self.stripped.len() > 64 {
            return Err(Unsure("a long packet of sound"));
        }
        let data = window.bytes(at, size as usize).ok_or(Unsure("a packet that isn't there"))?;
        Ok(([&self.stripped, data].concat(), whole))
    }

    /// Takes what a packet of a sound says: what it is, from its `first`,
    /// and from the others that it stays so.
    fn hear(&mut self, window: &mut Window, (at, size): (u64, u64), first: bool) -> Sure<()> {
        let sound = self.entry.sound.ok_or(Unsure("no sound"))?;
        if first && self.codec.starts_with("pcm_") {
            let fits = (1..=8).contains(&sound.channels) && sound.rate.fract() == 0.0;
            let pcm = Pcm { codec: self.codec, rate: sound.rate as u64, channels: sound.channels, bits: sound.depth };
            if !fits || !self.stripped.is_empty() {
                return Err(Unsure("PCM that isn't read"));
            }
            self.audio = Some(Audio::Pcm(pcm, pcm.samples(size)));
        } else if first {
            let (packet, size) = self.sound(window, (at, size), true)?;
            let audio = Audio::read(self.codec, self.entry.private.as_deref().unwrap_or_default(), &packet, size)?;
            if matches!(self.codec, "flac" | "opus") && sound.rate != audio.rate() as f64 {
                return Err(Unsure("a sound at another rate than the container's"));
            }
            if let Audio::Aac(config) = &audio
                && config.doubled
            {
                self.unheard = Some(config.alone(&packet).ok_or(Unsure("a long frame of HE-AAC"))?);
            }
            self.audio = Some(audio);
        } else if self.audio.as_ref().is_some_and(Audio::says_in_packets) {
            let (packet, size) = self.sound(window, (at, size), false)?;
            if !self.audio.as_ref().is_some_and(|audio| audio.goes_on(&packet, size)) {
                return Err(Unsure("sound that changes"));
            }
        }
        Ok(())
    }

    /// How much of its start isn't heard, in ticks.
    fn skipped(&self, tick: (u64, u64)) -> Sure<i64> {
        let delay = self.entry.delay.unwrap_or(0);
        let Some(audio) = self.audio.as_ref().filter(|_| delay > 0) else { return Ok(0) };
        if self.entry.sound.is_none_or(|sound| sound.rate != audio.rate() as f64) {
            return Err(Unsure("a delay at another rate"));
        }
        if delay > MOST_DELAY {
            return Err(Unsure("a long delay"));
        }
        let samples = rescale(delay as i64, audio.rate(), 1_000_000_000)?;
        rescale(samples, tick.1, audio.rate() * tick.0)
    }

    /// The stream as ffprobe prints it.
    fn stream(&self, index: usize) -> Sure<RawStream> {
        let mut stream = match (&self.video, &self.audio, &self.entry.video) {
            (Some(video), _, Some(shown)) => {
                let (num, den) = reduce(1_000_000_000, self.lasts, 30_000);
                RawStream { avg_frame_rate: Some(format!("{num}/{den}")), ..video.stream(shown)? }
            }
            (None, Some(audio), _) => audio.stream()?,
            _ => RawStream {
                codec_type: Some("subtitle".into()),
                codec_name: Some(self.codec.into()),
                ..Default::default()
            },
        };
        stream.index = index as i64;
        stream.tags = self.tags.clone().into_map();
        if !self.audio.as_ref().is_some_and(Audio::has_purpose) {
            let flag = |said: Option<u64>, unsaid| i64::from(said.unwrap_or(unsaid) != 0);
            stream.disposition.insert("default".into(), flag(self.entry.default, 1));
            stream.disposition.insert("forced".into(), flag(self.entry.forced, 0));
        }
        Ok(stream)
    }
}

/// The elements of a list, one after the other, without those that only
/// fill or check it.
struct Elements<'a> {
    data: &'a [u8],
}

impl<'a> Elements<'a> {
    fn of(data: &'a [u8]) -> Self {
        Self { data }
    }
}

impl<'a> Iterator for Elements<'a> {
    type Item = Sure<(u32, &'a [u8])>;

    fn next(&mut self) -> Option<Self::Item> {
        while !self.data.is_empty() {
            let Some((id, head, size)) = element(self.data) else {
                self.data = &[];
                return Some(Err(Unsure("an element that can't be read")));
            };
            let Some(value) = usize::try_from(size).ok().and_then(|size| self.data.get(head..)?.get(..size)) else {
                self.data = &[];
                return Some(Err(Unsure("an element that goes past what it is in")));
            };
            self.data = &self.data[head + value.len()..];
            if !matches!(id, VOID | CRC_32) {
                return Some(Ok((id, value)));
            }
        }
        None
    }
}

/// An element's id, how long its head is, and its size. `None` for a size
/// that isn't said, too.
fn element(data: &[u8]) -> Option<(u32, usize, u64)> {
    let first = *data.first()?;
    let length = first.leading_zeros() as usize + 1;
    if length > 4 {
        return None;
    }
    let id = data.get(..length)?.iter().fold(0u32, |id, byte| id << 8 | u32::from(*byte));
    let (size, its) = number(data.get(length..)?)?;
    Some((id, length + its, size))
}

/// A number whose length is in its first bits, and that length. `None` for
/// the one that says there is none.
fn number(data: &[u8]) -> Option<(u64, usize)> {
    let first = *data.first()?;
    let length = first.leading_zeros() as usize + 1;
    if length > 8 {
        return None;
    }
    let value = data.get(..length)?.iter().fold(0u64, |value, byte| value << 8 | u64::from(*byte));
    let most = (1u64 << (7 * length)) - 1;
    Some((value & most, length)).filter(|(value, _)| *value != most)
}

/// [`element`] at `at` in the file, and where its data is.
fn head(window: &mut Window, at: u64) -> Sure<(u32, u64, u64)> {
    let data = window.up_to(at, 12).ok_or(Unsure("the file ends early, or is too much to read"))?;
    let (id, length, size) = element(data).ok_or(Unsure("an element that can't be read"))?;
    Ok((id, at + length as u64, size))
}

/// Makes sure that what follows the segment, from `at` on, only fills the
/// file: elements that do, or zeros.
fn filled(window: &mut Window, mut at: u64) -> Sure<()> {
    let other = Unsure("something else after the segment");
    for _ in 0..64 {
        let rest = window.len() - at;
        if rest == 0 {
            return Ok(());
        }
        if window.up_to(at, 1).is_some_and(|data| data == [0]) {
            let rest = Some(rest).filter(|rest| *rest <= MOST_TAIL).and_then(|rest| window.bytes(at, rest as usize));
            return if rest.is_some_and(|rest| rest.iter().all(|byte| *byte == 0)) { Ok(()) } else { Err(other) };
        }
        let (id, data, size) = head(window, at)?;
        at = data.checked_add(size).filter(|end| matches!(id, VOID | CRC_32) && *end <= window.len()).ok_or(other)?;
    }
    Err(other)
}

/// The data of an element, which isn't a packet.
fn body(window: &mut Window, at: u64, size: u64) -> Sure<Vec<u8>> {
    if size > MOST_LIST {
        return Err(Unsure("a long list"));
    }
    Ok(window.bytes(at, size as usize).ok_or(Unsure("the file ends early, or is too much to read"))?.to_vec())
}

/// Makes sure that a number of `size` bytes is one. FFmpeg gives up the list
/// one is in that is longer, and looks for the next.
fn number_of(size: u64) -> Sure<()> {
    if (1..=8).contains(&size) { Ok(()) } else { Err(Unsure("a number of an odd length")) }
}

/// Goes past a number that nothing is asked of.
fn passed(value: &[u8]) -> Sure<()> {
    number_of(value.len() as u64)
}

fn uint(value: &[u8]) -> Sure<u64> {
    number_of(value.len() as u64)?;
    Ok(value.iter().fold(0, |n, byte| n << 8 | u64::from(*byte)))
}

fn float(value: &[u8]) -> Sure<f64> {
    let number = match *value {
        [a, b, c, d] => f64::from(f32::from_be_bytes([a, b, c, d])),
        [a, b, c, d, e, f, g, h] => f64::from_be_bytes([a, b, c, d, e, f, g, h]),
        _ => return Err(Unsure("a number of an odd length")),
    };
    if number.is_finite() { Ok(number) } else { Err(Unsure("a number that isn't one")) }
}

/// What a seek head names, and where in the segment that is.
fn seek_entries(list: &[u8]) -> Sure<Vec<(u32, u64)>> {
    let mut entries = Vec::new();
    for element in Elements::of(list) {
        let (SEEK, entry) = element? else { return Err(Unsure("more than entries in a seek head")) };
        let (mut id, mut place) = (None, None);
        for element in Elements::of(entry) {
            match element? {
                (SEEK_ID, value) if value.len() <= 4 => once(&mut id, uint(value)? as u32)?,
                (SEEK_POSITION, value) => once(&mut place, uint(value)?)?,
                _ => return Err(Unsure("a seek head's element that isn't known")),
            }
        }
        let (Some(id), Some(place)) = (id, place) else { return Err(Unsure("a seek head's entry that isn't whole")) };
        entries.push((id, place));
    }
    Ok(entries)
}

#[derive(Default)]
struct Info {
    scale: Option<u64>,
    duration: Option<f64>,
    title: Option<String>,
    muxer: Option<String>,
    date: Option<String>,
}

impl Info {
    fn read(list: &[u8]) -> Sure<Self> {
        let mut info = Info::default();
        for element in Elements::of(list) {
            match element? {
                (TIMESTAMP_SCALE, value) => once(&mut info.scale, uint(value)?)?,
                (0x4489, value) => once(&mut info.duration, float(value)?)?,
                (0x7BA9, value) => once(&mut info.title, text(value)?)?,
                (0x4D80, value) => once(&mut info.muxer, text(value)?)?,
                (0x4461, value) => once(&mut info.date, date(value)?)?,
                // The writing program, this file's id, and its neighbors'
                // ids and names.
                (WRITING_APP | 0x73A4 | 0x7384 | 0x3C_B923 | 0x3C_83AB | 0x3E_B923 | 0x3E_83BB | 0x4444, _) => {}
                _ => return Err(Unsure("the file's info has an element that isn't known")),
            }
        }
        Ok(info)
    }
}

/// A date, which is in ns from 2001 on, as FFmpeg writes it.
fn date(value: &[u8]) -> Sure<String> {
    let value = <[u8; 8]>::try_from(value).map_err(|_| Unsure("a date of an odd length"))?;
    written(i64::from_be_bytes(value) / 1000 + 978_307_200_000_000)
}

impl Entry {
    fn read(list: &[u8]) -> Sure<Self> {
        let mut entry = Entry::default();
        for element in Elements::of(list) {
            match element? {
                (TRACK_NUMBER, value) => once(&mut entry.number, uint(value)?)?,
                (TRACK_UID, value) => once(&mut entry.uid, uint(value)?)?,
                (TRACK_TYPE, value) => once(&mut entry.kind, uint(value)?)?,
                (CODEC_ID, value) => once(&mut entry.codec, text(value)?)?,
                (CODEC_PRIVATE, value) => once(&mut entry.private, value.to_vec())?,
                (CODEC_DELAY, value) => once(&mut entry.delay, uint(value)?)?,
                (DEFAULT_DURATION, value) => once(&mut entry.lasts, uint(value)?)?,
                (0x536E, value) => once(&mut entry.name, text(value)?)?,
                (0x22_B59C, []) => {}
                (0x22_B59C, value) => once(&mut entry.language, text(value)?)?,
                (0x88, value) => once(&mut entry.default, uint(value)?)?,
                (0x55AA, value) => once(&mut entry.forced, uint(value)?)?,
                (0xE0, value) => once(&mut entry.video, read_video(value)?)?,
                (0xE1, value) => once(&mut entry.sound, read_sound(value)?)?,
                (CONTENT_ENCODINGS, value) => once(&mut entry.encoding, read_encoding(value)?)?,
                (TRACK_TIMESTAMP_SCALE, value) if float(value)? == 1.0 => {}
                (0x41E4, value) => {
                    if let Some(dovi) = read_mapping(value)? {
                        once(&mut entry.dovi, dovi)?;
                    }
                }
                // Whether it is used and laced, caches, how long a field
                // lasts, how many additions a block has, an attachment,
                // overlays, how much to decode before a seek's place, what
                // the track is for.
                (
                    0xB9
                    | 0x9C
                    | 0x6DE7
                    | 0x6DF8
                    | 0x23_4E7A
                    | 0x55EE
                    | 0x7446
                    | 0xAA
                    | 0x6FAB
                    | 0x56BB
                    | 0x537F
                    | 0x55AB..=0x55AF,
                    value,
                ) => passed(value)?,
                // The language once more, the codec's name, its settings and
                // where to get it, and how others number the track.
                (0x22_B59D | 0x25_8688 | 0x3A_9697 | 0x3B_4040 | 0x26_B240 | 0x6624, _) => {}
                _ => return Err(Unsure("a track's element that isn't known")),
            }
        }
        Ok(entry)
    }
}

fn read_video(list: &[u8]) -> Sure<Shown> {
    let (mut width, mut height, mut across, mut down) = (None, None, None, None);
    let mut unit = None;
    let (mut interlaced, mut order) = (None, None);
    let mut color = None;
    for element in Elements::of(list) {
        match element? {
            (0xB0, value) => once(&mut width, uint(value)?)?,
            (0xBA, value) => once(&mut height, uint(value)?)?,
            (0x54B0, value) => once(&mut across, uint(value)?)?,
            (0x54BA, value) => once(&mut down, uint(value)?)?,
            (0x54B2, value) => once(&mut unit, uint(value)?)?,
            (0x9A, value) => once(&mut interlaced, uint(value)?)?,
            (0x9D, value) => once(&mut order, uint(value)?)?,
            (0x55B0, value) => once(&mut color, Color::read(value)?)?,
            // What is cut off it, other views and transparency, none of
            // which is there in most.
            (0x54AA | 0x54BB | 0x54CC | 0x54DD | 0x53B8 | 0x53C0, value) if uint(value)? == 0 => {}
            // How its shape may be changed, its gamma, and its pixels'
            // format, where that isn't the codec's.
            (0x54B3, value) => passed(value)?,
            (0x2F_B523, value) => _ = float(value)?,
            (0x2E_B524, _) => {}
            _ => return Err(Unsure("a video's element that isn't known")),
        }
    }
    let size = |size: Option<u64>| size.filter(|n| (1..=16_384).contains(n)).ok_or(Unsure("an unusual size"));
    let (width, height) = (size(width)?, size(height)?);
    // (A video in frames, one that doesn't say, or fields in an order that
    // isn't said.)
    if interlaced.unwrap_or(0) == 1 && order != Some(0) {
        return Err(Unsure("interlaced video"));
    }
    let shape = match (unit.unwrap_or(0), across, down) {
        (0, across, down) => Some((across.unwrap_or(width), down.unwrap_or(height))),
        (1..=3, Some(across), Some(down)) => Some((across, down)),
        (1..=3, ..) => None,
        _ => return Err(Unsure("an unusual unit")),
    };
    let shape = match shape {
        Some((0, _) | (_, 0)) | None => None,
        Some((across, down)) if across <= 1 << 20 && down <= 1 << 20 => {
            let shape = reduce(height * across, width * down, u64::MAX >> 1);
            if shape.0 > i32::MAX as u64 || shape.1 > i32::MAX as u64 {
                return Err(Unsure("an unusual shape"));
            }
            Some(shape)
        }
        Some(_) => return Err(Unsure("an unusual shape")),
    };
    let color = color.unwrap_or_default();
    Ok(Shown {
        width,
        height,
        shape,
        colors: color.colors()?,
        full_range: color.range == Some(2),
        progressive: interlaced.is_some_and(|flag| flag == 1 || flag == 2),
        mastering: color.mastering,
        light: color.light.zip(color.average).filter(|(most, average)| *most > 0 && *average > 0).map(|(most, _)| most),
        dovi: None,
    })
}

/// A video's colors, as the container has them.
#[derive(Default)]
struct Color {
    matrix: Option<u64>,
    transfer: Option<u64>,
    primaries: Option<u64>,
    range: Option<u64>,
    light: Option<u32>,
    average: Option<u32>,
    mastering: Option<Option<u32>>,
}

impl Color {
    fn read(list: &[u8]) -> Sure<Self> {
        let mut color = Color::default();
        let level = |value| u32::try_from(uint(value)?).map_err(|_| Unsure("an unusual light level"));
        for element in Elements::of(list) {
            match element? {
                (0x55B1, value) => once(&mut color.matrix, uint(value)?)?,
                (0x55BA, value) => once(&mut color.transfer, uint(value)?)?,
                (0x55BB, value) => once(&mut color.primaries, uint(value)?)?,
                (0x55B9, value) => once(&mut color.range, uint(value)?)?,
                (0x55BC, value) => once(&mut color.light, level(value)?)?,
                (0x55BD, value) => once(&mut color.average, level(value)?)?,
                (0x55D0, value) => color.mastering = mastering(value)?,
                // The depth, and how and where the chroma is sampled.
                (0x55B2..=0x55B8, value) => passed(value)?,
                _ => return Err(Unsure("a color's element that isn't known")),
            }
        }
        Ok(color)
    }

    fn colors(&self) -> Sure<Colors> {
        // (FFmpeg takes no notice of reserved ones.)
        let number = |number: Option<u64>, name: fn(u64) -> Option<&'static str>, reserved: &[u64]| {
            let number = number.unwrap_or(UNSPECIFIED);
            match name(number) {
                Some(_) => Ok(number),
                None if reserved.contains(&number) => Ok(UNSPECIFIED),
                None => Err(Unsure("a color without a name")),
            }
        };
        Ok(Colors {
            primaries: number(self.primaries, primaries_name, &[0, 3])?,
            transfer: number(self.transfer, transfer_name, &[0, 3])?,
            matrix: number(self.matrix, matrix_name, &[3])?,
        })
    }
}

/// The mastering display's metadata, where there is any, and its peak.
fn mastering(list: &[u8]) -> Sure<Option<Option<u32>>> {
    let mut places = [None; 8];
    let (mut most, mut least) = (None, None);
    for element in Elements::of(list) {
        match element? {
            (id @ 0x55D1..=0x55D8, value) => once(&mut places[id as usize - 0x55D1], float(value)?)?,
            (0x55D9, value) => once(&mut most, float(value)?)?,
            (0x55DA, value) => once(&mut least, float(value)?)?,
            _ => return Err(Unsure("a mastering display's element that isn't known")),
        }
    }
    let placed = places.iter().all(|place| place.is_some_and(|place| place > 0.0));
    let peak = most.zip(least).filter(|(most, least)| *least >= 0.0 && most > least).map(|(most, _)| most);
    if peak.is_some_and(|peak| peak.fract() != 0.0 || !(1.0..=10_000.0).contains(&peak)) {
        return Err(Unsure("an unusual peak"));
    }
    Ok((placed || peak.is_some()).then_some(peak.map(|peak| peak as u32)))
}

/// What a container says of a sound.
#[derive(Clone, Copy, Debug)]
struct Sound {
    rate: f64,
    channels: u64,
    /// A sample's bits.
    depth: u64,
}

fn read_sound(list: &[u8]) -> Sure<Sound> {
    let (mut rate, mut output, mut channels, mut depth) = (None, None, None, None);
    for element in Elements::of(list) {
        match element? {
            (0xB5, value) => once(&mut rate, float(value)?)?,
            (OUTPUT_SAMPLING_FREQUENCY, value) => once(&mut output, float(value)?)?,
            (0x9F, value) => once(&mut channels, uint(value)?)?,
            (0x6264, value) => once(&mut depth, uint(value)?)?,
            // How its channels are placed, and its samples' emphasis.
            (0x7D7B, _) => {}
            (0x52F1, value) => passed(value)?,
            _ => return Err(Unsure("a sound's element that isn't known")),
        }
    }
    let rate = rate.unwrap_or(8000.0);
    if rate == 8000.0 || !(1000.0..=400_000.0).contains(&rate) {
        return Err(Unsure("an unusual sample rate"));
    }
    let rate = output.filter(|rate| *rate != 0.0).unwrap_or(rate);
    if !(1000.0..=400_000.0).contains(&rate) {
        return Err(Unsure("an unusual sample rate"));
    }
    let sound = Sound { rate, channels: channels.unwrap_or(1), depth: depth.unwrap_or(0) };
    if !(1..=64).contains(&sound.channels) || sound.depth > 64 {
        return Err(Unsure("an unusual sound"));
    }
    Ok(sound)
}

/// Which PCM the track `codec` is.
fn pcm(codec: &str, sound: Option<Sound>) -> Option<&'static str> {
    Some(match (codec, sound?.depth) {
        ("A_PCM/INT/LIT", 16) => "pcm_s16le",
        ("A_PCM/INT/LIT", 24) => "pcm_s24le",
        ("A_PCM/INT/LIT", 32) => "pcm_s32le",
        ("A_PCM/INT/BIG", 16) => "pcm_s16be",
        ("A_PCM/INT/BIG", 24) => "pcm_s24be",
        ("A_PCM/INT/BIG", 32) => "pcm_s32be",
        ("A_PCM/FLOAT/IEEE", 32) => "pcm_f32le",
        _ => return None,
    })
}

/// How a track's packets are packed, in one way or none.
fn read_encoding(list: &[u8]) -> Sure<Encoding> {
    let mut all = Elements::of(list);
    let Some((CONTENT_ENCODING, encoding)) = all.next().transpose()? else {
        return Err(Unsure("a track packed in no way"));
    };
    if all.next().is_some() {
        return Err(Unsure("a track packed twice"));
    }
    let (mut how, mut settings) = (0, Vec::new());
    for element in Elements::of(encoding) {
        match element? {
            // Its order, and that it is of the packets, and compression.
            (0x5031, value) => passed(value)?,
            (CONTENT_ENCODING_SCOPE, value) if uint(value)? == 1 => {}
            (CONTENT_ENCODING_TYPE, value) if uint(value)? == 0 => {}
            (CONTENT_COMPRESSION, value) => {
                for element in Elements::of(value) {
                    match element? {
                        (CONTENT_COMP_ALGO, value) => how = uint(value)?,
                        (CONTENT_COMP_SETTINGS, value) => settings = value.to_vec(),
                        _ => return Err(Unsure("a way to pack that isn't known")),
                    }
                }
            }
            _ => return Err(Unsure("a way to pack that isn't known")),
        }
    }
    match how {
        0 => Ok(Encoding::Compressed),
        3 if !settings.is_empty() => Ok(Encoding::Stripped(settings)),
        _ => Err(Unsure("a way to pack that isn't known")),
    }
}

/// Dolby Vision's configuration, where a track's mapping of what its blocks
/// add is one: its profile, level and compatibility.
fn read_mapping(list: &[u8]) -> Sure<Option<[u8; 3]>> {
    let (mut kind, mut data) = (None, None);
    for element in Elements::of(list) {
        match element? {
            (0x41E7, value) => once(&mut kind, uint(value)?)?,
            (0x41ED, value) => once(&mut data, value)?,
            (0x41F0, value) => passed(value)?,
            (0x41A4, _) => {}
            _ => return Err(Unsure("a mapping's element that isn't known")),
        }
    }
    let kind = kind.unwrap_or(0) as u32;
    match &kind.to_be_bytes() {
        b"dvcC" | b"dvvC" => {
            let Some([_, _, high, low, more, ..]) = data else { return Err(Unsure("a short Dolby Vision record")) };
            let both = u16::from_be_bytes([*high, *low]);
            Ok(Some([(both >> 9) as u8, (both >> 3 & 0x3F) as u8, more >> 4]))
        }
        // The enhancement layer's parameters.
        b"hvcE" => Ok(None),
        _ => Err(Unsure("blocks that add something")),
    }
}

/// A chapter: its id, when it starts and ends (ns), and its title and tags.
struct Chapter {
    uid: u64,
    start: i64,
    end: Option<i64>,
    tags: Tags,
}

fn read_chapters(list: &[u8]) -> Sure<Vec<Chapter>> {
    let mut chapters = Vec::new();
    for element in Elements::of(list) {
        let (0x45B9, edition) = element? else { return Err(Unsure("more than editions among the chapters")) };
        for element in Elements::of(edition) {
            match element? {
                (0xB6, chapter) => chapters.extend(read_chapter(chapter)?),
                // Its id, its flags and its names.
                (0x45BC | 0x45BD | 0x45DB | 0x45DD, value) => passed(value)?,
                (0x4520, _) => {}
                _ => return Err(Unsure("an edition's element that isn't known")),
            }
        }
    }
    if chapters.len() > MOST_CHAPTERS {
        return Err(Unsure("too many chapters"));
    }
    // FFmpeg takes those that start after the one before.
    let mut latest = 0;
    let mut kept: Vec<Chapter> = Vec::new();
    for chapter in chapters {
        if latest != 0 && chapter.start <= latest {
            continue;
        }
        latest = chapter.start;
        if chapter.end.is_none_or(|end| end >= chapter.start) {
            kept.push(chapter);
        }
    }
    if !all_differ(kept.iter().map(|c| c.uid)) || !kept.is_sorted_by(|a, b| a.start < b.start) {
        return Err(Unsure("chapters with the same id or start"));
    }
    Ok(kept)
}

fn read_chapter(list: &[u8]) -> Sure<Option<Chapter>> {
    let (mut uid, mut start, mut end, mut title) = (None, None, None, None);
    let time = |value| i64::try_from(uint(value)?).ok().filter(|t| *t < 1 << 60).ok_or(Unsure("a chapter's time"));
    for element in Elements::of(list) {
        match element? {
            (0x73C4, value) => once(&mut uid, uint(value)?)?,
            (0x91, value) => once(&mut start, time(value)?)?,
            (0x92, value) => once(&mut end, time(value)?)?,
            (0x80, display) => {
                for element in Elements::of(display) {
                    match element? {
                        // (The last of its titles is the one.)
                        (0x85, value) => title = Some(text(value)?),
                        (0x437C..=0x437E, _) => {}
                        _ => return Err(Unsure("a title's element that isn't known")),
                    }
                }
            }
            // Its flags, what it is on a disc, and another file's edition.
            (0x98 | 0x4598 | 0x63C3 | 0x6EBC | 0x4588, value) => passed(value)?,
            // Its id as a text, its tracks, what it does, the chapters within
            // it, and another file it is.
            (0x5654 | 0x8F | 0x6944 | 0xB6 | 0x6E67, _) => {}
            _ => return Err(Unsure("a chapter's element that isn't known")),
        }
    }
    let (Some(uid), Some(start)) = (uid.filter(|uid| *uid > 0), start) else { return Ok(None) };
    let mut tags = Tags::default();
    tags.set("title", title);
    Ok(Some(Chapter { uid, start, end, tags }))
}

/// The chapters as ffprobe prints them: one without an end ends with the
/// next, or with the file (`last`, µs).
fn shown_chapters(chapters: Vec<Chapter>, last: i64) -> Sure<Vec<RawChapter>> {
    let last = last.checked_mul(1000).ok_or(Unsure("a time past all times"))?;
    let starts: Vec<i64> = chapters.iter().skip(1).map(|c| c.start).chain([i64::MAX]).collect();
    let ns = (1, 1_000_000_000);
    let shown = chapters.into_iter().zip(starts).map(|(chapter, next)| {
        let end = chapter.end.unwrap_or_else(|| last.min(next).max(chapter.start));
        RawChapter {
            start_time: Some(seconds(chapter.start, ns)),
            end_time: Some(seconds(end, ns)),
            tags: chapter.tags.into_map(),
        }
    });
    Ok(shown.collect())
}

/// What a tag is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Of {
    File,
    Track(u64),
    Chapter(u64),
    Attachment,
}

/// Tags of one thing, and the name of its level (`COLLECTION`).
struct Tagged {
    of: Of,
    level: Option<String>,
    values: Vec<Value>,
}

/// A tag: its name, its value, and the tags of the value.
struct Value {
    name: String,
    value: Option<String>,
    language: Option<String>,
    default: bool,
    more: Vec<Value>,
}

fn read_tags(list: &[u8], tagged: &mut Vec<Tagged>) -> Sure<()> {
    for element in Elements::of(list) {
        let (TAG, tag) = element? else { return Err(Unsure("more than tags among them")) };
        let mut targets = None;
        let mut values = Vec::new();
        for element in Elements::of(tag) {
            match element? {
                (TARGETS, value) => once(&mut targets, read_targets(value)?)?,
                (SIMPLE_TAG, value) => values.extend(read_value(value, 0)?),
                _ => return Err(Unsure("a tag's element that isn't known")),
            }
        }
        let (of, level) = targets.unwrap_or((Of::File, None));
        if tagged.len() == MOST_TAGS {
            return Err(Unsure("too many tags"));
        }
        tagged.push(Tagged { of, level, values });
    }
    if tagged.iter().map(|tag| count(&tag.values)).sum::<usize>() > MOST_TAGS {
        return Err(Unsure("too many tags"));
    }
    // (Lists may lie over each other, and each says all of its own.)
    let level = |tag: &Tagged| tag.level.as_ref().map_or(0, String::len);
    if tagged.iter().map(|tag| said(&tag.values, level(tag))).sum::<usize>() > 4 * MOST_SAID as usize {
        return Err(Unsure("tags that say a great deal"));
    }
    Ok(())
}

/// How many tags FFmpeg makes of these, with those in them: each of its
/// names, with and without the language, goes before the names in it.
fn count(values: &[Value]) -> usize {
    let names = |value: &Value| if value.default && value.language.is_some() { 2 } else { 1 };
    values.iter().map(|value| names(value) * (1 + count(&value.more))).sum()
}

/// How many bytes FFmpeg makes of these, whose names go after one of `before`
/// bytes: each value is there under all of its names.
fn said(values: &[Value], before: usize) -> usize {
    let length = |text: &Option<String>| text.as_ref().map_or(0, String::len);
    let of = |value: &Value| {
        let name = before + 1 + value.name.len();
        let plain = (value.default || value.language.is_none()).then_some(name);
        let in_language = value.language.as_ref().map(|language| name + 1 + language.len());
        let names = plain.into_iter().chain(in_language);
        names.map(|name| name + length(&value.value) + said(&value.more, name)).sum::<usize>()
    };
    values.iter().map(of).sum()
}

fn read_targets(list: &[u8]) -> Sure<(Of, Option<String>)> {
    let (mut level, mut track, mut chapter, mut attachment) = (None, None, None, None);
    for element in Elements::of(list) {
        match element? {
            (0x63CA, value) => once(&mut level, text(value)?)?,
            (TAG_TRACK_UID, value) => once(&mut track, uint(value)?)?,
            (0x63C4, value) => once(&mut chapter, uint(value)?)?,
            (0x63C6, value) => once(&mut attachment, uint(value)?)?,
            // Its level's number, and an edition's id.
            (0x68CA | 0x63C9, value) => passed(value)?,
            _ => return Err(Unsure("a tag's target that isn't known")),
        }
    }
    let uid = |uid: Option<u64>| uid.filter(|uid| *uid > 0);
    let of = match (uid(attachment), uid(chapter), uid(track)) {
        (Some(_), ..) => Of::Attachment,
        (_, Some(uid), _) => Of::Chapter(uid),
        (.., Some(uid)) => Of::Track(uid),
        _ => Of::File,
    };
    Ok((of, level))
}

fn read_value(list: &[u8], depth: usize) -> Sure<Option<Value>> {
    if depth > 3 {
        return Err(Unsure("tags in tags in tags"));
    }
    let (mut name, mut value, mut language, mut default) = (None, None, None, None);
    let mut more = Vec::new();
    for element in Elements::of(list) {
        match element? {
            (TAG_NAME, its) => once(&mut name, text(its)?)?,
            (TAG_STRING, its) => once(&mut value, text(its)?)?,
            (0x447A, []) => {}
            (0x447A, its) => once(&mut language, text(its)?)?,
            (0x4484 | 0x44B4, its) => once(&mut default, uint(its)?)?,
            (SIMPLE_TAG, its) => more.extend(read_value(its, depth + 1)?),
            // The language once more, and a value that isn't a text.
            (0x447B | 0x4485, _) => {}
            _ => return Err(Unsure("a tag's element that isn't known")),
        }
    }
    let Some(name) = name else { return Ok(None) };
    if name.len() > 100 {
        return Err(Unsure("a long name of a tag"));
    }
    let language = language.filter(|language| language != "und");
    if language.as_ref().is_some_and(|language| language.len() > 20) {
        return Err(Unsure("a long name of a language"));
    }
    Ok(Some(Value { name, value, language, default: default.unwrap_or(0) != 0, more }))
}

impl Tagged {
    fn add_to(&self, tags: &mut Tags, prefix: Option<&str>) -> Sure<()> {
        add_values(&self.values, tags, prefix)
    }
}

fn add_values(values: &[Value], tags: &mut Tags, prefix: Option<&str>) -> Sure<()> {
    for value in values {
        let name = match prefix {
            Some(prefix) => format!("{prefix}/{}", value.name),
            None => value.name.clone(),
        };
        let mut names = Vec::new();
        if value.default || value.language.is_none() {
            names.push(name.clone());
        }
        names.extend(value.language.as_ref().map(|language| format!("{name}-{language}")));
        for name in names {
            tags.set(&name, value.value.clone());
            if !value.more.is_empty() {
                add_values(&value.more, tags, Some(&name))?;
            }
        }
    }
    // FFmpeg's own names for two of them, which it gives after every list.
    for (theirs, own) in [("LEAD_PERFORMER", "performer"), ("PART_NUMBER", "track")] {
        if tags.has(theirs) && tags.has(own) {
            return Err(Unsure("two tags of one name"));
        }
        if let Some((name, _)) = tags.0.iter_mut().find(|(name, _)| name.eq_ignore_ascii_case(theirs)) {
            *name = own.to_owned();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fuzz::{self, Bytes, Rng};
    use crate::reader::{ac3, dts, flac, h264, opus, truehd};
    use crate::source::Source;

    fn el(id: u32, parts: &[&[u8]]) -> Vec<u8> {
        let data = parts.concat();
        let id = id.to_be_bytes();
        let id = &id[id.iter().take_while(|byte| **byte == 0).count()..];
        [id, &[0x08], &(data.len() as u32).to_be_bytes(), &data].concat()
    }

    fn n(id: u32, value: u64) -> Vec<u8> {
        el(id, &[&value.to_be_bytes()])
    }

    fn block(track: u8, time: i16, flags: u8, data: &[u8]) -> Vec<u8> {
        el(SIMPLE_BLOCK, &[&[0x80 | track], &time.to_be_bytes(), &[flags], data])
    }

    const KEY: &[u8] = b"\0\0\0\x0B\x65\x88\x84\0\x47\x0D\x64\x09\xD5\xE4\x01";
    const OTHER: &[u8] = b"\0\0\0\x03\x41\x9A\x01";

    /// What a film in H.264 and AC-3 is made of: 20 s, a cluster a second.
    struct Film {
        info: Vec<u8>,
        video: Vec<u8>,
        sound: Vec<u8>,
        /// Its sound's codec, how many channels it has, and its packets,
        /// which are repeated.
        codec: &'static str,
        channels: u64,
        heard: Vec<Vec<u8>>,
        /// More lists, before the clusters and after them.
        before: Vec<u8>,
        after: Vec<u8>,
        /// When its sound starts, in s.
        sound_from: i64,
        /// How long each picture says it lasts, in ms.
        picture: Option<u64>,
        /// Whether the cues list its key frames.
        cues: bool,
    }

    impl Default for Film {
        fn default() -> Self {
            Film {
                info: [n(TIMESTAMP_SCALE, 1_000_000), el(0x4489, &[&20_040f64.to_be_bytes()])].concat(),
                video: [
                    n(DEFAULT_DURATION, 40_000_000),
                    el(0xE0, &[&n(0xB0, 320), &n(0xBA, 180), &n(0x54B0, 16), &n(0x54BA, 9), &n(0x54B2, 3)]),
                    el(CODEC_PRIVATE, &[h264::tests::PRIVATE]),
                    el(0x536E, &[b"A film"]),
                ]
                .concat(),
                sound: [n(0x88, 0), el(0x22_B59C, &[b"fre"])].concat(),
                codec: "A_AC3",
                channels: 6,
                heard: vec![ac3::tests::frame(ac3::tests::FILM, 896)],
                before: Vec::new(),
                after: Vec::new(),
                sound_from: 0,
                picture: None,
                cues: true,
            }
        }
    }

    impl Film {
        fn file(&self) -> Vec<u8> {
            let video = [n(TRACK_NUMBER, 1), n(TRACK_UID, 11), n(TRACK_TYPE, 1), el(CODEC_ID, &[b"V_MPEG4/ISO/AVC"])];
            let sound =
                [n(TRACK_NUMBER, 2), n(TRACK_UID, 12), n(TRACK_TYPE, 2), el(CODEC_ID, &[self.codec.as_bytes()])];
            let rate = el(0xE1, &[&el(0xB5, &[&48_000f64.to_be_bytes()]), &n(0x9F, self.channels), &n(0x6264, 16)]);
            let tracks = el(
                TRACKS,
                &[
                    &el(TRACK_ENTRY, &[&video.concat(), &self.video]),
                    &el(TRACK_ENTRY, &[&sound.concat(), &rate, &self.sound]),
                ],
            );
            let mut heard = self.heard.iter().cycle();
            let (mut clusters, mut cues) = (Vec::new(), Vec::new());
            let front = [el(INFO, &[&self.info]), tracks, self.before.clone()].concat();
            // The seek head, which is as long whatever it says.
            let seek = |cues: u64, after: u64| {
                let entry = |id: u32, at: u64| el(SEEK, &[&el(SEEK_ID, &[&id.to_be_bytes()]), &n(SEEK_POSITION, at)]);
                let after = match self.after.first_chunk().map(|id| u32::from_be_bytes(*id)) {
                    None | Some(CLUSTER) => Vec::new(),
                    Some(id) => entry(id, after),
                };
                let cues = if self.cues { entry(CUES, cues) } else { Vec::new() };
                el(SEEK_HEAD, &[&cues, &after])
            };
            let first = (seek(0, 0).len() + front.len()) as u64;
            for second in 0..20i64 {
                let at = first + clusters.len() as u64;
                let mut blocks = n(CLUSTER_TIMESTAMP, second as u64 * 1000);
                for nth in 0..25 {
                    let (data, key) = if nth == 0 && second % 5 == 0 { (KEY, KEYFRAME) } else { (OTHER, 0) };
                    let picture = block(1, nth * 40, key, data);
                    blocks.extend(match self.picture {
                        None => picture,
                        Some(lasts) => {
                            let others = if key == 0 { n(REFERENCE_BLOCK, 1) } else { Vec::new() };
                            // (Without the element's head, and its flag.)
                            let data = [&picture[6..9], &[0], data].concat();
                            el(BLOCK_GROUP, &[&el(BLOCK, &[&data]), &n(BLOCK_DURATION, lasts), &others])
                        }
                    });
                    if second >= self.sound_from {
                        blocks.extend(block(2, nth * 40, KEYFRAME, heard.next().unwrap()));
                    }
                }
                clusters.extend(el(CLUSTER, &[&blocks]));
                if second % 5 == 0 {
                    let place = el(CUE_TRACK_POSITIONS, &[&n(CUE_TRACK, 1), &n(CUE_CLUSTER_POSITION, at)]);
                    cues.extend(el(CUE_POINT, &[&n(CUE_TIME, second as u64 * 1000), &place]));
                }
            }
            let at = first + clusters.len() as u64;
            let cues = if self.cues { el(CUES, &[&cues]) } else { Vec::new() };
            let header = el(EBML, &[&el(0x4282, &[b"matroska"])]);
            let seek = seek(at, at + cues.len() as u64);
            [header, el(SEGMENT, &[&seek, &front, &clusters, &cues, &self.after])].concat()
        }
    }

    /// `file`, in a folder that goes with what this gives.
    fn written_out(file: &[u8]) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = crate::testing::tempdir();
        let path = dir.path().join("film.mkv");
        std::fs::write(&path, file).unwrap();
        (dir, path)
    }

    fn open(file: &[u8]) -> Sure<(Mkv, RawOutput)> {
        let (_dir, path) = written_out(file);
        open_at(&path)
    }

    fn open_at(path: &std::path::Path) -> Sure<(Mkv, RawOutput)> {
        let mut file = Mkv::open(Window::new(Source::open(path).unwrap(), MOST_READ).unwrap())?;
        let said = file.streams()?;
        Ok((file, said))
    }

    /// What the headers of `file` say.
    fn headers_of(file: &[u8]) -> Sure<crate::probe::RawOutput> {
        let (_dir, path) = written_out(file);
        crate::reader::headers::read(&path)
    }

    /// Files that are left to ffprobe where there is one.
    #[test]
    fn headers_say_what_plays() {
        let chapter = [n(0x73C4, 1), n(0x91, 0), n(0x92, 5_000_000_000), el(0x80, &[&el(0x85, &[b"One"])])].concat();
        let film = Film {
            codec: "A_AAC",
            sound: [n(0x88, 0), el(0x22_B59C, &[b"fre"]), el(0x536E, &[b"Loud"]), n(0x7F7F, 1)].concat(),
            before: el(CHAPTERS, &[&el(0x45B9, &[&el(0xB6, &[&chapter])])]),
            ..Default::default()
        };
        assert!(open(&film.file()).is_err());
        let said = headers_of(&film.file()).unwrap();
        let [video, sound] = &said.streams[..] else { panic!("{} streams", said.streams.len()) };
        assert_eq!((video.codec_name.as_deref(), video.pix_fmt.as_deref()), (Some("h264"), Some("yuv420p")));
        assert_eq!((video.width, video.height, video.index), (Some(320), Some(180), 0));
        assert_eq!(
            (video.avg_frame_rate.as_deref(), &video.tags["title"][..]),
            (Some("1000000000/40000000"), "A film")
        );
        assert_eq!((sound.codec_name.as_deref(), sound.channels, sound.index), (Some("aac"), Some(6), 1));
        assert_eq!((sound.sample_rate.as_deref(), &sound.tags["language"][..]), (Some("48000"), "fre"));
        assert_eq!((sound.tags["title"].as_str(), sound.disposition["default"]), ("Loud", 0));
        assert_eq!(said.chapters[0].tags["title"], "One");
        assert_eq!(said.format.unwrap().duration.as_deref(), Some("20.040000"));
        // In fields, and in a codec whose private data isn't read.
        let fields = el(0xE0, &[&n(0xB0, 720), &n(0xBA, 576), &n(0x9A, 1)]);
        let said = headers_of(&Film { video: fields, ..film }.file()).unwrap();
        assert_eq!((said.streams[0].width, said.streams[0].field_order.as_deref()), (Some(720), Some("tt")));
        assert!(headers_of(b"RIFF\x10\0\0\0AVI LIST").is_err());
    }

    fn why_not(film: Film) -> &'static str {
        match open(&film.file()) {
            Ok(_) => "it's certain",
            Err(Unsure(why)) => why,
        }
    }

    #[test]
    fn a_film_is_read() {
        let tag = |id: u32, uid: u64, name: &str, value: &str| {
            let value = el(SIMPLE_TAG, &[&el(TAG_NAME, &[name.as_bytes()]), &el(TAG_STRING, &[value.as_bytes()])]);
            el(TAG, &[&el(TARGETS, &[&n(id, uid)]), &value])
        };
        let chapter = |uid: u64, start: u64, title: &str| {
            el(0xB6, &[&n(0x73C4, uid), &n(0x91, start * 1_000_000_000), &el(0x80, &[&el(0x85, &[title.as_bytes()])])])
        };
        let film = Film {
            before: el(CHAPTERS, &[&el(0x45B9, &[&chapter(5, 0, "One"), &chapter(6, 8, "Two")])]),
            after: el(TAGS, &[&tag(TAG_TRACK_UID, 12, "BPS", "224000"), &tag(0x68CA, 50, "ARTIST", "Someone")]),
            ..Default::default()
        };
        let (mut file, said) = open(&film.file()).unwrap();
        let [video, sound] = &said.streams[..] else { panic!("{} streams", said.streams.len()) };
        assert_eq!((video.codec_name.as_deref(), video.profile.as_deref()), (Some("h264"), Some("High")));
        assert_eq!((video.width, video.height, video.has_b_frames), (Some(320), Some(180), Some(2)));
        assert_eq!(
            (video.avg_frame_rate.as_deref(), video.sample_aspect_ratio.as_deref()),
            (Some("25/1"), Some("1:1"))
        );
        assert_eq!((video.tags["title"].as_str(), video.disposition["default"]), ("A film", 1));
        // What a track that names no language is in.
        assert_eq!(video.tags["language"], "eng");
        assert_eq!((sound.codec_name.as_deref(), sound.channel_layout.as_deref()), (Some("ac3"), Some("5.1(side)")));
        assert_eq!((sound.bit_rate.as_deref(), sound.tags["BPS"].as_str()), (Some("224000"), "224000"));
        assert_eq!((sound.tags["language"].as_str(), sound.disposition["default"]), ("fre", 0));
        let format = said.format.unwrap();
        assert_eq!((format.duration.as_deref(), format.start_time.as_deref()), (Some("20.040000"), Some("0.000000")));
        assert_eq!(format.tags["ARTIST"], "Someone");
        let chapters: Vec<_> = said.chapters.iter().map(|c| (c.start_time.clone(), c.end_time.clone())).collect();
        let time = |time: &str| Some(time.to_owned());
        assert_eq!(chapters, [(time("0.000000"), time("8.000000")), (time("8.000000"), time("20.040000"))]);
        assert_eq!(file.last_packets(0, 19_000, false).unwrap(), HashMap::from([(0, 20_000), (1, 19_992)]));
        // A part ends 11 s past where it is looked for.
        assert_eq!(file.last_packets(0, 1_000, true).unwrap(), HashMap::from([(0, 12_000), (1, 11_992)]));
        // Without cues the key frames are looked for.
        let (mut file, _) = open(&Film { cues: false, ..Default::default() }.file()).unwrap();
        assert_eq!(file.last_packets(0, 19_000, false).unwrap(), HashMap::from([(0, 20_000), (1, 19_992)]));
    }

    #[test]
    fn a_films_sound_is_read() {
        let read = |codec: &'static str, channels: u64, private: &[u8], heard: Vec<Vec<u8>>| {
            let sound = if private.is_empty() { Vec::new() } else { el(CODEC_PRIVATE, &[private]) };
            let (mut file, said) = open(&Film { codec, channels, sound, heard, ..Default::default() }.file())?;
            let sound = said.streams.into_iter().nth(1).unwrap();
            let name = [sound.codec_name, sound.profile, sound.channel_layout].map(Option::unwrap_or_default).join(" ");
            Ok((name, sound.bit_rate, file.last_packets(0, 19_000, false)?[&1]))
        };
        let said =
            |name: &str, bit_rate: Option<&str>, end: i64| Ok((name.to_owned(), bit_rate.map(str::to_owned), end));
        let (core, flac) = (dts::tests::core(1024), flac::tests::frame);
        assert_eq!(read("A_DTS", 6, &[], vec![core.clone()]), said("dts DTS 5.1(side)", Some("768000"), 19_970));
        assert_eq!(read("A_TRUEHD", 6, &[], truehd::tests::units().into()), said("truehd  5.1(side)", None, 19_960));
        // How long the last packet is, the 500th.
        let frames = vec![flac(0), flac(0), flac(0), flac(96)];
        assert_eq!(read("A_FLAC", 2, &flac::tests::PRIVATE, frames), said("flac  stereo", None, 19_962));
        let packets = vec![vec![0xFC, 1, 2], vec![0xFD, 1, 2]];
        assert_eq!(read("A_OPUS", 2, &opus::tests::PRIVATE, packets), said("opus  stereo", None, 20_000));
        let samples = vec![vec![0; 4800], vec![0; 9600]];
        assert_eq!(read("A_PCM/INT/LIT", 2, &[], samples), said("pcm_s16le  ", Some("1536000"), 20_010));
        // One that turns into something else.
        assert_eq!(
            read("A_DTS", 6, &[], vec![core, vec![0; 99]]).err().map(|Unsure(why)| why),
            Some("sound that changes")
        );
    }

    #[test]
    fn what_isnt_certain_is_left() {
        let film = Film::default;
        assert_eq!(why_not(film()), "it's certain");
        assert_eq!(why_not(Film { sound_from: 3, ..film() }), "it's certain");
        assert_eq!(why_not(Film { sound_from: 7, ..film() }), "a track that starts late");
        // Pictures that say they last twice as long as they do.
        let pictures =
            [n(DEFAULT_DURATION, 80_000_000), film().video[n(DEFAULT_DURATION, 0).len()..].to_vec()].concat();
        assert_eq!(why_not(Film { sound_from: 3, video: pictures, ..film() }), "a track that starts late");
        let after = |element: Vec<u8>| Film { after: element, ..film() };
        assert_eq!(why_not(Film { sound_from: 20, ..film() }), "a track without packets");
        assert_eq!(why_not(Film { info: n(TIMESTAMP_SCALE, 1_000_000), ..film() }), "no duration");
        assert_eq!(why_not(Film { before: el(0xFD, &[]), ..film() }), "an element that isn't known");
        let more = |sound: Vec<u8>| Film { sound, ..film() };
        assert_eq!(why_not(more(n(0xFD, 1))), "a track's element that isn't known");
        assert_eq!(why_not(more([n(0x88, 1), n(0x88, 0)].concat())), "an element that is there twice");
        assert_eq!(why_not(more(el(0x536E, &[b"\xFF"]))), "a text that isn't UTF-8");
        assert_eq!(why_not(more(n(0x56AA, 20_000_000_000))), "a long delay");
        // No time can be told from such a rate.
        let sound = |rate: f64| {
            let element = |id: u32, rate: f64| el(id, &[&rate.to_be_bytes()]);
            read_sound(&[element(0xB5, 48_000.0), element(OUTPUT_SAMPLING_FREQUENCY, rate)].concat())
        };
        assert!(sound(0.0).is_ok_and(|sound| sound.rate == 48_000.0));
        assert!(sound(96_000.0).is_ok_and(|sound| sound.rate == 96_000.0));
        assert!([-48_000.0, 0.5, 1e9, f64::NAN, f64::INFINITY].into_iter().all(|rate| sound(rate).is_err()));
        // Too many of what each takes memory, and a name that FFmpeg cuts.
        let attached =
            el(ATTACHED_FILE, &[&el(FILE_NAME, &[]), &el(FILE_MIME_TYPE, &[b"image/png"]), &n(FILE_DATA, 1)]);
        assert_eq!(why_not(after(el(ATTACHMENTS, &[&attached.repeat(501)]))), "too many files attached");
        let tag = |name: &[u8]| el(TAG, &[&el(SIMPLE_TAG, &[&el(TAG_NAME, &[name]), &el(TAG_STRING, &[b"1"])])]);
        assert_eq!(why_not(after(el(TAGS, &[&tag(b"A").repeat(4001)]))), "too many tags");
        // (Each in two languages, in one in two, in one in two.)
        let both = |more: &[u8]| {
            el(
                SIMPLE_TAG,
                &[&el(TAG_NAME, &[b"A"]), &el(0x447A, &[b"eng"]), &n(0x4484, 1), &el(TAG_STRING, &[b"1"]), more],
            )
        };
        let nested = |tags: usize| after(el(TAGS, &[&el(TAG, &[&both(&both(&both(&[]).repeat(tags)))])]));
        assert!(open(&nested(400).file()).is_ok());
        assert_eq!(why_not(nested(500)), "too many tags");
        // (A long value under the eight names of three such.)
        let long = |bytes: usize| {
            let value = el(SIMPLE_TAG, &[&el(TAG_NAME, &[b"A"]), &el(TAG_STRING, &[&vec![b'1'; bytes]])]);
            after(el(TAGS, &[&el(TAG, &[&both(&both(&both(&value)))])]))
        };
        assert!(open(&long(500_000).file()).is_ok());
        assert_eq!(why_not(long(530_000)), "tags that say a great deal");
        assert_eq!(why_not(after(el(TAGS, &[&tag(&[b'A'; 101])]))), "a long name of a tag");
        let chapter = el(0xB6, &[&n(0x73C4, 1), &n(0x91, 0)]);
        let chapters = el(CHAPTERS, &[&el(0x45B9, &[&chapter.repeat(1001)])]);
        assert_eq!(why_not(Film { before: chapters, ..film() }), "too many chapters");
        let packed = |how: u64, with: &[u8]| {
            let how = el(CONTENT_COMPRESSION, &[&n(CONTENT_COMP_ALGO, how), with]);
            more(el(CONTENT_ENCODINGS, &[&el(CONTENT_ENCODING, &[&how])]))
        };
        assert_eq!(why_not(packed(0, &[])), "a track that is compressed");
        assert_eq!(why_not(packed(3, &[])), "a way to pack that isn't known");
        // The sound with the id of the video.
        let (mut same, id) = (film().file(), n(TRACK_UID, 12));
        let at = same.windows(id.len()).position(|bytes| bytes == id).unwrap();
        same[at..at + id.len()].copy_from_slice(&n(TRACK_UID, 11));
        assert_eq!(open(&same).err().map(|Unsure(why)| why), Some("two tracks with the same id"));
        let mut short = film().file();
        short.pop();
        assert_eq!(open(&short).err().map(|Unsure(why)| why), Some("a segment that isn't whole"));
    }

    /// FFmpeg gives up the list that a number of over 8 bytes is in, and what
    /// it says, even where nothing is asked of the number.
    #[test]
    fn a_number_that_is_too_long_is_found_wherever_it_is() {
        let film = Film::default;
        let long = |id: u32| el(id, &[&[0; 9]]);
        let track = |element: Vec<u8>| Film { sound: element, ..film() };
        let after = |list: u32, element: Vec<u8>| Film { after: el(list, &[&element]), ..film() };
        let within =
            |ids: &[u32]| ids.iter().rev().skip(1).fold(long(ids[ids.len() - 1]), |inner, id| el(*id, &[&inner]));
        for film in [
            Film { info: [film().info, long(0x2A_D7B1)].concat(), ..film() },
            track(long(0x55EE)),
            track(long(0x55AE)),
            track(within(&[CONTENT_ENCODINGS, CONTENT_ENCODING, 0x5031])),
            Film { video: [film().video, within(&[0x41E4, 0x41F0])].concat(), ..film() },
            after(TAGS, within(&[TAG, TARGETS, 0x68CA])),
            after(CHAPTERS, within(&[0x45B9, 0x45BD])),
            after(CHAPTERS, within(&[0x45B9, 0xB6, 0x98])),
            after(ATTACHMENTS, within(&[ATTACHED_FILE, 0x46AE])),
            Film { cues: false, ..after(CUES, within(&[CUE_POINT, CUE_TRACK_POSITIONS, 0xB2])) },
        ] {
            assert_eq!(why_not(film), "a number of an odd length");
        }
        // And one that is long enough, but can't be.
        assert_eq!(why_not(Film { channels: 65, ..film() }), "an unusual sound");
        assert_eq!(why_not(Film { channels: 1 << 31, ..film() }), "an unusual sound");
    }

    /// FFmpeg also counts pictures by the rate the container says, where they
    /// say how long each lasts.
    #[test]
    fn a_wrong_rate_hides_a_sound_that_starts_late() {
        let why = |each: u64| {
            let rest = Film::default().video[n(DEFAULT_DURATION, 0).len()..].to_vec();
            let video = [n(DEFAULT_DURATION, each), rest].concat();
            why_not(Film { sound_from: 3, video, picture: Some(40), ..Default::default() })
        };
        assert_eq!((why(40_000_000), why(80_000_000)), ("it's certain", "a track that starts late"));
    }

    #[test]
    fn a_time_past_all_times_is_refused() {
        let late = el(CLUSTER, &[&n(CLUSTER_TIMESTAMP, 1 << 62), &block(1, 0, KEYFRAME, KEY)]);
        let (mut file, _) = open(&Film { after: late, ..Default::default() }.file()).unwrap();
        assert_eq!(file.last_packets(0, 19_000, false), Err(Unsure("a time past all times")));
    }

    #[test]
    fn a_film_that_says_it_lasts_for_ages_has_no_bit_rate() {
        let long = [n(TIMESTAMP_SCALE, 1_000_000), el(0x4489, &[&1e10f64.to_be_bytes()])].concat();
        let (_, said) = open(&Film { info: long, ..Default::default() }.file()).unwrap();
        assert_eq!(said.format.unwrap().bit_rate, None);
    }

    #[test]
    fn what_fills_a_file_after_its_segment_is_passed_over() {
        let film = Film::default().file();
        let why = |after: &[u8]| {
            let whole = [&film[..], after].concat();
            let read = open(&whole).and_then(|(mut file, said)| {
                assert_eq!(said.format.and_then(|f| f.size), Some(whole.len().to_string()), "all of it");
                file.last_packets(0, 0, false)
            });
            read.err().map_or("it's certain", |Unsure(why)| why)
        };
        assert_eq!(why(&[]), "it's certain");
        assert_eq!(why(&el(VOID, &[&[7; 128]])), "it's certain");
        assert_eq!(why(&[el(VOID, &[&[7; 9]]), el(CRC_32, &[&[7; 4]]), vec![0; 300]].concat()), "it's certain");
        assert_eq!(
            why(&el(VOID, &[&[7; 9], &CLUSTER.to_be_bytes(), &[7; 9]])),
            "what looks like more after the segment"
        );
        assert_eq!(why(&el(VOID, &[&[7; 128]])[..50]), "something else after the segment");
        assert_eq!(why(&[0, 0, 0, 1]), "something else after the segment");
        assert_eq!(why(&film), "something else after the segment");
    }

    #[test]
    fn laces_are_taken_apart() {
        // Three of 300, 2 and 3 bytes, as Xiph and EBML have them, and three
        // of a size.
        assert_eq!(lace_sizes(&[2, 255, 45, 2], 4 + 305, 1), Some(vec![300, 2, 3]));
        assert_eq!(lace_sizes(&[2, 0x41, 0x2C, 0x5E, 0xD5], 5 + 305, 3), Some(vec![300, 2, 3]));
        assert_eq!(lace_sizes(&[2], 1 + 306, 2), Some(vec![102; 3]));
        assert_eq!(lace_sizes(&[2], 1 + 305, 2), None);
        assert_eq!(lace_sizes(&[2, 255, 45, 2], 4 + 301, 1), None);
        assert_eq!(lace_sizes(&[2, 0x41, 0x2C, 0x40, 0], 5 + 305, 3), None);
        assert_eq!(lace_sizes(&[], 0, 1), None);
        assert_eq!(lace_sizes(&[1, 2, 3], 3, 0), Some(vec![3]));
    }

    #[test]
    fn dates_are_written_as_ffmpeg_does() {
        let written = |ns: i64| date(&ns.to_be_bytes()).ok();
        assert_eq!(written(0).as_deref(), Some("2001-01-01T00:00:00.000000Z"));
        assert_eq!(written(700_000_000_123_456_789).as_deref(), Some("2023-03-08T20:26:40.123456Z"));
        // The last day of a leap year.
        assert_eq!(written(757_382_399_999_999_999).as_deref(), Some("2024-12-31T23:59:59.999999Z"));
        assert_eq!((written(i64::MIN), date(&[1]).is_ok()), (None, false));
    }

    #[test]
    fn hostile_files_are_refused_or_read() {
        let seeds = [
            Film::default().file(),
            Film { cues: false, sound_from: 2, ..Default::default() }.file(),
            Film { after: el(TAGS, &[&el(TAG, &[&el(SIMPLE_TAG, &[&el(TAG_NAME, &[b"A"])])])]), ..Default::default() }
                .file(),
        ];
        // Mostly where the lists are, which the clusters are much longer than.
        let input = move |rng: &mut Rng| {
            let seed = &seeds[rng.below(seeds.len())];
            let (head, rest) = seed.split_at(if rng.one_in(4) { seed.len() } else { 1500 });
            Bytes([&rng.mutate(head), rest].concat())
        };
        let limit = |file: &Bytes| (32 << 20) + 64 * file.0.len();
        fuzz::check("Matroska files for the reader", 1000, input, limit, |file| {
            let (_dir, path) = written_out(&file.0);
            if let Ok((mut file, _)) = open_at(&path) {
                let _ = file.first_frames();
                let _ = file.last_packets(0, 19_000, false);
                let _ = file.last_packets(0, 1_000, true);
            }
            let _ = crate::reader::headers::read(&path);
        });
    }
}
