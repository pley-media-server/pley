// SPDX-License-Identifier: AGPL-3.0-only
//! HEVC's parameter sets, as far as they say what ffprobe does of a stream
//! (ITU-T H.265).

use super::bits::Bits;
use super::h264::take_set;
use super::nal::{Colors, Format, Messages, UNSPECIFIED, Usability, ends, matrix_name, transfer_name, unescape};

const VIDEO: u8 = 32;
const SEQUENCE: u8 = 33;
const PARAMETERS: u8 = 34;
pub const MESSAGES: u8 = 39;
pub const MESSAGES_AFTER: u8 = 40;
/// Dolby Vision's metadata, and its enhancement layer.
pub const DOLBY_VISION: u8 = 62;
const ENHANCEMENT: u8 = 63;

/// A sequence parameter set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sequence {
    id: u64,
    pub profile: Option<&'static str>,
    pub level: i64,
    pub width: u64,
    pub height: u64,
    pub pixels: &'static str,
    pub usability: Usability,
    pub reorder: u64,
}

/// Everything a stream's private data says.
#[derive(Clone, Debug)]
pub struct Config {
    pub sequence: Sequence,
    written: Vec<Vec<u8>>,
    pub length_size: usize,
    /// What its own messages say.
    pub messages: Messages,
}

/// What a unit in a packet is to the probe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    /// A picture, or a part of one.
    Picture {
        /// Nothing before it is needed for what follows.
        key: bool,
        /// It isn't shown where the stream starts at the key picture before
        /// it, which it needs something before.
        skipped: bool,
    },
    Messages,
    DolbyVision,
    Nothing,
}

impl Config {
    /// Reads the private data (`hvcC`), with one sequence in it. `None` where
    /// anything in it is out of the ordinary.
    pub fn read(private: &[u8]) -> Option<Self> {
        let (head, mut rest) = private.split_at_checked(23)?;
        if head[0] != 1 {
            return None;
        }
        let length_size = usize::from(head[21] & 3) + 1;
        let mut sequence = None;
        let (mut video, mut pictures) = (None, false);
        let mut written = Vec::new();
        let mut messages = Messages::default();
        for _ in 0..head[22] {
            let (array, after) = rest.split_first_chunk::<3>()?;
            rest = after;
            for _ in 0..u16::from_be_bytes([array[1], array[2]]) {
                let set = take_set(&mut rest)?;
                let (header, body) = set.split_first_chunk::<2>()?;
                // Of another layer, or a part of the pictures alone.
                if header[0] & 0x81 != 0 || header[1] != 1 {
                    return None;
                }
                let kind = header[0] >> 1;
                if kind != array[0] & 0x3F {
                    return None;
                }
                match kind {
                    VIDEO if video.is_none() => video = Some(layers(&unescape(body))?),
                    SEQUENCE if sequence.is_none() => sequence = Some(Sequence::read(&unescape(body), video?)?),
                    PARAMETERS => {
                        let body = unescape(body);
                        let mut bits = Bits::new(&body);
                        bits.ue_to(63)?;
                        if bits.ue()? != sequence.as_ref().map(|s: &Sequence| s.id)? {
                            return None;
                        }
                        pictures = true;
                    }
                    MESSAGES => messages.take(body, Format::Hevc)?,
                    _ => return None,
                }
                written.push(set.to_vec());
            }
        }
        let sequence = sequence.filter(|_| pictures && rest.is_empty())?;
        Some(Config { sequence, written, length_size, messages })
    }

    /// What a unit is, from its first bytes (`whole`: all of it is there).
    pub fn unit(&self, unit: &[u8], whole: bool) -> Option<Unit> {
        let header = unit.first_chunk::<2>()?;
        let kind = header[0] >> 1;
        let layer = (header[0] & 1) << 5 | header[1] >> 3;
        if header[0] & 0x80 != 0 || header[1] & 7 == 0 {
            return None;
        }
        // An enhancement layer's picture, as some files have it.
        if layer > 0 {
            return None;
        }
        Some(match kind {
            0..=9 => Unit::Picture { key: false, skipped: matches!(kind, 8 | 9) },
            16..=21 => Unit::Picture { key: true, skipped: false },
            VIDEO | SEQUENCE | PARAMETERS => {
                if !whole || !self.written.iter().any(|set| set == unit) {
                    return None;
                }
                Unit::Nothing
            }
            MESSAGES | MESSAGES_AFTER => Unit::Messages,
            DOLBY_VISION => Unit::DolbyVision,
            ENHANCEMENT => Unit::Nothing,
            // A picture's delimiter, and filling.
            35 | 38 => Unit::Nothing,
            _ => return None,
        })
    }

    pub fn colors(&self) -> Colors {
        let mut colors = self.sequence.usability.colors.unwrap_or(Colors::NONE);
        let named = |transfer: &u64| *transfer != UNSPECIFIED && transfer_name(*transfer).is_some();
        if let Some(transfer) = self.messages.transfer.map(u64::from).filter(named) {
            colors.transfer = transfer;
        }
        colors
    }
}

/// How many layers in time a video parameter set allows, of one with a single
/// layer otherwise, read to its end.
fn layers(body: &[u8]) -> Option<u64> {
    let mut bits = Bits::new(body);
    bits.skip(4)?;
    // Its base layer is there, and no other.
    (bits.bits(8)? == 0b1100_0000).then_some(())?;
    let layers = bits.bits(3).filter(|n| *n < 7)? + 1;
    bits.skip(1)?;
    (bits.bits(16)? == 0xFFFF).then_some(())?;
    profiles(&mut bits, layers)?;
    for _ in 0..if bits.bit()? { layers } else { 1 } {
        let held = bits.ue_to(15)?;
        bits.ue_to(held)?;
        bits.ue()?;
    }
    let most_layer = bits.bits(6)? as usize;
    for _ in 0..bits.ue_to(1023)? {
        bits.skip(most_layer + 1)?;
    }
    // How long a tick is.
    if bits.bit()? {
        bits.skip(64)?;
        if bits.bit()? {
            bits.ue()?;
        }
        if bits.ue_to(1)? == 1 {
            bits.ue()?;
            buffers(&mut bits, layers)?;
        }
    }
    // (An extension is for more layers.)
    (!bits.bit()? && ends(bits)).then_some(layers)
}

/// The profile and the level of a stream with so many `layers`, each of which
/// may have its own.
fn profiles(bits: &mut Bits, layers: u64) -> Option<(u64, i64)> {
    let whole = (profile(bits)?, bits.bits(8)? as i64);
    let mut said = Vec::new();
    for _ in 1..layers {
        said.push((bits.bit()?, bits.bit()?));
    }
    if layers > 1 {
        bits.skip(2 * (9 - layers as usize))?;
    }
    for (its_profile, its_level) in said {
        if its_profile {
            profile(bits)?;
        }
        if its_level {
            bits.skip(8)?;
        }
    }
    Some(whole)
}

/// A profile and its constraints.
fn profile(bits: &mut Bits) -> Option<u64> {
    if bits.bits(2)? != 0 {
        return None;
    }
    bits.skip(1)?;
    let mut profile = bits.bits(5)?;
    for other in 0..32 {
        if bits.bit()? && profile == 0 && other > 0 {
            profile = other;
        }
    }
    bits.skip(48)?;
    Some(profile)
}

impl Sequence {
    fn read(body: &[u8], most_layers: u64) -> Option<Self> {
        let mut bits = Bits::new(body);
        bits.skip(4)?;
        let layers = bits.bits(3)? + 1;
        if layers > most_layers {
            return None;
        }
        bits.skip(1)?;
        let (profile_number, level) = profiles(&mut bits, layers)?;
        let id = bits.ue_to(15)?;
        let chroma = bits.ue_to(3)?;
        if chroma == 3 && bits.bit()? {
            return None;
        }
        let (width, height) = (bits.ue_to(16_384)?, bits.ue_to(16_384)?);
        let (mut shown_width, mut shown_height) = (width, height);
        if bits.bit()? {
            let (step_across, step_down) = match chroma {
                1 => (2, 2),
                2 => (2, 1),
                _ => (1, 1),
            };
            let (left, right) = (bits.ue_to(16_384)? * step_across, bits.ue_to(16_384)? * step_across);
            let (top, bottom) = (bits.ue_to(16_384)? * step_down, bits.ue_to(16_384)? * step_down);
            shown_width = width.checked_sub(left + right).filter(|w| *w > 0)?;
            shown_height = height.checked_sub(top + bottom).filter(|h| *h > 0)?;
        }
        let depth = bits.ue_to(4)? + 8;
        if bits.ue()? + 8 != depth {
            return None;
        }
        let order_bits = bits.ue_to(12)? + 4;
        let mut reorder = 0;
        let all = bits.bit()?;
        for _ in if all { 0 } else { layers - 1 }..layers {
            let most = bits.ue_to(15)?;
            reorder = bits.ue_to(most)?;
            bits.ue()?;
        }
        let smallest_block = bits.ue_to(3)? + 3;
        let block = smallest_block + bits.ue_to(3)?;
        let smallest_transform = bits.ue_to(3)? + 2;
        let transform = smallest_transform + bits.ue_to(3)?;
        let deepest = block.checked_sub(smallest_transform)?;
        bits.ue_to(deepest)?;
        bits.ue_to(deepest)?;
        let whole_blocks = |size: u64| size > 0 && size.is_multiple_of(1 << smallest_block);
        if !(4..=6).contains(&block)
            || smallest_transform >= smallest_block
            || transform > block.min(5)
            || !whole_blocks(width)
            || !whole_blocks(height)
        {
            return None;
        }
        if bits.bit()? && bits.bit()? {
            scaling_lists(&mut bits)?;
        }
        bits.skip(2)?;
        if bits.bit()? {
            if bits.bits(4)? + 1 > depth || bits.bits(4)? + 1 > depth {
                return None;
            }
            bits.ue_to(2)?;
            bits.ue_to(2)?;
            bits.skip(1)?;
        }
        reference_sets(&mut bits)?;
        if bits.bit()? {
            for _ in 0..bits.ue_to(32)? {
                bits.skip(order_bits as usize + 1)?;
            }
        }
        bits.skip(2)?;
        let usability = if bits.bit()? { Self::usability(&mut bits, layers)? } else { Usability::NONE };
        if usability.colors.is_some_and(|c| matrix_name(c.matrix) == Some("gbr")) {
            return None;
        }
        // Extensions: that of the range's profiles is a few flags.
        if bits.bit()? {
            let extensions = bits.bits(8)?;
            if extensions & 0x7F != 0 {
                return None;
            }
            if extensions & 0x80 != 0 {
                bits.skip(9)?;
            }
        }
        if !ends(bits) {
            return None;
        }
        let pixels = match (depth, chroma) {
            (8, 1) if usability.full_range == Some(true) => "yuvj420p",
            (8, 1) => "yuv420p",
            (8, 2) => "yuv422p",
            (8, 3) => "yuv444p",
            (10, 1) => "yuv420p10le",
            (10, 2) => "yuv422p10le",
            (10, 3) => "yuv444p10le",
            (12, 1) => "yuv420p12le",
            (12, 2) => "yuv422p12le",
            (12, 3) => "yuv444p12le",
            _ => return None,
        };
        let profile = match profile_number {
            1 => "Main",
            2 => "Main 10",
            3 => "Main Still Picture",
            4 => "Rext",
            _ => return None,
        };
        Some(Sequence {
            id,
            profile: Some(profile),
            level,
            width: shown_width,
            height: shown_height,
            pixels,
            usability,
            reorder,
        })
    }

    fn usability(bits: &mut Bits, layers: u64) -> Option<Usability> {
        let usability = Usability::read(bits)?;
        bits.skip(3)?;
        // A window to show by default, which isn't cut to.
        if bits.bit()? {
            for _ in 0..4 {
                bits.ue_to(16_384)?;
            }
        }
        if bits.bit()? {
            // (FFmpeg guesses at streams that end here.)
            if bits.left() < 66 {
                return None;
            }
            bits.skip(64)?;
            if bits.bit()? {
                bits.ue()?;
            }
            if bits.bit()? {
                buffers(bits, layers)?;
            }
        }
        if bits.bit()? {
            if bits.left() < 8 {
                return None;
            }
            bits.skip(3)?;
            for _ in 0..5 {
                bits.ue()?;
            }
        }
        Some(usability)
    }
}

/// Reads past the decoder's buffer sizes.
fn buffers(bits: &mut Bits, layers: u64) -> Option<()> {
    let (units, pictures) = (bits.bit()?, bits.bit()?);
    let mut parts = false;
    if units || pictures {
        parts = bits.bit()?;
        if parts {
            bits.skip(19)?;
        }
        bits.skip(8)?;
        if parts {
            bits.skip(4)?;
        }
        bits.skip(15)?;
    }
    for _ in 0..layers {
        let mut fixed = bits.bit()?;
        if !fixed {
            fixed = bits.bit()?;
        }
        let mut low_delay = false;
        if fixed {
            bits.ue()?;
        } else {
            low_delay = bits.bit()?;
        }
        let count = if low_delay { 1 } else { bits.ue_to(31)? + 1 };
        for _ in 0..count * (u64::from(units) + u64::from(pictures)) {
            bits.ue()?;
            bits.ue()?;
            if parts {
                bits.ue()?;
                bits.ue()?;
            }
            bits.skip(1)?;
        }
    }
    Some(())
}

/// Reads past the weights of the transforms' coefficients.
fn scaling_lists(bits: &mut Bits) -> Option<()> {
    for size in 0..4u64 {
        for list in (0..6).step_by(if size == 3 { 3 } else { 1 }) {
            if !bits.bit()? {
                bits.ue_to(if size == 3 { list / 3 } else { list })?;
                continue;
            }
            if size > 1 {
                bits.se()?;
            }
            for _ in 0..64.min(1 << (4 + (size << 1))) {
                bits.se()?;
            }
        }
    }
    Some(())
}

/// Reads past the sets of pictures near one that it may refer to.
fn reference_sets(bits: &mut Bits) -> Option<()> {
    let count = bits.ue_to(64)?;
    // How many pictures the last set has.
    let mut pictures = 0;
    for set in 0..count {
        if set > 0 && bits.bit()? {
            bits.skip(1)?;
            bits.ue_to(32_767)?;
            let mut kept = 0;
            for _ in 0..=pictures {
                if bits.bit()? || bits.bit()? {
                    kept += 1;
                }
            }
            pictures = kept;
        } else {
            let (before, after) = (bits.ue_to(16)?, bits.ue_to(16)?);
            pictures = before + after;
            for _ in 0..pictures {
                bits.ue_to(32_767)?;
                bits.skip(1)?;
            }
        }
        if pictures > 16 {
            return None;
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fuzz::{self, Bytes};

    /// x265's parameter sets of HDR10 in 320x180 pixels, and its messages
    /// with the mastering display and how bright it gets.
    const PRIVATE: &[u8] = b"\x01\x02\x20\x00\x00\x00\x90\x00\x00\x00\x00\x00\x3c\xf0\x00\xfc\xfd\xfa\xfa\x00\x00\x0f\x04\
        \x20\x00\x01\x00\x18\x40\x01\x0c\x01\xff\xff\x02\x20\x00\x00\x03\x00\x90\x00\x00\x03\x00\x00\x03\x00\x3c\x95\x94\x09\
        \x21\x00\x01\x00\x2e\x42\x01\x01\x02\x20\x00\x00\x03\x00\x90\x00\x00\x03\x00\x00\x03\x00\x3c\xa0\x0a\x08\x0c\x1f\x3b\
        \x65\x95\x95\x29\x30\xbc\x05\xa8\x48\x80\x48\x20\x00\x00\x03\x00\x20\x00\x00\x03\x03\x01\
        \x22\x00\x01\x00\x06\x44\x01\xc0\x73\xc1\x89\
        \x27\x00\x02\x00\x09\x4e\x01\x90\x04\x03\xe8\x01\x90\x80\
        \x00\x1e\x4e\x01\x89\x18\x33\xc2\x86\xc4\x1d\x4c\x0b\xb8\x84\xd0\x3e\x80\x3d\x13\x40\x42\x00\x98\x96\x80\x00\x00\x03\x00\x32\x80";

    #[test]
    fn private_data_is_read() {
        let config = Config::read(PRIVATE).unwrap();
        let Sequence { profile, level, width, height, pixels, reorder, .. } = config.sequence;
        assert_eq!((profile, level, pixels, reorder), (Some("Main 10"), 60, "yuv420p10le", 2));
        assert_eq!((width, height, config.length_size), (320, 180, 4));
        let Messages { mastering, light, .. } = config.messages;
        assert_eq!((mastering, light), (Some(Some(10_000_000)), Some(1000)));
        assert_eq!(config.colors(), Colors { primaries: 9, transfer: 16, matrix: 9 });
        for length in 0..PRIVATE.len() {
            assert!(Config::read(&PRIVATE[..length]).is_none(), "{length} bytes");
        }
    }

    #[test]
    fn units_are_told_apart() {
        let config = Config::read(PRIVATE).unwrap();
        // A key picture, one that follows it, one before it that can't be
        // decoded from here on, and the sequence's own parameters.
        assert!(matches!(config.unit(b"\x28\x01\xAF\x00", false), Some(Unit::Picture { key: true, skipped: false })));
        assert!(matches!(config.unit(b"\x02\x01\xD0\x00", false), Some(Unit::Picture { key: false, .. })));
        assert!(matches!(config.unit(b"\x12\x01\xD0\x00", false), Some(Unit::Picture { skipped: true, .. })));
        assert!(matches!(config.unit(&PRIVATE[57..103], true), Some(Unit::Nothing)));
        assert!(config.unit(&PRIVATE[57..102], true).is_none() && config.unit(&PRIVATE[57..103], false).is_none());
        assert!(matches!(config.unit(b"\x7C\x01\x19", false), Some(Unit::DolbyVision)));
        assert!(config.unit(&[], true).is_none());
    }

    #[test]
    fn hostile_private_data_is_refused_or_read() {
        fuzz::check(
            "HEVC's private data",
            3000,
            |rng| Bytes(rng.mutate(PRIVATE)),
            |_| 1 << 20,
            |data| {
                if let Some(config) = Config::read(&data.0) {
                    let _ = (config.colors(), config.unit(&data.0, true));
                }
            },
        );
    }
}
