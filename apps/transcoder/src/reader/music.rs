// SPDX-License-Identifier: AGPL-3.0-only
//! What music files of every format share: one sound, pictures beside it, and
//! how FFmpeg works out when it starts and how long it lasts.

use std::path::Path;

use super::bits::Window;
use super::dict::Dict;
use super::id3::Id3;
use super::{Sure, Unsure, flac_file, mp3, rescale, rivals, seconds};
use crate::probe::{RawChapter, RawFormat, RawOutput, RawStream};

/// Ticks in a second of FFmpeg's own clock, of a picture's, and of a
/// chapter's in milliseconds.
const CLOCK: u64 = 1_000_000;
const PICTURES_CLOCK: u64 = 90_000;
pub const MILLISECONDS: u64 = 1000;
/// Most of a file that is read, most chapters and most pictures. (FFmpeg
/// itself stops at a thousand streams.)
pub const MOST_READ: u64 = 8 * 1024 * 1024;
pub const MOST_MARKS: usize = 1000;
const MOST_PICTURES: usize = 100;

/// Reads what ffprobe would print of a music file, where this is one.
pub fn open(mut window: Window, path: &Path) -> Result<Sure<RawOutput>, Box<Window>> {
    let is_named = |extension: &str| path.extension().is_some_and(|named| named.eq_ignore_ascii_case(extension));
    let starts_with = |window: &mut Window, at: u64, magic: &[u8]| window.up_to(at, magic.len()) == Some(magic);
    if starts_with(&mut window, 0, flac_file::MAGIC) {
        window.allow(MOST_READ);
        return Ok(flac_file::open(window, Id3::default()));
    }
    // (Without these names, FFmpeg may go by another that it knows.)
    if !(is_named("mp3") || is_named("flac")) {
        return Err(Box::new(window));
    }
    window.allow(MOST_READ);
    let id3 = match Id3::read(&mut window) {
        Ok(id3) => id3,
        Err(unsure) => return Ok(Err(unsure)),
    };
    Ok(match starts_with(&mut window, id3.end(), flac_file::MAGIC) {
        true if is_named("flac") => {
            rivals::is_as_named(&mut window, &id3.places, None).and_then(|()| flac_file::open(window, id3))
        }
        false if is_named("mp3") => mp3::open(window, id3),
        _ => Err(Unsure("a file with another's name")),
    })
}

/// A music file's sound, as its container has it.
pub struct Sound {
    pub stream: RawStream,
    /// Ticks in a second.
    pub clock: u64,
    /// In ticks, as is how long it lasts where the file says.
    pub starts: i64,
    pub lasts: Option<i64>,
    /// Its bit rate, and where its packets start, to tell how long it lasts
    /// by where the file doesn't say.
    pub bit_rate: i64,
    pub data: u64,
}

/// A chapter, in ticks of its own clock.
#[derive(Clone, Debug)]
pub struct Mark {
    pub id: i64,
    pub clock: u64,
    pub starts: i64,
    pub ends: Option<i64>,
    pub tags: Dict,
}

/// What a music file has beside its sound.
#[derive(Default)]
pub struct Beside {
    pub tags: Dict,
    pub marks: Vec<Mark>,
    pub pictures: usize,
}

impl Beside {
    /// Adds a chapter, in place of one of its number.
    pub fn mark(&mut self, mark: Mark) -> Sure<()> {
        if mark.ends.is_some_and(|ends| ends < mark.starts) {
            return Ok(());
        }
        if self.marks.len() == MOST_MARKS {
            return Err(Unsure("a great many chapters"));
        }
        // (FFmpeg only looks for one where the numbers don't just go up.)
        if self.marks.last().is_some_and(|last| last.id >= mark.id) {
            return Err(Unsure("chapters whose numbers don't go up"));
        }
        self.marks.push(mark);
        Ok(())
    }
}

/// When a file starts and how long it lasts, in µs.
fn times(sound: &Sound, pictures: bool, size: u64) -> Sure<(i64, i64)> {
    let in_clock = |ticks: i64, clock: u64| rescale(ticks, CLOCK, clock);
    let mut starts = in_clock(sound.starts, sound.clock)?;
    let lasts = match sound.lasts {
        Some(lasts) => lasts,
        // By its bit rate, from its first packet to the file's end.
        None => {
            let left = size.checked_sub(sound.data).filter(|left| *left > 0).ok_or(Unsure("no sound"))?;
            let rate = u64::try_from(sound.bit_rate).ok().filter(|rate| *rate > 0).ok_or(Unsure("no bit rate"))?;
            let left = i64::try_from(left).map_err(|_| Unsure("a file past all sizes"))?;
            let lasts = rescale(left, 8 * sound.clock, rate)?;
            let mut longest = in_clock(lasts, sound.clock)?;
            if pictures {
                longest = longest.max(in_clock(rescale(left, 8 * PICTURES_CLOCK, rate)?, PICTURES_CLOCK)?);
            }
            return if longest > 0 { Ok((starts, longest)) } else { Err(Unsure("no sound")) };
        }
    };
    let lasts = in_clock(lasts, sound.clock)?;
    if lasts <= 0 {
        return Err(Unsure("a length that is none"));
    }
    // A picture is taken to start with the sound, by a coarser clock.
    if pictures {
        starts = starts.min(in_clock(rescale(starts, PICTURES_CLOCK, CLOCK)?, PICTURES_CLOCK)?);
    }
    Ok((starts, lasts))
}

/// The file as ffprobe prints it: `format`, `size` bytes, with `sound` and
/// what is `beside` it.
pub fn output(format: &str, size: u64, sound: Sound, beside: Beside) -> Sure<RawOutput> {
    if beside.pictures > MOST_PICTURES {
        return Err(Unsure("a great many pictures"));
    }
    let (starts, lasts) = times(&sound, beside.pictures > 0, size)?;
    let marks = chapters(beside.marks, starts.saturating_add(lasts))?;
    let mut stream = sound.stream;
    stream.codec_type = Some("audio".into());
    stream.bit_rate = (sound.bit_rate > 0).then(|| sound.bit_rate.to_string());
    let mut streams = vec![stream];
    streams.extend((1..=beside.pictures).map(|index| RawStream {
        index: index as i64,
        codec_type: Some("video".into()),
        disposition: [("attached_pic".to_owned(), 1)].into(),
        ..Default::default()
    }));
    let bit_rate = (size as f64 * 8.0 * CLOCK as f64 / lasts as f64) as i64;
    Ok(RawOutput {
        frames: Vec::new(),
        streams,
        format: Some(RawFormat {
            format_name: Some(format.to_owned()),
            duration: Some(seconds(lasts, (1, CLOCK))),
            start_time: Some(seconds(starts, (1, CLOCK))),
            bit_rate: (bit_rate > 0).then(|| bit_rate.to_string()),
            size: Some(size.to_string()),
            tags: beside.tags.into_map()?,
        }),
        chapters: marks,
        packets: Vec::new(),
    })
}

/// The chapters of a file that ends at `end` µs: one that doesn't say when it
/// ends does where the next starts.
fn chapters(marks: Vec<Mark>, end: i64) -> Sure<Vec<RawChapter>> {
    // (A cue sheet's and a comment's.)
    if marks.iter().any(|mark| mark.clock != marks[0].clock) {
        return Err(Unsure("chapters by two clocks"));
    }
    let mut order: Vec<usize> = (0..marks.len()).collect();
    order.sort_by_key(|at| (marks[*at].starts, marks[*at].id));
    let mut ends: Vec<Option<i64>> = marks.iter().map(|mark| mark.ends).collect();
    for (place, &at) in order.iter().enumerate() {
        if ends[at].is_some() {
            continue;
        }
        let (starts, clock) = (marks[at].starts, marks[at].clock);
        let mut until = rescale(end, clock, CLOCK)?;
        if let Some(&next) = order.get(place + 1) {
            let next = marks[next].starts;
            if next > starts && next < until {
                until = next;
            }
        }
        ends[at] = Some(until.max(starts));
    }
    marks
        .into_iter()
        .zip(ends)
        .map(|(mark, ends)| {
            Ok(RawChapter {
                start_time: Some(seconds(mark.starts, (1, mark.clock))),
                end_time: ends.map(|ends| seconds(ends, (1, mark.clock))),
                tags: mark.tags.into_map()?,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sound(starts: i64, lasts: Option<i64>) -> Sound {
        Sound { stream: RawStream::default(), clock: 14_112_000, starts, lasts, bit_rate: 128_000, data: 1000 }
    }

    #[test]
    fn a_file_lasts_as_long_as_it_says_or_as_its_bit_rate_gives() {
        assert_eq!(times(&sound(353_600, Some(14_112_000)), false, 9000), Ok((25_057, 1_000_000)));
        assert_eq!(times(&sound(353_600, Some(14_112_000)), true, 9000), Ok((25_056, 1_000_000)), "a picture's clock");
        assert_eq!(times(&sound(0, None), false, 17_000), Ok((0, 1_000_000)));
        assert!(times(&sound(0, None), false, 1000).is_err(), "nothing after the headers");
        assert!(times(&Sound { bit_rate: 0, ..sound(0, None) }, false, 17_000).is_err());
    }

    #[test]
    fn a_hundred_pictures_are_enough() {
        let pictures =
            |pictures| output("flac", 9000, sound(0, Some(14_112_000)), Beside { pictures, ..Default::default() });
        assert_eq!(pictures(100).unwrap().streams.len(), 101);
        assert!(pictures(101).is_err());
    }

    #[test]
    fn chapters_end_where_the_next_starts() {
        let mark = |id, starts, ends| Mark { id, clock: MILLISECONDS, starts, ends, tags: Dict::default() };
        let marks = vec![mark(1, 0, None), mark(2, 4000, Some(5000)), mark(3, 2000, None), mark(4, 9000, None)];
        let times: Vec<_> = chapters(marks, 8_000_000).unwrap().into_iter().map(|c| c.end_time.unwrap()).collect();
        assert_eq!(times, ["2.000000", "5.000000", "4.000000", "9.000000"]);
        let by_samples = Mark { clock: 48_000, ..mark(1, 0, None) };
        assert!(chapters(vec![by_samples, mark(2, 2000, None)], 1_000_000).is_err(), "two clocks");
        let mut beside = Beside::default();
        beside.mark(mark(1, 5, Some(4))).unwrap();
        assert!(beside.marks.is_empty(), "it ends before it starts");
        beside.mark(mark(2, 0, None)).unwrap();
        assert!(beside.mark(mark(2, 0, None)).is_err());
    }
}
