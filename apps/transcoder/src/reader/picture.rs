// SPDX-License-Identifier: AGPL-3.0-only
//! Pictures in music files. The probe only says that there is one, but
//! FFmpeg reads on through the sound until it knows a picture's size and its
//! pixels, so what it makes of the sound can depend on them: only a picture
//! whose header says both for certain is taken.

use super::bits::Window;
use super::dict::until_zero;
use super::{Sure, Unsure, id3};

/// Most segments of a JPEG, or chunks of a PNG, before the picture itself.
const MOST_PARTS: usize = 2000;
const PNG: [u8; 8] = *b"\x89PNG\r\n\x1a\n";

/// The names of a picture's kind, and whether it is a JPEG or a PNG.
pub const KINDS: [(&str, Kind); 10] = [
    ("image/gif", Kind::Other),
    ("image/jpeg", Kind::Jpeg),
    ("image/jpg", Kind::Jpeg),
    ("image/jxl", Kind::Other),
    ("image/png", Kind::Png),
    ("image/tiff", Kind::Other),
    ("image/bmp", Kind::Other),
    ("image/webp", Kind::Other),
    ("JPG", Kind::Jpeg),
    ("PNG", Kind::Png),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Jpeg,
    Png,
    /// One that isn't read here.
    Other,
}

/// Where a picture is read from: the file, or bytes unpacked from it.
pub trait Bytes {
    /// The `n` bytes from `at` on.
    fn bytes(&mut self, at: u64, n: usize) -> Option<&[u8]>;
}

impl Bytes for Window {
    fn bytes(&mut self, at: u64, n: usize) -> Option<&[u8]> {
        Window::bytes(self, at, n)
    }
}

impl Bytes for &[u8] {
    fn bytes(&mut self, at: u64, n: usize) -> Option<&[u8]> {
        let at = usize::try_from(at).ok()?;
        self.get(at..at.checked_add(n)?)
    }
}

/// A picture as FLAC has it (and Vorbis comments, in Base64), in the `size`
/// bytes at `start`: whether FFmpeg takes it. Unsure of one it takes and
/// may not make out.
pub fn in_flac(data: &mut impl Bytes, start: u64, size: u64) -> Sure<bool> {
    let missing = Unsure("a picture that isn't there");
    let mut number = |at: u64| -> Sure<u64> {
        let bytes = data.bytes(start + at, 4).ok_or(missing)?;
        Ok(bytes.iter().fold(0, |n, byte| n << 8 | u64::from(*byte)))
    };
    if size < 34 {
        return Ok(false);
    }
    let named = number(4)?;
    if !(1..64).contains(&named) || named + 24 > size - 8 {
        return Ok(false);
    }
    let described = number(8 + named)?;
    let after = 8 + named + 4;
    if described > size - after - 20 {
        return Ok(false);
    }
    let length = number(after + described + 16)?;
    let (at, left) = (after + described + 20, size - after - described - 20);
    let name = until_zero(data.bytes(start + 8, named as usize).ok_or(missing)?);
    let Some((_, kind)) = KINDS.iter().find(|(known, _)| known.as_bytes() == name) else { return Ok(false) };
    if length == 0 || length > left {
        // (FFmpeg mends one whose block is too short for it.)
        return if length & 0xFF_FFFF == left && length > 0 {
            Err(Unsure("a picture that is cut short"))
        } else {
            Ok(false)
        };
    }
    if is_plain(data, start + at, length, *kind) { Ok(true) } else { Err(Unsure("a picture that isn't read")) }
}

/// A picture as ID3 has it, in the `size` bytes at `start`, after its tag's
/// name: whether FFmpeg takes it.
pub fn in_id3(data: &mut impl Bytes, start: u64, size: u64, version: u8) -> Sure<bool> {
    const MOST_HEAD: u64 = 4096;
    if size <= 4 || (version == 2 && size <= 6) {
        return Ok(false);
    }
    let head = data.bytes(start, size.min(MOST_HEAD) as usize).ok_or(Unsure("a picture that isn't there"))?;
    let left = &head[1..];
    // Its name ends with a zero, but for the three letters of ID3v2.2.
    let (name, left) = match version {
        2 => left.split_at(3),
        _ => match left.iter().position(|byte| *byte == 0) {
            Some(end) => (&left[..end], &left[end + 1..]),
            None if size > MOST_HEAD => return Err(Unsure("a picture with a long name")),
            None => return Ok(false),
        },
    };
    let Some((_, kind)) = KINDS.iter().find(|(known, _)| known.as_bytes().eq_ignore_ascii_case(name)) else {
        return Ok(false);
    };
    let Some((_, left)) = left.split_first() else { return Ok(false) };
    let Some((_, left)) = id3::text(left, head[0])? else { return Ok(false) };
    if left.is_empty() {
        return if size > MOST_HEAD { Err(Unsure("a picture with a long description")) } else { Ok(false) };
    }
    let before = (head.len() - left.len()) as u64;
    if is_plain(data, start + before, size - before, *kind) {
        Ok(true)
    } else {
        Err(Unsure("a picture that isn't read"))
    }
}

/// Whether the picture of this `kind` in the `size` bytes at `start` has a
/// size and pixels that FFmpeg knows from its header.
fn is_plain(data: &mut impl Bytes, start: u64, size: u64, kind: Kind) -> bool {
    if size >= 8 && data.bytes(start, 8) == Some(&PNG) {
        return is_plain_png(data, start, size).is_some();
    }
    kind == Kind::Jpeg && is_plain_jpeg(data, start, size).is_some()
}

/// Whether FFmpeg makes a picture of this size.
fn is_sized(width: u64, height: u64) -> bool {
    const MOST: u64 = i32::MAX as u64;
    (1..=MOST).contains(&width) && (1..=MOST).contains(&height) && (width + 128) * (height + 128) < MOST / 8
}

fn is_plain_png(data: &mut impl Bytes, start: u64, size: u64) -> Option<()> {
    let end = start.checked_add(size)?;
    let mut at = start + 8;
    let mut alpha = None;
    for part in 0..MOST_PARTS {
        let head = data.bytes(at, 8).filter(|_| at + 12 <= end)?;
        let length = u64::from(u32::from_be_bytes(head[..4].try_into().ok()?));
        let name: [u8; 4] = head[4..].try_into().ok()?;
        if at + 12 + length > end {
            return None;
        }
        match (&name, part) {
            (b"IHDR", 0) if length == 13 => {
                let header = data.bytes(at + 8, 13)?;
                let size = |at: usize| u64::from(u32::from_be_bytes([0, 1, 2, 3].map(|n| header[at + n])));
                let (depth, color) = (header[8], header[9]);
                // Gray, RGB, a palette, gray and RGB with transparency.
                let known = match color {
                    0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
                    2 | 4 | 6 => matches!(depth, 8 | 16),
                    3 => matches!(depth, 1 | 2 | 4 | 8),
                    _ => false,
                };
                if !known || header[10..12] != [0, 0] || header[12] > 1 || !is_sized(size(0), size(4)) {
                    return None;
                }
                alpha = Some(matches!(color, 4 | 6) || (color == 0 && depth == 1));
            }
            (b"IDAT", 1..) => return Some(()),
            // (Transparency that such pixels can't have.)
            (b"tRNS", 1..) if alpha == Some(true) => return None,
            (b"IHDR" | b"IDAT" | b"IEND", _) | (_, 0) => return None,
            _ => {}
        }
        at += 12 + length;
    }
    None
}

fn is_plain_jpeg(data: &mut impl Bytes, start: u64, size: u64) -> Option<()> {
    let end = start.checked_add(size)?;
    let mut at = start;
    if data.bytes(at, 2)? != [0xFF, 0xD8] {
        return None;
    }
    at += 2;
    for _ in 0..MOST_PARTS {
        let head = data.bytes(at, 4).filter(|_| at + 4 <= end)?;
        let (mark, kind, length) = (head[0], head[1], u64::from(u16::from_be_bytes([head[2], head[3]])));
        if mark != 0xFF || length < 2 || at + 2 + length > end {
            return None;
        }
        match kind {
            // Applications' own, and comments.
            0xE0..=0xEF | 0xFE => {}
            // Quantization, and how often the coding restarts.
            0xDB => {
                let mut tables = data.bytes(at + 4, length as usize - 2)?;
                while let Some((kind, rest)) = tables.split_first() {
                    let size = if kind >> 4 == 1 { 128 } else { 64 };
                    if kind >> 4 > 1 || kind & 15 > 3 {
                        return None;
                    }
                    tables = rest.get(size..)?;
                }
            }
            0xDD if length == 4 => {}
            // The codes, in which FFmpeg looks for the next mark here.
            0xC4 => {
                if data.bytes(at + 4, length as usize - 2)?.contains(&0xFF) {
                    return None;
                }
            }
            // The frame: baseline, extended or progressive.
            0xC0..=0xC2 => {
                let frame = data.bytes(at + 4, length as usize - 2)?;
                let (&[depth, h1, h2, w1, w2, count], parts) = frame.split_first_chunk::<6>()?;
                let (width, height) = (u64::from(w1) << 8 | u64::from(w2), u64::from(h1) << 8 | u64::from(h2));
                let blocks = width.div_ceil(8) * height.div_ceil(8);
                if depth != 8 || parts.len() != 3 * usize::from(count) || !is_sized(width, height) || blocks > 4 * size
                {
                    return None;
                }
                if parts.chunks(3).any(|part| part[2] > 3) {
                    return None;
                }
                // (Twice as many of every part is the same as one.)
                let mut wide: Vec<u8> = parts.chunks(3).map(|part| part[1] >> 4).collect();
                let mut high: Vec<u8> = parts.chunks(3).map(|part| part[1] & 15).collect();
                for sampled in [&mut wide, &mut high] {
                    if sampled.iter().all(|n| *n == 2) {
                        sampled.fill(1);
                    }
                }
                let sampled = (&wide[..], &high[..]);
                let known = matches!(sampled, ([1..=4], [1..=4]) | ([1 | 2, 1, 1], [1 | 2, 1, 1]));
                return known.then_some(());
            }
            _ => return None,
        }
        at += 2 + length;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg(frame: &[u8]) -> Vec<u8> {
        let mut data = b"\xFF\xD8\xFF\xE0\0\x07JFIF\0\xFF\xDB\0\x43\0".to_vec();
        data.extend([1; 64]);
        data.extend_from_slice(frame);
        data.extend([0; 4000]);
        data
    }

    const FRAME: &[u8] = b"\xFF\xC0\0\x11\x08\0\x64\0\xC8\x03\x01\x22\0\x02\x11\x01\x03\x11\x01";

    fn png(color: u8, depth: u8, chunks: &[&[u8; 4]]) -> Vec<u8> {
        let mut data = PNG.to_vec();
        data.extend(b"\0\0\0\x0DIHDR\0\0\0\x64\0\0\0\x64");
        data.extend([depth, color, 0, 0, 0, 1, 2, 3, 4]);
        for chunk in chunks {
            data.extend(2u32.to_be_bytes());
            data.extend(*chunk);
            data.extend([0; 6]);
        }
        data
    }

    fn block(mime: &str, picture: &[u8], length: u32) -> Vec<u8> {
        let mut data = 3u32.to_be_bytes().to_vec();
        data.extend((mime.len() as u32).to_be_bytes());
        data.extend(mime.as_bytes());
        data.extend(5u32.to_be_bytes());
        data.extend(b"Cover");
        data.extend([0; 16]);
        data.extend(length.to_be_bytes());
        data.extend(picture);
        data
    }

    fn taken(data: &[u8]) -> Sure<bool> {
        in_flac(&mut { data }, 0, data.len() as u64)
    }

    #[test]
    fn a_picture_with_a_header_that_says_it_all_is_taken() {
        let plain = |data: &[u8], kind| is_plain(&mut { data }, 0, data.len() as u64, kind);
        assert!(plain(&jpeg(FRAME), Kind::Jpeg));
        assert!(!plain(&jpeg(FRAME), Kind::Png), "FFmpeg goes by its name");
        assert!(plain(&png(2, 8, &[b"pHYs", b"IDAT"]), Kind::Jpeg), "but knows a PNG");
        assert!(plain(&png(2, 8, &[b"tRNS", b"IDAT"]), Kind::Png));
        assert!(!plain(&png(6, 8, &[b"tRNS", b"IDAT"]), Kind::Png));
        assert!(!plain(&png(2, 4, &[b"IDAT"]), Kind::Png) && !plain(&png(2, 8, &[b"IEND"]), Kind::Png));
        for (width, height) in [(0, 100), (1 << 31, 1), (u32::MAX - 127, u32::MAX - 127), (16_384, 16_384)] {
            let mut png = png(2, 8, &[b"IDAT"]);
            png[16..20].copy_from_slice(&width.to_be_bytes());
            png[20..24].copy_from_slice(&height.to_be_bytes());
            assert!(!plain(&png, Kind::Png), "{width}x{height}");
        }
        let sampled = |sampled: [u8; 3]| {
            let mut frame = FRAME.to_vec();
            for (at, sampled) in [11, 14, 17].into_iter().zip(sampled) {
                frame[at] = sampled;
            }
            plain(&jpeg(&frame), Kind::Jpeg)
        };
        assert!(sampled([0x11, 0x11, 0x11]) && sampled([0x22, 0x12, 0x12]) && sampled([0x22, 0x22, 0x22]));
        assert!(!sampled([0x11, 0x22, 0x11]) && !sampled([0x21, 0x21, 0x11]) && !sampled([0x20, 0x10, 0x10]));
        for (at, byte) in [(4, 12), (11, 0x44), (12, 4), (9, 4), (1, 0xC3)] {
            let mut frame = FRAME.to_vec();
            frame[at] = byte;
            assert!(!plain(&jpeg(&frame), Kind::Jpeg), "{at}");
        }
        for end in 0..90 {
            assert!(!plain(&jpeg(FRAME)[..end], Kind::Jpeg), "{end}");
        }
    }

    #[test]
    fn a_flac_picture_is_taken_or_left_as_ffmpeg_does() {
        let picture = jpeg(FRAME);
        let length = picture.len() as u32;
        assert_eq!(taken(&block("image/jpeg", &picture, length)), Ok(true));
        assert_eq!(taken(&block("IMAGE/JPEG", &picture, length)), Ok(false), "a name it doesn't know");
        assert_eq!(taken(&block("image/jpeg", &picture, 0)), Ok(false));
        assert_eq!(taken(&block("image/jpeg", &picture, length + 1)), Ok(false));
        assert!(taken(&block("image/jpeg", &picture, length + (1 << 24))).is_err(), "one it mends");
        assert!(taken(&block("image/webp", &picture, length)).is_err());
        let whole = block("image/jpeg", &picture, length);
        for end in 0..80 {
            assert_eq!(taken(&whole[..end]), Ok(false), "{end}");
        }
    }

    #[test]
    fn an_id3_picture_is_taken_or_left_as_ffmpeg_does() {
        let taken = |start: &[u8], picture: &[u8], version| {
            let data = [start, picture].concat();
            in_id3(&mut &data[..], 0, data.len() as u64, version)
        };
        let picture = jpeg(FRAME);
        assert_eq!(taken(b"\0IMAGE/jpg\0\x03\0", &picture, 3), Ok(true));
        assert_eq!(taken(b"\x01image/jpeg\0\x03\xFF\xFEa\0\0\0", &picture, 4), Ok(true));
        assert_eq!(taken(b"\x01image/jpeg\0\x03a\0\0\0", &picture, 4), Ok(false), "no mark of its byte order");
        assert_eq!(taken(b"\0JPG\x03\0", &picture, 2), Ok(true));
        assert_eq!(taken(b"\0image/heic\0\x03\0", &picture, 3), Ok(false));
        assert_eq!(taken(b"\0image/jpeg\0\x03\0", b"", 3), Ok(false));
        assert!(taken(b"\0image/jpeg\0\x03", &[b'a'; 5000], 3).is_err());
        assert!(taken(b"\0image/gif\0\x03\0", &picture, 3).is_err());
    }
}
