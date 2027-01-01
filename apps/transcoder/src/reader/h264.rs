// SPDX-License-Identifier: AGPL-3.0-only
//! H.264's parameter sets and the start of its pictures, as far as they say
//! what ffprobe does of a stream (ITU-T H.264).

use super::bits::Bits;
use super::nal::{Colors, Usability, ends, matrix_name, unescape};

const PICTURE: u8 = 1;
const KEY_PICTURE: u8 = 5;
const MESSAGES: u8 = 6;
const SEQUENCE: u8 = 7;
const PARAMETERS: u8 = 8;

/// A sequence parameter set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sequence {
    id: u64,
    pub profile: &'static str,
    pub level: i64,
    /// The picture without what is cut off it, and whether that is off its
    /// left or top.
    pub width: u64,
    pub height: u64,
    cut_before: bool,
    chroma: u64,
    depth: u64,
    /// Whether every picture is a whole frame of whole macroblocks.
    pub progressive: bool,
    pub usability: Usability,
    /// How many pictures may come before one they're shown after, where that
    /// is said.
    pub reorder: Option<u64>,
}

/// Everything a stream's private data says.
#[derive(Clone, Debug)]
pub struct Config {
    pub sequence: Sequence,
    /// The parameter sets as they are written, and the pictures' by number.
    written: Vec<Vec<u8>>,
    pictures: Vec<u64>,
    pub length_size: usize,
}

/// What the head of a packet says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picture {
    /// Nothing before it is needed to show it or what follows.
    pub key: bool,
    /// It may be shown before pictures that come before it.
    pub both_ways: bool,
}

/// What a unit in a packet is to the probe.
pub enum Unit {
    Picture(Picture),
    Messages,
    /// Nothing that changes what is known.
    Nothing,
}

impl Config {
    /// Reads the private data (`avcC`), with one sequence in it. `None` where
    /// anything in it is out of the ordinary.
    pub fn read(private: &[u8]) -> Option<Self> {
        let (head, mut rest) = private.split_at_checked(6)?;
        if head[0] != 1 || head[5] & 0x1F != 1 {
            return None;
        }
        let length_size = usize::from(head[4] & 3) + 1;
        let set = take_set(&mut rest)?;
        let (header, body) = set.split_first()?;
        let sequence = Sequence::read(&unescape(body)).filter(|_| header & 0x9F == SEQUENCE)?;
        let mut config = Config { sequence, written: vec![set.to_vec()], pictures: Vec::new(), length_size };
        let (count, after) = rest.split_first()?;
        rest = after;
        for _ in 0..*count {
            let set = take_set(&mut rest)?;
            let (header, body) = set.split_first()?;
            let id = picture_set(&unescape(body), config.sequence.id).filter(|_| header & 0x9F == PARAMETERS)?;
            config.pictures.push(id);
            config.written.push(set.to_vec());
        }
        Some(config).filter(|c| !c.pictures.is_empty())
    }

    /// What a unit is, from its first bytes (`whole`: all of it is there).
    pub fn unit(&self, unit: &[u8], whole: bool) -> Option<Unit> {
        let (header, body) = unit.split_first()?;
        if header & 0x80 != 0 {
            return None;
        }
        Some(match header & 0x1F {
            kind @ (PICTURE | KEY_PICTURE) => {
                let body = unescape(body);
                let mut bits = Bits::new(&body);
                bits.ue()?;
                let shape = bits.ue_to(9)? % 5;
                let parameters = bits.ue()?;
                // Extended's kinds of picture aren't decoded.
                if !self.pictures.contains(&parameters) || shape > 2 {
                    return None;
                }
                let key = kind == KEY_PICTURE;
                if key && shape != 2 {
                    return None;
                }
                Unit::Picture(Picture { key, both_ways: shape == 1 })
            }
            MESSAGES => Unit::Messages,
            // Sets the private data has too; others could change anything.
            SEQUENCE | PARAMETERS => {
                if !whole || !self.written.iter().any(|set| set == unit) {
                    return None;
                }
                Unit::Nothing
            }
            // A picture's delimiter, the end of a sequence or the stream, and
            // filling.
            9..=12 => Unit::Nothing,
            _ => return None,
        })
    }

    /// The size ffprobe gives: the container's where that only cuts off the
    /// rest of the last macroblocks.
    pub fn size(&self, width: u64, height: u64) -> (u64, u64) {
        let own = (self.sequence.width, self.sequence.height);
        let same = |container: u64, own: u64| {
            container > 0 && container <= own && container.next_multiple_of(16) == own.next_multiple_of(16)
        };
        let containers = !self.sequence.cut_before && same(width, own.0) && same(height, own.1);
        if containers { (width, height) } else { own }
    }

    /// The pixels' format, of a stream whose container says it uses the
    /// `full_range`.
    pub fn pixels(&self, full_range: bool) -> Option<&'static str> {
        let Sequence { usability, chroma, depth, .. } = &self.sequence;
        let full = usability.full_range.unwrap_or(full_range);
        Some(match (depth, chroma, full) {
            (8, 1, false) => "yuv420p",
            (8, 1, true) => "yuvj420p",
            (8, 2, false) => "yuv422p",
            (8, 2, true) => "yuvj422p",
            (10, 1, _) => "yuv420p10le",
            (10, 2, _) => "yuv422p10le",
            _ => return None,
        })
    }

    pub fn colors(&self) -> Colors {
        self.sequence.usability.colors.unwrap_or(Colors::NONE)
    }
}

/// The next parameter set of a private data, after its length.
pub fn take_set<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
    let (length, after) = rest.split_first_chunk::<2>()?;
    let (set, after) = after.split_at_checked(usize::from(u16::from_be_bytes(*length)))?;
    *rest = after;
    Some(set)
}

impl Sequence {
    fn read(body: &[u8]) -> Option<Self> {
        let mut bits = Bits::new(body);
        let profile_number = bits.bits(8)?;
        let constraints = bits.bits(8)?;
        let constraint = |n: u32| constraints >> (7 - n) & 1 == 1;
        let level = bits.bits(8)? as i64;
        let id = bits.ue_to(31)?;
        let profile = match profile_number {
            66 if constraint(1) => "Constrained Baseline",
            66 => "Baseline",
            77 => "Main",
            100 => "High",
            110 if constraint(3) => "High 10 Intra",
            110 => "High 10",
            122 if constraint(3) => "High 4:2:2 Intra",
            122 => "High 4:2:2",
            _ => return None,
        };
        let (mut chroma, mut depth) = (1, 8);
        if profile_number >= 100 {
            chroma = bits.ue_to(2).filter(|chroma| *chroma > 0)?;
            depth = bits.ue_to(2)? + 8;
            if depth == 9 || bits.ue()? + 8 != depth || bits.bit()? {
                return None;
            }
            if bits.bit()? {
                scaling_lists(&mut bits, 8)?;
            }
        }
        bits.ue_to(12)?;
        match bits.ue_to(2)? {
            0 => {
                bits.ue_to(12)?;
            }
            1 => {
                bits.skip(1)?;
                bits.se()?;
                bits.se()?;
                for _ in 0..bits.ue_to(254)? {
                    bits.se()?;
                }
            }
            _ => {}
        }
        let references = bits.ue_to(16)?;
        bits.skip(1)?;
        let across = bits.ue_to(1023)? + 1;
        let down = bits.ue_to(1023)? + 1;
        let progressive = bits.bit()?;
        if !progressive {
            bits.skip(1)?;
        }
        bits.skip(1)?;
        let (width, height) = (across * 16, down * 16 * if progressive { 1 } else { 2 });
        let mut cut = [0; 4];
        if bits.bit()? {
            let step_down = if chroma == 1 { 2 } else { 1 } * if progressive { 1 } else { 2 };
            for (side, step) in cut.iter_mut().zip([2, 2, step_down, step_down]) {
                *side = bits.ue_to(16_384)? * step;
            }
        }
        let [left, right, top, bottom] = cut;
        let (width, height) = (width.checked_sub(left + right)?, height.checked_sub(top + bottom)?);
        let mut sequence = Sequence {
            id,
            profile,
            level,
            width,
            height,
            cut_before: left > 0 || top > 0,
            chroma,
            depth,
            progressive,
            usability: Usability::NONE,
            reorder: None,
        };
        if bits.bit()? {
            sequence.usability(&mut bits)?;
        }
        // No references at all, and no word of the order: FFmpeg takes it
        // for one that reorders nothing.
        let sound = width > 0 && height > 0 && references > 0;
        let named = sequence.usability.colors.is_none_or(|c| matrix_name(c.matrix) != Some("gbr"));
        (sound && named && ends(bits)).then_some(sequence)
    }

    fn usability(&mut self, bits: &mut Bits) -> Option<()> {
        self.usability = Usability::read(bits)?;
        // How long a tick is.
        if bits.bit()? {
            bits.skip(65)?;
        }
        let mut buffers = false;
        for _ in 0..2 {
            if bits.bit()? {
                buffers = true;
                let count = bits.ue_to(31)? + 1;
                bits.skip(8)?;
                for _ in 0..count {
                    bits.ue()?;
                    bits.ue()?;
                    bits.skip(1)?;
                }
                bits.skip(20)?;
            }
        }
        if buffers {
            bits.skip(1)?;
        }
        bits.skip(1)?;
        if bits.bit()? {
            bits.skip(1)?;
            for _ in 0..4 {
                bits.ue_to(16)?;
            }
            self.reorder = Some(bits.ue_to(16)?);
            bits.ue_to(16)?;
        }
        Some(())
    }
}

/// Reads past the weights of a transform's coefficients.
fn scaling_lists(bits: &mut Bits, lists: usize) -> Option<()> {
    for list in 0..lists {
        if !bits.bit()? {
            continue;
        }
        let (mut last, mut next) = (8i64, 8i64);
        for _ in 0..if list < 6 { 16 } else { 64 } {
            if next != 0 {
                next = (last + bits.se().filter(|d| (-128..=127).contains(d))? + 256) % 256;
            }
            if next != 0 {
                last = next;
            }
        }
    }
    Some(())
}

/// The number of a picture parameter set of the sequence `sequence`, read to
/// its end.
fn picture_set(body: &[u8], sequence: u64) -> Option<u64> {
    let mut bits = Bits::new(body);
    let id = bits.ue_to(255)?;
    if bits.ue()? != sequence {
        return None;
    }
    bits.skip(2)?;
    // More than one group of slices (FMO) isn't decoded.
    bits.ue_to(0)?;
    bits.ue_to(31)?;
    bits.ue_to(31)?;
    bits.skip(3)?;
    bits.se()?;
    bits.se()?;
    bits.se().filter(|offset| (-12..=12).contains(offset))?;
    bits.skip(3)?;
    if !ends(bits.clone()) {
        let large = bits.bit()?;
        if bits.bit()? {
            scaling_lists(&mut bits, if large { 8 } else { 6 })?;
        }
        bits.se().filter(|offset| (-12..=12).contains(offset))?;
    }
    ends(bits).then_some(id)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::fuzz::{self, Bytes};

    /// x264's, of 320x180 pixels in 320x192, two frames of which come before
    /// one they're shown after.
    pub const PRIVATE: &[u8; 44] =
        b"\x01\x64\x00\x0c\xff\xe1\x00\x18\x67\x64\x00\x0c\xac\xd9\x41\x41\x9f\x9f\x01\x10\x00\x00\
        \x3e\x90\x00\x0b\xb8\x00\xf1\x42\x99\x60\x01\x00\x05\x68\xef\x82\x5c\xb0\xfd\xf8\xf8\x00";
    /// The same encoder's, interlaced.
    const INTERLACED: &[u8; 45] =
        b"\x01\x64\x00\x15\xff\xe1\x00\x19\x67\x64\x00\x15\xac\xd9\x41\x43\x3f\x26\x02\x20\x00\x00\
        \x03\x00\x20\x00\x00\x06\x43\xe2\x85\x32\xc0\x01\x00\x05\x68\xfe\x82\x5c\xb0\xfd\xf8\xf8\
        \x00";

    #[test]
    fn private_data_is_read() {
        let config = Config::read(PRIVATE).unwrap();
        let sequence = &config.sequence;
        assert_eq!((sequence.profile, sequence.level, sequence.reorder), ("High", 12, Some(2)));
        assert_eq!((config.size(320, 180), config.pixels(false), config.length_size), ((320, 180), Some("yuv420p"), 4));
        // The container only says how much of the last macroblocks is cut off.
        assert_eq!((config.size(310, 178), config.size(640, 360)), ((310, 178), (320, 180)));
        assert!(sequence.progressive && !Config::read(INTERLACED).unwrap().sequence.progressive);
        for length in 0..PRIVATE.len() - 4 {
            assert!(Config::read(&PRIVATE[..length]).is_none(), "{length} bytes");
        }
    }

    #[test]
    fn units_are_told_apart() {
        let config = Config::read(PRIVATE).unwrap();
        let picture = |unit: &[u8]| match config.unit(unit, false) {
            Some(Unit::Picture(Picture { key, both_ways })) => Some((key, both_ways)),
            _ => None,
        };
        assert_eq!(picture(b"\x65\x88\x80\x00"), Some((true, false)));
        assert_eq!(picture(b"\x41\x9A\x00"), Some((false, false)));
        assert_eq!(picture(b"\x01\x9E\x00"), Some((false, true)));
        // A key picture that needs others, parameters that aren't there.
        assert_eq!(picture(b"\x65\x9A\x00"), None);
        assert_eq!(picture(b"\x41\x99\x00"), None);
        let (sequence, other) = (&PRIVATE[8..32], &INTERLACED[8..33]);
        assert!(matches!(config.unit(sequence, true), Some(Unit::Nothing)));
        assert!(config.unit(sequence, false).is_none() && config.unit(other, true).is_none());
        assert!(config.unit(&[], true).is_none());
    }

    #[test]
    fn hostile_private_data_is_refused_or_read() {
        let input = |rng: &mut fuzz::Rng| Bytes(rng.mutate(PRIVATE));
        fuzz::check(
            "H.264's private data",
            3000,
            input,
            |_| 1 << 20,
            |data| {
                if let Some(config) = Config::read(&data.0) {
                    let _ = (config.size(320, 180), config.pixels(true), config.colors());
                    let _ = config.unit(&data.0, true);
                }
            },
        );
    }
}
