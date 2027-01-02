// SPDX-License-Identifier: AGPL-3.0-only
//! MP4, MOV and their kin, as FFmpeg, GPAC, phones and stores write them
//! (ISO/IEC 14496-12 and 14496-14, and Apple's QuickTime File Format): one
//! movie box, which lists every sample of every track.
//!
//! The times are what FFmpeg makes of that list. It takes an edit list as a
//! change to the list itself: the samples before the edit are left out from
//! the last key frame on, and the others' times move to where the edit puts
//! them. It reads the samples in the order they are in the file, as long as
//! no track gets a second ahead.

pub(super) mod headers;

use std::collections::{HashMap, VecDeque};
use std::io::Cursor;

use serde_json::json;

use super::bits::Window;
use super::nal::{Colors, UNSPECIFIED, matrix_name, primaries_name, transfer_name};
use super::{
    Audio, ENOUGH_SOUND, ENOUGH_VIDEO, FIRST_PACKETS, MOST_READ, MOST_SOUND, SURELY_READ, SURELY_UNREAD, Shown, Sure,
    Tags, Unsure, Video, all_differ, milliseconds, once, reduce, rescale, seconds, text, written,
};
use crate::mp4::{self, BoxHead, Edit, Fields, Samples};
use crate::probe::{RawChapter, RawFormat, RawOutput, RawStream};

const MOST_TRACKS: usize = 64;
/// Most samples of all tracks together: three hours of film with three
/// sounds.
const MOST_SAMPLES: usize = 2_000_000;
/// Most boxes in the file itself, each of which may take a read of its own.
const MOST_BOXES: usize = 100;
/// Most tags in one list, and of one thing.
const MOST_TAGS: usize = 500;
/// Most chapters, each of which may take a read of its own.
const MOST_CHAPTERS: usize = 1000;
/// Most bytes of the chapters' names together.
const MOST_NAMES: u64 = 1 << 20;
/// Packets among which one of the video's has surely been seen by the probe,
/// which looks at the times of the first 128.
const SURELY_TIMED: usize = 100;
/// How far ahead of another a track may be, where its sample comes first in
/// the file (µs).
const AHEAD: u64 = 1_000_000;
/// From 1904, which dates are counted from, to 1970 (s).
const FROM_1904: i64 = 2_082_844_800;

impl From<&'static str> for Unsure {
    fn from(why: &'static str) -> Self {
        Unsure(why)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Video,
    Audio,
    Subtitle,
    /// The names of the chapters, which aren't shown as a stream's packets.
    Chapters,
    /// A cover, which is a stream too, without samples.
    Cover,
}

impl Kind {
    /// Whether what is known of the file comes from it: of the others, only
    /// how long they are.
    fn leads(self) -> bool {
        matches!(self, Kind::Video | Kind::Audio)
    }
}

/// What bounds a track's lists.
#[derive(Clone, Copy)]
struct Bounds {
    /// How long the file is, which its samples must be in.
    file: u64,
    /// How many samples there may still be.
    samples: usize,
}

/// A sample, as FFmpeg lists it.
#[derive(Clone, Copy, Debug)]
struct Sample {
    /// Where it is in the file.
    at: u64,
    /// When it is decoded.
    dts: i64,
    size: u32,
    lasts: u32,
    /// How much later than it is decoded it is shown.
    later: i32,
    key: bool,
    /// Outside the edit: only decoded for those that are shown.
    dropped: bool,
}

struct Track {
    kind: Kind,
    id: u32,
    enabled: bool,
    codec: &'static str,
    private: Vec<u8>,
    shown: Option<Shown>,
    /// How the picture is laid on the screen, where that isn't as it is.
    laid: Option<Matrix>,
    video: Option<Video>,
    audio: Option<Audio>,
    tags: Tags,
    /// The tracks it names as those of the chapters.
    chapters: Vec<u32>,
    /// Ticks in a second, which its times are in.
    scale: u64,
    lasts: i64,
    /// When it starts, where that is known without its packets.
    starts: Option<i64>,
    samples: Vec<Sample>,
    /// Whether its samples say how much later they are shown, and what is
    /// taken from all times for those that say "before".
    reorders: bool,
    shift: i64,
    /// The first time shown, as the edit list leaves it.
    first: i64,
    /// Its frames in a second, and its bits.
    rate: (u64, u64),
    bit_rate: u64,
}

/// Where the reading of the file is.
struct Walk {
    /// The next sample of each track, and when it is decoded (µs).
    next: Vec<(usize, i64)>,
    /// Packets that only come out with the next of their track.
    held: Vec<Option<usize>>,
    ready: VecDeque<(usize, usize)>,
}

/// What the movie says of itself, apart from its tracks.
#[derive(Default)]
struct Said {
    tags: Tags,
    chapters: Vec<Chapter>,
    /// What its covers are in.
    covers: Vec<&'static str>,
}

/// A chapter: its number, when it starts and ends in ticks, of which there
/// are so many a second, and its title.
struct Chapter {
    id: usize,
    start: i64,
    end: Option<i64>,
    scale: u64,
    title: String,
}

pub struct Mp4 {
    window: Window,
    tracks: Vec<Track>,
    /// The video's first packets, where they are.
    first: Vec<(u64, u64)>,
}

impl Mp4 {
    pub fn open(window: Window) -> Self {
        Self { window, tracks: Vec::new(), first: Vec::new() }
    }

    /// Reads all that ffprobe says of its streams, its format and its
    /// chapters.
    pub fn streams(&mut self) -> Sure<RawOutput> {
        let (brands, movie) = self.top_level()?;
        let mut said = Said::default();
        let quicktime = read_brands(&brands, &mut said.tags)?;
        let mut movie = Movie::new(&movie);
        let (mut header, mut told) = (None, None);
        for part in movie.parts()? {
            let body = movie.body(&part);
            match &part.kind {
                b"mvhd" => once(&mut header, Header::read(body)?)?,
                b"trak" if self.tracks.len() < MOST_TRACKS => {
                    let header = header.as_ref().ok_or(Unsure("a track before the movie's header"))?;
                    let listed: usize = self.tracks.iter().map(|t| t.samples.len()).sum();
                    let bounds = Bounds { file: self.window.len(), samples: MOST_SAMPLES - listed };
                    self.tracks.push(Track::read(&mut movie, &part, header, quicktime, bounds)?);
                }
                // (FFmpeg takes only some of its tags then.)
                b"udta" if self.tracks.is_empty() => return Err(Unsure("tags before the tracks")),
                b"udta" => {
                    once(&mut told, ())?;
                    read_user_data(&mut movie, &part, &mut said)?;
                    // (Each is a stream from there on.)
                    let covers = said.covers.drain(..);
                    self.tracks.extend(covers.map(Track::cover));
                    if self.tracks.len() > MOST_TRACKS {
                        return Err(Unsure("too many tracks"));
                    }
                }
                b"iods" | b"free" | b"skip" => {}
                b"mvex" => return Err(Unsure("a file in fragments")),
                _ => return Err(Unsure("a movie's box that isn't known")),
            }
        }
        let header = header.ok_or(Unsure("a movie without a header"))?;
        said.tags.set("creation_time", header.made);
        if self.tracks.iter().filter(|t| t.kind == Kind::Video).count() > 1 {
            return Err(Unsure("more than one video"));
        }
        if !self.tracks.iter().any(|t| t.kind.leads()) {
            return Err(Unsure("neither video nor sound"));
        }
        if !all_differ(self.tracks.iter().filter(|t| t.kind != Kind::Cover).map(|t| u64::from(t.id))) {
            return Err(Unsure("two tracks with the same number"));
        }
        self.read_chapters(&mut said.chapters)?;
        let (start, lasts) = self.first_packets()?;
        let size = self.window.len();
        let bit_rate = Some((size as f64 * 8.0 * 1_000_000.0 / lasts as f64) as i64).filter(|rate| *rate > 0);
        Ok(RawOutput {
            frames: Vec::new(),
            streams: self.tracks.iter().enumerate().map(|(i, t)| t.stream(i)).collect::<Sure<_>>()?,
            format: Some(RawFormat {
                format_name: Some("mov,mp4,m4a,3gp,3g2,mj2".into()),
                duration: Some(seconds(lasts, (1, 1_000_000))),
                start_time: Some(seconds(start, (1, 1_000_000))),
                bit_rate: bit_rate.map(|rate| rate.to_string()),
                size: Some(size.to_string()),
                tags: said.tags.into_map(),
            }),
            chapters: shown_chapters(said.chapters, start.saturating_add(lasts))?,
            packets: Vec::new(),
        })
    }

    /// The file's own boxes: what it says it is, and its movie box. What they
    /// hold must be all there is.
    fn top_level(&mut self) -> Sure<(Vec<u8>, Vec<u8>)> {
        let (mut brands, mut movie, mut media) = (None, None, false);
        let (mut at, end) = (0, self.window.len());
        for _ in 0..MOST_BOXES {
            if at == end {
                let (Some(brands), Some(movie), true) = (brands, movie, media) else {
                    return Err(Unsure("a file without its movie, or its media"));
                };
                return Ok((brands, movie));
            }
            let cut = Unsure("a file that is cut short");
            let head = self.window.bytes(at, 8).ok_or(cut)?;
            let kind = [head[4], head[5], head[6], head[7]];
            let (size, header) = match u32::from_be_bytes([head[0], head[1], head[2], head[3]]) {
                0 => (end - at, 8),
                1 => {
                    let size = self.window.bytes(at + 8, 8).ok_or(cut)?;
                    (u64::from_be_bytes(size.try_into().unwrap_or_default()), 16)
                }
                size => (u64::from(size), 8),
            };
            let next = at.checked_add(size).filter(|next| *next <= end).ok_or(cut)?;
            let size = size.checked_sub(header).ok_or(Unsure("a box smaller than its head"))?;
            let whole = |window: &mut Window| {
                let body = usize::try_from(size).ok().and_then(|size| window.bytes(at + header, size));
                body.map(<[u8]>::to_vec).ok_or(Unsure("a movie box that is too long"))
            };
            match &kind {
                b"ftyp" if at == 0 => brands = Some(whole(&mut self.window)?),
                b"moov" => once(&mut movie, whole(&mut self.window)?)?,
                b"mdat" => media |= size > 0,
                b"free" | b"skip" if at > 0 => {}
                b"wide" if at > 0 && size == 0 => {}
                _ => return Err(Unsure("a box that isn't known")),
            }
            at = next;
        }
        Err(Unsure("too many boxes"))
    }

    /// Reads the names of the chapters from the track that has them, which a
    /// track names. They replace those the movie lists.
    fn read_chapters(&mut self, chapters: &mut Vec<Chapter>) -> Sure<()> {
        // (The last track that names any does.)
        let named = self.tracks.iter().rev().map(|track| &track.chapters).find(|named| !named.is_empty());
        let (mut count, mut bytes) = (0, 0);
        for id in named.cloned().unwrap_or_default() {
            let Some(track) = self.tracks.iter_mut().find(|t| t.kind != Kind::Cover && t.id == id) else {
                continue;
            };
            if track.kind != Kind::Subtitle {
                return Err(Unsure("chapters that aren't named in a text"));
            }
            count += track.samples.len();
            bytes += track.samples.iter().map(|sample| u64::from(sample.size)).sum::<u64>();
            if count > MOST_CHAPTERS || bytes > MOST_NAMES {
                return Err(Unsure("too many chapters"));
            }
            track.kind = Kind::Chapters;
            for (id, sample) in track.samples.iter().enumerate() {
                let end = track.samples.get(id + 1).map_or(track.lasts, |next| next.dts);
                let end = Some(end).filter(|end| *end >= sample.dts);
                // (Its length, and as much as that can say.)
                let text = self.window.bytes(sample.at, sample.size.min(2 + 0xFFFF) as usize);
                let text = text.ok_or(Unsure("a chapter's name that isn't there"))?;
                let Some((size, title)) = text.split_first_chunk().map(|(n, t)| (u16::from_be_bytes(*n), t)) else {
                    continue;
                };
                // (Those that are cut short aren't taken.)
                let Some(title) = title.get(..usize::from(size)) else {
                    continue;
                };
                if matches!(title, [0xFE, 0xFF, ..] | [0xFF, 0xFE, ..]) {
                    return Err(Unsure("a chapter's name in UTF-16"));
                }
                let chapter = Chapter { id, start: sample.dts, end, scale: track.scale, title: self::text(title)? };
                match chapters.iter_mut().find(|known| known.id == id) {
                    Some(known) => *known = chapter,
                    None => chapters.push(chapter),
                }
            }
        }
        Ok(())
    }

    /// Goes through the packets FFmpeg reads to know the tracks, and maybe
    /// past them: each of what is known of a track from its packets is only
    /// known where it makes no difference how far FFmpeg reads. Gives when
    /// the file starts and how long it lasts (µs).
    fn first_packets(&mut self) -> Sure<(i64, i64)> {
        let mut walk = self.walk(&vec![0; self.tracks.len()])?;
        let mut seen = vec![0usize; self.tracks.len()];
        let (mut bytes, mut latest, mut began) = (0, 0, None);
        let (mut count, mut moved) = (0, None);
        while let Some((index, nth)) = self.next_sample(&mut walk)? {
            let track = &mut self.tracks[index];
            let sample = track.samples[nth];
            let time = rescale(sample.dts, 1000, track.scale)?;
            if track.kind == Kind::Chapters {
                continue;
            }
            count += 1;
            seen[index] += 1;
            if track.kind == Kind::Subtitle {
                bytes += u64::from(sample.size);
                continue;
            }
            latest = latest.max(time.saturating_sub(*began.get_or_insert(time)));
            // (It also goes by how many frames there are, which in a video
            // with a long wait in it are further apart than the first ones.)
            if track.kind == Kind::Video {
                latest = latest.max(rescale(seen[index] as i64, 1000 * track.rate.1, track.rate.0)?);
            }
            if nth < track.needs() && (bytes >= SURELY_READ.0 || latest >= SURELY_READ.1) {
                return Err(Unsure("a track that starts late"));
            }
            let place = (sample.at, u64::from(sample.size));
            match &track.video {
                Some(video) => {
                    if moved.is_none() && track.shown_at(nth) != sample.dts {
                        moved = Some(count);
                    }
                    if self.first.len() < FIRST_PACKETS {
                        self.first.push(place);
                    }
                    let picture = video.picture(&mut self.window, place)?;
                    if nth == 0 && !(sample.key && picture.key) {
                        return Err(Unsure("a video that doesn't start with a key frame"));
                    }
                    if picture.both_ways && video.reorder()? == 0 {
                        return Err(Unsure("frames shown in an order that isn't said"));
                    }
                }
                None => track.hear(&mut self.window, place, nth == 0)?,
            }
            bytes += u64::from(sample.size);
            let enough = self.tracks.iter().zip(&seen).all(|(track, seen)| match track.kind {
                Kind::Video => *seen >= ENOUGH_VIDEO,
                Kind::Audio => *seen >= ENOUGH_SOUND,
                Kind::Subtitle | Kind::Chapters | Kind::Cover => true,
            });
            if enough || bytes > SURELY_UNREAD.0 || latest > SURELY_UNREAD.1 {
                break;
            }
        }
        if self.tracks.iter().zip(&seen).any(|(track, seen)| *seen < track.needs()) {
            return Err(Unsure("a track without packets"));
        }
        if let Some(track) = self.tracks.iter().find(|t| t.kind == Kind::Video) {
            let reorders = track.video.as_ref().is_some_and(|video| video.reorder().is_ok_and(|frames| frames > 0));
            // The probe has frames decoded where the packets' times look like
            // they aren't those they're shown at.
            if reorders && moved.is_none_or(|nth| nth > SURELY_TIMED) {
                return Err(Unsure("frames that may carry the times they are decoded at"));
            }
            // (FFmpeg counts them from the times then.)
            if !reorders && track.goes_back() {
                return Err(Unsure("frames shown in an order that isn't said"));
            }
        }
        let known = timings(&self.tracks, |track| track.starts)?;
        // Subtitles may have been come to, or not.
        let packets = |track: &Track| {
            let comes = track.kind == Kind::Subtitle && !track.samples.is_empty();
            track.starts.or_else(|| comes.then(|| track.shown_at(0)))
        };
        if timings(&self.tracks, packets)? != known {
            return Err(Unsure("subtitles the file's length hangs on"));
        }
        Ok(known)
    }

    /// What its first video frames carry, as ffprobe shows it.
    pub fn first_frames(&mut self) -> Sure<String> {
        self.window.allow(MOST_READ);
        let track = self.tracks.iter().find(|t| t.kind == Kind::Video).ok_or(Unsure("no video"))?;
        let (Some(video), Some(shown)) = (&track.video, &track.shown) else {
            return Err(Unsure("no video"));
        };
        if track.samples.iter().take(FIRST_PACKETS).any(|sample| sample.dropped) {
            return Err(Unsure("a video whose first frames aren't shown"));
        }
        video.first_frames(&mut self.window, &self.first, shown)
    }

    /// When the last packet of each stream ends (ms from `start`), as
    /// ffprobe's packets from `from` on say, to the file's end or a `part`.
    pub fn last_packets(&mut self, start: i64, from: i64, part: bool) -> Sure<HashMap<i64, i64>> {
        self.window.allow(MOST_READ);
        // (A time before 0 isn't asked for.)
        let target = from.saturating_add(start).max(0).checked_mul(1000).ok_or(Unsure("a time past all times"))?;
        let video = self.tracks.iter().position(|t| t.kind == Kind::Video).ok_or(Unsure("no video"))?;
        let scale = self.tracks[video].scale;
        let found = self.tracks[video].seek(rescale(target, scale, 1_000_000)?, target > 0)?;
        let key = self.tracks[video].samples[found].dts;
        let mut places = Vec::new();
        for (index, track) in self.tracks.iter().enumerate() {
            places.push(match track.kind {
                Kind::Cover => 0,
                _ if index == video => found,
                _ => track.seek(rescale(key, track.scale, scale)?, target > 0)?,
            });
        }
        let mut walk = self.walk(&places)?;
        let mut ends: HashMap<i64, i64> = HashMap::new();
        let mut last = vec![None; self.tracks.len()];
        // FFmpeg stops at the first packet from here on.
        let until = target.saturating_add(crate::probe::length_read(part) * 1000);
        // Covers come before everything else, at no time but the start.
        for (index, _) in self.tracks.iter().enumerate().filter(|(_, track)| track.kind == Kind::Cover) {
            ends.insert(index as i64, -start);
        }
        while let Some((index, nth)) = self.next_packet(&mut walk)? {
            let track = &self.tracks[index];
            let (shown, tick) = (track.shown_at(nth), (1, track.scale));
            if rescale(shown, 1_000_000, track.scale)? >= until {
                break;
            }
            // FFmpeg takes how long a packet of E-AC-3 lasts from the one
            // before it, where no other comes after it.
            let lone = track.codec == "eac3" && places[index] == nth && nth + 1 == track.samples.len();
            last[index] = Some(nth);
            let end = milliseconds(shown, tick)?
                .saturating_add(milliseconds(if lone { 0 } else { track.lasts(nth)? }, tick)?)
                .saturating_sub(start)
                .clamp(-crate::plan::MAX_DURATION_MS, crate::plan::MAX_DURATION_MS);
            ends.entry(index as i64).and_modify(|last| *last = end.max(*last)).or_insert(end);
        }
        // A sound whose packets say how long they last still says the same.
        for (index, nth) in last.into_iter().enumerate() {
            let track = &mut self.tracks[index];
            let sample = nth.and_then(|nth: usize| track.samples.get(nth).copied());
            if let (Some(sample), Kind::Audio) = (sample, track.kind) {
                track.hear(&mut self.window, (sample.at, u64::from(sample.size)), false)?;
            }
        }
        Ok(ends)
    }

    /// A reading of the file that starts at a sample of each track.
    fn walk(&self, places: &[usize]) -> Sure<Walk> {
        let next = self.tracks.iter().zip(places).map(|(track, nth)| Ok((*nth, track.decoded_at(*nth)?)));
        Ok(Walk { next: next.collect::<Sure<_>>()?, held: vec![None; places.len()], ready: VecDeque::new() })
    }

    /// The next sample FFmpeg reads, its track first.
    fn next_sample(&self, walk: &mut Walk) -> Sure<Option<(usize, usize)>> {
        let mut first: Option<(usize, i64, u64)> = None;
        for (index, (track, (nth, time))) in self.tracks.iter().zip(&walk.next).enumerate() {
            let Some(sample) = track.samples.get(*nth) else {
                continue;
            };
            let sooner = first.is_none_or(
                |(_, than, at)| {
                    if time.abs_diff(than) <= AHEAD { sample.at < at } else { *time < than }
                },
            );
            if sooner {
                first = Some((index, *time, sample.at));
            }
        }
        let Some((index, ..)) = first else { return Ok(None) };
        let nth = walk.next[index].0;
        walk.next[index] = (nth + 1, self.tracks[index].decoded_at(nth + 1)?);
        Ok(Some((index, nth)))
    }

    /// The next packet ffprobe prints. Those of AC-3 are put together from
    /// what is read, and each is only done when the next begins.
    fn next_packet(&self, walk: &mut Walk) -> Sure<Option<(usize, usize)>> {
        loop {
            if let Some(packet) = walk.ready.pop_front() {
                return Ok(Some(packet));
            }
            let Some((index, nth)) = self.next_sample(walk)? else {
                let left = walk.held.iter_mut().enumerate().filter_map(|(index, held)| Some((index, held.take()?)));
                walk.ready.extend(left);
                return Ok(walk.ready.pop_front());
            };
            if self.tracks[index].kind == Kind::Chapters {
                continue;
            }
            if !self.tracks[index].audio.as_ref().is_some_and(Audio::says_in_packets) {
                return Ok(Some((index, nth)));
            }
            walk.ready.extend(walk.held[index].replace(nth).map(|nth| (index, nth)));
        }
    }
}

/// The chapters as ffprobe prints them: one without an end ends with the
/// next, or with the file (`last`, µs).
fn shown_chapters(chapters: Vec<Chapter>, last: i64) -> Sure<Vec<RawChapter>> {
    let Some(scale) = chapters.first().map(|chapter| chapter.scale) else {
        return Ok(Vec::new());
    };
    if chapters.iter().any(|chapter| chapter.scale != scale) {
        return Err(Unsure("chapters that are listed twice"));
    }
    let last = rescale(last, scale, 1_000_000)?;
    let mut starts: Vec<i64> = chapters.iter().map(|chapter| chapter.start).collect();
    starts.sort_unstable();
    if starts.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(Unsure("two chapters at the same time"));
    }
    let shown = chapters.into_iter().map(|chapter| {
        let next = starts.get(starts.partition_point(|start| *start <= chapter.start)).copied().unwrap_or(i64::MAX);
        let end = chapter.end.unwrap_or_else(|| last.min(next).max(chapter.start));
        let mut tags = Tags::default();
        tags.set("title", Some(chapter.title));
        RawChapter {
            start_time: Some(seconds(chapter.start, (1, scale))),
            end_time: Some(seconds(end, (1, scale))),
            tags: tags.into_map(),
        }
    });
    Ok(shown.collect())
}

/// When a file starts and how long it lasts (µs), as FFmpeg puts it together
/// from its tracks, where some may have no start (yet). Subtitles only count
/// where they make less than a second of difference.
fn timings(tracks: &[Track], starts: impl Fn(&Track) -> Option<i64>) -> Sure<(i64, i64)> {
    const SECOND: i64 = 1_000_000;
    let missing = Unsure("a file without a length");
    let once = |with: &dyn Fn(&Track) -> Sure<Option<i64>>| -> Sure<(i64, i64)> {
        // The start, the end and the length, without the subtitles and of
        // those alone.
        let (mut main, mut aside) = ((None, None, None), (None, None, None));
        for track in tracks {
            let text = matches!(track.kind, Kind::Subtitle | Kind::Chapters);
            let of = if text { &mut aside } else { &mut main };
            let lasts = rescale(track.lasts, 1_000_000, track.scale)?;
            of.2 = of.2.max(Some(lasts));
            if let Some(start) = with(track)? {
                let start = rescale(start, 1_000_000, track.scale)?;
                of.0 = Some(of.0.map_or(start, |known: i64| known.min(start)));
                of.1 = of.1.max(Some(start.checked_add(lasts).ok_or(missing)?));
            }
        }
        let main = (main.0.ok_or(missing)?, main.1.ok_or(missing)?, main.2.ok_or(missing)?);
        let start = aside.0.filter(|aside| *aside < main.0 && main.0.saturating_sub(*aside) < SECOND).unwrap_or(main.0);
        let more = |main: i64, aside: Option<i64>| {
            aside.filter(|a| *a > main && a.saturating_sub(main) < SECOND).unwrap_or(main)
        };
        let (end, lasts) = (more(main.1, aside.1), more(main.2, aside.2));
        Ok((start, lasts.max(end.checked_sub(start).ok_or(missing)?)))
    };
    let (start, lasts) = once(&|track| Ok(starts(track)))?;
    if lasts <= 0 {
        return Err(missing);
    }
    // Once more, with the file's start for those that have none: a cover
    // rounds it to ticks of its own, maybe to a little sooner.
    let (start, _) = once(&|track| starts(track).map_or_else(|| rescale(start, track.scale, 1_000_000), Ok).map(Some))?;
    Ok((start, lasts))
}

impl Track {
    fn read(movie: &mut Movie, trak: &BoxHead, header: &Header, quicktime: Dialect, bounds: Bounds) -> Sure<Self> {
        let (mut head, mut edits, mut media) = (None, None, None);
        let mut said = Said::default();
        let mut chapters = Vec::new();
        let mut told = None;
        for part in movie.children(trak)? {
            match &part.kind {
                b"tkhd" => once(&mut head, TrackHead::read(movie.body(&part))?)?,
                b"edts" => {
                    for part in movie.children(&part)? {
                        match &part.kind {
                            b"elst" => once(&mut edits, read_edits(movie.body(&part))?)?,
                            _ => return Err(Unsure("more than a list among the edits")),
                        }
                    }
                }
                b"mdia" => once(&mut media, Media::read(movie, &part, quicktime, bounds)?)?,
                b"udta" => {
                    once(&mut told, ())?;
                    read_user_data(movie, &part, &mut said)?;
                }
                b"tref" => {
                    for part in movie.children(&part)? {
                        match &part.kind {
                            b"chap" => {
                                let (ids, _) = movie.body(&part).as_chunks();
                                chapters = ids.iter().map(|id| u32::from_be_bytes(*id)).collect();
                            }
                            // Tracks that go together.
                            b"fall" | b"folw" | b"forc" | b"subt" | b"sync" => {}
                            _ => return Err(Unsure("a tie between tracks that isn't known")),
                        }
                    }
                }
                b"tapt" | b"load" | b"free" | b"skip" => {}
                _ => return Err(Unsure("a track's box that isn't known")),
            }
        }
        let head = head.ok_or(Unsure("a track without a header"))?;
        if !said.chapters.is_empty() || !said.covers.is_empty() {
            return Err(Unsure("a track with chapters or covers of its own"));
        }
        let mut tags = said.tags;
        let Media { kind, codec, private, mut shown, language, scale, lasts, samples, .. } =
            media.ok_or(Unsure("a track without media"))?;
        let media = (samples.reorders, samples.shift, samples.uneven, samples.rate, samples.bit_rate);
        let (reorders, shift, uneven, rate, bit_rate) = media;
        tags.set("language", language);
        let video = if kind == Kind::Video { Some(Video::read(codec, &private)?) } else { None };
        let mut laid = None;
        if let Some(shown) = &mut shown {
            laid = Some(head.laid(header)).filter(|laid| *laid != UPRIGHT);
            // (Stretched, its pixels have another shape.)
            if laid.is_some_and(|laid| turned(&laid).is_none()) {
                return Err(Unsure("a video laid in an unusual way"));
            }
            let (across, down) = (u64::from(head.width >> 16), u64::from(head.height >> 16));
            let same = (across, down) == (shown.width, shown.height);
            if shown.shape.is_none() && across > 0 && down > 0 && !same {
                shown.shape = Some((shown.height * across, shown.width * down));
            }
        }
        let mut track = Track {
            kind,
            id: head.id,
            enabled: head.enabled,
            codec,
            private,
            shown,
            laid,
            video,
            audio: None,
            tags,
            chapters,
            scale,
            lasts,
            starts: None,
            samples: samples.list,
            reorders,
            shift,
            first: 0,
            rate,
            bit_rate,
        };
        if let Some(edits) = edits.filter(|edits: &Vec<Edit>| !edits.is_empty()) {
            track.edit(&edits, header.scale)?;
        } else if kind != Kind::Subtitle {
            track.starts = Some(track.shown_at(0));
        }
        if kind == Kind::Video && reorders && uneven {
            track.last_until_the_next();
        }
        Ok(track)
    }

    /// A cover in `codec`.
    fn cover(codec: &'static str) -> Self {
        Track {
            kind: Kind::Cover,
            id: 0,
            enabled: false,
            codec,
            private: Vec::new(),
            shown: None,
            laid: None,
            video: None,
            audio: None,
            tags: Tags::default(),
            chapters: Vec::new(),
            scale: 90_000,
            lasts: 0,
            starts: None,
            samples: Vec::new(),
            reorders: false,
            shift: 0,
            first: 0,
            rate: (0, 1),
            bit_rate: 0,
        }
    }

    /// Changes the list of samples as FFmpeg does for an edit list: one edit,
    /// maybe after a wait.
    fn edit(&mut self, edits: &[Edit], movie_scale: u64) -> Sure<()> {
        let empty = edits.iter().take_while(|edit| edit.media_time == -1).count();
        let [edit] = &edits[empty..] else {
            return Err(Unsure("more than one edit"));
        };
        let ticks = |lasts: u64| {
            let lasts = i64::try_from(lasts).map_err(|_| Unsure("an edit without an end"))?;
            rescale(lasts, self.scale, movie_scale)
        };
        let mut waited = 0i64;
        for wait in &edits[..empty] {
            waited = waited.checked_add(ticks(wait.duration)?).ok_or(Unsure("a time past all times"))?;
        }
        let (from, lasts) = (edit.media_time, ticks(edit.duration)?);
        let until = from.checked_add(lasts).filter(|_| from >= 0 && lasts > 0 && edit.rate == 1 << 16);
        let until = until.filter(|until| *until < 1 << 60 && waited < 1 << 60).ok_or(Unsure("an unusual edit"))?;
        let sound = self.kind == Kind::Audio;
        let mut list = std::mem::take(&mut self.samples);
        let place = self.edit_starts(&list, from);
        // (Without a sample's own place for it, FFmpeg counts how long they
        // last from the first on.)
        let named = if self.reorders { place } else { 0 };
        let mut waits = Vec::new();
        let (mut clock, mut first) = (waited - self.shift, -1i64);
        let (mut began, mut past_key) = (false, false);
        // The samples kept are put where the list starts, over those that
        // have been read.
        let mut kept = 0;
        for nth in place..list.len() {
            let sample = list[nth];
            let lasts = list.get(nth + 1).map_or(lasts, |next| next.dts - sample.dts);
            let later = i64::from(sample.later) + self.shift;
            let shown = sample.dts + later;
            let within = (from..until).contains(&shown);
            // A packet of sound may begin before the edit and end in it.
            let partly = sound && shown < from && shown + lasts > from;
            if partly {
                clock -= from - shown;
            }
            if within {
                let time = clock + later;
                first = if first < 0 { time } else { first.min(time) };
            }
            if (partly || within) && !began {
                began = true;
                // Those before it lead up to it.
                let mut time = clock;
                for (sample, lasts) in list[..kept].iter_mut().zip(&waits).rev() {
                    time -= lasts;
                    sample.dts = time;
                }
            }
            if !began {
                waits.push(lasts);
            }
            let dropped = !(partly || within);
            list[kept] = Sample { dts: clock, lasts: list[kept + named].lasts, dropped, ..sample };
            kept += 1;
            if began {
                clock += lasts;
            }
            if shown + lasts >= until && (sample.key || sound) {
                // Frames after a key frame may still be shown before it.
                if self.reorders && !sound && !past_key {
                    past_key = true;
                    continue;
                }
                break;
            }
        }
        list.truncate(kept);
        if !began {
            return Err(Unsure("an edit without samples"));
        }
        self.first = first - waited;
        if self.kind == Kind::Video && self.first > 0 {
            list.iter_mut().for_each(|sample| sample.dts -= self.first);
        }
        if !list.is_sorted_by(|a, b| a.dts < b.dts) {
            return Err(Unsure("samples out of order"));
        }
        self.samples = list;
        self.starts = Some(waited);
        self.lasts = self.lasts.min(waited + lasts);
        Ok(())
    }
}

impl Track {
    /// The sample FFmpeg starts an edit that begins at `from` with: the last
    /// key frame shown before it, or a second before it for a sound.
    fn edit_starts(&self, samples: &[Sample], from: i64) -> usize {
        let from = if self.kind == Kind::Audio { (from - self.scale as i64).max(samples[0].dts) } else { from };
        let wanted = from - self.shift;
        let found = find(samples, wanted, true);
        let shown = |nth: &usize| {
            let sample = &samples[*nth];
            !self.reorders || (sample.key && sample.dts + i64::from(sample.later) <= wanted)
        };
        found.and_then(|found| (0..=found).rev().find(shown)).unwrap_or(0)
    }

    /// Has each frame last until the next is shown, where they don't all last
    /// the same: the list has it in the order they are decoded.
    fn last_until_the_next(&mut self) {
        let mut shown: Vec<(i64, usize)> = (0..self.samples.len()).map(|nth| (self.shown_at(nth), nth)).collect();
        shown.sort_unstable();
        let lasts = |pair: &[(i64, usize)]| u32::try_from(pair[1].0 - pair[0].0).ok().filter(|lasts| *lasts > 0);
        if shown.windows(2).all(|pair| lasts(pair).is_some()) {
            for pair in shown.windows(2) {
                self.samples[pair[0].1].lasts = lasts(pair).unwrap_or_default();
            }
        }
    }

    /// Whether a frame is shown before one that is decoded before it.
    fn goes_back(&self) -> bool {
        (1..self.samples.len()).any(|nth| self.shown_at(nth) < self.shown_at(nth - 1))
    }

    /// When a sample is shown.
    fn shown_at(&self, nth: usize) -> i64 {
        let sample = &self.samples[nth];
        sample.dts + self.shift + i64::from(sample.later)
    }

    /// When a sample is decoded (µs).
    fn decoded_at(&self, nth: usize) -> Sure<i64> {
        self.samples.get(nth).map_or(Ok(0), |sample| rescale(sample.dts, 1_000_000, self.scale))
    }

    /// How long a packet lasts.
    fn lasts(&self, nth: usize) -> Sure<i64> {
        if let Some(audio) = self.audio.as_ref().filter(|audio| audio.says_in_packets()) {
            let (samples, rate) = audio.samples();
            return Ok((samples * self.scale / rate) as i64);
        }
        let sample = &self.samples[nth];
        match sample.lasts {
            // (Then FFmpeg goes by how many frames there are in a second.)
            0 => Err(Unsure("a frame without a length")),
            lasts => Ok(i64::from(lasts)),
        }
    }

    /// The sample FFmpeg reads on from for `ticks`, a time in the file.
    fn seek(&self, ticks: i64, backward: bool) -> Sure<usize> {
        let wanted = ticks.checked_sub(self.first + self.shift).ok_or(Unsure("a time past all times"))?;
        match find(&self.samples, wanted, backward) {
            Some(found) => Ok(found),
            None if wanted < self.samples[0].dts => Ok(0),
            None => Err(Unsure("no sample to read on from")),
        }
    }

    /// Takes what a packet of a sound says: what it is, from its `first`,
    /// and from the others that it stays so.
    fn hear(&mut self, window: &mut Window, (at, size): (u64, u64), first: bool) -> Sure<()> {
        let goes_on = self.audio.as_ref().is_some_and(|audio| !audio.says_in_packets());
        if !first && goes_on {
            return Ok(());
        }
        if size > MOST_SOUND {
            return Err(Unsure("a long packet of sound"));
        }
        let packet = window.bytes(at, size as usize).ok_or(Unsure("a packet that isn't there"))?;
        if first {
            let audio = Audio::read(self.codec, &self.private, packet, size)?;
            // (Whose times are in its frames' own rate, or in twice that.)
            if matches!(&audio, Audio::Aac(config) if config.doubled) {
                return Err(Unsure("HE-AAC in MP4"));
            }
            self.audio = Some(audio);
        } else if !self.audio.as_ref().is_some_and(|audio| audio.goes_on(packet, size)) {
            return Err(Unsure("sound that changes"));
        }
        Ok(())
    }

    /// How many of its packets FFmpeg needs to know it. (One of AC-3 is only
    /// done when the next begins.)
    fn needs(&self) -> usize {
        match self.kind {
            Kind::Audio if matches!(self.codec, "ac3" | "eac3") => 2,
            Kind::Video | Kind::Audio => 1,
            Kind::Subtitle | Kind::Chapters | Kind::Cover => 0,
        }
    }

    /// The stream as ffprobe prints it.
    fn stream(&self, index: usize) -> Sure<RawStream> {
        let mut stream = match (&self.video, &self.audio, &self.shown) {
            (Some(video), _, Some(shown)) => {
                let (num, den) = self.rate;
                let mut stream = video.stream(shown)?;
                stream.avg_frame_rate = Some(format!("{num}/{den}"));
                stream.side_data_list.extend(self.laid.and_then(|laid| shown_laid(&laid)));
                stream
            }
            (None, Some(audio), _) => audio.stream()?,
            _ => {
                let kind = match self.kind {
                    Kind::Subtitle => "subtitle",
                    Kind::Cover => "video",
                    _ => "data",
                };
                let codec = Some(self.codec.into());
                RawStream { codec_type: Some(kind.into()), codec_name: codec, ..Default::default() }
            }
        };
        let tick = (1, self.scale);
        stream.index = index as i64;
        stream.start_time = self.starts.map(|start| seconds(start, tick));
        stream.duration = Some(seconds(self.lasts, tick));
        stream.bit_rate = stream.bit_rate.or_else(|| (self.bit_rate > 0).then(|| self.bit_rate.to_string()));
        stream.tags = self.tags.clone().into_map();
        if self.kind == Kind::Cover {
            stream.disposition.insert("attached_pic".into(), 1);
        } else if !self.audio.as_ref().is_some_and(Audio::has_purpose) {
            stream.disposition.insert("default".into(), i64::from(self.enabled));
        }
        Ok(stream)
    }
}

/// How a picture is laid on the screen, as ffprobe shows it, where it is only
/// turned.
fn shown_laid(laid: &Matrix) -> Option<serde_json::Value> {
    let rotation = turned(laid)?;
    let row = |(nth, [a, b, c]): (usize, &[i32; 3])| format!("\n{:08}: {a} {b} {c}", nth * 3);
    Some(json!({
        "side_data_type": "Display Matrix",
        "displaymatrix": laid.iter().enumerate().map(row).collect::<String>(),
        "rotation": rotation,
    }))
}

/// The last key sample decoded at `wanted` or before it, or the first at it
/// or after.
fn find(samples: &[Sample], wanted: i64, backward: bool) -> Option<usize> {
    let after = samples.partition_point(|sample| sample.dts < wanted);
    if !backward {
        return (after..samples.len()).find(|nth| samples[*nth].key);
    }
    let end = if samples.get(after).is_some_and(|sample| sample.dts == wanted) { after + 1 } else { after };
    (0..end).rev().find(|nth| samples[*nth].key)
}

/// The movie box, in memory.
struct Movie<'a> {
    data: &'a [u8],
    boxes: mp4::Reader<Cursor<&'a [u8]>>,
}

impl<'a> Movie<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, boxes: mp4::Reader { inner: Cursor::new(data), pos: 0 } }
    }

    fn parts(&mut self) -> Sure<Vec<BoxHead>> {
        self.children(&BoxHead { kind: *b"moov", body: 0, end: self.data.len() as u64 })
    }

    fn children(&mut self, of: &BoxHead) -> Sure<Vec<BoxHead>> {
        Ok(self.boxes.children(of)?)
    }

    /// The boxes in `of` that come after its first `skip` bytes.
    fn children_after(&mut self, of: &BoxHead, skip: u64) -> Sure<Vec<BoxHead>> {
        let body = of.body + skip;
        if body > of.end {
            return Err(Unsure("a box that is too short"));
        }
        self.children(&BoxHead { body, ..*of })
    }

    /// The entries in `of` that come after its first `skip` bytes: boxes too,
    /// but FFmpeg takes only a short size for theirs.
    fn entries(&mut self, of: &BoxHead, skip: u64) -> Sure<Vec<BoxHead>> {
        let entries = self.children_after(of, skip)?;
        let short = |entry: &BoxHead| {
            let (head, size) = (entry.body as usize - 8, entry.end - entry.body + 8);
            self.data.get(head..head + 4).is_some_and(|said| said == (size as u32).to_be_bytes())
        };
        if entries.iter().all(short) { Ok(entries) } else { Err(Unsure("an entry of an unusual size")) }
    }

    fn body(&self, of: &BoxHead) -> &'a [u8] {
        self.data.get(of.body as usize..of.end as usize).unwrap_or_default()
    }
}

/// Which of the two formats a file says it is, which a few boxes hang on.
#[derive(Clone, Copy)]
struct Dialect {
    quicktime: bool,
    /// Whether it says it may be read as QuickTime.
    either: bool,
}

/// The file's type: what it is, and what else it can be read as.
fn read_brands(data: &[u8], tags: &mut Tags) -> Sure<Dialect> {
    let mut fields = Fields::new(data);
    let major = fields.take::<4>()?;
    let minor = fields.u32()?;
    let others = &data[8..];
    tags.set("major_brand", Some(text(&major)?));
    tags.set("minor_version", Some(minor.to_string()));
    tags.set("compatible_brands", Some(text(others)?));
    Ok(Dialect { quicktime: major == *b"qt  ", either: others.as_chunks().0.contains(b"qt  ") })
}

/// A matrix that says how a picture is laid on the screen.
type Matrix = [[i32; 3]; 3];

const ONE: i32 = 1 << 16;
const UPRIGHT: Matrix = [[ONE, 0, 0], [0, ONE, 0], [0, 0, 1 << 30]];

/// How far `matrix` turns a picture, in degrees as FFmpeg counts them, where
/// it only does that in quarters, mirrors it and moves it.
fn turned(matrix: &Matrix) -> Option<i64> {
    let [[a, b, 0], [c, d, 0], [_, _, 0x4000_0000]] = *matrix else {
        return None;
    };
    let square = [a, b, c, d].iter().all(|n| matches!(*n, 0 | ONE) || *n == -ONE);
    let turned = match (a, b) {
        (ONE, 0) => 0,
        (_, 0) => -180,
        (0, ONE) => -90,
        (0, _) => 90,
        _ => return None,
    };
    (square && (a == 0) != (b == 0) && (c == 0) == (b == 0) && (d == 0) == (a == 0)).then_some(turned)
}

fn read_matrix(fields: &mut Fields) -> Sure<Matrix> {
    let mut matrix = Matrix::default();
    for value in matrix.iter_mut().flatten() {
        *value = fields.i32()?;
    }
    Ok(matrix)
}

/// The movie's header.
struct Header {
    made: Option<String>,
    scale: u64,
    matrix: Matrix,
}

impl Header {
    fn read(data: &[u8]) -> Sure<Self> {
        let mut fields = Fields::new(data);
        let version = fields.take::<4>()?[0];
        let made = read_date(version, &mut fields)?;
        let scale = read_scale(&mut fields)?;
        // How long it is, how fast and how loud it plays.
        fields.skip(if version == 1 { 8 } else { 4 } + 16)?;
        Ok(Header { made, scale, matrix: read_matrix(&mut fields)? })
    }
}

/// When something was made and last changed, of which the first is kept.
fn read_date(version: u8, fields: &mut Fields) -> Sure<Option<String>> {
    let time = match version {
        0 => {
            let time = i64::from(fields.u32()?);
            fields.skip(4)?;
            // (Some count from 1970.)
            if time > 0 && time < FROM_1904 { time + FROM_1904 } else { time }
        }
        1 => {
            let time = fields.i64()?;
            fields.skip(8)?;
            time.max(0)
        }
        _ => return Err(Unsure("a header of an unknown version")),
    };
    let time = (time > 0).then(|| (time - FROM_1904).checked_mul(1_000_000).ok_or(Unsure("a date out of reach")));
    time.transpose()?.map(written).transpose()
}

/// Ticks in a second.
fn read_scale(fields: &mut Fields) -> Sure<u64> {
    let scale = fields.i32()?;
    u64::try_from(scale).ok().filter(|scale| *scale > 0).ok_or(Unsure("no time scale"))
}

/// A track's header.
struct TrackHead {
    id: u32,
    enabled: bool,
    matrix: Matrix,
    /// In 65536ths.
    width: u32,
    height: u32,
}

impl TrackHead {
    fn read(data: &[u8]) -> Sure<Self> {
        let mut fields = Fields::new(data);
        let [version, _, _, flags] = fields.take::<4>()?;
        let long = version == 1;
        fields.skip(if long { 16 } else { 8 })?;
        let id = fields.u32()?;
        // How long it is, its layer, its group and how loud it is.
        fields.skip(4 + if long { 8 } else { 4 } + 8 + 8)?;
        let matrix = read_matrix(&mut fields)?;
        let head = TrackHead { id, enabled: flags & 1 == 1, matrix, width: fields.u32()?, height: fields.u32()? };
        if version > 1 || head.width > i32::MAX as u32 || head.height > i32::MAX as u32 {
            return Err(Unsure("an unusual track header"));
        }
        Ok(head)
    }

    /// How the picture is laid on the screen: as the track says, and then as
    /// the movie does.
    fn laid(&self, header: &Header) -> Matrix {
        let mut laid = Matrix::default();
        for (row, of) in laid.iter_mut().zip(&self.matrix) {
            for (column, value) in row.iter_mut().enumerate() {
                let parts = of.iter().zip(&header.matrix).zip([16, 16, 30]);
                let sum: i64 = parts.map(|((a, b), shift)| (i64::from(*a) * i64::from(b[column])) >> shift).sum();
                *value = sum as i32;
            }
        }
        laid
    }
}

fn read_edits(data: &[u8]) -> Sure<Vec<Edit>> {
    let edits = mp4::parse_elst(data)?;
    let size = if data[0] == 1 { 20 } else { 12 };
    if data[0] > 1 || data.len() != 8 + edits.len() * size {
        return Err(Unsure("an edit list of an odd length"));
    }
    Ok(edits)
}

/// A language, as a track or a text has it: three letters in five bits each,
/// or a number of the Macintosh's.
fn language(code: u16) -> Sure<Option<String>> {
    const MACINTOSHS: [&str; 18] = [
        "eng", "fra", "ger", "ita", "dut", "sve", "spa", "dan", "por", "nor", "heb", "jpn", "ara", "fin", "gre", "ice",
        "mlt", "tur",
    ];
    match code {
        0x7FFF => Ok(None),
        0x400.. => {
            let letters = [10, 5, 0].map(|shift| 0x60 + (code >> shift & 0x1F) as u8);
            if !letters.iter().all(u8::is_ascii_lowercase) {
                return Err(Unsure("a language that isn't letters"));
            }
            Ok(Some(letters.iter().map(|letter| char::from(*letter)).collect()))
        }
        number => match MACINTOSHS.get(usize::from(number)) {
            Some(name) => Ok(Some((*name).to_owned())),
            None => Err(Unsure("a language that isn't known")),
        },
    }
}

/// What a track's media box says of it.
struct Media {
    kind: Kind,
    codec: &'static str,
    private: Vec<u8>,
    shown: Option<Shown>,
    language: Option<String>,
    scale: u64,
    lasts: i64,
    samples: Listed,
}

impl Media {
    fn read(movie: &mut Movie, mdia: &BoxHead, dialect: Dialect, bounds: Bounds) -> Sure<Self> {
        let (mut header, mut handler, mut tables) = (None, None, None);
        for part in movie.children(mdia)? {
            let body = movie.body(&part);
            match &part.kind {
                b"mdhd" => {
                    let mut fields = Fields::new(body);
                    let version = fields.take::<4>()?[0];
                    read_date(version, &mut fields)?;
                    let scale = read_scale(&mut fields)?;
                    let lasts = match version {
                        1 => fields.i64()?,
                        _ => i64::from(Some(fields.u32()?).filter(|lasts| *lasts != u32::MAX).unwrap_or(0)),
                    };
                    let [high, low] = fields.take::<2>()?;
                    once(&mut header, (scale, lasts, language(u16::from_be_bytes([high, low]))?))?;
                }
                b"hdlr" => once(&mut handler, handler_kind(body)?)?,
                b"minf" if header.is_some() && handler.is_some() => {
                    for part in movie.children(&part)? {
                        match &part.kind {
                            b"stbl" => once(&mut tables, part)?,
                            b"dinf" => read_places(movie, &part)?,
                            // (Where its data is, in QuickTime.)
                            b"hdlr" if matches!(&handler_kind(movie.body(&part))?, b"url " | b"alis") => {}
                            b"vmhd" | b"smhd" | b"nmhd" | b"sthd" | b"gmhd" => {}
                            _ => return Err(Unsure("a box of a track's media that isn't known")),
                        }
                    }
                }
                b"elng" | b"free" | b"skip" => {}
                _ => return Err(Unsure("a box of a track's media that isn't known")),
            }
        }
        let (Some((scale, lasts, language)), Some(handler), Some(tables)) = (header, handler, tables) else {
            return Err(Unsure("a track whose media isn't all there"));
        };
        let boxes = movie.children(&tables)?;
        let (described, rest) = boxes.split_first().ok_or(Unsure("a track without samples"))?;
        if described.kind != *b"stsd" {
            return Err(Unsure("a track that doesn't say what it is first"));
        }
        let Described { kind, codec, private, shown } = Described::read(movie, described, &handler, dialect)?;
        let samples = Listed::read(movie, rest, kind, scale, lasts, bounds)?;
        let lasts = lasts.min(samples.total);
        if lasts <= 0 {
            return Err(Unsure("a track without a length"));
        }
        Ok(Media { kind, codec, private, shown, language, scale, lasts, samples })
    }
}

/// What handles a track, or a part of it: what it is.
fn handler_kind(data: &[u8]) -> Sure<[u8; 4]> {
    let mut fields = Fields::new(data);
    fields.skip(8)?;
    let kind = fields.take::<4>()?;
    fields.skip(12)?;
    Ok(kind)
}

/// Where a track's samples are, which must be this file.
fn read_places(movie: &mut Movie, dinf: &BoxHead) -> Sure<()> {
    for part in movie.children(dinf)? {
        let b"dref" = &part.kind else {
            return Err(Unsure("more than places among the places"));
        };
        let count = Fields::new(movie.body(&part).get(4..).unwrap_or_default()).u32()?;
        let places = movie.entries(&part, 8)?;
        // (A short alias names no file.)
        let here = |place: &BoxHead| {
            let size = place.end - place.body;
            size >= 4 && (place.kind == *b"url " || (place.kind == *b"alis" && size <= 100))
        };
        if places.is_empty() || places.len() != count as usize || !places.iter().all(here) {
            return Err(Unsure("samples that may be in another file"));
        }
    }
    Ok(())
}

/// Whose box the iPod asks for in a video's sample entry.
const IPODS: [u8; 16] = *b"kh@\xF2_$O\xC5\xBA9\xA5\x1B\xCF\x03#\xF3";

/// What a track's samples are.
struct Described {
    kind: Kind,
    codec: &'static str,
    private: Vec<u8>,
    shown: Option<Shown>,
}

impl Described {
    fn read(movie: &mut Movie, stsd: &BoxHead, handler: &[u8; 4], dialect: Dialect) -> Sure<Self> {
        let mut fields = Fields::new(movie.body(stsd));
        let version = fields.take::<4>()?[0];
        let count = fields.u32()?;
        let entries = movie.entries(stsd, 8)?;
        let (1, [entry]) = (count, &entries[..]) else {
            return Err(Unsure("samples of more than one kind"));
        };
        match (handler, &entry.kind) {
            (b"vide", b"avc1") => Self::video(movie, entry, "h264", b"avcC"),
            (b"vide", b"hvc1" | b"hev1" | b"dvh1" | b"dvhe") => Self::video(movie, entry, "hevc", b"hvcC"),
            (b"soun", b"mp4a") => Self::audio(movie, entry, "aac", version, dialect),
            (b"soun", b"ac-3") => Self::audio(movie, entry, "ac3", version, dialect),
            (b"soun", b"ec-3") => Self::audio(movie, entry, "eac3", version, dialect),
            (b"sbtl" | b"text" | b"subt", b"tx3g" | b"text") => {
                Ok(Described { kind: Kind::Subtitle, codec: "mov_text", private: Vec::new(), shown: None })
            }
            _ => Err(Unsure("a track of a kind that isn't read")),
        }
    }

    fn video(movie: &mut Movie, entry: &BoxHead, codec: &'static str, private: &[u8; 4]) -> Sure<Self> {
        let mut fields = Fields::new(movie.body(entry));
        // What it is kept in, and QuickTime's version and vendor.
        fields.skip(8 + 16)?;
        let mut number = || fields.take::<2>().map(u16::from_be_bytes);
        let (width, height) = (number()?, number()?);
        fields.skip(14)?;
        let name = fields.take::<32>()?;
        let depth = fields.take::<2>().map(u16::from_be_bytes)?;
        if matches!(depth & 0x1F, 1 | 2 | 4 | 8) || name[1..].starts_with(b"Planar") || width == 0 || height == 0 {
            return Err(Unsure("an unusual video"));
        }
        let (mut own, mut shape, mut colors, mut frames) = (None, None, None, None);
        let (mut mastering, mut light, mut dovi) = (None, None, None);
        for part in movie.children_after(entry, 78)? {
            let body = movie.body(&part);
            let mut fields = Fields::new(body);
            match &part.kind {
                kind if kind == private => once(&mut own, body.to_vec())?,
                b"pasp" => once(&mut shape, (fields.i32()?, fields.i32()?))?,
                b"colr" => match &fields.take::<4>()? {
                    kind @ (b"nclx" | b"nclc") => once(&mut colors, read_colors(&mut fields, kind == b"nclx")?)?,
                    _ => return Err(Unsure("a color profile")),
                },
                b"fiel" => once(&mut frames, fields.take::<2>()?)?,
                b"mdcv" => {
                    // Where the display's colors and its white are, and the
                    // brightest it gets, in ten-thousandths of a cd/m².
                    fields.skip(16)?;
                    let (most, _) = (fields.u32()?, fields.u32()?);
                    if most % 10_000 != 0 || !(1..=10_000).contains(&(most / 10_000)) {
                        return Err(Unsure("an unusual peak"));
                    }
                    once(&mut mastering, Some(most / 10_000))?;
                }
                b"clli" => {
                    let [high, low, _, _] = fields.take::<4>()?;
                    once(&mut light, u32::from(u16::from_be_bytes([high, low])))?;
                }
                b"dvcC" | b"dvvC" => {
                    let [_, _, high, low, more] = fields.take::<5>()?;
                    let both = u16::from_be_bytes([high, low]);
                    once(&mut dovi, [(both >> 9) as u8, (both >> 3 & 0x3F) as u8, more >> 4])?;
                }
                // (Apple's, which says nothing that isn't known.)
                b"uuid" if movie.data[..part.body as usize].ends_with(&IPODS) => {}
                // (And the other layer of a Dolby Vision video.)
                b"hvcE" if body.len() >= 23 => {}
                b"btrt" | b"free" | b"skip" => {}
                _ => return Err(Unsure("a video's box that isn't known")),
            }
        }
        let progressive = match frames {
            None => false,
            Some([1, _]) => true,
            Some(_) => return Err(Unsure("a video in fields")),
        };
        let shape = match shape {
            Some((across @ 1.., down @ 1..)) => Some((across as u64, down as u64)),
            Some((across, down)) if across < 0 || down < 0 => return Err(Unsure("an unusual shape of pixels")),
            _ => None,
        };
        let none = Colors { primaries: UNSPECIFIED, transfer: UNSPECIFIED, matrix: UNSPECIFIED };
        let (colors, full_range) = colors.unwrap_or((none, false));
        let shown = Shown {
            width: u64::from(width),
            height: u64::from(height),
            shape,
            colors,
            full_range,
            progressive,
            mastering,
            light,
            dovi,
        };
        let private = own.ok_or(Unsure("a video without private data"))?;
        Ok(Described { kind: Kind::Video, codec, private, shown: Some(shown) })
    }

    fn audio(movie: &mut Movie, entry: &BoxHead, codec: &'static str, version: u8, dialect: Dialect) -> Sure<Self> {
        let mut fields = Fields::new(movie.body(entry));
        fields.skip(8)?;
        let more = match u16::from_be_bytes(fields.take::<2>()?) {
            0 => 0,
            1 if dialect.quicktime || dialect.either || version == 0 => 16,
            2 if dialect.quicktime || dialect.either || version == 0 => 36,
            _ => return Err(Unsure("an unusual sound")),
        };
        if more == 36 {
            // Its own rate and channels, which FFmpeg wants to make sense.
            fields.skip(18 + 4)?;
            let (rate, channels) = (f64::from_bits(fields.u64()?), fields.i32()?);
            if !(0.0..=f64::from(i32::MAX)).contains(&rate) || channels < 0 {
                return Err(Unsure("an unusual sound"));
            }
        }
        let mut private = None;
        let mut parts = movie.children_after(entry, 28 + more)?;
        // QuickTime has them in a box of their own.
        if let Some(at) = parts.iter().position(|part| part.kind == *b"wave") {
            let wave = parts.remove(at);
            let inner = movie.children(&wave)?;
            if inner
                .iter()
                .any(|part| !matches!(&part.kind, b"frma" | b"mp4a" | b"esds" | b"dac3" | b"dec3" | [0, 0, 0, 0]))
            {
                return Err(Unsure("a sound's box that isn't known"));
            }
            parts.extend(inner);
        }
        for part in parts {
            let body = movie.body(&part);
            match &part.kind {
                b"esds" if codec == "aac" => once(&mut private, read_esds(body)?)?,
                b"dac3" if codec == "ac3" && body.len() >= 3 => once(&mut private, Vec::new())?,
                b"dec3" if codec == "eac3" && body.len() >= 5 => once(&mut private, Vec::new())?,
                b"btrt" | b"chan" | b"frma" | b"mp4a" | b"sbtd" | b"free" | b"skip" | [0, 0, 0, 0] => {}
                _ => return Err(Unsure("a sound's box that isn't known")),
            }
        }
        let private = private.ok_or(Unsure("a sound without private data"))?;
        Ok(Described { kind: Kind::Audio, codec, private, shown: None })
    }
}

/// A video's colors, and whether they use the full range.
fn read_colors(fields: &mut Fields, ranged: bool) -> Sure<(Colors, bool)> {
    let mut number = |name: fn(u64) -> Option<&'static str>| -> Sure<u64> {
        let number = u64::from(u16::from_be_bytes(fields.take::<2>()?));
        if number != UNSPECIFIED && name(number).is_none() {
            return Err(Unsure("a color without a name"));
        }
        Ok(number)
    };
    let colors =
        Colors { primaries: number(primaries_name)?, transfer: number(transfer_name)?, matrix: number(matrix_name)? };
    Ok((colors, ranged && fields.take::<1>()?[0] >> 7 == 1))
}

/// The private data of an MPEG-4 sound, from its description.
fn read_esds(data: &[u8]) -> Sure<Vec<u8>> {
    match read_description(data)? {
        (0x40, private) => Ok(private.to_vec()),
        _ => Err(Unsure("a sound that isn't AAC")),
    }
}

/// What kind of sound a description is of, and its private data.
fn read_description(data: &[u8]) -> Sure<(u8, &[u8])> {
    let odd = Unsure("an unusual description of a sound");
    let mut rest = data.get(4..).ok_or(odd)?;
    let inside = |rest: &mut &[u8], tag: u8| -> Sure<()> {
        let (kind, mut after) = rest.split_first().ok_or(odd)?;
        let mut size = 0usize;
        for nth in 0.. {
            let (byte, next) = after.split_first().filter(|_| nth < 4).ok_or(odd)?;
            after = next;
            size = size << 7 | usize::from(byte & 0x7F);
            if byte & 0x80 == 0 {
                break;
            }
        }
        *rest = after.get(..size).filter(|_| *kind == tag).ok_or(odd)?;
        Ok(())
    };
    inside(&mut rest, 3)?;
    // Its number, and flags for more, which there isn't.
    let flags = rest.get(2).ok_or(odd)?;
    rest = rest.get(3..).filter(|_| flags & 0xE0 == 0).ok_or(odd)?;
    inside(&mut rest, 4)?;
    let kind = *rest.first().ok_or(odd)?;
    rest = rest.get(13..).ok_or(odd)?;
    // (Sounds other than AAC have none.)
    if matches!(kind, 0x40 | 0x66..=0x68) {
        inside(&mut rest, 5)?;
    }
    Ok((kind, rest))
}

/// A track's samples, as its tables list them.
struct Listed {
    list: Vec<Sample>,
    /// How long they last together.
    total: i64,
    reorders: bool,
    shift: i64,
    /// Whether the table of how long they last has more than one entry.
    uneven: bool,
    rate: (u64, u64),
    bit_rate: u64,
}

impl Listed {
    fn read(movie: &mut Movie, boxes: &[BoxHead], kind: Kind, scale: u64, lasts: i64, bounds: Bounds) -> Sure<Self> {
        for (nth, part) in boxes.iter().enumerate() {
            match &part.kind {
                b"stts" | b"ctts" | b"stss" | b"stsc" | b"stsz" | b"stz2" | b"stco" | b"co64" | b"sdtp" => {
                    if boxes[..nth].iter().any(|before| before.kind == part.kind) || part.end - part.body < 4 {
                        return Err(Unsure("a table that is there twice, or isn't whole"));
                    }
                }
                // (Of these, FFmpeg takes the groups of sync points.)
                b"sgpd" | b"sbgp"
                    if movie.body(part).get(4..8).is_some_and(|kind| !matches!(kind, b"sync" | b"rap ")) => {}
                b"csgp" | b"cslg" | b"subs" | b"padb" | b"stdp" | b"free" | b"skip" => {}
                _ => return Err(Unsure("a table that isn't known")),
            }
        }
        let tables = mp4::read_tables(&mut movie.boxes, boxes)?;
        let (Some(places), Some(sizes)) = (tables.chunk_table, tables.size_table) else {
            return Err(Unsure("a track without samples"));
        };
        // (They are no longer than the movie's box, which is in memory.)
        let mut budget = movie.data.len() as u64 * 2;
        let count = Fields::new(movie.body(&sizes).get(8..).unwrap_or_default()).u32()? as usize;
        let sizes = mp4::sample_sizes(&mut movie.boxes, sizes, &mut budget)?;
        let places = mp4::chunk_offsets(&mut movie.boxes, places, &mut budget)?;
        // Every table is of the same samples, all of them of the one kind.
        let sum = |counts: &mut dyn Iterator<Item = u32>| counts.map(u64::from).sum::<u64>();
        let all = count as u64;
        let same = mp4::samples_in_chunks(&tables.stsc, places.len() as u64)? == all
            && sum(&mut tables.stts.iter().map(|run| run.0)) == all
            && (tables.ctts.is_empty() || sum(&mut tables.ctts.iter().map(|run| run.0)) == all)
            && tables.stsc.iter().all(|run| run.2 == 1)
            && tables.stsc.first().is_some_and(|run| run.0 == 1)
            && tables.stsc.last().is_some_and(|run| run.0 as usize <= places.len());
        if count == 0 || count > bounds.samples || !same {
            return Err(Unsure("tables that don't agree"));
        }
        // As many as could be there at a byte each, before room is made.
        if all > bounds.file || tables.stts.iter().any(|run| run.0 == 0) {
            return Err(Unsure("tables that don't agree"));
        }
        // (Sound that isn't compressed is listed another way.)
        if kind == Kind::Audio && tables.stts.len() == 1 && tables.stts[0].1 == 1 {
            return Err(Unsure("a sound listed by its samples"));
        }
        let total: i64 = tables.stts.iter().map(|run| i64::from(run.0) * i64::from(run.1)).sum();
        let mut list: Vec<Sample> = Vec::with_capacity(count);
        let mut samples = Samples::new(&tables);
        let (mut run, mut bytes) = (0, 0u64);
        for (chunk, mut at) in (1u64..).zip(places) {
            while tables.stsc.get(run + 1).is_some_and(|next| u64::from(next.0) <= chunk) {
                run += 1;
            }
            for _ in 0..tables.stsc[run].1 {
                let sample = samples.next().ok_or(Unsure("tables that don't agree"))?;
                let size = sizes.get(list.len());
                let end = at.checked_add(size).filter(|end| size > 0 && *end <= bounds.file);
                list.push(Sample {
                    at,
                    dts: sample.dts as i64 - tables.dts_shift,
                    size: size as u32,
                    lasts: 0,
                    later: (sample.cts - sample.dts) as i32,
                    key: sample.key,
                    dropped: false,
                });
                at = end.ok_or(Unsure("a sample that isn't in the file"))?;
                bytes += size;
            }
        }
        for nth in 0..count {
            let next = list.get(nth + 1).map_or(total - tables.dts_shift, |next| next.dts);
            list[nth].lasts = u32::try_from(next - list[nth].dts).unwrap_or(0);
            if list[nth].lasts == 0 && nth + 1 < count {
                return Err(Unsure("samples at the same time"));
            }
        }
        let bits = bytes.checked_mul(8).and_then(|bits| bits.checked_mul(scale)).ok_or(Unsure("too many bytes"))?;
        let frames = all.checked_mul(scale).ok_or(Unsure("too many samples"))?;
        let rate = reduce(frames, total.max(1) as u64, i32::MAX as u64);
        if rate.0 == 0 || rate.1 == 0 {
            return Err(Unsure("a video without a frame rate"));
        }
        Ok(Listed {
            list,
            total,
            reorders: !tables.ctts.is_empty(),
            shift: tables.dts_shift,
            uneven: tables.stts.len() > 1,
            rate,
            bit_rate: bits / lasts.min(total).max(1) as u64,
        })
    }
}

/// How a tag's value is written.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Written {
    Text,
    Byte,
    /// A byte, after three others.
    Fourth,
    /// A number and how many there are.
    Of,
}

/// What FFmpeg calls a tag, and how its value is written.
fn tag_name(kind: &[u8; 4]) -> Option<(&'static str, Written)> {
    use Written::{Byte, Fourth, Of, Text};
    Some(match kind {
        b"\xA9nam" => ("title", Text),
        b"\xA9too" | b"\xA9swr" | b"\xA9enc" => ("encoder", Text),
        b"\xA9ART" | b"\xA9aut" => ("artist", Text),
        b"\xA9alb" => ("album", Text),
        b"\xA9day" => ("date", Text),
        b"\xA9gen" => ("genre", Text),
        b"\xA9cmt" | b"\xA9inf" => ("comment", Text),
        b"\xA9wrt" | b"\xA9com" => ("composer", Text),
        b"\xA9grp" => ("grouping", Text),
        b"\xA9lyr" => ("lyrics", Text),
        b"\xA9cpy" | b"cprt" => ("copyright", Text),
        b"\xA9PRD" | b"\xA9prd" => ("producer", Text),
        b"\xA9chp" => ("chapter", Text),
        b"\xA9dir" => ("director", Text),
        b"\xA9dis" => ("disclaimer", Text),
        b"\xA9ed1" => ("edit_date", Text),
        b"\xA9fmt" => ("original_format", Text),
        b"\xA9hst" => ("host_computer", Text),
        b"\xA9mak" | b"manu" => ("make", Text),
        b"\xA9mod" | b"modl" => ("model", Text),
        b"\xA9ope" => ("original_artist", Text),
        b"\xA9prf" => ("performers", Text),
        b"\xA9req" => ("playback_requirements", Text),
        b"\xA9src" => ("original_source", Text),
        b"\xA9st3" => ("subtitle", Text),
        b"\xA9trk" => ("track", Text),
        b"\xA9url" => ("URL", Text),
        b"\xA9wrn" => ("warning", Text),
        b"\xA9xyz" => ("location", Text),
        b"aART" => ("album_artist", Text),
        b"apID" => ("account_id", Text),
        b"catg" => ("category", Text),
        b"desc" => ("description", Text),
        b"keyw" => ("keywords", Text),
        b"ldes" => ("synopsis", Text),
        b"name" => ("name", Text),
        b"purd" => ("purchase_date", Text),
        b"soaa" => ("sort_album_artist", Text),
        b"soal" => ("sort_album", Text),
        b"soar" => ("sort_artist", Text),
        b"soco" => ("sort_composer", Text),
        b"sonm" => ("sort_name", Text),
        b"sosn" => ("sort_show", Text),
        b"tven" => ("episode_id", Text),
        b"tvnn" => ("network", Text),
        b"tvsh" => ("show", Text),
        b"akID" => ("account_type", Byte),
        b"cpil" => ("compilation", Byte),
        b"egid" => ("episode_uid", Byte),
        b"hdvd" => ("hd_video", Byte),
        b"pcst" => ("podcast", Byte),
        b"pgap" => ("gapless_playback", Byte),
        b"rtng" => ("rating", Byte),
        b"stik" => ("media_type", Byte),
        b"tves" => ("episode_sort", Fourth),
        b"tvsn" => ("season_number", Fourth),
        b"disk" => ("disc", Of),
        b"trkn" => ("track", Of),
        _ => return None,
    })
}

/// What a file or a track says of itself: QuickTime's texts, and iTunes'
/// list of tags.
fn read_user_data(movie: &mut Movie, udta: &BoxHead, said: &mut Said) -> Sure<()> {
    let parts = movie.children(udta)?;
    if parts.len() > MOST_TAGS {
        return Err(Unsure("too many tags"));
    }
    let mut meta = None;
    for part in parts {
        let body = movie.body(&part);
        match &part.kind {
            b"meta" => once(&mut meta, read_meta(movie, &part, said)?)?,
            b"chpl" => read_chapter_list(body, &mut said.chapters)?,
            b"free" | b"skip" => {}
            // Windows' own tags, and a track's title: FFmpeg reads neither.
            b"Xtra" | b"titl" => {}
            kind => match tag_name(kind) {
                Some((name, Written::Text)) => read_text(name, body, &mut said.tags)?,
                // Those FFmpeg takes no notice of.
                None if kind[0] == 0xA9 => {}
                _ => return Err(Unsure("user data that isn't known")),
            },
        }
    }
    Ok(())
}

/// Chapters as Nero lists them.
fn read_chapter_list(body: &[u8], chapters: &mut Vec<Chapter>) -> Sure<()> {
    let mut fields = Fields::new(body);
    let version = fields.take::<4>()?[0];
    fields.skip(if version > 0 { 4 } else { 0 })?;
    let count = usize::from(fields.take::<1>()?[0]);
    for id in 0..count {
        let start = fields.i64()?;
        let size = usize::from(fields.take::<1>()?[0]);
        let title = &body[body.len() - fields.remaining()..];
        let title = text(title.get(..size).ok_or(Unsure("a chapter's name that is cut short"))?)?;
        fields.skip(size)?;
        if start < 0 || chapters.iter().any(|known| known.id == id) {
            return Err(Unsure("chapters that are listed twice"));
        }
        chapters.push(Chapter { id, start, end: None, scale: 10_000_000, title });
    }
    Ok(())
}

/// One of QuickTime's texts, which are in one language or more.
fn read_text(name: &'static str, body: &[u8], tags: &mut Tags) -> Sure<()> {
    if body.is_empty() {
        return Err(Unsure("a text that is empty"));
    }
    // Too short to say its size and language: only the text.
    if body.len() <= 4 {
        tags.set(name, Some(ascii(body)?));
        return Ok(());
    }
    let mut fields = Fields::new(body);
    let size = usize::from(u16::from_be_bytes(fields.take::<2>()?));
    let code = u16::from_be_bytes(fields.take::<2>()?);
    // Some are only the text.
    if size > body.len() {
        tags.set(name, Some(text(body)?));
        return Ok(());
    }
    let value = body[4..].get(..size).ok_or(Unsure("a text that is cut short"))?;
    let value = if code < 0x400 || code == 0x7FFF { ascii(value)? } else { text(value)? };
    tags.set(name, Some(value.clone()));
    if let Some(language) = language(code)?.filter(|language| language != "und") {
        tags.set(&format!("{name}-{language}"), Some(value));
    }
    Ok(())
}

/// A text in the Macintosh's characters, of which only those that are ASCII's
/// too are read.
fn ascii(value: &[u8]) -> Sure<String> {
    if value.is_ascii() { text(value) } else { Err(Unsure("a text in the Macintosh's characters")) }
}

fn read_meta(movie: &mut Movie, meta: &BoxHead, said: &mut Said) -> Sure<()> {
    // (QuickTime's has no version.)
    let skip = match movie.body(meta).get(4..12) {
        Some([b'h', b'd', b'l', b'r', ..]) => 0,
        Some([.., b'h', b'd', b'l', b'r']) => 4,
        _ => return Err(Unsure("metadata that doesn't say what it is")),
    };
    let mut listed = false;
    for part in movie.children_after(meta, skip)? {
        match &part.kind {
            b"hdlr" if handler_kind(movie.body(&part))? == *b"mdir" => {}
            b"ilst" => {
                let items = movie.children(&part)?;
                if items.len() > MOST_TAGS || std::mem::replace(&mut listed, true) {
                    return Err(Unsure("too many tags"));
                }
                for item in items {
                    read_item(movie, &item, said)?;
                }
            }
            b"free" | b"skip" => {}
            _ => return Err(Unsure("metadata that isn't known")),
        }
    }
    Ok(())
}

/// One of iTunes' tags.
fn read_item(movie: &mut Movie, item: &BoxHead, said: &mut Said) -> Sure<()> {
    let tags = &mut said.tags;
    match &item.kind {
        b"----" => return read_named_item(movie.body(item), tags),
        b"covr" => return read_covers(movie, item, &mut said.covers),
        _ => {}
    }
    let Some((name, how)) = tag_name(&item.kind) else {
        return match &item.kind {
            // How fast it is, and numbers of the store's and of Google's.
            b"tmpo" | b"cmID" | b"cnID" | b"atID" | b"plID" | b"geID" | b"sfID" | b"xid " | b"purl" | b"ownr"
            | b"itnu" | b"shwm" | b"gsst" | b"gstd" | b"gssd" | b"gspu" | b"gspm" | b"gshh" => Ok(()),
            kind if kind[0] == 0xA9 => Ok(()),
            _ => Err(Unsure("a tag that isn't known")),
        };
    };
    let values = movie.entries(item, 0)?;
    if values.is_empty() || values.last().is_some_and(|last| last.end != item.end) {
        return Err(Unsure("a tag that isn't all values"));
    }
    for (nth, value) in values.iter().enumerate() {
        let mut fields = Fields::new(movie.body(value));
        let (b"data", kind) = (&value.kind, fields.u32()?) else {
            return Err(Unsure("a tag that isn't all values"));
        };
        fields.skip(4)?;
        let value = &movie.body(value)[8..];
        let number = |at: usize| value.get(at..at + 2).map(|n| i16::from_be_bytes([n[0], n[1]]));
        let short = Unsure("a tag that is too short");
        let value = match how {
            Written::Text => match kind {
                0 | 3 => ascii(value)?,
                1 | 4 => text(value)?,
                // Pictures, and texts in other characters.
                5..=20 | 2 => return Ok(()),
                _ => return Err(Unsure("a tag's value of an unusual kind")),
            },
            Written::Byte => value.first().ok_or(short)?.to_string(),
            Written::Fourth => value.get(3).ok_or(short)?.to_string(),
            Written::Of => match (number(2).ok_or(short)?, number(4).unwrap_or(0)) {
                (nth, 0) => nth.to_string(),
                (nth, of) => format!("{nth}/{of}"),
            },
        };
        if how != Written::Text {
            tags.set(name, Some(value));
            return Ok(());
        }
        if nth > 0 || tags.has(name) {
            return Err(Unsure("a tag with more than one value"));
        }
        tags.set(name, Some(value));
    }
    Ok(())
}

/// The covers, of which those that aren't pictures FFmpeg knows are left out.
fn read_covers(movie: &mut Movie, item: &BoxHead, covers: &mut Vec<&'static str>) -> Sure<()> {
    for value in movie.entries(item, 0)? {
        let body = movie.body(&value);
        let (b"data", kind) = (&value.kind, Fields::new(body).u32()?) else {
            return Err(Unsure("a cover that isn't one"));
        };
        let picture = body.get(8..).unwrap_or_default();
        match (kind, picture) {
            (13 | 14, [0xFF, 0xD8, 0xFF, ..]) => covers.push("mjpeg"),
            (13 | 14, [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, ..]) => covers.push("png"),
            (0..=12, [_, ..]) => {}
            _ => return Err(Unsure("a cover of an unusual kind")),
        }
        if covers.len() > MOST_TRACKS {
            return Err(Unsure("too many covers"));
        }
    }
    Ok(())
}

/// A tag with a name of its own.
fn read_named_item(body: &[u8], tags: &mut Tags) -> Sure<()> {
    let odd = Unsure("a tag that isn't a name and a value");
    let mut fields = Fields::new(body);
    let mut part = |kind: &[u8; 4]| -> Sure<&[u8]> {
        let size = fields.u32()? as usize;
        let start = body.len() - fields.remaining();
        if fields.take::<4>()? != *kind {
            return Err(odd);
        }
        fields.skip(size.checked_sub(8).ok_or(odd)?)?;
        body[start + 4..].get(4..size - 8).ok_or(odd)
    };
    let (_, name, value) = (part(b"mean")?, part(b"name")?, part(b"data")?);
    let name = text(name)?;
    let value = value.get(4..).ok_or(odd)?;
    match name.as_str() {
        "iTunSMPB" | "DISCSUBTITLE" => Err(Unsure("a tag that changes more than itself")),
        "cdec" => Ok(()),
        _ if fields.remaining() > 0 || value.is_empty() => Err(odd),
        _ => {
            tags.set(&name, Some(text(value)?));
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fuzz::{self, Bytes, Rng};
    use crate::reader::{ac3, h264};
    use crate::source::Source;

    fn bx(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
        let data = parts.concat();
        [&(data.len() as u32 + 8).to_be_bytes(), &kind[..], &data].concat()
    }

    fn n(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|value| value.to_be_bytes()).collect()
    }

    /// One with a version and flags.
    fn full(kind: &[u8; 4], flags: u32, values: &[u32]) -> Vec<u8> {
        bx(kind, &[&n(&[flags]), &n(values)])
    }

    const KEY: &[u8] = b"\0\0\0\x0B\x65\x88\x84\0\x47\x0D\x64\x09\xD5\xE4\x01";
    const OTHER: &[u8] = b"\0\0\0\x03\x41\x9A\x01";
    const UPRIGHT: [u32; 9] = [1 << 16, 0, 0, 0, 1 << 16, 0, 0, 0, 1 << 30];

    /// What a film in H.264 and AC-3 is made of: 20 s, a chunk a second.
    struct Film {
        brand: [u8; 4],
        /// More boxes in the movie, before its tracks and after them, in its
        /// video's track and its sample entry.
        before: Vec<u8>,
        movie: Vec<u8>,
        track: Vec<u8>,
        entry: Vec<u8>,
        /// The video's edits, of how long and from where.
        edits: Vec<(u32, i32)>,
        matrix: [u32; 9],
        /// Whether the movie comes after the media.
        last: bool,
    }

    impl Default for Film {
        fn default() -> Self {
            Film {
                brand: *b"isom",
                before: Vec::new(),
                movie: Vec::new(),
                track: Vec::new(),
                entry: bx(b"pasp", &[&n(&[1, 1])]),
                edits: vec![(20_000, 1024)],
                matrix: UPRIGHT,
                last: false,
            }
        }
    }

    impl Film {
        fn file(&self) -> Vec<u8> {
            let heard = ac3::tests::frame(ac3::tests::FILM, 896);
            // A second of each, and where they are in it.
            let (mut media, mut places) = (Vec::new(), [Vec::new(), Vec::new()]);
            for second in 0..20 {
                places[0].push(media.len() as u32);
                for nth in 0..25 {
                    media.extend(if nth == 0 && second % 5 == 0 { KEY } else { OTHER });
                }
                places[1].push(media.len() as u32);
                (0..25).for_each(|_| media.extend(&heard));
            }
            let head = bx(b"ftyp", &[&self.brand, &n(&[512]), b"isomavc1"]);
            let track = |id: u32, kind: &[u8; 4], more: &[u8], scale: u32, tables: &[Vec<u8>], at: u32| {
                let header = [&[0, 0, id, 0, 20_000, 0, 0, 0, 0][..], &self.matrix, &[320 << 16, 180 << 16]].concat();
                let places: Vec<u32> = places[id as usize - 1].iter().map(|place| place + at).collect();
                let tables = [&tables.concat()[..], &full(b"stsc", 0, &[1, 1, 25, 1])].concat();
                let tables = bx(b"stbl", &[&tables, &full(b"stco", 0, &[&[20], &places[..]].concat())]);
                let here = bx(b"dinf", &[&bx(b"dref", &[&n(&[0, 1]), &full(b"url ", 1, &[])])]);
                let handler = bx(b"hdlr", &[&n(&[0, 0]), kind, &n(&[0, 0, 0]), b"\0"]);
                // (In French.)
                let header_of_media = full(b"mdhd", 0, &[0, 0, scale, 20 * scale, 0x1A41 << 16]);
                let media = bx(b"mdia", &[&header_of_media, &handler, &bx(b"minf", &[&here, &tables])]);
                bx(b"trak", &[&full(b"tkhd", 3, &header), more, &media])
            };
            let sizes: Vec<u32> = (0..500).map(|nth| if nth % 125 == 0 { KEY } else { OTHER }.len() as u32).collect();
            let picture = [&[0; 24][..], &n(&[320 << 16 | 180, 0, 0, 0]), &[0; 34], &n(&[0x0018_FFFF])].concat();
            let picture = bx(b"avc1", &[&picture[..78], &bx(b"avcC", &[h264::tests::PRIVATE]), &self.entry]);
            let video = [
                bx(b"stsd", &[&n(&[0, 1]), &picture]),
                full(b"stts", 0, &[1, 500, 512]),
                full(b"ctts", 0, &[1, 500, 1024]),
                full(b"stss", 0, &[4, 1, 126, 251, 376]),
                full(b"stsz", 0, &[&[0, 500], &sizes[..]].concat()),
            ];
            let sound =
                [&[0; 16][..], &n(&[6 << 16 | 16, 0, 48_000 << 16]), &bx(b"dac3", &[&[0x10, 0x3D, 0xC0]])].concat();
            let sound = [
                bx(b"stsd", &[&n(&[0, 1]), &bx(b"ac-3", &[&sound])]),
                full(b"stts", 0, &[1, 500, 1536]),
                full(b"stsz", 0, &[heard.len() as u32, 500]),
            ];
            let edits = self.edits.iter().flat_map(|(lasts, from)| [*lasts, *from as u32, 1 << 16]);
            let edits = full(b"elst", 0, &[self.edits.len() as u32].into_iter().chain(edits).collect::<Vec<_>>());
            let more = [&bx(b"edts", &[&edits]), &self.track[..]].concat();
            let header = [&[0, 0, 1000, 20_000, 1 << 16, 0, 0, 0][..], &UPRIGHT, &[0; 7]].concat();
            let movie = |at: u32| {
                let tracks = [track(1, b"vide", &more, 12_800, &video, at), track(2, b"soun", &[], 48_000, &sound, at)];
                bx(b"moov", &[&full(b"mvhd", 0, &header), &self.before, &tracks.concat(), &self.movie])
            };
            let at = head.len() as u32 + 8;
            let media = bx(b"mdat", &[&media]);
            if self.last {
                return [head, media, movie(at)].concat();
            }
            let movie = movie(at + movie(0).len() as u32);
            [head, movie, media].concat()
        }
    }

    /// `file`, in a folder that goes with what this gives.
    fn written_out(file: &[u8]) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = crate::testing::tempdir();
        let path = dir.path().join("film.mp4");
        std::fs::write(&path, file).unwrap();
        (dir, path)
    }

    fn open(file: &[u8]) -> Sure<(Mp4, RawOutput)> {
        let (_dir, path) = written_out(file);
        open_at(&path)
    }

    fn open_at(path: &std::path::Path) -> Sure<(Mp4, RawOutput)> {
        let mut file = Mp4::open(Window::new(Source::open(path).unwrap(), MOST_READ).unwrap());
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
        let what = || bx(b"what", &[]);
        let mut film = Film {
            movie: [tags(&[item(b"what", 1, b"?"), item(b"\xA9nam", 1, b"A film")]), what()].concat(),
            track: what(),
            entry: what(),
            // Turned a quarter.
            matrix: [0, 1 << 16, 0, u32::MAX << 16, 0, 0, 0, 0, 1 << 30],
            ..Default::default()
        };
        assert!(open(&film.file()).is_err());
        for last in [false, true] {
            film.last = last;
            let said = headers_of(&film.file()).unwrap();
            let [video, sound] = &said.streams[..] else { panic!("{} streams", said.streams.len()) };
            assert_eq!((video.codec_name.as_deref(), video.pix_fmt.as_deref()), (Some("h264"), Some("yuv420p")));
            assert_eq!(
                (video.width, video.height, video.level),
                (Some(320), Some(180), Some(h264::tests::PRIVATE[3].into()))
            );
            assert_eq!((video.avg_frame_rate.as_deref(), video.disposition["default"]), (Some("25/1"), 1));
            assert_eq!((&video.tags["language"][..], video.side_data_list[0]["rotation"].as_i64()), ("fra", Some(-90)));
            assert_eq!((sound.codec_name.as_deref(), sound.channels), (Some("ac3"), Some(6)));
            assert_eq!(sound.sample_rate.as_deref(), Some("48000"));
            let format = said.format.unwrap();
            assert_eq!((format.duration.as_deref(), &format.tags["title"][..]), (Some("20.000000"), "A film"));
        }
    }

    fn why_not(film: Film) -> &'static str {
        match open(&film.file()) {
            Ok(_) => "it's certain",
            Err(Unsure(why)) => why,
        }
    }

    fn item(kind: &[u8; 4], how: u32, value: &[u8]) -> Vec<u8> {
        bx(kind, &[&bx(b"data", &[&n(&[how, 0]), value])])
    }

    fn tags(items: &[Vec<u8>]) -> Vec<u8> {
        let handler = bx(b"hdlr", &[&n(&[0, 0]), b"mdirappl", &[0; 9]]);
        bx(b"udta", &[&bx(b"meta", &[&n(&[0]), &handler, &bx(b"ilst", &[&items.concat()])])])
    }

    #[test]
    fn a_film_is_read() {
        let named = [full(b"mean", 0, &[]), bx(b"name", &[&n(&[0]), b"Mood"]), bx(b"data", &[&n(&[1, 0]), b"Good"])];
        let film = Film {
            movie: tags(&[
                item(b"\xA9nam", 1, b"A film"),
                item(b"trkn", 0, &[0, 0, 0, 3, 0, 12, 0, 0]),
                item(b"stik", 21, &[9]),
                bx(b"----", &[&named.concat()]),
            ]),
            track: bx(b"udta", &[&bx(b"name", &[b"A name"]), &bx(b"\xA9nam", &[&[0, 5, 0x15, 0xC7], b"Title"])]),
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
        assert_eq!((video.start_time.as_deref(), video.duration.as_deref()), (Some("0.000000"), Some("20.000000")));
        assert_eq!((video.tags["title"].as_str(), video.tags["name"].as_str()), ("Title", "A name"));
        assert_eq!((video.tags["language"].as_str(), video.disposition["default"]), ("fra", 1));
        assert_eq!((sound.codec_name.as_deref(), sound.channel_layout.as_deref()), (Some("ac3"), Some("5.1(side)")));
        assert_eq!((sound.bit_rate.as_deref(), sound.duration.as_deref()), (Some("224000"), Some("16.000000")));
        let format = said.format.unwrap();
        assert_eq!((format.duration.as_deref(), format.start_time.as_deref()), (Some("20.000000"), Some("0.000000")));
        let tag = |name: &str| format.tags[name].as_str();
        assert_eq!((tag("title"), tag("track"), tag("media_type"), tag("Mood")), ("A film", "3/12", "9", "Good"));
        assert_eq!((tag("major_brand"), tag("compatible_brands")), ("isom", "isomavc1"));
        assert_eq!(file.last_packets(0, 19_000, false).unwrap(), HashMap::from([(0, 20_000), (1, 16_000)]));
        // A part ends 11 s past where it is looked for.
        // The sound, which comes later in the file, is a second behind then,
        // and its last packet isn't done.
        assert_eq!(file.last_packets(0, 1_000, true).unwrap(), HashMap::from([(0, 12_000), (1, 10_912)]));
        let (_, last) = open(&Film { last: true, ..film }.file()).unwrap();
        assert_eq!(last.streams[0].duration.as_deref(), Some("20.000000"));
    }

    /// What Windows, Google and some tools for films write, which FFmpeg
    /// takes no notice of, and names too short to say their size.
    #[test]
    fn tags_that_say_nothing_are_passed_over() {
        let film = |name: &[u8]| Film {
            movie: tags(&[item(b"gsst", 1, b"0"), item(b"gstd", 1, b"12345")]),
            track: bx(b"udta", &[&bx(b"name", &[name]), &bx(b"titl", &[b"What FFmpeg leaves out"])]),
            ..Default::default()
        };
        for name in ["E", "Eng", "Main"] {
            let (_, said) = open(&film(name.as_bytes()).file()).unwrap();
            assert_eq!(said.streams[0].tags["name"], name);
            assert!(!said.streams[0].tags.contains_key("titl") && !said.format.unwrap().tags.contains_key("gsst"));
        }
        assert_eq!(why_not(film(b"")), "a text that is empty");
        assert_eq!(why_not(film(b"\x8E")), "a text in the Macintosh's characters");
        let windows = bx(b"udta", &[&bx(b"Xtra", &[&[0, 0, 0, 40], b"WM/SharedUserRating"])]);
        assert_eq!(why_not(Film { movie: windows, ..Default::default() }), "it's certain");
    }

    #[test]
    fn a_cover_rounds_when_the_file_starts() {
        let (file, _) = open(&Film::default().file()).unwrap();
        let mut tracks: Vec<Track> = file.tracks.into_iter().filter(|track| track.kind == Kind::Audio).collect();
        tracks[0].scale = 44_100;
        tracks[0].starts = Some(2112);
        let start = |tracks: &[Track]| timings(tracks, |track| track.starts).unwrap().0;
        assert_eq!(start(&tracks), 47_891);
        // 4,310 of a cover's 90,000 ticks a second.
        tracks.push(Track::cover("mjpeg"));
        assert_eq!(start(&tracks), 47_889);
    }

    #[test]
    fn edits_move_times() {
        let times = |edits: &[(u32, i32)]| {
            let (mut file, said) = open(&Film { edits: edits.to_vec(), ..Default::default() }.file()).unwrap();
            let (video, format) = (&said.streams[0], said.format.unwrap());
            let said = [&video.start_time, &video.duration, &format.start_time, &format.duration];
            let said = said.map(|time| time.as_deref().unwrap().trim_end_matches('0').to_owned());
            (said, file.last_packets(0, 19_000, false).map(|ends| ends[&0]).ok())
        };
        let said = |said: [&str; 4], end: i64| (said.map(str::to_owned), Some(end));
        assert_eq!(times(&[]), said(["0.08", "20.", "0.", "20.08"], 20_080));
        assert_eq!(times(&[(500, -1), (20_000, 1024)]), said(["0.5", "20.", "0.", "20.5"], 20_500));
        // From 2 s on, which the key frame at the start is needed for, and on
        // to the second key frame after its end, which there isn't.
        assert_eq!(times(&[(10_000, 1024 + 25_600)]), said(["0.", "10.", "0.", "16."], 18_000));
    }

    #[test]
    fn chapters_and_covers_are_read() {
        let list = |names: &[(u64, &str)]| {
            let of = |(start, name): &(u64, &str)| {
                [&(start * 10_000_000).to_be_bytes()[..], &[name.len() as u8], name.as_bytes()].concat()
            };
            let names: Vec<u8> = names.iter().flat_map(of).collect();
            bx(b"chpl", &[&n(&[0]), &[names.len().min(2) as u8], &names])
        };
        let picture =
            [bx(b"data", &[&n(&[13, 0]), b"\xFF\xD8\xFF\xE0"]), bx(b"data", &[&n(&[14, 0]), b"\x89PNG\r\n\x1A\n"])];
        let cover = bx(b"covr", &[&picture.concat()]);
        let film = |names: &[(u64, &str)]| Film {
            movie: bx(b"udta", &[&tags(std::slice::from_ref(&cover))[8..], &list(names)]),
            ..Default::default()
        };
        let (mut file, said) = open(&film(&[(0, "One"), (8, "")]).file()).unwrap();
        let covers: Vec<_> = said.streams.iter().skip(2).collect();
        let codecs: Vec<_> = covers.iter().map(|cover| cover.codec_name.as_deref()).collect();
        assert_eq!((codecs, covers[0].disposition["attached_pic"]), (vec![Some("mjpeg"), Some("png")], 1));
        let chapters: Vec<_> = said.chapters.iter().map(|c| (c.start_time.clone(), c.end_time.clone())).collect();
        let time = |time: &str| Some(time.to_owned());
        assert_eq!(chapters, [(time("0.000000"), time("8.000000")), (time("8.000000"), time("20.000000"))]);
        assert_eq!((said.chapters[0].tags["title"].as_str(), said.chapters[1].tags["title"].as_str()), ("One", ""));
        // A cover comes before all packets, at the file's start.
        let ends = HashMap::from([(0, 20_000), (1, 16_000), (2, 0), (3, 0)]);
        assert_eq!(file.last_packets(0, 19_000, false).unwrap(), ends);
        assert_eq!(why_not(film(&[(0, "One"), (0, "Two")])), "two chapters at the same time");
    }

    #[test]
    fn how_a_picture_is_shown_is_read() {
        let turned = |[a, b, c, d]: [i32; 4]| {
            let [a, b, c, d] = [a, b, c, d].map(|n| (n << 16) as u32);
            let film = Film { matrix: [a, b, 0, c, d, 0, 180 << 16, 0, 1 << 30], ..Default::default() };
            let (_, said) = open(&film.file()).unwrap();
            let info = crate::probe::media_info(said, std::path::Path::new("film.mp4"));
            let video = info.video().unwrap();
            (video.rotation, video.mirrored)
        };
        assert_eq!(turned([1, 0, 0, 1]), (None, None));
        assert_eq!(turned([0, 1, -1, 0]), (Some(-90), Some(false)));
        assert_eq!(turned([0, -1, 1, 0]), (Some(90), Some(false)));
        assert_eq!(turned([-1, 0, 0, -1]), (Some(-180), Some(false)));
        assert_eq!(turned([0, 1, 1, 0]), (Some(-90), Some(true)));
        let entry = [
            bx(b"colr", &[b"nclx", &[0, 9, 0, 16, 0, 9, 0]]),
            bx(b"mdcv", &[&[0; 16], &n(&[10_000_000, 1])]),
            bx(b"clli", &[&n(&[1000 << 16 | 400])]),
            bx(b"dvvC", &[&[1, 0, 0x10, 0x35, 0x10], &[0; 19]]),
        ];
        let (_, said) = open(&Film { entry: entry.concat(), ..Default::default() }.file()).unwrap();
        let video = &said.streams[0];
        assert_eq!(
            (video.color_transfer.as_deref(), video.color_primaries.as_deref()),
            (Some("smpte2084"), Some("bt2020"))
        );
        let dovi = &video.side_data_list[0];
        assert_eq!((&dovi["dv_profile"], &dovi["dv_level"]), (&json!(8), &json!(6)));
        assert_eq!(dovi["dv_bl_signal_compatibility_id"], 1);
    }

    #[test]
    fn what_isnt_certain_is_left() {
        let film = Film::default;
        assert_eq!(why_not(film()), "it's certain");
        assert_eq!(why_not(Film { before: tags(&[]), ..film() }), "tags before the tracks");
        assert_eq!(why_not(Film { brand: *b"qt  ", ..film() }), "it's certain");
        assert_eq!(why_not(Film { movie: full(b"mvex", 0, &[]), ..film() }), "a file in fragments");
        assert_eq!(why_not(Film { movie: bx(b"what", &[]), ..film() }), "a movie's box that isn't known");
        assert_eq!(why_not(Film { track: bx(b"what", &[]), ..film() }), "a track's box that isn't known");
        assert_eq!(why_not(Film { entry: bx(b"sinf", &[]), ..film() }), "a video's box that isn't known");
        assert_eq!(why_not(Film { edits: vec![(5_000, 0), (5_000, 0)], ..film() }), "more than one edit");
        assert_eq!(why_not(Film { edits: vec![(5_000, 1 << 30)], ..film() }), "an edit without samples");
        let aslant = [1 << 16, 1 << 16, 0, u32::MAX << 16, 1 << 16, 0, 0, 0, 1 << 30];
        assert_eq!(why_not(Film { matrix: aslant, ..film() }), "a video laid in an unusual way");
        let wide = [2 << 16, 0, 0, 0, 1 << 16, 0, 0, 0, 1 << 30];
        assert_eq!(why_not(Film { matrix: wide, ..film() }), "a video laid in an unusual way");
        let bright = bx(b"mdcv", &[&[0; 16], &n(&[10_000_001, 1])]);
        assert_eq!(why_not(Film { entry: bright, ..film() }), "an unusual peak");
        let tagged = |kind, how, value: &[u8]| Film { movie: tags(&[item(kind, how, value)]), ..film() };
        assert_eq!(why_not(tagged(b"what", 1, b"?")), "a tag that isn't known");
        assert_eq!(why_not(tagged(b"\xA9nam", 1, b"\xFF")), "a text that isn't UTF-8");
        assert_eq!(why_not(tagged(b"\xA9nam", 0, b"\x8E")), "a text in the Macintosh's characters");
        let many = vec![item(b"\xA9nam", 1, b"A film"); MOST_TAGS + 1];
        assert_eq!(why_not(Film { movie: tags(&many), ..film() }), "too many tags");
        let twice = [tags(&[]), tags(&[])].concat();
        assert_eq!(why_not(Film { movie: twice.clone(), ..film() }), "an element that is there twice");
        assert_eq!(why_not(Film { track: twice, ..film() }), "an element that is there twice");
        // A size of 64 bits, which FFmpeg takes for one of 1 here.
        let long = bx(b"\xA9nam", &[&n(&[1]), b"data", &n(&[0, 26, 1, 0]), b"Title"]);
        assert_eq!(why_not(Film { movie: tags(&[long]), ..film() }), "an entry of an unusual size");
        let mut short = film().file();
        short.pop();
        assert_eq!(open(&short).err().map(|Unsure(why)| why), Some("a file that is cut short"));
    }

    #[test]
    fn languages_are_named_as_ffmpeg_does() {
        let language = |code| language(code).ok();
        assert_eq!(language(0x15C7), Some(Some("eng".into())));
        assert_eq!(language(0x55C4), Some(Some("und".into())));
        assert_eq!((language(2), language(0x7FFF)), (Some(Some("ger".into())), Some(None)));
        assert_eq!((language(200), language(0x400)), (None, None));
    }

    #[test]
    fn hostile_files_are_refused_or_read() {
        let item = item(b"\xA9nam", 1, b"A film");
        let seeds = [
            Film::default().file(),
            Film { edits: vec![(500, -1), (9_000, 3072)], ..Default::default() }.file(),
            Film { movie: tags(&[item]), edits: Vec::new(), ..Default::default() }.file(),
        ];
        // Mostly where the lists are, which the media is much longer than.
        let input = move |rng: &mut Rng| {
            let seed = &seeds[rng.below(seeds.len())];
            let (head, rest) = seed.split_at(if rng.one_in(4) { seed.len() } else { 3500 });
            Bytes([&rng.mutate(head), rest].concat())
        };
        let limit = |file: &Bytes| (32 << 20) + 64 * file.0.len();
        fuzz::check("MP4 files for the reader", 1000, input, limit, |file| {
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
