// SPDX-License-Identifier: AGPL-3.0-only
//! Vorbis comments: the tags of FLAC, Ogg Vorbis and Opus, as FFmpeg takes
//! them, with the chapters and pictures that are written as tags.

use super::dict::{Dict, until_zero};
use super::music::{Beside, MILLISECONDS, Mark};
use super::{Sure, Unsure, picture};

/// The names that FFmpeg has others for.
const NAMES: [(&str, &str); 5] = [
    ("ALBUMARTIST", "album_artist"),
    ("TRACKNUMBER", "track"),
    ("DISCNUMBER", "disc"),
    ("DISCSUBTITLE", "disc_subtitle"),
    ("DESCRIPTION", "comment"),
];
/// Most comments read.
const MOST: usize = 10_000;

/// Adds what `block` says to what is known of the file. Nothing, where it is
/// cut short before the first comment.
pub fn read(block: &[u8], beside: &mut Beside) -> Sure<()> {
    let number = |at: usize| block.get(at..at + 4).map(|n| u32::from_le_bytes([n[0], n[1], n[2], n[3]]));
    let Some(vendor) = number(0).filter(|_| block.len() >= 8) else { return Ok(()) };
    // (The count must fit too.)
    if vendor as usize > block.len() - 8 {
        return Ok(());
    }
    let mut at = 4 + vendor as usize;
    let count = number(at).unwrap_or_default();
    at += 4;
    for read in 0..count as usize {
        if read == MOST {
            return Err(Unsure("a great many comments"));
        }
        let Some(size) = number(at) else { break };
        at += 4;
        let Some(comment) = block.get(at..).and_then(|left| left.get(..size as usize)) else { break };
        at += comment.len();
        let Some(equals) = comment.iter().position(|byte| *byte == b'=') else { continue };
        let (name, value) = (&comment[..equals], &comment[equals + 1..]);
        if !name.is_empty() && !value.is_empty() {
            take(name, value, beside)?;
        }
    }
    beside.tags.rename(&NAMES)
}

fn take(name: &[u8], value: &[u8], beside: &mut Beside) -> Sure<()> {
    if name.contains(&0) {
        return Err(Unsure("a tag's name with a zero in it"));
    }
    if name.eq_ignore_ascii_case(b"METADATA_BLOCK_PICTURE") {
        let block = unpack(value).ok_or(Unsure("a picture that isn't Base64"))?;
        beside.pictures += usize::from(picture::in_flac(&mut &block[..], 0, block.len() as u64)?);
        return Ok(());
    }
    let value = until_zero(value);
    if is_chapter(name, value, beside)? { Ok(()) } else { beside.tags.join(name, value) }
}

/// Takes a chapter's time (`CHAPTER001=00:05:00.000`) or its name
/// (`CHAPTER001NAME`), if this is either.
fn is_chapter(name: &[u8], value: &[u8], beside: &mut Beside) -> Sure<bool> {
    let Some((start, numbered)) = name.split_at_checked(7).filter(|_| name.len() >= 9) else { return Ok(false) };
    if !start.eq_ignore_ascii_case(b"CHAPTER") {
        return Ok(false);
    }
    let Some((id, _)) = count(numbered, 3)? else { return Ok(false) };
    if name.len() > 10 {
        let mark = beside.marks.iter_mut().find(|mark| mark.id == id);
        let Some(mark) = mark.filter(|_| name[name.len() - 4..].eq_ignore_ascii_case(b"NAME")) else {
            return Ok(false);
        };
        mark.tags.set(b"title", value)?;
        return Ok(true);
    }
    let mut left = value;
    let mut time = [0; 4];
    for (part, (width, after)) in time.iter_mut().zip([(2, b':'), (2, b':'), (2, b'.'), (3, 0)]) {
        let Some((number, rest)) = count(left, width)? else { return Ok(false) };
        *part = number;
        left = match rest.split_first() {
            Some((byte, rest)) if *byte == after => rest,
            _ if after == 0 => rest,
            _ => return Ok(false),
        };
    }
    let [hours, minutes, seconds, thousandths] = time;
    let starts = thousandths + 1000 * (seconds + 60 * (minutes + 60 * hours));
    beside.mark(Mark { id, clock: MILLISECONDS, starts, ends: None, tags: Dict::default() })?;
    Ok(true)
}

/// The number of up to `width` digits that `text` starts with, and what
/// follows it. Unsure of a sign or a space, which C's reading allows.
fn count(text: &[u8], width: usize) -> Sure<Option<(i64, &[u8])>> {
    if text.first().is_some_and(|byte| byte.is_ascii_whitespace() || matches!(byte, b'+' | b'-' | 0x0B)) {
        return Err(Unsure("a chapter's number with a sign or a space"));
    }
    let digits = text.iter().take(width).take_while(|byte| byte.is_ascii_digit()).count();
    let (number, rest) = text.split_at(digits);
    let number = number.iter().fold(0, |n, digit| n * 10 + i64::from(digit - b'0'));
    Ok((digits > 0).then_some((number, rest)))
}

/// Base64, whole and filled up at its end.
fn unpack(text: &[u8]) -> Option<Vec<u8>> {
    let filled = text.iter().rev().take_while(|byte| **byte == b'=').count();
    if !text.len().is_multiple_of(4) || filled > 2 {
        return None;
    }
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3);
    for four in text[..text.len() - filled].chunks(4) {
        let mut bits = 0u32;
        for byte in four {
            let six = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return None,
            };
            bits = bits << 6 | u32::from(six);
        }
        bits <<= 6 * (4 - four.len());
        bytes.extend_from_slice(&bits.to_be_bytes()[1..four.len()]);
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(comments: &[&str]) -> Vec<u8> {
        let mut data = b"\x04\0\0\0Test".to_vec();
        data.extend((comments.len() as u32).to_le_bytes());
        for comment in comments {
            data.extend((comment.len() as u32).to_le_bytes());
            data.extend(comment.as_bytes());
        }
        data
    }

    fn tags(comments: &[&str]) -> Vec<(String, String)> {
        let mut beside = Beside::default();
        read(&block(comments), &mut beside).unwrap();
        let mut tags: Vec<_> = beside.tags.into_map().unwrap().into_iter().collect();
        tags.sort();
        tags
    }

    #[test]
    fn comments_are_joined_and_renamed() {
        let said =
            tags(&["ARTIST=One", "Artist=Two", "TRACKNUMBER=3", "ALBUMARTIST=A", "EMPTY=", "=x", "none", "a=b=c"]);
        let said: Vec<(&str, &str)> = said.iter().map(|(name, value)| (&**name, &**value)).collect();
        assert_eq!(said, [("Artist", "One;Two"), ("a", "b=c"), ("album_artist", "A"), ("track", "3")]);
        let whole = block(&["TITLE=Song", "ARTIST=One"]);
        for end in 0..whole.len() {
            let mut beside = Beside::default();
            read(&whole[..end], &mut beside).unwrap();
            assert_eq!(beside.tags.get("title").is_some(), end >= 26, "{end}");
            assert_eq!(beside.tags.get("artist"), None, "{end}");
        }
    }

    #[test]
    fn chapters_come_as_comments() {
        let mut beside = Beside::default();
        let comments =
            ["CHAPTER001=00:00:00.000", "CHAPTER001NAME=Start", "chapter02=01:02:03.5", "CHAPTER003NAME=None"];
        read(&block(&comments), &mut beside).unwrap();
        assert_eq!(beside.marks.iter().map(|m| (m.id, m.starts)).collect::<Vec<_>>(), [(1, 0), (2, 3_723_005)]);
        assert_eq!(beside.marks[0].tags.get("title"), Some(&b"Start"[..]));
        assert_eq!(beside.tags.get("CHAPTER003NAME"), Some(&b"None"[..]), "there is none of that number");
        assert!(read(&block(&["CHAPTER004= 1:00:00.000"]), &mut beside).is_err());
    }

    #[test]
    fn base64_is_unpacked_whole_or_not_at_all() {
        assert_eq!(unpack(b"TWFu"), Some(b"Man".to_vec()));
        assert_eq!((unpack(b"TWE="), unpack(b"TQ==")), (Some(b"Ma".to_vec()), Some(b"M".to_vec())));
        assert_eq!((unpack(b"TWE"), unpack(b"TW E"), unpack(b"===="), unpack(b"")), (None, None, None, Some(vec![])));
    }
}
