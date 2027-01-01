// SPDX-License-Identifier: AGPL-3.0-only
//! ID3 tags, at the start of a file (versions 2.2, 2.3 and 2.4) and at its
//! end (version 1), as FFmpeg takes them: which names it gives them, which of
//! two it keeps, and what it makes of an odd one.

use super::bits::Window;
use super::dict::{Dict, until_zero};
use super::music::{Beside, MILLISECONDS, MOST_MARKS, Mark};
use super::{Sure, Unsure, picture};

/// The header of a tag, and of its frames from version 2.3 on.
const HEADER: u64 = 10;
/// Most tags after each other.
const MOST_TAGS: usize = 100;
/// Most frames of them all, with those inside chapters.
const MOST_FRAMES: usize = 10_000;
/// Most private data.
const MOST_PRIVATE: usize = 1024 * 1024;

/// The names FFmpeg has for frames: for every version's, for version 2.2's,
/// and for what version 2.4 brought.
const NAMES: [(&str, &str); 16] = [
    ("COMM", "comment"),
    ("TALB", "album"),
    ("TCOM", "composer"),
    ("TCON", "genre"),
    ("TCOP", "copyright"),
    ("TENC", "encoded_by"),
    ("TIT2", "title"),
    ("TLAN", "language"),
    ("TPE1", "artist"),
    ("TPE2", "album_artist"),
    ("TPE3", "performer"),
    ("TPOS", "disc"),
    ("TPUB", "publisher"),
    ("TRCK", "track"),
    ("TSSE", "encoder"),
    ("USLT", "lyrics"),
];
const OLD_NAMES: [(&str, &str); 9] = [
    ("TAL", "album"),
    ("TCO", "genre"),
    ("TCP", "compilation"),
    ("TT2", "title"),
    ("TEN", "encoded_by"),
    ("TP1", "artist"),
    ("TP2", "album_artist"),
    ("TP3", "performer"),
    ("TRK", "track"),
];
const NEW_NAMES: [(&str, &str); 9] = [
    ("TCMP", "compilation"),
    ("TDRC", "date"),
    ("TDRL", "date"),
    ("TDEN", "creation_time"),
    ("TSOA", "album-sort"),
    ("TSOP", "artist-sort"),
    ("TSOT", "title-sort"),
    ("TSST", "disc_subtitle"),
    ("TIT1", "grouping"),
];

/// The genres by their number.
const GENRES: &str = "\
    Blues|Classic Rock|Country|Dance|Disco|Funk|Grunge|Hip-Hop|Jazz|Metal|New Age|Oldies|Other|Pop|R&B|Rap|Reggae|\
    Rock|Techno|Industrial|Alternative|Ska|Death Metal|Pranks|Soundtrack|Euro-Techno|Ambient|Trip-Hop|Vocal|\
    Jazz+Funk|Fusion|Trance|Classical|Instrumental|Acid|House|Game|Sound Clip|Gospel|Noise|AlternRock|Bass|Soul|\
    Punk|Space|Meditative|Instrumental Pop|Instrumental Rock|Ethnic|Gothic|Darkwave|Techno-Industrial|Electronic|\
    Pop-Folk|Eurodance|Dream|Southern Rock|Comedy|Cult|Gangsta|Top 40|Christian Rap|Pop/Funk|Jungle|\
    Native American|Cabaret|New Wave|Psychedelic|Rave|Showtunes|Trailer|Lo-Fi|Tribal|Acid Punk|Acid Jazz|Polka|\
    Retro|Musical|Rock & Roll|Hard Rock|Folk|Folk-Rock|National Folk|Swing|Fast Fusion|Bebop|Latin|Revival|Celtic|\
    Bluegrass|Avantgarde|Gothic Rock|Progressive Rock|Psychedelic Rock|Symphonic Rock|Slow Rock|Big Band|Chorus|\
    Easy Listening|Acoustic|Humour|Speech|Chanson|Opera|Chamber Music|Sonata|Symphony|Booty Bass|Primus|\
    Porn Groove|Satire|Slow Jam|Club|Tango|Samba|Folklore|Ballad|Power Ballad|Rhythmic Soul|Freestyle|Duet|\
    Punk Rock|Drum Solo|A Cappella|Euro-House|Dance Hall|Goa|Drum & Bass|Club-House|Hardcore Techno|Terror|Indie|\
    BritPop|Negerpunk|Polsk Punk|Beat|Christian Gangsta Rap|Heavy Metal|Black Metal|Crossover|\
    Contemporary Christian|Christian Rock|Merengue|Salsa|Thrash Metal|Anime|Jpop|Synthpop|Abstract|Art Rock|\
    Baroque|Bhangra|Big Beat|Breakbeat|Chillout|Downtempo|Dub|EBM|Eclectic|Electro|Electroclash|Emo|Experimental|\
    Garage|Global|IDM|Illbient|Industro-Goth|Jam Band|Krautrock|Leftfield|Lounge|Math Rock|New Romantic|Nu-Breakz|\
    Post-Punk|Post-Rock|Psytrance|Shoegaze|Space Rock|Trop Rock|World Music|Neoclassical|Audiobook|Audio Theatre|\
    Neue Deutsche Welle|Podcast|Indie Rock|G-Funk|Dubstep|Garage Rock|Psybient|";

fn genre(number: usize) -> Option<&'static str> {
    GENRES.split_terminator('|').nth(number)
}

/// A frame's flags.
mod flags {
    pub const LENGTH: u16 = 1;
    pub const UNSYNCHRONIZED: u16 = 2;
    pub const ENCRYPTED: u16 = 4;
    pub const COMPRESSED: u16 = 8;
}

/// What the tags at a file's start say.
#[derive(Default)]
pub struct Id3 {
    pub tags: Dict,
    /// Where each tag starts and ends.
    pub places: Vec<(u64, u64)>,
    frames: usize,
    pictures: usize,
    chapters: Vec<Mark>,
    counted: i64,
    /// Who a private frame is from, and what is in it.
    private: Vec<(Vec<u8>, Vec<u8>)>,
}

impl Id3 {
    /// Reads the tags that the file starts with, if any.
    pub fn read(window: &mut Window) -> Sure<Self> {
        let mut said = Self::default();
        loop {
            let at = said.end();
            let Some(&[b'I', b'D', b'3', version, minor, flags, ref size @ ..]) =
                window.up_to(at, HEADER as usize).and_then(|head| head.first_chunk::<10>())
            else {
                break;
            };
            if version == 0xFF || minor == 0xFF || size.iter().any(|byte| *byte > 0x7F) {
                break;
            }
            let size = size.iter().fold(0, |size, byte| size << 7 | u64::from(*byte));
            if flags & 0x10 != 0 {
                return Err(Unsure("an ID3 tag with a footer"));
            }
            if at + HEADER + size > window.len() {
                return Err(Unsure("an ID3 tag that is cut short"));
            }
            if said.places.len() == MOST_TAGS {
                return Err(Unsure("a great many ID3 tags"));
            }
            said.places.push((at, at + HEADER + size));
            match version {
                2 if flags & 0x40 != 0 => {}
                2..=4 => said.tag(window, at + HEADER, size as i64, version, flags)?,
                _ => {}
            }
        }
        said.tags.rename(&NAMES)?;
        said.tags.rename(&OLD_NAMES)?;
        said.tags.rename(&NEW_NAMES)?;
        join_date(&mut said.tags)?;
        Ok(said)
    }

    /// Where the tags end.
    pub fn end(&self) -> u64 {
        self.places.last().map_or(0, |(_, end)| *end)
    }

    /// Adds all but the tags to what the file's own format has beside the
    /// sound.
    pub fn add_to(self, beside: &mut Beside) -> Sure<()> {
        beside.pictures += self.pictures;
        for chapter in self.chapters {
            beside.mark(chapter)?;
        }
        for (from, data) in self.private {
            let name = [b"id3v2_priv.", until_zero(&from)].concat();
            let mut shown = Vec::with_capacity(data.len());
            for byte in data {
                match byte {
                    b'\\' | 0..32 | 127.. => shown.extend_from_slice(format!("\\x{byte:02x}").as_bytes()),
                    _ => shown.push(byte),
                }
            }
            beside.tags.set_first(&name, &shown)?;
        }
        Ok(())
    }

    /// Reads a tag's frames, in the `left` bytes at `at`.
    fn tag(&mut self, window: &mut Window, mut at: u64, mut left: i64, version: u8, all: u8) -> Sure<()> {
        let missing = Unsure("an ID3 frame that isn't there");
        let header = if version == 2 { 6 } else { HEADER as i64 };
        if version > 2 && all & 0x40 != 0 {
            let size = window.bytes(at, 4).ok_or(missing)?;
            let size = size.iter().fold(0, |size, byte| size << 7 | i64::from(byte & 0x7F));
            // (From version 2.4 on, its size counts itself.)
            let size = size + if version == 4 { 0 } else { 4 };
            if size < 4 || size > left {
                return Ok(());
            }
            at += size as u64;
            left -= size;
        }
        while left >= header {
            let head = window.bytes(at, header as usize).ok_or(missing)?;
            let (name, size, flags) = if version == 2 {
                ([head[0], head[1], head[2], 0], u32::from_be_bytes([0, head[3], head[4], head[5]]), 0)
            } else {
                let (name, rest) = head.split_first_chunk::<4>().ok_or(missing)?;
                let size = u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]);
                (*name, size, u16::from_be_bytes([rest[4], rest[5]]))
            };
            at += header as u64;
            left -= header;
            let size = if version == 4 { size_of(window, at, size, left)? } else { Some(size) };
            let Some(size) = size.map(i64::from).filter(|size| *size <= left && *size <= 1 << 28) else { break };
            let start = at;
            at += size as u64;
            left -= size;
            // (So go an empty frame, and the zeros after the last.)
            if size == 0 {
                continue;
            }
            self.count()?;
            let (start, size) = match flags & flags::LENGTH {
                0 => (start, size as u64),
                _ if size < 4 => break,
                _ => (start + 4, size as u64 - 4),
            };
            if flags & flags::ENCRYPTED != 0 {
                continue;
            }
            let known = match &name {
                [b'T', ..] | b"COMM" | b"USLT" | b"APIC" | b"CHAP" | b"PRIV" => version > 2 || name[0] == b'T',
                b"COM\0" | b"PIC\0" => version == 2,
                b"CHA\0" | b"PRI\0" if version == 2 => return Err(Unsure("an ID3 frame that isn't its version's")),
                // (What starts with a zero is what fills the tag up.)
                [0, ..] => break,
                _ => false,
            };
            if !known {
                continue;
            }
            if flags & flags::COMPRESSED != 0 {
                return Err(Unsure("a compressed ID3 frame"));
            }
            let unsynchronized = all & 0x80 != 0 || flags & flags::UNSYNCHRONIZED != 0;
            let is_picture = matches!(&name, b"APIC" | b"PIC\0");
            if is_picture && !unsynchronized {
                self.pictures += usize::from(picture::in_id3(window, start, size, version)?);
                continue;
            }
            let data = window.bytes(start, size as usize).ok_or(Unsure("a long ID3 frame"))?;
            if !unsynchronized {
                self.frame(&name, data, version)?;
                continue;
            }
            let data = synchronized(data);
            if is_picture {
                self.pictures += usize::from(picture::in_id3(&mut &data[..], 0, data.len() as u64, version)?);
            } else {
                self.frame(&name, &data, version)?;
            }
        }
        Ok(())
    }

    /// Counts a frame.
    fn count(&mut self) -> Sure<()> {
        self.frames += 1;
        if self.frames > MOST_FRAMES { Err(Unsure("a great many ID3 frames")) } else { Ok(()) }
    }

    fn frame(&mut self, name: &[u8; 4], data: &[u8], version: u8) -> Sure<()> {
        match name {
            [b'T', ..] => text_frame(name, data, &mut self.tags),
            b"COMM" | b"COM\0" => described(b"comment", data, &mut self.tags),
            b"USLT" => described(b"lyrics", data, &mut self.tags),
            b"CHAP" => self.chapter(data, version),
            b"PRIV" => {
                let Some((from, data)) = text(data, 0)? else { return Ok(()) };
                if self.private.iter().map(|(_, data)| data.len()).sum::<usize>() + data.len() > MOST_PRIVATE {
                    return Err(Unsure("a great deal of private data"));
                }
                self.private.push((from, data.to_vec()));
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn chapter(&mut self, data: &[u8], version: u8) -> Sure<()> {
        let Some((element, data)) = text(data, 0)? else { return Ok(()) };
        let Some((times, mut data)) = data.split_first_chunk::<16>() else { return Ok(()) };
        let number = |at: usize| i64::from(u32::from_be_bytes([0, 1, 2, 3].map(|n| times[at + n])));
        let mut said = Dict::default();
        while data.len() > HEADER as usize {
            self.count()?;
            let (head, rest) = data.split_at(HEADER as usize);
            let size = head[4..8].iter().fold(0usize, |size, byte| match version {
                4 => size << 7 | usize::from(byte & 0x7F),
                _ => size << 8 | usize::from(*byte),
            });
            let Some((frame, rest)) = rest.split_at_checked(size) else { break };
            if let Some(name @ &[b'T', ..]) = head.first_chunk::<4>() {
                text_frame(name, frame, &mut said)?;
            }
            data = rest;
        }
        said.rename(&NAMES)?;
        said.rename(&NEW_NAMES)?;
        let mut tags = Dict::default();
        tags.set(b"title", &element)?;
        said.into_iter().try_for_each(|(name, value)| tags.set(&name, &value))?;
        let id = self.counted;
        self.counted += 1;
        if id == MOST_MARKS as i64 {
            return Err(Unsure("a great many chapters"));
        }
        self.chapters.push(Mark { id, clock: MILLISECONDS, starts: number(0), ends: Some(number(4)), tags });
        Ok(())
    }
}

/// How long a frame of version 2.4 is that says `size`, with `left` bytes of
/// the tag after its header. It should only count seven bits of each byte;
/// some programs count eight, which the next frame tells. None where neither
/// leads to one.
fn size_of(window: &mut Window, at: u64, size: u32, left: i64) -> Sure<Option<u32>> {
    let sevens = |size: u32| size.to_be_bytes().iter().fold(0, |size, byte| size << 7 | u32::from(byte & 0x7F));
    let is_sevens = |size: u32| size & 0x8080_8080 == 0;
    if size <= 0x7F {
        return Ok(Some(size));
    }
    if i64::from(size) > left {
        return Ok(Some(if is_sevens(size) { sevens(size) } else { size }));
    }
    let mut leads_on = |size: u32| -> Sure<bool> {
        let left = left - i64::from(size);
        let next = window.bytes(at + u64::from(size), left.min(8) as usize).ok_or(Unsure("no next ID3 frame"))?;
        if left < 4 || next.starts_with(&[0; 4]) {
            return Ok(next.iter().take(4).all(|byte| *byte == 0));
        }
        if left < HEADER as i64 || !next[..4].iter().all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit()) {
            return Ok(false);
        }
        let size = u32::from_be_bytes([next[4], next[5], next[6], next[7]]);
        let size = if is_sevens(size) { sevens(size) } else { size };
        Ok(i64::from(size) <= left - HEADER as i64)
    };
    if is_sevens(size) && leads_on(sevens(size))? {
        return Ok(Some(sevens(size)));
    }
    Ok(leads_on(size)?.then_some(size))
}

/// `data` without the zeros that keep a player from taking it for sound.
fn synchronized(data: &[u8]) -> Vec<u8> {
    let mut whole = Vec::with_capacity(data.len());
    let mut bytes = data.iter().peekable();
    while let Some(&byte) = bytes.next() {
        whole.push(byte);
        if byte == 0xFF {
            bytes.next_if(|next| **next == 0);
        }
    }
    whole
}

/// The text that `data` starts with, up to its first zero, in UTF-8, and what
/// comes after it. None where it doesn't say in which order its bytes are.
pub fn text(data: &[u8], encoding: u8) -> Sure<Option<(Vec<u8>, &[u8])>> {
    if data.is_empty() {
        return Ok(Some((Vec::new(), data)));
    }
    let (little, mut left) = match encoding {
        0 | 3 => {
            let end = data.iter().position(|byte| *byte == 0);
            let (said, left) = data.split_at(end.unwrap_or(data.len()));
            let said = if encoding == 3 {
                said.to_vec()
            } else {
                said.iter().map(|b| char::from(*b)).collect::<String>().into()
            };
            return Ok(Some((said, left.get(1..).unwrap_or_default())));
        }
        1 => match data.split_first_chunk() {
            Some(([0xFF, 0xFE], left)) => (true, left),
            Some(([0xFE, 0xFF], left)) => (false, left),
            Some(([0, 0], left)) => return Ok(Some((Vec::new(), left))),
            _ => return Ok(None),
        },
        2 => (false, data),
        _ => return Ok(Some((Vec::new(), data))),
    };
    let mut units = Vec::new();
    while let Some((unit, rest)) = left.split_first_chunk::<2>() {
        left = rest;
        match if little { u16::from_le_bytes(*unit) } else { u16::from_be_bytes(*unit) } {
            0 => break,
            unit => units.push(unit),
        }
    }
    let said: Result<String, _> = char::decode_utf16(units).collect();
    Ok(Some((said.map_err(|_| Unsure("half a pair of UTF-16"))?.into_bytes(), left)))
}

/// Takes a text frame, unless there is one of its name.
fn text_frame(name: &[u8; 4], data: &[u8], tags: &mut Dict) -> Sure<()> {
    let Some((&encoding, data)) = data.split_first() else { return Ok(()) };
    let Some((said, left)) = text(data, encoding)? else { return Ok(()) };
    let name = until_zero(name);
    match name {
        b"TCON" | b"TCO" => {
            if let Some(genre) = numbered(&said)?.and_then(genre) {
                return tags.set_first(name, genre.as_bytes());
            }
        }
        b"TXXX" | b"TXX" => {
            let Some((value, _)) = text(left, encoding)? else { return Ok(()) };
            return tags.set_first(&said, &value);
        }
        _ => {}
    }
    if said.is_empty() { Ok(()) } else { tags.set_first(name, &said) }
}

/// The number that a genre starts with, in parentheses or not.
fn numbered(said: &[u8]) -> Sure<Option<usize>> {
    let said = said.strip_prefix(b"(").unwrap_or(said);
    let said = &said[said.iter().take_while(|byte| byte.is_ascii_whitespace() || **byte == 0x0B).count()..];
    let (minus, said) = match said.split_first() {
        Some((b'-', said)) => (true, said),
        Some((b'+', said)) => (false, said),
        _ => (false, said),
    };
    let digits = said.iter().take_while(|byte| byte.is_ascii_digit()).count();
    if digits > 9 {
        return Err(Unsure("a genre with a long number"));
    }
    let number = said[..digits].iter().fold(0, |number, digit| number * 10 + usize::from(digit - b'0'));
    Ok((digits > 0 && !(minus && number > 0)).then_some(number))
}

/// Takes a comment or lyrics, which have a language and a description, both
/// in the name FFmpeg gives them.
fn described(name: &[u8], data: &[u8], tags: &mut Dict) -> Sure<()> {
    let Some((&[encoding, ref language @ ..], data)) = data.split_first_chunk::<4>() else { return Ok(()) };
    let Some((description, left)) = text(data, encoding)? else { return Ok(()) };
    let Some((said, _)) = text(left, encoding)? else { return Ok(()) };
    let language = until_zero(language).to_ascii_lowercase();
    let language = if matches!(&language[..], b"xxx" | b"und") { &[] } else { &language[..] };
    let mut name = name.to_vec();
    if !description.is_empty() {
        let after = description.len().checked_sub(4).map(|at| description[at]);
        if language.is_empty() && (description.len() == 3 || after == Some(b'-')) {
            return Err(Unsure("a description that may be a language"));
        }
        name.push(b'-');
        name.extend_from_slice(&description);
    }
    if language.len() == 3 || (!description.is_empty() && !language.is_empty()) {
        name.push(b'-');
        name.extend_from_slice(language);
    }
    tags.set_first(&name, &said)
}

/// Makes one date of the year, the day and the time that versions before 2.4
/// have apart.
fn join_date(tags: &mut Dict) -> Sure<()> {
    let mut take = |names: [&str; 2]| {
        let is_plain = |said: &&[u8]| said.len() == 4 && said.iter().all(u8::is_ascii_digit);
        let said = names.iter().find_map(|name| tags.get_exactly(name).filter(is_plain));
        let said = String::from_utf8_lossy(said?).into_owned();
        names.iter().for_each(|name| drop(tags.remove(name)));
        Some(said)
    };
    let Some(mut date) = take(["TYER", "TYE"]) else { return Ok(()) };
    if let Some(day) = take(["TDAT", "TDA"]) {
        date += &format!("-{}-{}", &day[2..], &day[..2]);
        if let Some(time) = take(["TIME", "TIM"]) {
            date += &format!(" {}:{}", &time[..2], &time[2..]);
        }
    }
    tags.set(b"date", date.as_bytes())
}

/// Reads the tag of version 1 at a file's end, if there is one.
pub fn read_last(window: &mut Window, tags: &mut Dict) -> Sure<()> {
    const SIZE: u64 = 128;
    let Some(at) = window.len().checked_sub(SIZE).filter(|at| *at > 0) else { return Ok(()) };
    let tag = window.bytes(at, SIZE as usize).ok_or(Unsure("no end of the file"))?;
    if !tag.starts_with(b"TAG") {
        return Ok(());
    }
    for (name, place) in
        [("title", 3..33), ("artist", 33..63), ("album", 63..93), ("date", 93..97), ("comment", 97..127)]
    {
        let said = until_zero(&tag[place]);
        let end = said.iter().rposition(|byte| *byte != b' ').map_or(0, |last| last + 1);
        if end > 0 {
            tags.set(name.as_bytes(), &said[..end])?;
        }
    }
    if tag[125] == 0 && tag[126] != 0 {
        tags.set(b"track", tag[126].to_string().as_bytes())?;
    }
    if let Some(genre) = genre(tag[127].into()) {
        tags.set(b"genre", genre.as_bytes())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::music;
    use super::*;
    use crate::source::Source;

    fn with<T>(data: &[u8], read: impl FnOnce(&mut Window) -> T) -> T {
        let dir = crate::testing::tempdir();
        let path = dir.path().join("sound.mp3");
        std::fs::write(&path, data).unwrap();
        read(&mut Window::new(Source::open(&path).unwrap(), music::MOST_READ).unwrap())
    }

    /// A tag of `frames`, each with its name, its flags and what is in it.
    fn tag(version: u8, flags: u8, frames: &[(&str, u8, &[u8])]) -> Vec<u8> {
        let sevens = |size: usize| [21, 14, 7, 0].map(|at| (size >> at & 0x7F) as u8);
        let mut all = Vec::new();
        for (name, flags, data) in frames {
            all.extend(name.as_bytes());
            match version {
                2 => all.extend(&(data.len() as u32).to_be_bytes()[1..]),
                4 => all.extend(sevens(data.len())),
                _ => all.extend((data.len() as u32).to_be_bytes()),
            }
            if version > 2 {
                all.extend([0, *flags]);
            }
            all.extend(*data);
        }
        all.extend([0; 20]);
        [&[b'I', b'D', b'3', version, 0, flags][..], &sevens(all.len()), &all].concat()
    }

    fn read(tags: &[u8]) -> Sure<Id3> {
        with(&[tags, &[0xFF; 20]].concat(), Id3::read)
    }

    fn tags(version: u8, frames: &[(&str, u8, &[u8])]) -> Vec<(String, String)> {
        let mut beside = Beside::default();
        let mut said = read(&tag(version, 0, frames)).unwrap();
        beside.tags = std::mem::take(&mut said.tags);
        said.add_to(&mut beside).unwrap();
        let mut tags: Vec<_> = beside.tags.into_map().unwrap().into_iter().collect();
        tags.sort();
        tags
    }

    fn pairs(tags: &[(String, String)]) -> Vec<(&str, &str)> {
        tags.iter().map(|(name, value)| (&**name, &**value)).collect()
    }

    #[test]
    fn frames_become_tags() {
        let said = tags(
            3,
            &[
                ("TIT2", 0, b"\0Caf\xE9\0more"),
                ("TIT2", 0, b"\0Another"),
                ("TPE1", 0, b"\x01\xFF\xFEB\0\xF6\0"),
                ("TALB", 0, b"\x01B\0\xF6\0"),
                ("TCON", 0, b"\0(17)"),
                ("TXXX", 0, b"\0Mood\0Calm"),
                ("TXXX", 0, b"\0Empty\0"),
                ("TRCK", 0, b"\0"),
                ("COMM", 0, b"\0ENG\0Fine"),
                ("COMM", 0, b"\0XXXiTunNORM\0 0001"),
                ("USLT", 0, b"\x03deu\0La"),
                ("PRIV", 0, b"Me\0a\\\x01"),
                ("WXXX", 0, b"\0\0http://a"),
            ],
        );
        let wanted = [
            ("Empty", ""),
            ("Mood", "Calm"),
            ("artist", "Bö"),
            ("comment-eng", "Fine"),
            ("comment-iTunNORM", " 0001"),
            ("genre", "Rock"),
            ("id3v2_priv.Me", "a\\x5c\\x01"),
            ("lyrics-deu", "La"),
            ("title", "Café"),
        ];
        assert_eq!(pairs(&said), wanted);
        assert_eq!(
            pairs(&tags(2, &[("TT2", 0, b"\0Old"), ("COM", 0, b"\0eng\0So")])),
            [("comment-eng", "So"), ("title", "Old")]
        );
    }

    #[test]
    fn a_date_is_put_together() {
        let date = |frames: &[(&str, u8, &[u8])]| {
            tags(3, frames).into_iter().find(|(name, _)| name == "date").map(|(_, date)| date)
        };
        let (year, day, time) =
            (("TYER", 0, &b"\x001999"[..]), ("TDAT", 0, &b"\x003112"[..]), ("TIME", 0, &b"\x002359"[..]));
        assert_eq!(date(&[time, day, year]).as_deref(), Some("1999-12-31 23:59"));
        assert_eq!(date(&[year, time]).as_deref(), Some("1999"));
        assert_eq!(date(&[("TYER", 0, b"\x00199"), day]), None);
        assert_eq!(date(&[("TDRC", 0, b"\x002001-02"), year]).as_deref(), Some("1999"));
    }

    #[test]
    fn genres_go_by_their_numbers() {
        let number = |said: &str| numbered(said.as_bytes()).unwrap();
        assert_eq!(["(17)", "17", "( 9", "80s", "+5", "0x1F"].map(number), [17, 17, 9, 80, 5, 0].map(Some));
        assert_eq!(["Rock", "", "(RX)", "-3", "("].map(number), [None; 5]);
        assert!(numbered(b"12345678901").is_err());
        assert_eq!((genre(0), genre(191), genre(192)), (Some("Blues"), Some("Psybient"), None));
    }

    #[test]
    fn a_frames_size_is_read_as_it_was_meant() {
        // Two hundred bytes, as version 2.4 says it and as version 2.3 does.
        let long = [&b"\0"[..], &[b'a'; 199]].concat();
        let right = tag(4, 0, &[("TIT2", 0, &long), ("TPE1", 0, b"\0One")]);
        let mut wrong = right.clone();
        wrong[14..18].copy_from_slice(&200u32.to_be_bytes());
        for data in [right, wrong] {
            let said = read(&data).unwrap().tags;
            assert_eq!((said.get("title").map(<[u8]>::len), said.get("artist")), (Some(199), Some(&b"One"[..])));
        }
    }

    #[test]
    fn what_is_hidden_from_players_is_shown() {
        let said = read(&tag(3, 0x80, &[("TIT2", 0, b"\x01\xFF\0\xFEa\0")])).unwrap();
        assert_eq!(said.tags.get("title"), Some(&b"a"[..]));
        let said = read(&tag(4, 0, &[("TIT2", 3, b"\0\0\0\x04\x01\xFF\0\xFEa\0"), ("TPE1", 4, b"\0Secret")])).unwrap();
        assert_eq!((said.tags.get("title"), said.tags.get("artist")), (Some(&b"a"[..]), None));
        assert!(read(&tag(4, 0, &[("TIT2", 8, b"\0Packed")])).is_err());
        assert!(read(&tag(4, 0x10, &[])).is_err());
    }

    #[test]
    fn chapters_have_their_titles() {
        let chapter = |name: &str, starts: u32, ends: u32, title: &[u8]| {
            let head = [name.as_bytes(), b"\0", &starts.to_be_bytes(), &ends.to_be_bytes(), &[0xFF; 8]].concat();
            [&head[..], b"TIT2\0\0\0", &[title.len() as u8, 0, 0], title].concat()
        };
        let (one, two) = (chapter("ch0", 0, 900, b"\0Start"), chapter("ch1", 900, 800, b"\0Back"));
        let last = &chapter("ch2", 900, 1800, b"\0")[..24];
        let mut beside = Beside::default();
        read(&tag(3, 0, &[("CHAP", 0, &one), ("CHAP", 0, &two), ("CHAP", 0, last)]))
            .unwrap()
            .add_to(&mut beside)
            .unwrap();
        let said: Vec<_> =
            beside.marks.iter().map(|mark| (mark.id, mark.starts, mark.tags.get("title").unwrap())).collect();
        assert_eq!(said, [(0, 0, &b"Start"[..]), (2, 900, &b"ch2"[..])], "one that ends before it starts is none");
    }

    #[test]
    fn hostile_tags_are_refused_or_read() {
        let frames: [(&str, u8, &[u8]); 5] = [
            ("TIT2", 1, b"\0\0\0\x05\0Name"),
            ("COMM", 2, b"\x01eng\xFF\xFE\0\0\xFF\xFEa\0"),
            ("CHAP", 0, b"a\0\0\0\0\0\0\0\0\x09\0\0\0\0\0\0\0\0TIT2\0\0\0\x02\0\0\0a"),
            ("APIC", 0, b"\0image/png\0\x03\0\x89PNG\r\n\x1a\n"),
            ("PRIV", 0, b"\0\0"),
        ];
        for version in 2..=5 {
            let whole = tag(version, 0, &frames);
            for at in 0..whole.len() {
                for byte in [0, 1, 0x7F, 0x80, 0xFF] {
                    let mut data = whole.clone();
                    data[at] = byte;
                    let _ = read(&data);
                }
                let _ = with(&whole[..at], Id3::read);
            }
        }
    }

    #[test]
    fn a_file_with_a_great_many_of_anything_is_left() {
        let many = |frame: (&str, u8, &[u8]), count| {
            let id3 = read(&tag(3, 0, &vec![frame; count]))?;
            let mut beside = Beside::default();
            id3.add_to(&mut beside).map(|()| beside)
        };
        let chapter = [&b"a\0"[..], &[0; 16]].concat();
        let full = [&chapter[..], &b"TIT2\0\0\0\x02\0\0\0a".repeat(5000)].concat();
        assert_eq!(many(("CHAP", 0, &chapter), 1000).unwrap().marks.len(), 1000);
        assert!(many(("CHAP", 0, &chapter), 1001).is_err());
        assert!(many(("CHAP", 0, &full), 1).is_ok() && many(("CHAP", 0, &full), 2).is_err(), "frames in chapters");
        assert!(many(("TIT2", 0, b"\0a"), 10_000).is_ok() && many(("TIT2", 0, b"\0a"), 10_001).is_err());
        let private = [&b"a\0"[..], &[0; 300_000]].concat();
        assert!(many(("PRIV", 0, &private), 3).is_ok() && many(("PRIV", 0, &private), 4).is_err());
        assert!(many(("TIT2", 0, b""), 100_000).is_ok(), "empty ones are as good as nothing");
        let names: Vec<_> = (0..1001).map(|n| format!("\0Name {n}\0Value")).collect();
        let frames: Vec<_> = names.iter().map(|name| ("TXXX", 0, name.as_bytes())).collect();
        assert!(read(&tag(3, 0, &frames[1..])).is_ok() && read(&tag(3, 0, &frames)).is_err());
        assert!(read(&tag(3, 0, &[]).repeat(101)).is_err());
    }

    #[test]
    fn the_first_version_is_at_the_end() {
        let mut data = vec![0; 200];
        data[72..75].copy_from_slice(b"TAG");
        data[75..83].copy_from_slice(b"Name    ");
        data[169..175].copy_from_slice(b"Fine\0x");
        data[198] = 7;
        data[199] = 17;
        let mut tags = Dict::default();
        with(&data, |window| read_last(window, &mut tags)).unwrap();
        let names = ["title", "artist", "comment", "track", "genre"].map(|name| tags.get(name));
        assert_eq!(names, [Some(&b"Name"[..]), None, Some(b"Fine"), Some(b"7"), Some(b"Rock")]);
        with(&data[72..], |window| read_last(window, &mut Dict::default())).unwrap();
    }
}
