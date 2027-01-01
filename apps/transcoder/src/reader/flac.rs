// SPDX-License-Identifier: AGPL-3.0-only
//! FLAC's headers (RFC 9639): the stream's, which a container keeps, and
//! those of its frames.

use super::bits::Bits;
use super::layout::{BC, BL, BR, FC, FL, FR, FRONT, LFE, SL, SR, STEREO};

/// How much of a frame its header takes at most, with a byte to spare.
pub const HEAD: u64 = 20;
/// The speakers of so many channels, where nothing else says which.
const LAYOUTS: [u64; 8] = [
    FC,
    STEREO,
    FRONT,
    STEREO | BL | BR,
    FRONT | SL | SR,
    FRONT | LFE | SL | SR,
    FRONT | LFE | BC | SL | SR,
    FL | FR | FC | LFE | BL | BR | SL | SR,
];
const RATES: [u64; 12] = [0, 88_200, 176_400, 192_000, 8000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 96_000];
const DEPTHS: [u64; 8] = [0, 8, 12, 0, 16, 20, 24, 32];
/// The name, in a file's comments, of which speakers it is for.
const MASK: &[u8] = b"WAVEFORMATEXTENSIBLE_CHANNEL_MASK";
const COMMENTS: u8 = 4;

/// What a track of FLAC says of itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    pub rate: u64,
    pub speakers: u64,
    pub depth: u64,
    channels: u64,
    most_samples: u64,
}

impl Config {
    /// Reads the head of a FLAC file up to its first frame, as Matroska has
    /// it.
    pub fn read(private: &[u8]) -> Option<Self> {
        let rest = private.strip_prefix(b"fLaC")?;
        // The stream's info comes first, and is this long.
        let (head, rest) = rest.split_first_chunk::<4>()?;
        if head[0] & 0x7F != 0 || head[1..] != [0, 0, 34] {
            return None;
        }
        let (info, rest) = rest.split_at_checked(34)?;
        Self::stream_info(info)?.with_mask(rest)
    }

    /// Reads what FLAC calls the stream's info.
    pub fn stream_info(info: &[u8]) -> Option<Self> {
        let mut bits = Bits::new(info);
        bits.skip(16)?;
        let most_samples = bits.bits(16).filter(|n| *n >= 16)?;
        bits.skip(48)?;
        let rate = bits.bits(20).filter(|rate| *rate > 0)?;
        let channels = bits.bits(3)? + 1;
        let depth = bits.bits(5)? + 1;
        let speakers = LAYOUTS[channels as usize - 1];
        (depth >= 4).then_some(Self { rate, speakers, depth, channels, most_samples })
    }

    /// Takes the speakers that the comments among `blocks`, the rest of the
    /// head, name.
    fn with_mask(mut self, mut blocks: &[u8]) -> Option<Self> {
        let mut named = None;
        while !blocks.is_empty() {
            let (head, rest) = blocks.split_first_chunk::<4>()?;
            let size = u32::from_be_bytes([0, head[1], head[2], head[3]]);
            let (block, rest) = rest.split_at_checked(size as usize)?;
            blocks = rest;
            if head[0] & 0x7F != COMMENTS {
                continue;
            }
            for comment in comments(block)? {
                let Some((name, value)) = comment.split_at_checked(MASK.len()) else { continue };
                if name.eq_ignore_ascii_case(MASK)
                    && value.first() == Some(&b'=')
                    && named.replace(&value[1..]).is_some()
                {
                    return None;
                }
            }
        }
        if let Some(mask) = named {
            let digits = std::str::from_utf8(mask).ok()?.strip_prefix("0x")?;
            let speakers = u64::from_str_radix(digits, 16).ok().filter(|m| (1..=0x3_FFFF).contains(m))?;
            if speakers.count_ones() as u64 == self.channels {
                self.speakers = speakers;
            }
        }
        Some(self)
    }

    /// How many samples the frame `packet` is, of which only the head may be
    /// there. `None` where that can't be read, or isn't this stream's.
    pub fn samples(&self, packet: &[u8]) -> Option<u64> {
        let mut bits = Bits::new(packet);
        if bits.bits(15)? != 0x7FFC {
            return None;
        }
        bits.skip(1)?;
        let (samples, rate) = (bits.bits(4)?, bits.bits(4)?);
        let channels = match bits.bits(4)? {
            n @ 0..=7 => n + 1,
            8..=10 => 2,
            _ => return None,
        };
        let depth = bits.bits(3).filter(|code| *code != 3)?;
        if bits.bit()? {
            return None;
        }
        // The frame's number, whose first byte says how many it takes.
        let more = match (bits.bits(8)? as u8).leading_ones() {
            0 => 0,
            1 | 8 => return None,
            ones => ones - 1,
        };
        for _ in 0..more {
            (bits.bits(2)? == 0b10).then_some(())?;
            bits.skip(6)?;
        }
        let samples = match samples {
            0 => return None,
            1 => 192,
            code @ 2..=5 => 576 << (code - 2),
            6 => bits.bits(8)? + 1,
            7 => bits.bits(16)? + 1,
            code => 256 << (code - 8),
        };
        let rate = match rate {
            code @ 0..=11 => RATES[code as usize],
            12 => bits.bits(8)? * 1000,
            13 => bits.bits(16)?,
            14 => bits.bits(16)? * 10,
            _ => return None,
        };
        let head = packet.len() - bits.left() / 8 + 1;
        // Its check sum, and the kind of its first part.
        if sum(packet.get(..head)?) != 0 {
            return None;
        }
        let first = *packet.get(head)?;
        let known = first & 0x80 == 0 && matches!(first >> 1, 0 | 1 | 8..=12 | 32..);
        let same = channels == self.channels
            && (rate == 0 || rate == self.rate)
            && (depth == 0 || DEPTHS[depth as usize] == self.depth)
            && samples <= self.most_samples;
        (known && same).then_some(samples)
    }
}

/// The comments in `block`, which must be whole.
fn comments(block: &[u8]) -> Option<Vec<&[u8]>> {
    let take = |data: &mut &[u8]| -> Option<u32> {
        let (number, rest) = data.split_first_chunk::<4>()?;
        *data = rest;
        Some(u32::from_le_bytes(*number))
    };
    let mut data = block;
    let vendor = take(&mut data)? as usize;
    data = data.get(vendor..)?;
    let count = take(&mut data)?;
    let mut comments = Vec::new();
    for _ in 0..count {
        let size = take(&mut data)? as usize;
        let (comment, rest) = data.split_at_checked(size)?;
        comments.push(comment);
        data = rest;
    }
    Some(comments)
}

/// A frame header's check sum, 0 with its own at the end.
fn sum(data: &[u8]) -> u8 {
    data.iter()
        .fold(0, |sum, byte| (0..8).fold(sum ^ byte, |sum: u8, _| sum << 1 ^ if sum & 0x80 != 0 { 0x07 } else { 0 }))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::fuzz::{self, Bytes};

    /// The head of a FLAC stream of two channels at 48 kHz, in 16 bits.
    pub const PRIVATE: [u8; 42] = [
        b'f', b'L', b'a', b'C', 0x80, 0, 0, 34, 0x10, 0, 0x10, 0, 0, 0, 0, 0, 0, 0, 0x0B, 0xB8, 0x02, 0xF0, 0, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];

    /// The start of one of its frames, of `samples` up to 256.
    pub fn frame(samples: u8) -> Vec<u8> {
        let mut frame = vec![0xFF, 0xF8, 0x6A, 0x18, 0, samples.wrapping_sub(1)];
        frame.push(sum(&frame));
        frame.extend([0; 6]);
        frame
    }

    fn with_comment(comment: &[u8]) -> Vec<u8> {
        let size = (12 + comment.len()) as u8;
        let mut private = PRIVATE.to_vec();
        private.extend([0x84, 0, 0, size, 0, 0, 0, 0, 1, 0, 0, 0, comment.len() as u8, 0, 0, 0]);
        private.extend(comment);
        private
    }

    #[test]
    fn a_stream_and_its_frames_are_read() {
        let config = Config::read(&PRIVATE).unwrap();
        assert_eq!((config.rate, config.speakers, config.depth), (48_000, STEREO, 16));
        assert_eq!(config.samples(&frame(200)), Some(200));
        assert_eq!(config.samples(&frame(0)), Some(256));
        let mut damaged = frame(200);
        damaged[5] ^= 1;
        assert_eq!(config.samples(&damaged), None, "its check sum is another");
        assert_eq!(config.samples(&frame(200)[..6]), None);
        let other = Config { depth: 24, ..config };
        assert_eq!(other.samples(&frame(200)), None, "another stream's");
    }

    #[test]
    fn the_speakers_may_be_in_a_comment() {
        let speakers = |comment: &[u8]| Config::read(&with_comment(comment)).map(|c| c.speakers);
        assert_eq!(speakers(b"WAVEFORMATEXTENSIBLE_CHANNEL_MASK=0x600"), Some(SL | SR));
        assert_eq!(speakers(b"waveformatextensible_channel_mask=0x600"), Some(SL | SR));
        assert_eq!(speakers(b"WAVEFORMATEXTENSIBLE_CHANNEL_MASK=0x7"), Some(STEREO), "for other channels");
        assert_eq!(speakers(b"WAVEFORMATEXTENSIBLE_CHANNEL_MASK=12"), None);
        assert_eq!(speakers(b"TITLE=a name"), Some(STEREO));
        let mut short = with_comment(b"TITLE=a name");
        short.pop();
        assert_eq!(Config::read(&short), None);
    }

    #[test]
    fn hostile_input_is_refused_or_read() {
        let (private, frame) = (with_comment(b"WAVEFORMATEXTENSIBLE_CHANNEL_MASK=0x600"), frame(9));
        let config = Config::read(&PRIVATE).unwrap();
        fuzz::check(
            "FLAC's headers",
            3000,
            move |rng| {
                let valid = *rng.pick(&[&private, &frame]);
                Bytes(rng.mutate(valid))
            },
            |_| 1 << 20,
            move |data| {
                let _ = (Config::read(&data.0), Config::stream_info(&data.0), config.samples(&data.0));
            },
        );
    }
}
