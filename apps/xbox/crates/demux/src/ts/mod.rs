//! MPEG-TS: files, Blu-ray's M2TS among them, and channels that never end.

mod parser;
mod tables;

pub(crate) use parser::{Event, PACKET, Packet, Parser};

use crate::reading::{Container, Tracks};
use crate::source::Reader;
use crate::track::Stream;
use crate::{Error, Result, SECOND, Ticks, search};

/// Times are kept in 33 bits.
const WRAP: i64 = 1 << 33;
/// A second by the streams' clock.
const CLOCK: i64 = 90_000;
/// How far times go on or back by themselves; further, and the clock was set anew.
const AHEAD: i64 = 10 * CLOCK;
const BACK: i64 = CLOCK;
/// How much is read in search of the program's table, and then of the streams' first times.
const MAX_START: u64 = 16 << 20;
/// How much of the end is read for the last time.
const TAIL: u64 = 1 << 20;
/// How far back from a time a keyframe is looked for first.
const BEFORE: Ticks = 2 * SECOND;

/// Puts a stream's times on one line that goes on through wraps and jumps of its clock.
#[derive(Default)]
pub(crate) struct Timeline {
    /// What is added to a time as the stream has it, and what was before the last jump: streams
    /// don't jump at the same packet.
    offset: i64,
    before: Option<i64>,
    last: Vec<Last>,
    /// About where the next time is of a stream without any.
    near: i64,
}

/// The last packet of a stream.
struct Last {
    id: u32,
    time: i64,
    /// How much later than the one before it was.
    step: i64,
    offset: i64,
}

impl Timeline {
    /// A line whose 0 is `base` by the stream's clock, read from around `near` on.
    pub fn new(base: i64, near: Ticks) -> Timeline {
        Timeline { offset: -base, before: None, last: Vec::new(), near: near * 9 / 1000 }
    }

    /// When a packet is shown and decoded, and whether the clock was set anew before it.
    pub fn place(&mut self, packet: &Packet) -> (Ticks, Option<Ticks>, bool) {
        let raw = packet.dts.unwrap_or(packet.pts);
        let known = self.last.iter_mut().find(|last| last.id == packet.id);
        let near = known.as_ref().map_or(self.near, |last| last.time);
        // The way round the clock that is nearest.
        let by = |offset: i64| near + (raw + offset - near + WRAP / 2).rem_euclid(WRAP) - WRAP / 2;
        let goes_on = |offset: &i64| (-BACK..AHEAD).contains(&(by(*offset) - near));
        let offsets = [Some(self.offset), self.before].into_iter().flatten();
        let (time, jumped) = match (known, { offsets }.find(goes_on)) {
            (Some(last), Some(offset)) => {
                let jumped = last.offset != offset;
                let step = by(offset) - near;
                if (1..CLOCK).contains(&step) && !jumped {
                    last.step = step;
                }
                (last.time, last.offset) = (by(offset), offset);
                (last.time, jumped)
            }
            (Some(last), None) => {
                last.time = near + last.step;
                last.offset = last.time - raw;
                (self.before, self.offset) = (Some(self.offset), last.offset);
                (last.time, true)
            }
            (None, _) => {
                let time = by(self.offset);
                self.last.push(Last { id: packet.id, time, step: 0, offset: self.offset });
                (time, false)
            }
        };
        self.near = time;
        let later = (packet.pts - raw + WRAP / 2).rem_euclid(WRAP) - WRAP / 2;
        let ticks = |time: i64| time * 1000 / 9;
        (ticks(time + later) + packet.after, packet.dts.map(|_| ticks(time)), jumped)
    }
}

/// Passes what the parser found to the tracks.
pub(crate) fn pass(event: Event, timeline: &mut Timeline, tracks: &mut Tracks) {
    match event {
        Event::Streams(streams) => take_on(streams, tracks),
        Event::Sound(id, track) => {
            if let Some(index) = tracks.index(id) {
                tracks.streams[index].became(track);
                if tracks.is_primed() {
                    tracks.announce();
                }
            }
        }
        Event::Packet(packet) => {
            let Some(index) = tracks.index(packet.id) else { return };
            let (pts, dts, jumped) = timeline.place(&packet);
            if jumped {
                tracks.gap_in(index);
            }
            tracks.packet(index, pts, dts, None, packet.keyframe, packet.data);
        }
    }
}

/// Takes on a program's streams, keeping what is known of those that go on.
fn take_on(streams: Vec<Stream>, tracks: &mut Tracks) {
    tracks.others_follow();
    let mut before = std::mem::take(&mut tracks.streams);
    for mut stream in streams {
        if let Some(old) = before.iter().position(|old| old.id == stream.id && old.goes_on_as(&stream)) {
            stream = before.swap_remove(old);
        }
        tracks.streams.push(stream);
    }
    if tracks.is_primed() {
        tracks.announce();
    } else {
        tracks.choose();
    }
}

/// How packets lie in what is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    /// Where the first one starts.
    pub first: u64,
    pub stride: usize,
}

/// Finds the packets in the first bytes of a file.
pub(crate) fn layout(head: &[u8]) -> Option<Layout> {
    const IN_A_ROW: usize = 5;
    for from in memchr::memchr_iter(0x47, head).take_while(|from| *from < 4096) {
        for stride in [PACKET, 192, 204] {
            let packets = (1..IN_A_ROW).map(|n| from + n * stride).take_while(|at| *at < head.len());
            let (mut seen, mut sound) = (1, true);
            for at in packets {
                sound &= head[at] == 0x47;
                seen += 1;
            }
            // A short file has as many as it has.
            if sound && (seen == IN_A_ROW || seen > 1 && from < 8) {
                return Some(Layout { first: from as u64, stride });
            }
        }
    }
    None
}

pub(crate) struct Ts {
    reader: Reader,
    layout: Layout,
    parser: Parser,
    timeline: Timeline,
    /// The time by the streams' clock that is 0 here. Until it is known, what was read is held.
    base: Option<i64>,
    held: Vec<Packet>,
    duration: Option<Ticks>,
    live: bool,
}

impl Ts {
    pub fn open(mut reader: Reader, layout: Layout, to_81: bool, live: bool) -> Result<(Ts, Tracks)> {
        reader.seek(layout.first);
        let parser = Parser::new(layout.stride == 192, to_81);
        let mut ts = Ts {
            reader,
            layout,
            parser,
            timeline: Timeline::default(),
            base: None,
            held: Vec::new(),
            duration: None,
            live,
        };
        let mut tracks = Tracks::new("ts");
        tracks.may_change = true;
        if live {
            tracks.join();
        }
        while ts.base.is_none() {
            let far = !live && ts.reader.position() > MAX_START;
            if far && !ts.parser.knows() {
                return Err(Error::Unsupported("no program that is read here".into()));
            }
            if !ts.step(&mut tracks)? || far {
                ts.settle(&mut tracks);
                break;
            }
        }
        if !live {
            ts.duration = ts.last_time();
            tracks.info.duration = ts.duration;
        }
        Ok((ts, tracks))
    }

    /// Settles where the timeline starts, and passes on what was held.
    fn settle(&mut self, tracks: &mut Tracks) {
        let firsts = self.held.iter().filter(|p| !self.live || !self.parser.has_video() || p.video && p.keyframe);
        let all = self.held.iter();
        // The smallest, by a clock that may wrap between them.
        let least = |a: i64, b: i64| if (b - a).rem_euclid(WRAP) > WRAP / 2 { b } else { a };
        let base = firsts.map(|p| p.pts).reduce(least).or_else(|| all.map(|p| p.pts).reduce(least)).unwrap_or(0);
        self.base = Some(base);
        self.timeline = Timeline::new(base, 0);
        for packet in std::mem::take(&mut self.held) {
            pass(Event::Packet(packet), &mut self.timeline, tracks);
        }
    }

    /// Whether enough is held to know where the timeline starts: from a file the first time of
    /// every stream, from a channel its first keyframe.
    fn held_enough(&self) -> bool {
        let Some(last) = self.held.last() else { return false };
        let since = |p: &Packet| (last.pts - p.pts + WRAP / 2).rem_euclid(WRAP) - WRAP / 2;
        let longest = self.held.iter().map(since).max().unwrap_or(0);
        if self.live && self.parser.has_video() {
            return last.video && last.keyframe || longest > 5 * CLOCK;
        }
        let known = |pid: u16| self.held.iter().any(|p| p.id == u32::from(pid));
        self.live || longest > CLOCK || self.parser.pids().all(|(pid, _)| known(pid))
    }

    /// The last time in the file.
    fn last_time(&self) -> Option<Ticks> {
        let base = self.base?;
        let mut reader = self.reader.another();
        let len = reader.len()?;
        for tail in [TAIL, 8 * TAIL] {
            let from = len.saturating_sub(tail).max(self.layout.first);
            let mut found = None;
            for (pid, video) in self.parser.pids() {
                reader.seek(from);
                let mut last: Option<(i64, i64)> = None;
                while let Ok(Some((at, time, _))) = self.next_time(&mut reader, pid, len) {
                    // The last frame lasts about as long as the one before.
                    last = Some(match last {
                        Some((before, step)) if time > before => (time, step.min(time - before)),
                        Some(last) => last,
                        None => (time, CLOCK),
                    });
                    reader.seek(at + self.layout.stride as u64);
                }
                let end = last.map(|(time, step)| time + step % CLOCK);
                if video && end.is_some() {
                    found = end;
                    break;
                }
                found = found.max(end);
            }
            if let Some(end) = found {
                return Some((end - base) * 1000 / 9);
            }
            if from == self.layout.first {
                break;
            }
        }
        None
    }

    /// The next time said for a stream from where `reader` stands on, before `end`: its packet's
    /// place, and when it is shown and decoded, as if the clock never wrapped.
    fn next_time(&self, reader: &mut Reader, pid: u16, end: u64) -> Result<Option<(u64, i64, i64)>> {
        let base = self.base.unwrap_or(0);
        let stride = self.layout.stride as u64;
        // Packets lie evenly from the first one on, unless something is missing.
        let from = reader.position().max(self.layout.first) - self.layout.first;
        reader.seek(self.layout.first + from.next_multiple_of(stride));
        loop {
            let at = reader.position();
            if at + PACKET as u64 > end {
                return Ok(None);
            }
            let data = reader.peek_more(PACKET)?;
            if data.len() < PACKET {
                return Ok(None);
            }
            let mut from = 0;
            while let Some(packet) = data.get(from..from + PACKET) {
                if packet[0] != 0x47 {
                    // On from the next that is one.
                    from += 1 + memchr::memchr(0x47, &data[from + 1..]).unwrap_or(data.len() - from - 1);
                    continue;
                }
                if u16::from_be_bytes([packet[1], packet[2]]) & 0x5FFF == 0x4000 | pid
                    && let Some((pts, dts)) = parser::first_time(packet)
                    && at + (from as u64) < end
                {
                    // Up to ten minutes before the first one, it is before it.
                    let since = |time: i64| {
                        let since = (time - base).rem_euclid(WRAP);
                        base + if since > WRAP - 600 * CLOCK { since - WRAP } else { since }
                    };
                    return Ok(Some((at + from as u64, since(pts), since(dts))));
                }
                from += self.layout.stride;
            }
            let read = from.min(data.len());
            reader.consume(read);
        }
    }

    /// Goes past what is no packet, to where they start again.
    fn resynchronize(&mut self) -> Result<bool> {
        let stride = self.layout.stride;
        loop {
            let data = self.reader.peek_more(3 * stride + 1)?;
            if data.len() < PACKET {
                return Ok(false);
            }
            let packet = |at: usize| data.get(at).is_none_or(|b| *b == 0x47);
            let found = memchr::memchr_iter(0x47, &data[1..]).map(|at| at + 1);
            let found = found.take_while(|at| at + PACKET <= data.len());
            match { found }.find(|at| packet(at + stride) && packet(at + 2 * stride)) {
                Some(at) => {
                    self.reader.consume(at);
                    return Ok(true);
                }
                None => {
                    let read = data.len() - PACKET + 1;
                    self.reader.consume(read);
                }
            }
        }
    }
}

impl Container for Ts {
    fn step(&mut self, tracks: &mut Tracks) -> Result<bool> {
        if self.base.is_some() {
            self.parser.want(|id| tracks.index(id).is_none_or(|index| tracks.wants(index, None)));
        }
        let data = self.reader.peek_more(PACKET)?;
        // As much at once as makes a picture or two.
        let data = &data[..data.len().min(64 << 10)];
        let ended = data.len() < PACKET;
        let read = self.parser.read(data, self.layout.stride);
        self.reader.consume(read);
        if self.reader.take_restarted() {
            self.parser.reset();
            tracks.wait_for_keyframe();
        }
        let ended = ended || read == 0 && !self.resynchronize()?;
        if ended {
            self.parser.finish();
        }
        while let Some(event) = self.parser.events.pop_front() {
            match event {
                Event::Packet(packet) if self.base.is_none() => {
                    self.held.push(packet);
                    if self.held_enough() {
                        self.settle(tracks);
                    }
                }
                event => {
                    if matches!(event, Event::Streams(_)) && !self.held.is_empty() {
                        self.settle(tracks);
                    }
                    pass(event, &mut self.timeline, tracks);
                }
            }
        }
        Ok(!ended)
    }

    fn seek(&mut self, tracks: &mut Tracks, to: Ticks) -> Result<bool> {
        if self.live {
            return Err(Error::Unsupported("a channel is only read as it comes".into()));
        }
        self.parser.reset();
        let base = self.base.unwrap_or(0);
        let first = self.layout.first;
        let from = to - BEFORE;
        let video = tracks.video_index().map(|index| tracks.streams[index].id as u16);
        let pid = video.or_else(|| self.parser.pids().next().map(|(pid, _)| pid));
        let mut reader = self.reader.another();
        let at = match (pid, reader.len()) {
            (Some(pid), Some(len)) if from > 0 => search::last_before(first..len, self.duration, from, |from, end| {
                reader.seek(from);
                Ok(self.next_time(&mut reader, pid, end)?.map(|(at, _, time)| (at, (time - base) * 1000 / 9)))
            })?,
            _ => first,
        };
        self.reader.seek(at);
        self.timeline = Timeline::new(base, if at == first { 0 } else { from });
        Ok(false)
    }

    fn seekable(&self) -> bool {
        !self.live
    }
}
