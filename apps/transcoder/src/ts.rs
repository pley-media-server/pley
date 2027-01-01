// SPDX-License-Identifier: AGPL-3.0-only
//! The first pictures of MPEG-TS (`.ts`, and `.m2ts` and `.mts` with four
//! bytes more a packet) and FLV, read before a probe (`opening.rs`): only
//! those of an ordinary file, whose every picture comes in a packet of its
//! own, as FFmpeg shows them too.

use std::io::Read;

use crate::opening::{FIRST_PACKETS, FirstPackets};

/// Most read of a file for them: half a second of the largest.
const MAX_READ: usize = 8 << 20;
const PACKET: usize = 188;

/// How many bytes come before each packet of MPEG-TS in a file that starts
/// with `head`; `None` in another.
pub(crate) fn sniff(head: &[u8]) -> Option<usize> {
    [0, 4].into_iter().find(|before| (0..2).all(|n| head.get(before + n * (before + PACKET)) == Some(&0x47)))
}

/// The stream of a program that is its video.
struct Video {
    pid: u16,
    codec: &'static str,
}

/// The first pictures of the only video of `file`, of MPEG-TS with `before`
/// bytes before each packet: its codec, and each picture with the start codes
/// between its NAL units.
pub(crate) fn pictures(file: &mut impl Read, before: usize) -> Option<(&'static str, Vec<Vec<u8>>)> {
    let mut packet = [0; 4 + PACKET];
    let packet = &mut packet[..before + PACKET];
    let (mut tables, mut table, mut video) = (None, None, None::<Video>);
    // The PES packets of the video, the last still going on, and the last
    // packet's count.
    let mut pictures: Vec<Vec<u8>> = Vec::new();
    let mut counted = None;
    // How long it says it is, unless it doesn't.
    let mut said = None;
    for _ in 0..MAX_READ / PACKET {
        file.read_exact(packet).ok()?;
        let packet = &packet[before..];
        let &[0x47, high, low, flags, ..] = packet else { return None };
        let (starts, pid) = (high & 0x40 != 0, u16::from(high & 0x1F) << 8 | u16::from(low));
        // Damaged, or scrambled.
        if high & 0x80 != 0 || flags & 0xC0 != 0 {
            return None;
        }
        let payload = match flags >> 4 & 3 {
            1 => &packet[4..],
            3 => packet.get(5 + usize::from(packet[4])..)?,
            _ => continue,
        };
        if pid == 0 {
            let section = section(payload, starts, 0)?;
            // One program, after the 5 bytes of every table: its number, and
            // where its own table is.
            let &[_, _, _, _, _, 0, number, high, low] = section else { return None };
            let at = (number != 0).then_some(u16::from(high & 0x1F) << 8 | u16::from(low))?;
            if *tables.get_or_insert(at) != at {
                return None;
            }
        } else if Some(pid) == tables {
            let section = section(payload, starts, 2)?;
            let known = table.get_or_insert_with(|| section.to_vec());
            if *known != section {
                return None;
            }
            video = Some(only_video(section)?);
        } else if let Some(Video { pid: of, codec }) = video
            && pid == of
        {
            let count = flags & 0xF;
            if counted.replace(count).is_some_and(|last| (last + 1) & 0xF != count) {
                return None;
            }
            if starts {
                if said.is_some_and(|said| pictures.last().is_some_and(|picture| picture.len() != said)) {
                    return None;
                }
                if pictures.len() == FIRST_PACKETS {
                    return Some((codec, pictures));
                }
                let (size, start) = elementary(payload)?;
                said = size;
                pictures.push(start.to_vec());
            } else if let Some(picture) = pictures.last_mut() {
                picture.extend(payload);
            }
        } else if video.is_none() && pid >= 0x20 {
            // FFmpeg, which reads the tables first, may show it.
            return None;
        }
    }
    None
}

/// The table of that kind in the one packet it takes, without its header's
/// first bytes and its checksum.
fn section(payload: &[u8], starts: bool, kind: u8) -> Option<&[u8]> {
    let (&skip, payload) = payload.split_first().filter(|_| starts)?;
    let section = payload.get(usize::from(skip)..)?;
    let size = usize::from(section.get(1)? & 0xF) << 8 | usize::from(*section.get(2)?);
    let section = section.get(..3 + size).filter(|section| section[0] == kind && crc32(section) == 0)?;
    // The one in force, and the only part.
    let whole = section.get(5)? & 1 == 1 && section.get(6..8)? == [0, 0];
    section.get(3..section.len() - 4).filter(|_| whole)
}

/// The checksum of MPEG-TS's tables, 0 over a whole one.
fn crc32(data: &[u8]) -> u32 {
    data.iter().fold(u32::MAX, |crc, byte| {
        (0..8).fold(
            crc ^ u32::from(*byte) << 24,
            |crc, _| {
                if crc & 1 << 31 != 0 { crc << 1 ^ 0x04C1_1DB7 } else { crc << 1 }
            },
        )
    })
}

/// The video of a program's table, where it has one alone.
fn only_video(section: &[u8]) -> Option<Video> {
    let length = |at: usize| Some(usize::from(section.get(at)? & 0xF) << 8 | usize::from(*section.get(at + 1)?));
    let mut at = 9 + length(7)?;
    let mut video = None;
    while at < section.len() {
        let codec = match section[at] {
            0x1B => Some("h264"),
            0x24 => Some("hevc"),
            // Sounds and subtitles, and what only Blu-rays and the broadcasts
            // of America name so.
            0x03..=0x05 | 0x0F | 0x11 | 0x80..=0x87 | 0x90..=0x92 | 0xA1 | 0xA2 => None,
            // What only its descriptors name, as sounds and subtitles are in
            // Europe.
            0x06 if !section.get(at + 5..at + 5 + length(at + 3)?)?.windows(4).any(|name| name == b"HEVC") => None,
            _ => return None,
        };
        if let Some(codec) = codec {
            let pid = u16::from(section.get(at + 1)? & 0x1F) << 8 | u16::from(*section.get(at + 2)?);
            if video.replace(Video { pid, codec }).is_some() {
                return None;
            }
        }
        at += 5 + length(at + 3)?;
    }
    video.filter(|_| at == section.len())
}

/// How long the video in a PES packet is, where it says so, and its start
/// after the packet's own header.
fn elementary(payload: &[u8]) -> Option<(Option<usize>, &[u8])> {
    let &[0, 0, 1, 0xE0..=0xEF, high, low, flags, _, header, ..] = payload else { return None };
    let start = payload.get(9 + usize::from(header)..).filter(|_| flags & 0xF0 == 0x80)?;
    match usize::from(high) << 8 | usize::from(low) {
        0 => Some((None, start)),
        size => Some((Some(size.checked_sub(3 + usize::from(header))?), start)),
    }
}

/// Most tags of an FLV file passed over.
const MAX_TAGS: usize = 1_000;

/// Where the first pictures of an FLV file with H.264 are.
pub(crate) fn flv_packets(file: &mut (impl Read + std::io::Seek)) -> Option<FirstPackets> {
    let mut head = [0; 9];
    file.read_exact(&mut head).ok()?;
    let start = u32::from_be_bytes([head[5], head[6], head[7], head[8]]);
    if !head.starts_with(b"FLV\x01") || start != 9 {
        return None;
    }
    let (mut private, mut packets) = (None, Vec::new());
    let mut at = 13u64;
    for _ in 0..MAX_TAGS {
        file.seek(std::io::SeekFrom::Start(at)).ok()?;
        let mut tag = [0; 16];
        file.read_exact(&mut tag).ok()?;
        let size = u64::from(u32::from_be_bytes([0, tag[1], tag[2], tag[3]]));
        let (body, end) = (at + 11, at + 11 + size);
        if tag[0] == 9 {
            // A frame of H.264, and whether it is its configuration (0) or a
            // picture (1).
            match (tag[11], tag[12]) {
                (0x17, 0) if private.is_none() && (6..65_536).contains(&size) => {
                    let mut said = vec![0; size as usize - 5];
                    file.seek(std::io::SeekFrom::Start(body + 5)).ok()?;
                    file.read_exact(&mut said).ok()?;
                    private = Some(said);
                }
                (0x17 | 0x27 | 0x37, 1) if private.is_some() && size > 5 => packets.push(body + 5..end),
                _ => return None,
            }
        } else if !matches!(tag[0], 8 | 18) {
            return None;
        }
        if packets.len() == FIRST_PACKETS {
            return Some(FirstPackets { stream: None, codec: "h264", private: private?, packets, says_light: false });
        }
        at = end + 4;
    }
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::opening::tests::{avc_configuration, avc_packet, avc_picture};

    fn crc(mut table: Vec<u8>) -> Vec<u8> {
        let sum = crc32(&table);
        table.extend(sum.to_be_bytes());
        table
    }

    /// A program's table with these streams: each one's type and PID.
    fn program(streams: &[(u8, u16)]) -> Vec<u8> {
        let mut table = vec![2, 0xB0, 0, 0, 1, 0xC1, 0, 0, 0xE1, 0, 0xF0, 0];
        for (kind, pid) in streams {
            table.extend([*kind, 0xE0 | (pid >> 8) as u8, *pid as u8, 0xF0, 0]);
        }
        table[2] = table.len() as u8 + 1;
        crc(table)
    }

    /// A packet of MPEG-TS, filled up in its adaptation field.
    fn packet(pid: u16, starts: bool, count: usize, payload: &[u8]) -> Vec<u8> {
        let high = if starts { 0x40 } else { 0 } | (pid >> 8) as u8;
        let filled = PACKET - 4 - payload.len();
        let mut packet = vec![0x47, high, pid as u8, if filled > 0 { 0x30 } else { 0x10 } | (count & 0xF) as u8];
        if filled > 0 {
            packet.push(filled as u8 - 1);
            packet.extend([0, 0xFF].into_iter().chain(std::iter::repeat(0xFF)).take(filled - 1));
        }
        packet.extend(payload);
        packet
    }

    /// Fourteen pictures of H.264 in a file of MPEG-TS, with `before` bytes
    /// before each packet, and the streams its table has.
    pub fn film(before: usize, streams: &[(u8, u16)]) -> Vec<u8> {
        let programs = crc(vec![0, 0xB0, 13, 0, 1, 0xC1, 0, 0, 0, 1, 0xF0, 0]);
        let mut packets = vec![packet(0, true, 0, &[&[0][..], &programs].concat())];
        packets.push(packet(0x1000, true, 0, &[&[0][..], &program(streams)].concat()));
        for n in 0..14 {
            let pes = [&[0, 0, 1, 0xE0, 0, 0, 0x80, 0, 0][..], &avc_picture(n == 0)].concat();
            packets.push(packet(0x100, true, n, &pes));
        }
        let start = vec![0; before];
        packets.into_iter().flat_map(|packet| [&start[..], &packet].concat()).collect()
    }

    /// Fourteen pictures of H.264 in an FLV file.
    pub fn flv_film() -> Vec<u8> {
        let mut file = b"FLV\x01\x01\0\0\0\x09\0\0\0\0".to_vec();
        let mut tag = |body: &[u8]| {
            file.extend([&[9][..], &(body.len() as u32).to_be_bytes()[1..], &[0; 7], body, &[0; 4]].concat());
        };
        tag(&[&[0x17, 0, 0, 0, 0][..], &avc_configuration()].concat());
        for n in 0..14 {
            tag(&[&[if n == 0 { 0x17 } else { 0x27 }, 1, 0, 0, 0][..], &avc_packet(n == 0)].concat());
        }
        file
    }

    #[test]
    fn the_first_pictures_of_mpeg_ts_are_read() {
        for before in [0, 4] {
            let film = film(before, &[(0x1B, 0x100), (0x81, 0x101)]);
            assert_eq!(sniff(&film), Some(before));
            let (codec, pictures) = pictures(&mut &film[..], before).unwrap();
            assert_eq!((codec, pictures.len()), ("h264", FIRST_PACKETS));
            assert_eq!((&pictures[0], &pictures[11]), (&avc_picture(true), &avc_picture(false)));
        }
        assert_eq!(sniff(b"\x47\x40"), None);

        let read = |film: &[u8]| pictures(&mut &film[..], 0).is_some();
        let good = film(0, &[(0x1B, 0x100)]);
        assert!(read(&good));
        assert!(!read(&film(0, &[(0x1B, 0x100), (0x24, 0x101)])), "two videos");
        assert!(!read(&film(0, &[(0x02, 0x100)])), "MPEG-2");
        assert!(!read(&good[..good.len() - PACKET * 2]), "fewer pictures");
        // A packet lost, doubled, scrambled, or of a table that is damaged.
        assert!(!read(&[&good[..PACKET * 5], &good[PACKET * 6..]].concat()));
        assert!(!read(&[&good[..PACKET * 5], &good[PACKET * 4..]].concat()));
        for (at, to) in [(PACKET * 5 + 3, 0xB3), (PACKET * 2 - 1, 0), (PACKET * 5, 0x46), (PACKET * 5 + 1, 0xC1)] {
            let mut damaged = good.clone();
            damaged[at] = to;
            assert!(!read(&damaged), "byte {at}");
        }
    }

    #[test]
    fn the_first_pictures_of_flv_are_found() {
        let film = flv_film();
        let read = |film: &[u8]| flv_packets(&mut std::io::Cursor::new(film));
        let first = read(&film).unwrap();
        assert_eq!((first.private, first.packets.len()), (avc_configuration(), FIRST_PACKETS));
        let at = first.packets[1].start as usize..first.packets[1].end as usize;
        assert_eq!(film[at.clone()], avc_packet(false));
        let mut other = film.clone();
        other[at.start - 5] = 0x22;
        assert!(read(&other).is_none(), "another codec");
        assert!(read(&film[..at.end]).is_none());
    }
}
