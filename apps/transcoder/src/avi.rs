// SPDX-License-Identifier: AGPL-3.0-only
//! Whether an AVI file's first picture is shown whatever comes after it, read
//! before a probe (`opening.rs`).

use std::io::{Read, Seek};

use crate::opening::{FIRST_PACKETS, Spot};

/// Most chunks passed over, and the largest picture read.
const MAX_CHUNKS: usize = 1_000;
const MAX_PICTURE: u64 = 4 << 20;

/// Whether the first packet of `file` is a picture of its only video, and none
/// of those a probe has decoded after it says anew how MPEG-4's are laid out,
/// which has FFmpeg start over; and whether it has sound too: FFmpeg then
/// reads on past the picture to learn what that is.
pub(crate) fn starts_with_a_picture(file: &mut (impl Read + Seek)) -> Option<()> {
    let mut file = Spot::new(file, 0);
    let mut head = [0; 88];
    file.fill(&mut head)?;
    let streams = u32::from_le_bytes([head[56], head[57], head[58], head[59]]);
    if &head[..4] != b"RIFF" || &head[8..16] != b"AVI LIST" || &head[20..28] != b"hdrlavih" || streams < 2 {
        return None;
    }
    // The chunks of the file, then of its `movi` list.
    file.go(12)?;
    let (mut pictures, mut video) = (0, [0; 4]);
    for _ in 0..MAX_CHUNKS {
        let mut chunk = [0; 8];
        file.fill(&mut chunk)?;
        let [a, b, c, d, size @ ..] = chunk;
        let (kind, size) = ([a, b, c, d], u64::from(u32::from_le_bytes(size)));
        let end = file.place() + size + size % 2;
        match &kind {
            b"LIST" => {
                let mut list = [0; 4];
                file.fill(&mut list)?;
                if &list == b"movi" {
                    continue;
                }
            }
            [b'0'..=b'9', b'0'..=b'9', b'd', b'b' | b'c'] => {
                if pictures == 0 {
                    video = kind;
                }
                // (An empty one repeats that before it.)
                if kind != video || size > MAX_PICTURE || (size == 0 && pictures == 0) {
                    return None;
                }
                pictures += usize::from(size > 0);
                let picture = file.next_bytes(size as usize)?;
                let anew = |four: &[u8]| matches!(four, [0, 0, 1, 0x20..=0x2F]);
                if pictures > 1 && picture.windows(4).any(anew) {
                    return None;
                }
                if pictures == FIRST_PACKETS {
                    return Some(());
                }
            }
            // Sound, which may not come first.
            [b'0'..=b'9', b'0'..=b'9', b'w', b'b'] if pictures > 0 => {}
            b"JUNK" | b"idx1" | [b'i', b'x', ..] if pictures > 0 || &kind == b"JUNK" => {}
            _ => return None,
        }
        file.go(end)?;
    }
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// An AVI file with two streams and these chunks.
    fn file(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut movi = b"movi".to_vec();
        for (kind, data) in chunks {
            movi.extend([&kind[..], &(data.len() as u32).to_le_bytes(), data, &[0][..data.len() % 2]].concat());
        }
        let mut header = [0; 56];
        header[24] = 2;
        let header = [b"hdrlavih", &56u32.to_le_bytes()[..], &header].concat();
        let list = |list: &[u8]| [b"LIST", &(list.len() as u32).to_le_bytes()[..], list].concat();
        [b"RIFF\0\0\0\0AVI ", &list(&header)[..], &list(&movi)].concat()
    }

    /// Fourteen pictures of MPEG-4, the first after how they are laid out.
    pub fn film() -> Vec<u8> {
        let mut chunks: Vec<(&[u8; 4], &[u8])> = vec![(b"00dc", &[0, 0, 1, 0x20, 1]), (b"01wb", &[1; 3])];
        chunks.extend([(b"00dc", &[0, 0, 1, 0xB6, 1][..]); 13]);
        file(&chunks)
    }

    #[test]
    fn a_picture_comes_first_and_says_how_they_are_laid_out() {
        let starts = |file: Vec<u8>| starts_with_a_picture(&mut std::io::Cursor::new(file)).is_some();
        let (first, next) = ((b"00dc", &[0, 0, 1, 0x20, 1][..]), (b"00dc", &[0, 0, 1, 0xB6, 1][..]));
        let with = |at: usize, chunk| {
            let mut chunks = vec![next; 13];
            chunks.insert(at, chunk);
            file(&chunks)
        };
        assert!(starts(film()) && starts(with(0, first)));
        assert!(starts(with(3, (b"00dc", &[]))) && starts(with(3, (b"ix00", &[1; 8]))));
        assert!(!starts(with(0, (b"01wb", &[1]))), "sound first");
        assert!(!starts(with(0, (b"00dc", &[]))), "nothing first");
        assert!(!starts(with(3, first)), "another layout later");
        assert!(!starts(with(3, (b"02dc", &[1]))), "another video");
        assert!(!starts(file(&[first, next])), "few pictures");
        let mut alone = film();
        alone[56] = 1;
        assert!(!starts(alone), "no sound");
    }
}
