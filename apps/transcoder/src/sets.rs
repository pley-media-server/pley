// SPDX-License-Identifier: AGPL-3.0-only
//! Whether FFmpeg gives a frame for a video's first keyframe (`opening.rs`),
//! from what H.264's and HEVC's parameter sets and the keyframe's own header
//! say (Rec. ITU-T H.264 and H.265, section 7.3).
//!
//! FFmpeg conceals what is wrong in a picture, and gives a frame all the
//! same, once it has started one: it has when the parameter sets and the
//! header of the picture's first slice read right. So those are read here in
//! full, a value out of FFmpeg's or the standard's bounds refused, and a
//! parameter set must end where its last value says: one that doesn't was
//! damaged, or has more than is known here. What is rare (fields of their
//! own, other chroma than 4:2:0, extensions) is refused too: ffprobe decodes
//! those.

use crate::dovi::{BitReader, unescape};

/// Most parameter sets kept of a track.
const MAX_SETS: usize = 64;
/// The largest picture read of, a side.
const MAX_SIDE: u64 = 16_384;

/// Reads fields within bounds: `None` past the end and for a value out of
/// them.
struct Bits<'a> {
    bits: BitReader<'a>,
    /// How many there are before the last that is set, which ends a parameter
    /// set or a slice.
    len: usize,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        let used = data.iter().rposition(|byte| *byte != 0).map_or(0, |last| last + 1);
        let end = data[..used].last().map_or(0, |byte| byte.trailing_zeros() as usize + 1);
        Self { bits: BitReader::new(data), len: used * 8 - end }
    }

    fn take(&mut self, count: u32) -> Option<u64> {
        self.bits.bits(count).ok()
    }

    fn flag(&mut self) -> Option<bool> {
        Some(self.take(1)? == 1)
    }

    /// An unsigned Exp-Golomb value up to `most`.
    fn up_to(&mut self, most: u64) -> Option<u64> {
        self.bits.ue().ok().filter(|value| *value <= most)
    }

    /// A signed one, at most that far from zero.
    fn within(&mut self, most: i64) -> Option<i64> {
        let value = self.bits.ue().ok()? as i64;
        let value = if value % 2 == 1 { value / 2 + 1 } else { -(value / 2) };
        (value.abs() <= most).then_some(value)
    }

    /// Whether only the bit that ends a parameter set is left.
    fn ended(&self) -> Option<()> {
        (self.bits.position() == self.len).then_some(())
    }

    /// Whether a picture's header that ends here, or at the next whole byte,
    /// is all in its slice, which has more.
    fn inside(&self) -> Option<()> {
        (self.bits.position().next_multiple_of(8) <= self.len).then_some(())
    }

    /// Passes the scaling of a transform's `count` coefficients.
    fn scaling(&mut self, count: usize) -> Option<()> {
        let (mut last, mut next) = (8, 8);
        for _ in 0..count {
            if next != 0 {
                next = (last + self.within(128).filter(|step| *step < 128)?) & 0xFF;
            }
            last = if next == 0 { last } else { next };
        }
        Some(())
    }

    /// Passes what both codecs say of how a picture is shown.
    fn shown(&mut self) -> Option<()> {
        // Pixels' shape, 255 being one of its own.
        if self.flag()? && self.take(8)? == 255 {
            self.take(32)?;
        }
        // Overscan, then the video's format and colors.
        if self.flag()? {
            self.take(1)?;
        }
        if self.flag()? {
            self.take(4)?;
            if self.flag()? {
                self.take(24)?;
            }
        }
        // Where chroma's samples are.
        if self.flag()? {
            self.up_to(5)?;
            self.up_to(5)?;
        }
        Some(())
    }
}

/// The parameter sets read of a track.
#[derive(Default)]
pub(crate) struct Sets {
    /// Each as it is in the file, as FFmpeg takes the same one again for
    /// nothing new.
    known: Vec<Vec<u8>>,
    sequences264: Vec<(u64, Sequence264)>,
    pictures264: Vec<(u64, Picture264)>,
    /// HEVC's video parameter sets, each with its layers in time.
    videos: Vec<(u64, u64)>,
    sequences265: Vec<(u64, Sequence265)>,
    pictures265: Vec<(u64, Picture265)>,
}

/// What a sequence's parameter set says that a picture's start depends on.
#[derive(Clone, Copy)]
struct Sequence264 {
    ten_bits: bool,
    frame_number: u32,
    /// How pictures are ordered: the bits that say so (0), or differences,
    /// unless there are none (1).
    order: Option<u32>,
    differences: bool,
    only_frames: bool,
}

#[derive(Clone, Copy)]
struct Picture264 {
    sequence: Sequence264,
    order_said: bool,
    quality: i64,
    deblocking_said: bool,
    redundant: bool,
}

#[derive(Clone)]
struct Sequence265 {
    ten_bits: bool,
    order: u32,
    /// How many pictures each of its sets of references has.
    references: Vec<usize>,
    long_term: bool,
    motion_from_others: bool,
    offsets: bool,
    /// Its size in the largest blocks, and how far those can be split.
    columns: u64,
    rows: u64,
    splits: u64,
    largest: u64,
}

#[derive(Clone)]
struct Picture265 {
    sequence: Sequence265,
    output_said: bool,
    extra: u32,
    quality: i64,
    chroma_said: bool,
    /// Whether slices may say how they are deblocked.
    deblocking: bool,
    deblocked: bool,
    across_slices: bool,
    entries: bool,
    extended: bool,
}

/// The data of a NAL unit, or of its start, after a header that long; `None`
/// where FFmpeg would take it to end early, which one that isn't damaged never
/// makes it do.
pub(crate) fn data_of(nal: &[u8], header: usize) -> Option<Vec<u8>> {
    let used = nal.iter().rposition(|byte| *byte != 0)? + 1;
    let ends = nal[..used].windows(3).any(|three| matches!(three, [0, 0, 0..=2]));
    (!ends).then(|| nal.get(header..used).map(unescape))?
}

/// Finds the set with that number.
fn numbered<T: Clone>(sets: &[(u64, T)], number: u64) -> Option<T> {
    sets.iter().find(|(n, _)| *n == number).map(|(_, set)| set.clone())
}

/// Adds a set; one with its number may not be there.
fn add<T: Clone>(sets: &mut Vec<(u64, T)>, number: u64, set: T) -> Option<()> {
    if numbered(sets, number).is_some() {
        return None;
    }
    sets.push((number, set));
    Some(())
}

impl Sets {
    /// Whether `nal` is a parameter set already taken. Else it is a new one,
    /// which is remembered.
    fn again(&mut self, nal: &[u8]) -> Option<bool> {
        if self.known.iter().any(|known| known == nal) {
            return Some(true);
        }
        if self.known.len() == MAX_SETS {
            return None;
        }
        self.known.push(nal.to_vec());
        Some(false)
    }

    /// Whether `nal`, a parameter set, was there before.
    pub(crate) fn has(&self, nal: &[u8]) -> bool {
        self.known.iter().any(|known| known == nal)
    }

    /// Takes one of H.264's parameter sets; `None` where FFmpeg may refuse
    /// it, or reads it otherwise.
    pub(crate) fn take264(&mut self, nal: &[u8]) -> Option<()> {
        if self.again(nal)? {
            return Some(());
        }
        let data = data_of(nal, 1)?;
        let mut bits = Bits::new(&data);
        match nal.first()? & 0x1F {
            7 => {
                let (number, sequence) = sequence264(&mut bits)?;
                add(&mut self.sequences264, number, sequence)
            }
            8 => {
                let number = bits.up_to(255)?;
                let sequence = numbered(&self.sequences264, bits.up_to(31)?)?;
                let picture = picture264(&mut bits, sequence)?;
                add(&mut self.pictures264, number, picture)
            }
            _ => None,
        }
    }

    /// Whether FFmpeg starts a picture with `nal`, the start of an IDR's
    /// first slice, and if so whether it has ten bits; `None` where it may
    /// not.
    pub(crate) fn starts264(&self, nal: &[u8]) -> Option<bool> {
        // One that others refer to, as all do.
        if nal.first()? & 0x60 == 0 {
            return None;
        }
        let data = data_of(nal, 1)?;
        let mut bits = Bits::new(&data);
        // The picture's first block, in a slice without others' (2 or 7).
        if bits.up_to(0)? != 0 || !matches!(bits.up_to(9)?, 2 | 7) {
            return None;
        }
        // A later picture of another sequence would have FFmpeg start over.
        let picture = numbered(&self.pictures264, bits.up_to(255)?).filter(|_| self.sequences264.len() == 1)?;
        let sequence = &picture.sequence;
        if bits.take(sequence.frame_number)? != 0 {
            return None;
        }
        // A field of its own waits for the other.
        if !sequence.only_frames && bits.flag()? {
            return None;
        }
        bits.up_to(65_535)?;
        if let Some(order) = sequence.order {
            bits.take(order)?;
        }
        let said = match sequence.order {
            Some(_) => usize::from(picture.order_said),
            None if sequence.differences => 1 + usize::from(picture.order_said),
            None => 0,
        };
        for _ in 0..said {
            bits.within(32_767)?;
        }
        if picture.redundant {
            bits.up_to(0)?;
        }
        // Whether those before are shown, and whether it's kept for long.
        bits.take(2)?;
        let most = if sequence.ten_bits { 63 } else { 51 };
        if !(0..=most).contains(&(picture.quality + bits.within(127)?)) {
            return None;
        }
        if picture.deblocking_said && bits.up_to(2)? != 1 {
            bits.within(6)?;
            bits.within(6)?;
        }
        bits.inside()?;
        Some(sequence.ten_bits)
    }

    /// Whether `nal`, in the same packet after the picture's first slice,
    /// goes on with it.
    pub(crate) fn goes_on264(nal: &[u8]) -> Option<()> {
        let data = data_of(nal, 1)?;
        (Bits::new(&data).up_to(u64::from(u32::MAX))? != 0).then_some(())
    }

    /// Takes one of HEVC's parameter sets, as [`Self::take264`].
    pub(crate) fn take265(&mut self, nal: &[u8]) -> Option<()> {
        if self.again(nal)? {
            return Some(());
        }
        let data = data_of(nal, 2)?;
        let mut bits = Bits::new(&data);
        match nal.first()? >> 1 & 0x3F {
            32 => {
                let (number, layers) = video265(&mut bits)?;
                add(&mut self.videos, number, layers)
            }
            33 => {
                let most = numbered(&self.videos, bits.take(4)?)?;
                let (number, sequence) = sequence265(&mut bits, most)?;
                add(&mut self.sequences265, number, sequence)
            }
            34 => {
                let number = bits.up_to(63)?;
                let sequence = numbered(&self.sequences265, bits.up_to(15)?)?;
                let picture = picture265(&mut bits, sequence)?;
                add(&mut self.pictures265, number, picture)
            }
            _ => None,
        }
    }

    /// Whether FFmpeg starts a picture with `nal`, the start of the first
    /// slice of a picture others don't have to come before, as
    /// [`Self::starts264`].
    pub(crate) fn starts265(&self, nal: &[u8]) -> Option<bool> {
        let data = data_of(nal, 2)?;
        let mut bits = Bits::new(&data);
        let (first, _) = (bits.flag()?, bits.flag()?);
        let picture = numbered(&self.pictures265, bits.up_to(63)?).filter(|_| first && self.sequences265.len() == 1)?;
        let sequence = &picture.sequence;
        bits.take(picture.extra)?;
        // A slice without others'; one that is shown.
        if bits.up_to(2)? != 2 || (picture.output_said && !bits.flag()?) {
            return None;
        }
        // IDRs (19 and 20) start over; others say where they are, and what
        // they would refer to.
        if !matches!(nal[0] >> 1 & 0x3F, 19 | 20) {
            bits.take(sequence.order)?;
            let sets = &sequence.references;
            if !bits.flag()? {
                references(&mut bits, sets, true)?;
            } else if sets.is_empty() || bits.take(bits_for(sets.len() as u64))? >= sets.len() as u64 {
                return None;
            }
            if sequence.long_term {
                return None;
            }
            if sequence.motion_from_others {
                bits.take(1)?;
            }
        }
        let offsets = if sequence.offsets { bits.take(2)? != 0 } else { false };
        let quality = picture.quality + bits.within(127)?;
        if !(if sequence.ten_bits { -12 } else { 0 }..=51).contains(&quality) {
            return None;
        }
        if picture.chroma_said {
            bits.within(12)?;
            bits.within(12)?;
        }
        let mut deblocked = picture.deblocked;
        if picture.deblocking && bits.flag()? {
            deblocked = !bits.flag()?;
            if deblocked {
                bits.within(6)?;
                bits.within(6)?;
            }
        }
        if picture.across_slices && (offsets || deblocked) {
            bits.take(1)?;
        }
        if picture.entries {
            // Each row or tile but the first starts somewhere.
            let count = bits.up_to(sequence.columns * sequence.rows)?;
            if count > 0 {
                let size = bits.up_to(31)? as u32 + 1;
                for _ in 0..count {
                    bits.take(size)?;
                }
            }
        }
        if picture.extended {
            for _ in 0..bits.up_to(256)? {
                bits.take(8)?;
            }
        }
        // A bit that is set ends it.
        bits.flag()?.then_some(())?;
        bits.inside()?;
        Some(sequence.ten_bits)
    }
}

/// How many bits say one of `count` things.
fn bits_for(count: u64) -> u32 {
    count.next_power_of_two().trailing_zeros()
}

fn sequence264(bits: &mut Bits) -> Option<(u64, Sequence264)> {
    let profile = bits.take(8)?;
    bits.take(16)?;
    let number = bits.up_to(31)?;
    let mut ten_bits = false;
    match profile {
        66 | 77 | 88 => {}
        100 | 110 => {
            if bits.up_to(3)? != 1 {
                return None;
            }
            let depths = (bits.up_to(6)?, bits.up_to(6)?);
            ten_bits = match depths {
                (0, 0) => false,
                (2, 2) => true,
                _ => return None,
            };
            // Without a transform, lossless.
            bits.take(1)?;
            if bits.flag()? {
                for list in 0..8 {
                    if bits.flag()? {
                        bits.scaling(if list < 6 { 16 } else { 64 })?;
                    }
                }
            }
        }
        _ => return None,
    }
    let frame_number = bits.up_to(12)? as u32 + 4;
    let (mut order, mut differences) = (None, false);
    match bits.up_to(2)? {
        0 => order = Some(bits.up_to(12)? as u32 + 4),
        1 => {
            differences = !bits.flag()?;
            bits.within(i64::from(i32::MAX))?;
            bits.within(i64::from(i32::MAX))?;
            for _ in 0..bits.up_to(254)? {
                bits.within(i64::from(i32::MAX))?;
            }
        }
        _ => {}
    }
    bits.up_to(16)?;
    bits.take(1)?;
    let (width, height) = ((bits.up_to(MAX_SIDE / 16 - 1)? + 1) * 16, (bits.up_to(MAX_SIDE / 16 - 1)? + 1) * 16);
    let only_frames = bits.flag()?;
    let field = if only_frames {
        1
    } else {
        bits.take(1)?;
        2
    };
    bits.take(1)?;
    if bits.flag()? {
        let sides = [bits.up_to(MAX_SIDE)?, bits.up_to(MAX_SIDE)?, bits.up_to(MAX_SIDE)?, bits.up_to(MAX_SIDE)?];
        if (sides[0] + sides[1]) * 2 >= width || (sides[2] + sides[3]) * 2 * field >= height * field {
            return None;
        }
    }
    if bits.flag()? {
        bits.shown()?;
        // How long frames last; then how they are sent, twice.
        if bits.flag()? {
            bits.take(32)?;
            bits.take(33)?;
        }
        let mut sent = false;
        for _ in 0..2 {
            if bits.flag()? {
                sent = true;
                let count = bits.up_to(31)? + 1;
                bits.take(8)?;
                for _ in 0..count {
                    bits.up_to(u64::from(u32::MAX) - 1)?;
                    bits.up_to(u64::from(u32::MAX) - 1)?;
                    bits.take(1)?;
                }
                bits.take(20)?;
            }
        }
        if sent {
            bits.take(1)?;
        }
        bits.take(1)?;
        // How far pictures refer, and how many wait to be shown.
        if bits.flag()? {
            bits.take(1)?;
            for _ in 0..6 {
                bits.up_to(16)?;
            }
        }
    }
    bits.ended()?;
    Some((number, Sequence264 { ten_bits, frame_number, order, differences, only_frames }))
}

fn picture264(bits: &mut Bits, sequence: Sequence264) -> Option<Picture264> {
    bits.take(1)?;
    let order_said = bits.flag()?;
    // Slices in groups, which FFmpeg doesn't decode.
    bits.up_to(0)?;
    bits.up_to(31)?;
    bits.up_to(31)?;
    bits.take(3)?;
    let depth = if sequence.ten_bits { 12 } else { 0 };
    let quality = 26 + depth + bits.within(26 + depth)?;
    bits.within(26 + depth)?;
    bits.within(12)?;
    let deblocking_said = bits.flag()?;
    bits.take(1)?;
    let redundant = bits.flag()?;
    if bits.ended().is_none() {
        // Of High: transforms of 8 by 8, and their scaling.
        let large = bits.flag()?;
        if bits.flag()? {
            for list in 0..if large { 8 } else { 6 } {
                if bits.flag()? {
                    bits.scaling(if list < 6 { 16 } else { 64 })?;
                }
            }
        }
        bits.within(12)?;
        bits.ended()?;
    }
    Some(Picture264 { sequence, order_said, quality, deblocking_said, redundant })
}

/// Passes HEVC's profile, tier and level, of the whole and of `layers` more;
/// the profile.
fn profile265(bits: &mut Bits, layers: u64) -> Option<u64> {
    let profile = bits.take(8)? & 0x1F;
    bits.take(40)?;
    bits.take(40)?;
    bits.take(8)?;
    if layers > 0 {
        let said = bits.take(16)?;
        for layer in 0..layers {
            let said = said >> (14 - 2 * layer);
            if said & 2 != 0 {
                bits.take(44)?;
                bits.take(44)?;
            }
            if said & 1 != 0 {
                bits.take(8)?;
            }
        }
    }
    Some(profile)
}

/// Passes how many pictures wait for how many, of each of the layers.
fn waiting265(bits: &mut Bits, layers: u64) -> Option<()> {
    let each = bits.flag()?;
    for _ in 0..if each { layers + 1 } else { 1 } {
        let most = bits.up_to(15)?;
        bits.up_to(most)?;
        bits.up_to(u64::from(u32::MAX) - 1)?;
    }
    Some(())
}

/// Passes how HEVC's pictures are sent.
fn sent265(bits: &mut Bits, layers: u64) -> Option<()> {
    let (units, slices) = (bits.flag()?, bits.flag()?);
    let mut parts = false;
    if units || slices {
        parts = bits.flag()?;
        if parts {
            bits.take(19)?;
        }
        bits.take(8)?;
        if parts {
            bits.take(4)?;
        }
        bits.take(15)?;
    }
    for _ in 0..=layers {
        let fixed = bits.flag()? || bits.flag()?;
        let soon = if fixed {
            bits.up_to(2_047)?;
            false
        } else {
            bits.flag()?
        };
        let count = if soon { 1 } else { bits.up_to(31)? + 1 };
        for _ in 0..count * (u64::from(units) + u64::from(slices)) {
            for _ in 0..if parts { 4 } else { 2 } {
                bits.up_to(u64::from(u32::MAX) - 1)?;
            }
            bits.take(1)?;
        }
    }
    Some(())
}

fn video265(bits: &mut Bits) -> Option<(u64, u64)> {
    let number = bits.take(4)?;
    // Its base layer is here, and the only one.
    if bits.take(2)? != 3 || bits.take(6)? != 0 {
        return None;
    }
    let layers = bits.take(3)?;
    bits.take(1)?;
    if layers > 6 || bits.take(16)? != 0xFFFF {
        return None;
    }
    profile265(bits, layers)?;
    waiting265(bits, layers)?;
    bits.take(6)?;
    bits.up_to(0)?;
    if bits.flag()? {
        bits.take(64)?;
        if bits.flag()? {
            bits.up_to(u64::from(u32::MAX) - 1)?;
        }
        if bits.up_to(1)? == 1 {
            bits.up_to(0)?;
            sent265(bits, layers)?;
        }
    }
    // No extension.
    if bits.flag()? {
        return None;
    }
    bits.ended()?;
    Some((number, layers))
}

/// Passes the scaling of HEVC's transforms, of 4, 8, 16 and 32 a side.
fn scaling265(bits: &mut Bits) -> Option<()> {
    for size in 0..4 {
        for list in 0..if size == 3 { 2 } else { 6 } {
            if !bits.flag()? {
                bits.up_to(list)?;
                continue;
            }
            if size > 1 {
                bits.within(247).filter(|first| *first >= -7)?;
            }
            for _ in 0..if size == 0 { 16 } else { 64 } {
                bits.within(128)?;
            }
        }
    }
    Some(())
}

/// Passes a set of references after those in `before`, a picture's own
/// (`own`) or the sequence's next; how many it has.
fn references(bits: &mut Bits, before: &[usize], own: bool) -> Option<usize> {
    if !before.is_empty() && bits.flag()? {
        let back = if own { bits.up_to(before.len() as u64 - 1)? as usize } else { 0 };
        bits.take(1)?;
        bits.up_to(32_767)?;
        let mut count = 0;
        for _ in 0..=before[before.len() - 1 - back] {
            count += usize::from(bits.flag()? || bits.flag()?);
        }
        return (count <= 16).then_some(count);
    }
    let count = (bits.up_to(15)? + bits.up_to(15)?) as usize;
    for _ in 0..count {
        bits.up_to(32_767)?;
        bits.take(1)?;
    }
    (count <= 16).then_some(count)
}

fn sequence265(bits: &mut Bits, most_layers: u64) -> Option<(u64, Sequence265)> {
    let layers = bits.take(3)?;
    if layers > most_layers {
        return None;
    }
    bits.take(1)?;
    // Main, and Main 10.
    if !matches!(profile265(bits, layers)?, 1 | 2) {
        return None;
    }
    let number = bits.up_to(15)?;
    if bits.up_to(3)? != 1 {
        return None;
    }
    let (width, height) = (bits.up_to(MAX_SIDE)?, bits.up_to(MAX_SIDE)?);
    if bits.flag()? {
        let sides = [bits.up_to(MAX_SIDE)?, bits.up_to(MAX_SIDE)?, bits.up_to(MAX_SIDE)?, bits.up_to(MAX_SIDE)?];
        if (sides[0] + sides[1]) * 2 >= width || (sides[2] + sides[3]) * 2 >= height {
            return None;
        }
    }
    let ten_bits = match (bits.up_to(8)?, bits.up_to(8)?) {
        (0, 0) => false,
        (2, 2) => true,
        _ => return None,
    };
    let order = bits.up_to(12)? as u32 + 4;
    waiting265(bits, layers)?;
    // The sizes of its blocks, as powers of two, and of their transforms.
    let (block, splits) = (bits.up_to(3)? + 3, bits.up_to(3)?);
    let (transform, more) = (bits.up_to(3)? + 2, bits.up_to(3)?);
    let largest = block + splits;
    if !(4..=6).contains(&largest)
        || transform >= block
        || transform + more > largest.min(5)
        || width == 0
        || height == 0
        || (width | height) % (1 << block) != 0
    {
        return None;
    }
    bits.up_to(largest - transform)?;
    bits.up_to(largest - transform)?;
    if bits.flag()? && bits.flag()? {
        scaling265(bits)?;
    }
    bits.take(1)?;
    let offsets = bits.flag()?;
    // Blocks as they are, not coded.
    if bits.flag()? {
        let depth = if ten_bits { 9 } else { 7 };
        if bits.take(4)? > depth || bits.take(4)? > depth {
            return None;
        }
        bits.up_to(2)?;
        bits.up_to(2)?;
        bits.take(1)?;
    }
    let mut sets = Vec::new();
    for _ in 0..bits.up_to(64)? {
        let count = references(bits, &sets, false)?;
        sets.push(count);
    }
    let long_term = bits.flag()?;
    if long_term {
        for _ in 0..bits.up_to(32)? {
            bits.take(order + 1)?;
        }
    }
    let motion_from_others = bits.flag()?;
    bits.take(1)?;
    if bits.flag()? {
        bits.shown()?;
        bits.take(3)?;
        // A window to show, which FFmpeg doesn't heed.
        if bits.flag()? {
            for _ in 0..4 {
                bits.up_to(MAX_SIDE)?;
            }
        }
        if bits.flag()? {
            bits.take(64)?;
            if bits.flag()? {
                bits.up_to(u64::from(u32::MAX) - 1)?;
            }
            if bits.flag()? {
                sent265(bits, layers)?;
            }
        }
        if bits.flag()? {
            bits.take(3)?;
            bits.up_to(4_095)?;
            for _ in 0..4 {
                bits.up_to(16)?;
            }
        }
    }
    // No extension.
    if bits.flag()? {
        return None;
    }
    bits.ended()?;
    let blocks = |side: u64| side.div_ceil(1 << largest);
    let (columns, rows) = (blocks(width), blocks(height));
    let sequence = Sequence265 {
        ten_bits,
        order,
        references: sets,
        long_term,
        motion_from_others,
        offsets,
        columns,
        rows,
        splits,
        largest,
    };
    Some((number, sequence))
}

fn picture265(bits: &mut Bits, sequence: Sequence265) -> Option<Picture265> {
    bits.take(1)?;
    let output_said = bits.flag()?;
    let extra = bits.take(3)? as u32;
    bits.take(2)?;
    bits.up_to(14)?;
    bits.up_to(14)?;
    let quality = 26 + bits.within(38)?;
    bits.take(2)?;
    if bits.flag()? {
        bits.up_to(sequence.splits)?;
    }
    bits.within(12)?;
    bits.within(12)?;
    let chroma_said = bits.flag()?;
    bits.take(3)?;
    let (tiles, in_rows) = (bits.flag()?, bits.flag()?);
    if tiles {
        let (columns, rows) = (bits.up_to(sequence.columns - 1)?, bits.up_to(sequence.rows - 1)?);
        if !bits.flag()? {
            for (count, all) in [(columns, sequence.columns), (rows, sequence.rows)] {
                let mut used = 0;
                for _ in 0..count {
                    used += bits.up_to(all)? + 1;
                }
                if used >= all {
                    return None;
                }
            }
        }
        bits.take(1)?;
    }
    let across_slices = bits.flag()?;
    let (mut deblocking, mut deblocked) = (false, true);
    if bits.flag()? {
        deblocking = bits.flag()?;
        deblocked = !bits.flag()?;
        if deblocked {
            bits.within(6)?;
            bits.within(6)?;
        }
    }
    if bits.flag()? {
        scaling265(bits)?;
    }
    bits.take(1)?;
    bits.up_to(sequence.largest - 2)?;
    let extended = bits.flag()?;
    // No extension.
    if bits.flag()? {
        return None;
    }
    bits.ended()?;
    let entries = tiles || in_rows;
    Some(Picture265 {
        sequence,
        output_said,
        extra,
        quality,
        chroma_said,
        deblocking,
        deblocked,
        across_slices,
        entries,
        extended,
    })
}
