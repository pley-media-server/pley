// SPDX-License-Identifier: AGPL-3.0-only
//! Opus's head (RFC 7845) and its packets (RFC 6716).

use super::layout::{BC, BL, BR, FC, FRONT, LFE, SL, SR, STEREO};

/// It is always decoded at this rate.
pub const RATE: u64 = 48_000;
/// Longest frame, in bytes, and longest packet, in samples.
const MOST_FRAME: usize = 1275;
const MOST_SAMPLES: u64 = 5760;
/// The speakers of so many channels, as Vorbis has them.
const LAYOUTS: [u64; 8] = [
    FC,
    STEREO,
    FRONT,
    STEREO | BL | BR,
    FRONT | BL | BR,
    FRONT | LFE | BL | BR,
    FRONT | LFE | BC | SL | SR,
    FRONT | LFE | BL | BR | SL | SR,
];

/// What a track of Opus says of itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    pub speakers: u64,
    /// Each packet is several streams', one after the other.
    several: bool,
}

impl Config {
    /// Reads the head of an Ogg Opus stream, as Matroska has it.
    pub fn read(private: &[u8]) -> Option<Self> {
        let head = private.strip_prefix(b"OpusHead")?;
        let (&[version, channels, _, _, _, _, _, _, _, _, family], rest) = head.split_first_chunk::<11>()?;
        if version > 15 || !(1..=8).contains(&channels) {
            return None;
        }
        let speakers = LAYOUTS[usize::from(channels) - 1];
        match family {
            0 if channels <= 2 => Some(Self { speakers, several: false }),
            1 => {
                let (&[streams, pairs], rest) = rest.split_first_chunk::<2>()?;
                let places = rest.get(..usize::from(channels))?;
                let all = u16::from(streams) + u16::from(pairs);
                let fits = streams > 0 && pairs <= streams && all <= 255;
                let known = places.iter().all(|place| *place == 255 || u16::from(*place) < all);
                (fits && known).then_some(Self { speakers, several: streams > 1 })
            }
            _ => None,
        }
    }

    /// How many samples `packet` is. `None` for one that isn't whole.
    pub fn samples(&self, packet: &[u8]) -> Option<u64> {
        let (&first, mut rest) = packet.split_first()?;
        let each = match first >> 3 {
            config @ 0..=11 => [480, 960, 1920, 2880][usize::from(config % 4)],
            config @ 12..=15 => [480, 960][usize::from(config % 2)],
            config => 120 << (config % 4),
        };
        // Of several streams, all but the last say how long their last frame
        // is.
        let (mut sizes, mut padding) = (Vec::new(), 0);
        let (count, same) = match first & 3 {
            0 => (1, true),
            1 => (2, true),
            2 => (2, false),
            _ => {
                let (&head, after) = rest.split_first()?;
                rest = after;
                let mut pads = head & 0x40 != 0;
                while pads {
                    let (&byte, after) = rest.split_first()?;
                    rest = after;
                    // (255 stands for 254 and what the next byte says.)
                    pads = byte == 255;
                    padding += usize::from(byte.min(254));
                }
                (usize::from(head & 0x3F), head & 0x80 == 0)
            }
        };
        let samples = each * count as u64;
        if count == 0 || samples > MOST_SAMPLES {
            return None;
        }
        for _ in 1..if same { 1 } else { count } {
            sizes.push(length(&mut rest)?);
        }
        let known = if same { 0 } else { sizes.iter().sum() };
        if self.several {
            let last = length(&mut rest)?;
            let all = if same { last * count } else { known + last };
            return (all + padding <= rest.len()).then_some(samples);
        }
        let left = rest.len().checked_sub(padding)?.checked_sub(known)?;
        let fits = if same { left.is_multiple_of(count) && left / count <= MOST_FRAME } else { left <= MOST_FRAME };
        fits.then_some(samples)
    }
}

/// A frame's length, in one byte or two.
fn length(data: &mut &[u8]) -> Option<usize> {
    let (&first, rest) = data.split_first()?;
    *data = rest;
    if first < 252 {
        return Some(usize::from(first));
    }
    let (&second, rest) = data.split_first()?;
    *data = rest;
    Some(usize::from(first) + 4 * usize::from(second))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::fuzz::{self, Bytes};

    /// The head of a stream of two channels.
    pub const PRIVATE: [u8; 19] = *b"OpusHead\x01\x02\x38\x01\x80\xbb\x00\x00\x00\x00\x00";
    const SURROUND: [u8; 27] = *b"OpusHead\x01\x06\x38\x01\x80\xbb\x00\x00\x00\x00\x01\x04\x02\x00\x04\x01\x02\x03\x05";

    #[test]
    fn heads_are_read() {
        assert_eq!(Config::read(&PRIVATE), Some(Config { speakers: STEREO, several: false }));
        let surround = Config { speakers: FRONT | LFE | BL | BR, several: true };
        assert_eq!(Config::read(&SURROUND), Some(surround));
        assert_eq!(Config::read(&SURROUND[..26]), None);
        let mut other = SURROUND;
        other[26] = 6;
        assert_eq!(Config::read(&other), None, "a channel of no stream");
        other[18] = 255;
        assert_eq!(Config::read(&other), None, "channels for no speakers");
    }

    #[test]
    fn packets_say_how_long_they_last() {
        let one = Config::read(&PRIVATE).unwrap();
        let several = Config::read(&SURROUND).unwrap();
        assert_eq!(one.samples(&[0xFC, 1, 2, 3]), Some(960));
        assert_eq!(one.samples(&[0xFD, 1, 2, 3]), None, "two frames that aren't as long");
        assert_eq!(one.samples(&[0xFD, 1, 2]), Some(1920));
        assert_eq!(one.samples(&[0x1B, 3, 1, 2, 3]), None, "longer than any packet");
        assert_eq!(one.samples(&[0xFB, 3, 1, 2, 3]), Some(2880));
        assert_eq!(one.samples(&[0xFB, 0x43, 2, 1, 2, 3, 0, 0]), Some(2880), "with padding");
        assert_eq!(one.samples(&[0xFB, 0x82, 2, 1, 2, 3]), Some(1920), "each as long as it is");
        assert_eq!(one.samples(&[0xFB, 0x82, 9, 1, 2, 3]), None);
        assert_eq!(one.samples(&[]), None);
        assert_eq!(several.samples(&[0xFC, 2, 1, 2, 9, 9, 9]), Some(960));
        assert_eq!(several.samples(&[0xFC, 9, 1, 2, 9, 9, 9]), None);
    }

    #[test]
    fn hostile_input_is_refused_or_read() {
        fuzz::check(
            "Opus's packets",
            3000,
            |rng| (Bytes(rng.mutate(&SURROUND)), Bytes(rng.bytes(2000))),
            |_| 1 << 20,
            |(private, packet)| {
                for private in [&private.0[..], &SURROUND, &PRIVATE] {
                    let _ = Config::read(private).map(|config| config.samples(&packet.0));
                }
            },
        );
    }
}
