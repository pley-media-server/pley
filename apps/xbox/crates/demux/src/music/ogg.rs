//! Ogg: Opus, Vorbis and FLAC in pages, each with the number of its last sample.

use std::ops::Range;

use super::{ID, NEAR};
use crate::audio::{self, Vorbis, count};
use crate::reading::{Container, Tracks};
use crate::source::Reader;
use crate::track::{Stream, audio_track};
use crate::{AudioCodec, AudioTrack, Error, Result, SECOND, Ticks, search};

const HEADER: usize = 27;
/// The longest packet believed, tags with pictures in them among them.
const MAX_PACKET: usize = 16 << 20;
/// How far is read for the headers.
const MAX_START: u64 = 32 << 20;
/// How far the next page may be when something is damaged.
const MAX_LOST: u64 = 4 << 20;
/// How much of the end is read for the last page: as long as one gets.
const TAIL: u64 = 64 << 10;

const CONTINUES: u8 = 1;
const LAST: u8 = 4;

struct Page {
    flags: u8,
    /// The number of the last sample whose packet ends here.
    last: Option<i64>,
    serial: u32,
    /// Where each packet, or the part of one, lies in `data`; whether the last one ends here.
    parts: Vec<Range<usize>>,
    whole: bool,
    data: Vec<u8>,
}

pub(crate) struct Ogg {
    reader: Reader,
    serial: u32,
    codec: AudioCodec,
    /// What Vorbis' packets last is told by the one before.
    vorbis: Option<Vorbis>,
    rate: u32,
    /// The number of the first packet's first sample, and of the sample that is heard first.
    start: i64,
    base: i64,
    /// Where the first page with sound is.
    first: u64,
    duration: Option<Ticks>,
    /// The beginning of a packet that goes on on the next page.
    begun: Option<Vec<u8>>,
    /// The number of the next packet's first sample.
    next: Option<i64>,
}

/// Reads the next page; none at the end.
fn page(reader: &mut Reader) -> Result<Option<Page>> {
    let head = reader.peek(HEADER)?;
    if head.len() < HEADER {
        return Ok(None);
    }
    if !head.starts_with(b"OggS\0") && !next_page(reader)? {
        return Ok(None);
    }
    let head = reader.peek(HEADER + 255)?;
    let Some((head, rest)) = head.split_first_chunk::<HEADER>() else { return Ok(None) };
    let Some(sizes) = rest.get(..usize::from(head[26])) else { return Ok(None) };
    let last = i64::from_le_bytes([head[6], head[7], head[8], head[9], head[10], head[11], head[12], head[13]]);
    let serial = u32::from_le_bytes([head[14], head[15], head[16], head[17]]);
    let (mut parts, mut from, mut at) = (Vec::new(), 0, 0);
    for size in sizes {
        at += usize::from(*size);
        if *size < 255 {
            parts.push(from..at);
            from = at;
        }
    }
    let whole = sizes.last().is_none_or(|size| *size < 255);
    if !whole {
        parts.push(from..at);
    }
    let (flags, size) = (head[5], HEADER + sizes.len());
    reader.consume(size);
    let mut data = Vec::new();
    match reader.read_to(&mut data, at) {
        // Cut short: what there is of it is of no use.
        Err(Error::Format(_)) => return Ok(None),
        other => other?,
    }
    Ok(Some(Page { flags, last: Some(last).filter(|last| *last >= 0), serial, parts, whole, data }))
}

/// Goes to the next page from inside of one.
fn next_page(reader: &mut Reader) -> Result<bool> {
    Ok(reader.find(b"OggS\0", MAX_LOST)?.is_some())
}

impl Ogg {
    pub fn open(mut reader: Reader) -> Result<(Ogg, Tracks)> {
        let unknown = || Error::Unsupported("Ogg without Opus, Vorbis or FLAC".into());
        let mut found: Option<(u32, AudioTrack)> = None;
        let mut headers: Vec<Vec<u8>> = Vec::new();
        let mut begun = false;
        let mut needed = 1;
        while headers.len() < needed {
            if reader.position() > MAX_START {
                return Err(unknown());
            }
            let page = page(&mut reader)?.ok_or_else(unknown)?;
            if found.is_none() {
                let packet = page.parts.first().map(|part| &page.data[part.clone()]).unwrap_or_default();
                let Some((track, count)) = first_header(packet) else { continue };
                (found, needed) = (Some((page.serial, track)), count);
            }
            if !found.as_ref().is_some_and(|(serial, _)| *serial == page.serial) {
                continue;
            }
            let count = page.parts.len();
            for (n, part) in page.parts.into_iter().enumerate() {
                let data = &page.data[part];
                match headers.last_mut().filter(|_| begun) {
                    Some(header) if header.len() + data.len() > MAX_PACKET => return Err(unknown()),
                    Some(header) => header.extend_from_slice(data),
                    None => headers.push(data.to_vec()),
                }
                begun = n + 1 == count && !page.whole;
            }
            // Of the last one a part may be missing.
            needed += usize::from(begun && headers.len() == needed);
            if begun && headers.len() < needed {
                continue;
            }
        }
        let (serial, mut track) = found.ok_or_else(unknown)?;
        let mut before = 0;
        match track.codec {
            AudioCodec::Vorbis => {
                let [first, second, third, ..] = &headers[..] else { return Err(unknown()) };
                let mut header = vec![2];
                for size in [first.len(), second.len()] {
                    header.extend(std::iter::repeat_n(255, size / 255));
                    header.push((size % 255) as u8);
                }
                track.header = [&header[..], first, second, third].concat();
            }
            AudioCodec::Opus => before = i64::from(u16::from_le_bytes([track.header[10], track.header[11]])),
            _ => {}
        }
        let vorbis = Vorbis::new(&track.header).filter(|_| track.codec == AudioCodec::Vorbis);
        if track.codec == AudioCodec::Vorbis && vorbis.is_none() {
            return Err(Error::Format("Vorbis with damaged headers".into()));
        }
        let rate = track.sample_rate;
        let mut ogg = Ogg {
            first: reader.position(),
            reader,
            serial,
            codec: track.codec,
            vorbis,
            rate,
            start: 0,
            base: before,
            duration: None,
            begun: None,
            next: None,
        };
        let mut stream = Stream::audio(ID, track);
        stream.preroll = match ogg.codec {
            AudioCodec::Opus => SECOND * 80 / 1000,
            // As long as the longest block.
            AudioCodec::Vorbis => audio::samples(8192, rate),
            _ => 0,
        };
        let mut tracks = Tracks::new("ogg");
        ogg.settle()?;
        ogg.duration = ogg.last()?.map(|last| ogg.time(last));
        (stream.end, tracks.info.duration) = (ogg.duration, ogg.duration);
        tracks.streams.push(stream);
        Ok((ogg, tracks))
    }

    /// Finds what the first page starts at: a recording may start at any number.
    fn settle(&mut self) -> Result<()> {
        let mut reader = self.reader.another();
        reader.seek(self.first);
        while let Some(page) = page(&mut reader)? {
            if page.serial == self.serial
                && let Some(last) = page.last
            {
                let lasts: i64 = self.lengths(&page).into_iter().sum();
                self.vorbis.iter_mut().for_each(Vorbis::after_gap);
                self.start = if page.flags & LAST != 0 { 0 } else { last.saturating_sub(lasts) };
                self.next = Some(self.start);
                self.base += self.start.max(0);
                break;
            }
        }
        Ok(())
    }

    /// How many samples each packet that ends on a page adds.
    fn lengths(&mut self, page: &Page) -> Vec<i64> {
        let ended = page.parts.len() - usize::from(!page.whole && !page.parts.is_empty());
        let begun = self.begun.as_deref();
        let length = |(n, part): (usize, &Range<usize>)| {
            // Its beginning says it.
            let continues = n == 0 && page.flags & CONTINUES != 0;
            let packet = if continues { begun.unwrap_or_default() } else { &page.data[part.clone()] };
            if packet.is_empty() {
                return 0;
            }
            let samples = match (&mut self.vorbis, self.codec) {
                (Some(vorbis), _) => vorbis.samples(packet),
                (None, AudioCodec::Opus) => audio::opus_samples(packet),
                _ => audio::flac_frame(packet).map(|(samples, _, _)| samples),
            };
            samples.map_or(0, i64::from)
        };
        page.parts[..ended].iter().enumerate().map(length).collect()
    }

    /// The number after the last sample, as the last page has it.
    fn last(&self) -> Result<Option<i64>> {
        let mut reader = self.reader.another();
        let Some(len) = reader.len() else { return Ok(None) };
        reader.seek(len.saturating_sub(TAIL + HEADER as u64 + 255).max(self.first));
        let mut last = None;
        while next_page(&mut reader)? {
            match self.number(&mut reader)? {
                Some((serial, number, _)) if serial == self.serial => last = number.or(last),
                _ => {}
            }
            reader.consume(4);
        }
        Ok(last)
    }

    /// What the page `reader` stands at says of itself: whose it is, its last sample's number and
    /// its flags.
    fn number(&self, reader: &mut Reader) -> Result<Option<(u32, Option<i64>, u8)>> {
        let head = reader.peek(HEADER)?.first_chunk::<HEADER>();
        Ok(head.map(|head| {
            let number =
                i64::from_le_bytes([head[6], head[7], head[8], head[9], head[10], head[11], head[12], head[13]]);
            let serial = u32::from_le_bytes([head[14], head[15], head[16], head[17]]);
            (serial, Some(number).filter(|number| *number >= 0), head[5])
        }))
    }

    fn time(&self, sample: i64) -> Ticks {
        audio::time(sample.saturating_sub(self.base), self.rate)
    }

    fn pass(&mut self, page: Page, tracks: &mut Tracks) {
        if page.flags & CONTINUES == 0 {
            self.begun = None;
        }
        let lengths = self.lengths(&page);
        let continued = page.flags & CONTINUES != 0;
        let sum: i64 = lengths.iter().sum();
        // Where the page's number and the packets don't agree, something is missing: but the last
        // page's number may leave out padding.
        if let Some(last) = page.last.filter(|_| page.flags & LAST == 0)
            && !lengths.is_empty()
        {
            let start = last.saturating_sub(sum);
            if self.next.is_some_and(|next| (next - start).abs() > 1) {
                tracks.gap_in(0);
            }
            self.next = Some(start);
        }
        let count = page.parts.len();
        for (n, part) in page.parts.into_iter().enumerate() {
            let data = &page.data[part];
            let started = n > 0 || !continued;
            if n + 1 == count && !page.whole {
                match &mut self.begun {
                    Some(begun) if !started && begun.len() + data.len() <= MAX_PACKET => begun.extend_from_slice(data),
                    begun => *begun = started.then(|| data.to_vec()),
                }
                break;
            }
            let packet = match (started, self.begun.take()) {
                (true, _) => data.to_vec(),
                (false, Some(mut begun)) => {
                    begun.extend_from_slice(data);
                    begun
                }
                (false, None) => Vec::new(),
            };
            let Some(next) = &mut self.next else { continue };
            let start = *next;
            *next = next.saturating_add(lengths.get(n).copied().unwrap_or(0));
            if !packet.is_empty() {
                let pts = self.time(start);
                tracks.packet(0, pts, None, None, true, packet);
            }
        }
    }
}

/// The track a stream's first packet tells of, and how many packets of headers there are.
fn first_header(packet: &[u8]) -> Option<(AudioTrack, usize)> {
    if packet.starts_with(b"OpusHead") && packet.len() >= 19 {
        let mut track = audio_track(AudioCodec::Opus, 0);
        (track.sample_rate, track.channels) = (48_000, u32::from(packet[9]));
        track.header = packet.to_vec();
        return Some((track, 2));
    }
    if let Some((channels, rate)) = audio::vorbis_info(packet) {
        let mut track = audio_track(AudioCodec::Vorbis, 0);
        (track.sample_rate, track.channels) = (rate, channels);
        return Some((track, 3));
    }
    // A version, the count of headers after this one, and FLAC's own beginning.
    let rest = packet.strip_prefix(b"\x7FFLAC\x01")?;
    let more = usize::from(u16::from_be_bytes([*rest.get(1)?, *rest.get(2)?]));
    let mut track = audio_track(AudioCodec::Flac, 0);
    track.header = audio::flac_header(rest.get(7..)?)?;
    (track.sample_rate, track.channels, track.bits, _) = audio::flac_info(&track.header[8..])?;
    Some((track, 1 + more.clamp(1, 1000)))
}

impl Container for Ogg {
    fn step(&mut self, tracks: &mut Tracks) -> Result<bool> {
        let at = self.reader.position();
        match page(&mut self.reader) {
            Ok(Some(page)) => {
                if page.serial == self.serial {
                    self.pass(page, tracks);
                }
                Ok(true)
            }
            Ok(None) => Ok(false),
            Err(e) => {
                self.reader.seek(at);
                Err(e)
            }
        }
    }

    fn seek(&mut self, tracks: &mut Tracks, to: Ticks) -> Result<bool> {
        let to = count(to - tracks.streams[0].preroll, self.rate) + self.base;
        let mut reader = self.reader.another();
        let at = match reader.len() {
            Some(len) if to > self.base => {
                let length = self.duration.map(|duration| count(duration, self.rate) + self.base);
                search::last_before(self.first..len, NEAR, length, to, |from, end| {
                    reader.seek(from);
                    while next_page(&mut reader)? && reader.position() < end {
                        let at = reader.position();
                        // The last one's number may leave out padding: its packets are timed from
                        // the page before.
                        if let Some((serial, Some(number), flags)) = self.number(&mut reader)?
                            && serial == self.serial
                            && flags & LAST == 0
                        {
                            return Ok(Some((at, number)));
                        }
                        reader.consume(4);
                    }
                    Ok(None)
                })?
            }
            _ => self.first,
        };
        self.reader.seek(at);
        (self.begun, self.next) = (None, None);
        self.vorbis.iter_mut().for_each(Vorbis::after_gap);
        if at == self.first {
            self.next = Some(self.start);
        }
        Ok(true)
    }
}
