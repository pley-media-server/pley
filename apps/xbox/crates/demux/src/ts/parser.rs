//! Takes MPEG-TS packets apart and puts access units together, whatever reads the packets: a
//! file, a live channel, or HLS' segments.

use std::collections::VecDeque;

use memchr::memmem;

use super::tables::{self, Carries, Entry, Section};
use crate::audio::{self, Cut, Latm};
use crate::picture::Messages;
use crate::track::{Said, Stream, audio_track};
use crate::{AudioCodec, AudioTrack, Ticks, VideoCodec, avc, codecs, hevc};

/// A packet, whatever its container puts around it.
pub(crate) const PACKET: usize = 188;
/// No picture is larger: what goes on longer without a new one is damaged.
const MAX_PICTURE: usize = 32 << 20;
/// Nor is anything between two frames of sound.
const MAX_SOUND: usize = 1 << 20;
/// The AC-3 a Blu-ray's TrueHD carries besides is a track of its own.
const CORE: u32 = 0x10000;
/// What its packets are told by.
const CORE_PACKETS: u8 = 0x76;
/// Times are kept in 33 bits.
const WRAP: i64 = 1 << 33;

/// What comes out of the packets.
pub(crate) enum Event {
    /// What the program's streams are, from here on.
    Streams(Vec<Stream>),
    /// What a track of sound turned out to be.
    Sound(u32, AudioTrack),
    Packet(Packet),
}

pub(crate) struct Packet {
    pub id: u32,
    /// Times by the stream's 90 kHz clock, which wraps after 33 bits.
    pub pts: i64,
    pub dts: Option<i64>,
    /// How much later it starts: a frame that shares its time with those before it.
    pub after: Ticks,
    pub video: bool,
    pub keyframe: bool,
    pub data: Vec<u8>,
}

/// The frames of a stream being cut out of what its packets carry.
struct Lane {
    pid: u16,
    id: u32,
    carries: Carries,
    /// Whether it is TrueHD's second stream, on the same PID.
    core: bool,
    wanted: bool,
    counter: Option<u8>,
    /// Whether what comes belongs to a unit whose beginning was seen.
    reading: bool,
    data: Vec<u8>,
    /// Where the times said so far count from in `data`.
    marks: VecDeque<(usize, i64, Option<i64>)>,
    /// The bytes left of the unit being read, when it says its length.
    left: Option<usize>,
    /// Of video: the pictures found in `data` so far.
    scan: Scan,
    /// The times of the last picture, how many came since its packet said one, and the
    /// time between two.
    last: Option<(i64, i64)>,
    unsaid: i64,
    step: i64,
    /// Of sound: when the next frame starts, whether frames follow each other as they should,
    /// and what the track is.
    next: Option<(i64, Ticks)>,
    synced: bool,
    track: AudioTrack,
    latm: Latm,
}

#[derive(Default)]
pub(crate) struct Parser {
    /// A Blu-ray's packets, which carry four bytes more.
    disc: bool,
    to_81: bool,
    programs: Section,
    /// The program that is played, by the PID of its table.
    program: Option<u16>,
    candidates: Vec<(u16, Section)>,
    lanes: Vec<Lane>,
    pub events: VecDeque<Event>,
}

impl Parser {
    pub fn new(disc: bool, to_81: bool) -> Parser {
        Parser { disc, to_81, ..Parser::default() }
    }

    /// Whether the program's table was read.
    pub fn knows(&self) -> bool {
        self.program.is_some()
    }

    pub fn has_video(&self) -> bool {
        self.lanes.iter().any(|l| matches!(l.carries, Carries::Video(_)))
    }

    /// The streams, as `(pid, whether it is video)`.
    pub fn pids(&self) -> impl Iterator<Item = (u16, bool)> + '_ {
        self.lanes.iter().map(|l| (l.pid, matches!(l.carries, Carries::Video(_))))
    }

    /// Settles which tracks are worth putting together.
    pub fn want(&mut self, wanted: impl Fn(u32) -> bool) {
        for lane in &mut self.lanes {
            let now = wanted(lane.id);
            if lane.wanted != now {
                lane.wanted = now;
                lane.forget();
            }
        }
    }

    /// Forgets what isn't whole: what comes next doesn't follow it.
    pub fn reset(&mut self) {
        for lane in &mut self.lanes {
            lane.forget();
            lane.counter = None;
            (lane.next, lane.last) = (None, None);
        }
        self.events.retain(|event| !matches!(event, Event::Packet(_)));
    }

    /// Gives what is whole, or as whole as it gets: nothing follows.
    pub fn finish(&mut self) {
        for lane in &mut self.lanes {
            lane.close(&mut self.events, true);
            lane.forget();
            lane.counter = None;
        }
    }

    /// Reads the packets in `data`, whose first byte is the first one's; they lie `stride` bytes
    /// apart. How many bytes were read: less than a packet's are left, or something that is none
    /// comes next.
    pub fn read(&mut self, data: &[u8], stride: usize) -> usize {
        let mut at = 0;
        while let Some(packet) = data.get(at..at + PACKET).and_then(<[u8]>::first_chunk::<PACKET>) {
            if packet[0] != 0x47 {
                break;
            }
            self.packet(packet);
            at += stride;
        }
        at.min(data.len())
    }

    fn packet(&mut self, packet: &[u8; PACKET]) {
        let starts = packet[1] & 0x40 != 0;
        let pid = u16::from_be_bytes([packet[1], packet[2]]) & 0x1FFF;
        // Damaged on its way, or empty.
        if packet[1] & 0x80 != 0 || pid == 0x1FFF {
            return;
        }
        let from = if packet[3] & 0x20 != 0 { 5 + usize::from(packet[4]) } else { 4 };
        let payload = if packet[3] & 0x10 != 0 { packet.get(from..).unwrap_or_default() } else { &[] };
        let mut known = false;
        for lane in self.lanes.iter_mut().filter(|l| l.pid == pid) {
            known = true;
            // Scrambled: nobody here has the key.
            if payload.is_empty() || !lane.wanted || packet[3] & 0xC0 != 0 {
                continue;
            }
            let counter = packet[3] & 15;
            let expected = lane.counter.replace(counter).map(|c| (c + 1) & 15);
            let jumps = from > 5 && packet[5] & 0x80 != 0;
            if expected.is_some_and(|e| e != counter) && !jumps {
                if expected == Some((counter + 1) & 15) {
                    // The same packet again.
                    continue;
                }
                if !starts {
                    // Some of it is missing: the frame is lost.
                    lane.forget();
                    continue;
                }
            }
            lane.add(payload, starts, &mut self.events);
        }
        if known {
            return;
        }
        if pid == 0 {
            if self.programs.add(payload, starts) && self.programs.kind() == Some(0) {
                let pids: Vec<u16> = tables::programs(self.programs.table()).take(64).collect();
                self.candidates.retain(|(pid, _)| pids.contains(pid));
                for pid in pids {
                    if !self.candidates.iter().any(|(known, _)| *known == pid) {
                        self.candidates.push((pid, Section::default()));
                    }
                }
                if self.program.is_some_and(|p| !self.candidates.iter().any(|(pid, _)| *pid == p)) {
                    self.program = None;
                }
            }
        } else if let Some((_, section)) = self.candidates.iter_mut().find(|(candidate, _)| *candidate == pid)
            && section.add(payload, starts)
            && section.kind() == Some(2)
            && self.program.is_none_or(|program| program == pid)
            && let Some(entries) = tables::streams(section.table(), self.disc).filter(|e| !e.is_empty())
        {
            self.program = Some(pid);
            self.streams(entries);
        }
    }

    /// Takes on what the program's table says, keeping what goes on as it was.
    fn streams(&mut self, entries: Vec<Entry>) {
        let mut lanes = Vec::new();
        let mut streams = Vec::new();
        let mut sounds = 0;
        for entry in entries {
            let id = u32::from(entry.pid);
            let mut lane = |id, core, carries| {
                let old = self.lanes.iter().position(|l| l.id == id && l.carries == carries);
                old.map_or_else(|| Lane::new(entry.pid, id, core, carries), |old| self.lanes.swap_remove(old))
            };
            let codec = match entry.carries {
                Carries::Video(codec) => {
                    let said = Said { dovi: entry.dovi, ..Said::default() };
                    streams.push(Stream::video(id, codec, &[], said, self.to_81));
                    lanes.push(lane(id, false, entry.carries));
                    continue;
                }
                Carries::OtherSound => {
                    sounds += 1;
                    continue;
                }
                Carries::Audio(codec) => codec,
                Carries::Latm => AudioCodec::Aac,
                Carries::Lpcm => AudioCodec::Pcm,
            };
            let mut sound = |id, core, codec, carries| {
                let mut lane = lane(id, core, carries);
                let known = std::mem::replace(&mut lane.track, audio_track(codec, sounds));
                lane.track.language.clone_from(&entry.language);
                if known.sample_rate > 0 {
                    lane.track = AudioTrack { ordinal: sounds, language: entry.language.clone(), ..known };
                }
                sounds += 1;
                streams.push(Stream::audio(id, lane.track.clone()));
                lanes.push(lane);
            };
            sound(id, false, codec, entry.carries);
            if codec == AudioCodec::TrueHd {
                sound(id | CORE, true, AudioCodec::Ac3, Carries::Audio(AudioCodec::Ac3));
            }
        }
        for lane in &mut self.lanes {
            lane.close(&mut self.events, true);
        }
        self.lanes = lanes;
        self.events.push_back(Event::Streams(streams));
    }
}

impl Lane {
    fn new(pid: u16, id: u32, core: bool, carries: Carries) -> Lane {
        Lane {
            pid,
            id,
            carries,
            core,
            wanted: true,
            counter: None,
            reading: false,
            data: Vec::new(),
            marks: VecDeque::new(),
            left: None,
            scan: Scan::default(),
            last: None,
            unsaid: 0,
            step: 0,
            next: None,
            synced: false,
            track: audio_track(AudioCodec::Aac, 0),
            latm: Latm::default(),
        }
    }

    fn forget(&mut self) {
        self.data.clear();
        self.marks.clear();
        self.scan.reset();
        self.left = None;
        (self.reading, self.synced) = (false, false);
    }

    /// Adds a packet's payload.
    fn add(&mut self, payload: &[u8], starts: bool, events: &mut VecDeque<Event>) {
        let mut payload = payload;
        if starts {
            let Some(Header { time, left, part, body }) = header(payload) else {
                self.forget();
                return;
            };
            // The other stream's on the same PID.
            if (part == Some(CORE_PACKETS)) != self.core {
                self.reading = false;
                return;
            }
            payload = body;
            self.reading = true;
            match self.carries {
                Carries::Video(codec) => {
                    let new = match begins(codec, payload) {
                        // The second field of MPEG-2's belongs to the picture of the first.
                        Part::First if codec == VideoCodec::Mpeg2 => {
                            self.scan.read(codec, &self.data, false);
                            !self.scan.fields.lone
                        }
                        Part::First | Part::Before => true,
                        Part::Within => false,
                    };
                    if new {
                        self.close(events, true);
                    } else if time.is_some() {
                        // Pictures and packets don't start together: all but the last are whole.
                        self.close(events, false);
                    }
                }
                Carries::Lpcm => self.close(events, true),
                _ => {}
            }
            self.left = left;
            if let Some((pts, dts)) = time {
                self.marks.push_back((self.data.len(), pts, dts));
            }
        } else if !self.reading {
            return;
        }
        if let Some(left) = &mut self.left {
            payload = &payload[..payload.len().min(*left)];
            *left -= payload.len();
        }
        self.data.extend_from_slice(payload);
        let most = if matches!(self.carries, Carries::Video(_)) { MAX_PICTURE } else { MAX_SOUND };
        if self.data.len() > most {
            self.forget();
        } else if self.left == Some(0) {
            // Whole, so there is no need to wait for the next: for pictures there is, when a
            // picture may go on in it.
            match self.carries {
                Carries::Video(_) => {}
                Carries::Lpcm => self.close(events, true),
                _ => self.sounds(events, false),
            }
        }
    }

    /// Cuts out what is whole. `last` when nothing that was read goes on.
    fn close(&mut self, events: &mut VecDeque<Event>, last: bool) {
        if self.data.is_empty() {
            return;
        }
        match self.carries {
            Carries::Video(codec) => self.pictures(codec, events, last),
            Carries::Lpcm => self.numbers(events),
            _ => self.sounds(events, last),
        }
    }

    fn pictures(&mut self, codec: VideoCodec, events: &mut VecDeque<Event>, last: bool) {
        self.scan.read(codec, &self.data, last);
        let found = self.scan.cuts.len();
        let whole = if last { found } else { found.saturating_sub(1) };
        for n in 0..whole {
            let (from, keyframe) = self.scan.cuts[n];
            let to = self.scan.cuts.get(n + 1).map_or(self.data.len(), |next| next.0);
            let mut said = None;
            // A start code may lie across two packets, or its first zero before.
            while self.marks.front().is_some_and(|mark| mark.0 <= from + 3) {
                said = self.marks.pop_front();
            }
            let times = match (said, self.last) {
                (Some((_, pts, dts)), _) => (pts, dts.unwrap_or(pts)),
                // As much later than the one before as they usually are apart.
                (None, Some((pts, dts))) => ((pts + self.step) % WRAP, (dts + self.step) % WRAP),
                (None, None) => continue,
            };
            if said.is_none() {
                self.unsaid += 1;
            } else if let Some((_, before)) = self.last {
                let since = (times.1 - before).rem_euclid(WRAP) + self.unsaid * self.step;
                let step = since / (self.unsaid + 1);
                self.step = if (1..90_000).contains(&step) { step } else { self.step };
                self.unsaid = 0;
            }
            self.last = Some(times);
            let data = if from == 0 && to == self.data.len() {
                // The next is likely about as large.
                std::mem::replace(&mut self.data, Vec::with_capacity(to + to / 8))
            } else {
                self.data[from..to].to_vec()
            };
            let (pts, dts) = (times.0, Some(times.1));
            events.push_back(Event::Packet(Packet { id: self.id, pts, dts, after: 0, video: true, keyframe, data }));
        }
        if last {
            self.scan.reset();
            self.passed(self.data.len());
        } else if whole > 0 {
            let bytes = self.scan.passed(whole);
            self.passed(bytes);
        }
    }

    /// Lets go of what was cut out.
    fn passed(&mut self, bytes: usize) {
        self.data.drain(..bytes);
        if self.data.is_empty() {
            self.marks.clear();
        }
        for mark in &mut self.marks {
            mark.0 = mark.0.saturating_sub(bytes);
        }
    }

    /// Blu-ray's PCM, a packet at a time.
    fn numbers(&mut self, events: &mut VecDeque<Event>) {
        if let (Some(head), Some((_, pts, _))) = (self.data.first_chunk(), self.marks.back())
            && let Some((channels, rate, bits)) = tables::lpcm(*head)
        {
            if (self.track.channels, self.track.sample_rate, self.track.bits) != (channels, rate, bits) {
                (self.track.channels, self.track.sample_rate, self.track.bits) = (channels, rate, bits);
                self.track.bitrate = Some(channels * rate * bits);
                events.push_back(Event::Sound(self.id, self.track.clone()));
            }
            let data = tables::lpcm_made_over(&self.data[4..], channels, bits);
            let (id, pts) = (self.id, *pts);
            events.push_back(Event::Packet(Packet {
                id,
                pts,
                dts: None,
                after: 0,
                video: false,
                keyframe: true,
                data,
            }));
        }
        self.passed(self.data.len());
    }

    /// Sound in frames that say their length.
    fn sounds(&mut self, events: &mut VecDeque<Event>, last: bool) {
        let mut at = 0;
        while at < self.data.len() {
            let rest = &self.data[at..];
            let latm = self.carries == Carries::Latm;
            // Most of TrueHD's units say nothing of themselves: the first must.
            if !self.synced && self.track.codec == AudioCodec::TrueHd && audio::sync(AudioCodec::TrueHd, rest) > 0 {
                let on = audio::sync(AudioCodec::TrueHd, rest);
                at += on;
                if self.data.len() - at < 8 {
                    break;
                }
                continue;
            }
            let cut = if latm { audio::cut_loas(rest, last) } else { audio::cut(self.track.codec, rest, last) };
            let (frame, header) = match cut {
                Cut::Frame(frame, header) => (frame, header),
                Cut::More => break,
                Cut::None => {
                    self.synced = false;
                    at +=
                        1 + if latm { audio::sync_loas(&rest[1..]) } else { audio::sync(self.track.codec, &rest[1..]) };
                    continue;
                }
            };
            if !self.synced && !self.marks.iter().any(|mark| mark.0 == at) {
                // Another must follow for this to be one.
                let next = &rest[frame.size..];
                let next = if latm { audio::cut_loas(next, last) } else { audio::cut(self.track.codec, next, last) };
                match next {
                    Cut::None if !rest[frame.size..].is_empty() => {
                        at += 1;
                        continue;
                    }
                    Cut::More | Cut::None if !last => break,
                    _ => {}
                }
            }
            self.synced = true;
            while self.marks.front().is_some_and(|mark| mark.0 <= at) {
                self.next = self.marks.pop_front().map(|(_, pts, _)| (pts, 0));
            }
            let from = at;
            at += frame.size;
            let (duration, data) = if latm {
                let Some(data) = self.latm.frame(&self.data[from..at]) else { continue };
                if self.track.header != self.latm.config {
                    self.track.header.clone_from(&self.latm.config);
                    (self.track.sample_rate, self.track.channels) =
                        (self.latm.said.sample_rate, self.latm.said.channels);
                    events.push_back(Event::Sound(self.id, self.track.clone()));
                }
                (self.latm.said.duration(), data)
            } else {
                if self.track.codec == AudioCodec::Aac
                    && let Some((frame, _, config)) = audio::adts(&self.data[from..at])
                    && self.track.header != config
                {
                    self.track.header = config.to_vec();
                    (self.track.sample_rate, self.track.channels) = (frame.sample_rate, frame.channels);
                    events.push_back(Event::Sound(self.id, self.track.clone()));
                }
                (frame.duration(), self.data[from + header..at].to_vec())
            };
            // Without a time yet there is nowhere to put it.
            if let Some((pts, after)) = &mut self.next {
                let (id, pts, starts) = (self.id, *pts, *after);
                *after += duration;
                let packet = Packet { id, pts, dts: None, after: starts, video: false, keyframe: true, data };
                events.push_back(Event::Packet(packet));
            }
        }
        self.passed(at.min(self.data.len()));
    }
}

/// What a packetized elementary stream's packet says before its data.
struct Header<'a> {
    time: Option<(i64, Option<i64>)>,
    /// The bytes of its data, when it says.
    left: Option<usize>,
    /// Which of several streams on a PID it belongs to.
    part: Option<u8>,
    body: &'a [u8],
}

fn header(data: &[u8]) -> Option<Header<'_>> {
    let head = data.first_chunk::<9>()?;
    // Padding, tables and the like have no such header.
    if head[..3] != [0, 0, 1] || matches!(head[3], 0xBC | 0xBE | 0xBF | 0xF0..=0xF2 | 0xF8 | 0xFF) || head[6] >> 6 != 2
    {
        return None;
    }
    let (flags, length) = (head[7], usize::from(head[8]));
    let extra = data.get(9..9 + length)?;
    let time = |at: usize| {
        let b = extra.get(at..at + 5)?;
        let high = i64::from(b[0] >> 1 & 7) << 30;
        Some(high | i64::from(b[1]) << 22 | i64::from(b[2] >> 1) << 15 | i64::from(b[3]) << 7 | i64::from(b[4] >> 1))
    };
    let pts = if flags & 0x80 != 0 { time(0) } else { None };
    let dts = if flags & 0xC0 == 0xC0 { time(5) } else { None };
    let left = usize::from(u16::from_be_bytes([head[4], head[5]]));
    Some(Header {
        time: pts.map(|pts| (pts, dts)),
        left: (left > 0).then(|| left.saturating_sub(3 + length)),
        part: if flags & 1 == 1 { part(flags, extra) } else { None },
        body: &data[9 + length..],
    })
}

/// The extension of a packet's stream number, after everything that may come before it.
fn part(flags: u8, extra: &[u8]) -> Option<u8> {
    let sizes = [(0x80, 5), (0x40, 5), (0x20, 6), (0x10, 3), (0x08, 1), (0x04, 1), (0x02, 2)];
    let mut at: usize = sizes.iter().filter(|(flag, _)| flags & flag != 0).map(|(_, size)| size).sum();
    let more = *extra.get(at)?;
    at += 1 + if more & 0x80 != 0 { 16 } else { 0 };
    if more & 0x40 != 0 {
        at += 1 + usize::from(*extra.get(at)?);
    }
    at += if more & 0x20 != 0 { 2 } else { 0 } + if more & 0x10 != 0 { 2 } else { 0 };
    if more & 1 == 0 {
        return None;
    }
    extra.get(at + 1).copied().filter(|part| part & 0x80 == 0)
}

/// What a unit between start codes is to the pictures around it.
enum Part {
    /// Comes before a picture: a new one, if there was a picture already.
    Before,
    /// A picture's beginning.
    First,
    Within,
}

fn part_of(codec: VideoCodec, unit: &[u8]) -> Part {
    let first = unit[0];
    match codec {
        VideoCodec::H264 => match first & 0x1F {
            1 | 2 | 5 if avc::starts_picture(unit) => Part::First,
            6..=9 | 15..=18 => Part::Before,
            _ => Part::Within,
        },
        VideoCodec::Hevc => match first >> 1 & 0x3F {
            // Another layer's belong to the picture before.
            _ if first & 1 == 1 || unit.get(1).is_none_or(|b| b >> 3 > 0) => Part::Within,
            0..=31 if hevc::starts_picture(unit) => Part::First,
            32..=35 | 39 | 41..=44 | 48..=55 => Part::Before,
            _ => Part::Within,
        },
        VideoCodec::Mpeg2 => match first {
            0 => Part::First,
            0xB3 | 0xB8 => Part::Before,
            _ => Part::Within,
        },
        VideoCodec::Mpeg4 => match first {
            0xB6 => Part::First,
            0..=0x2F | 0xB0 | 0xB3 => Part::Before,
            _ => Part::Within,
        },
        _ => match first {
            0x0D => Part::First,
            0x0E | 0x0F => Part::Before,
            _ => Part::Within,
        },
    }
}

/// What a packet's data starts with.
fn begins(codec: VideoCodec, payload: &[u8]) -> Part {
    let zeros = payload.iter().take(16).take_while(|b| **b == 0).count();
    let unit = payload.get(zeros + 1..).filter(|unit| zeros >= 2 && payload[zeros] == 1 && !unit.is_empty());
    unit.map_or(Part::Within, |unit| part_of(codec, unit))
}

/// Pairs MPEG-2's fields.
#[derive(Default)]
struct Fields {
    lone: bool,
    paired: bool,
}

impl Fields {
    /// Whether `unit` starts the second field of a picture.
    fn unit(&mut self, unit: &[u8]) -> bool {
        match unit[0] {
            0 => {
                self.paired = std::mem::take(&mut self.lone);
                self.paired
            }
            0xB5 if unit.len() > 3 && unit[1] >> 4 == 8 => {
                self.lone = !self.paired && unit[3] & 3 != 3;
                false
            }
            _ => false,
        }
    }
}

/// Finds the pictures in a stream as it comes, going through each byte once.
struct Scan {
    /// Where each picture starts, with what comes before it, and whether decoding can start at it.
    cuts: Vec<(usize, bool)>,
    /// Where the last unit starts, which may still go on, and from where on the next is looked for.
    unit: Option<usize>,
    looked: usize,
    /// Whether the picture that goes on has any of its own yet.
    drawn: bool,
    fields: Fields,
    sequence: bool,
}

impl Default for Scan {
    fn default() -> Scan {
        Scan { cuts: Vec::new(), unit: None, looked: 0, drawn: true, fields: Fields::default(), sequence: false }
    }
}

impl Scan {
    /// Starts over, in other data.
    fn reset(&mut self) {
        self.cuts.clear();
        *self = Scan { cuts: std::mem::take(&mut self.cuts), ..Scan::default() };
    }

    /// Lets go of the first `count` pictures, and says how many bytes that are.
    fn passed(&mut self, count: usize) -> usize {
        self.cuts.drain(..count);
        let bytes = self.cuts.first().map_or(0, |cut| cut.0);
        self.cuts.iter_mut().for_each(|cut| cut.0 -= bytes);
        self.unit = self.unit.map(|unit| unit - bytes);
        self.looked -= bytes;
        bytes
    }

    /// Looks at what came since the last time; `last` when nothing follows `data`.
    fn read(&mut self, codec: VideoCodec, data: &[u8], last: bool) {
        let from = self.looked;
        for at in memmem::find_iter(&data[from..], &[0, 0, 1]).map(|at| from + at) {
            if let Some(unit) = self.unit.replace(at + 3) {
                self.add(codec, data, unit, at);
            }
        }
        // The next start code may have begun already.
        self.looked = self.unit.unwrap_or(0).max(data.len().saturating_sub(2)).max(from);
        if last && let Some(unit) = self.unit.take() {
            self.add(codec, data, unit, data.len());
        }
    }

    /// Takes in the unit at `from`, which ends at `to` or a few zeros before.
    fn add(&mut self, codec: VideoCodec, data: &[u8], from: usize, mut to: usize) {
        while to > from && data[to - 1] == 0 {
            to -= 1;
        }
        if to == from {
            return;
        }
        let unit = &data[from..to];
        let second = codec == VideoCodec::Mpeg2 && self.fields.unit(unit);
        let part = if second { Part::Within } else { part_of(codec, unit) };
        if self.drawn && !matches!(part, Part::Within) {
            let start = from - 3;
            self.cuts.push((if start > 0 && data[start - 1] == 0 { start - 1 } else { start }, false));
            (self.drawn, self.sequence) = (false, false);
        }
        self.drawn |= matches!(part, Part::First);
        let Some((_, key)) = self.cuts.last_mut() else { return };
        *key |= match codec {
            VideoCodec::H264 => match unit[0] & 0x1F {
                5 => true,
                6 => {
                    let mut messages = Messages::default();
                    messages.read(codec, unit);
                    messages.recovery
                }
                7 => {
                    self.sequence = true;
                    false
                }
                1 => self.sequence && avc::intra_slice(unit),
                _ => false,
            },
            VideoCodec::Hevc => matches!(unit[0] >> 1, 16..=23),
            VideoCodec::Mpeg2 => unit[0] == 0 && !second && codecs::mpeg2_picture(&data[from - 3..to]) == Some(1),
            VideoCodec::Mpeg4 => unit[0] == 0xB6 && unit.get(1).is_some_and(|b| b >> 6 == 0),
            _ => matches!(unit[0], 0x0E | 0x0F),
        };
    }
}

/// When what a packet starts is shown and decoded, when it says.
pub(crate) fn first_time(packet: &[u8]) -> Option<(i64, i64)> {
    let from = if packet[3] & 0x20 != 0 { 5 + usize::from(packet[4]) } else { 4 };
    let (pts, dts) = header(packet.get(from..)?)?.time?;
    Some((pts, dts.unwrap_or(pts)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// However few bytes come at a time, the same pictures are found.
    #[test]
    fn pictures_are_found_as_they_come() {
        let units: [&[u8]; 8] = [
            &[0, 0, 0, 1, 9, 0x10],
            &[0, 0, 0, 1, 0x67, 1, 2],
            &[0, 0, 0, 1, 0x68, 0, 0, 3],
            &[0, 0, 1, 0x65, 0x88, 7, 0, 0, 0],
            &[0, 0, 1, 0x65, 0x08, 7],
            &[0, 0, 1, 0x41, 0x9A, 0, 0, 2],
            &[0, 0, 0, 1, 9, 0x30],
            &[0, 0, 0, 1, 0x41, 0x9A, 5],
        ];
        let data = units.concat();
        let expected = [(0, true), (36, false), (44, false)];
        for each in 1..data.len() {
            let mut scan = Scan::default();
            for to in (each..data.len()).step_by(each) {
                scan.read(VideoCodec::H264, &data[..to], false);
            }
            scan.read(VideoCodec::H264, &data, true);
            assert_eq!(scan.cuts, expected, "{each} bytes at a time");
            // The first one goes, and the others stay where they are.
            assert_eq!(scan.passed(1), 36);
            assert_eq!(scan.cuts, [(0, false), (8, false)]);
        }
    }
}
