// SPDX-License-Identifier: AGPL-3.0-only
//! What the movie box of an MP4 file says, past what isn't known in it
//! ([`crate::reader::headers`]).

use super::*;
use crate::reader::headers;

pub fn read(window: &mut Window) -> Sure<RawOutput> {
    let data = movie_box(window)?;
    let mut movie = Movie::new(&data);
    let parts = movie.parts()?;
    let of = |kind: &[u8; 4]| parts.iter().find(|part| part.kind == *kind).copied();
    let header = of(b"mvhd").map(|part| movie.body(&part)).ok_or(Unsure("a movie without a header"))?;
    let laid = Header::read(header).ok();
    let (scale, mut lasts) = length(header)?;
    // In fragments, it may say how long they are apart from that.
    if lasts == 0
        && let Some(part) = of(b"mvex").and_then(|part| movie.within(&part, &[b"mehd"]))
    {
        let mut fields = Fields::new(movie.body(&part));
        lasts = if fields.take::<4>()?[0] == 1 { fields.u64()? } else { u64::from(fields.u32()?) };
    }

    let tracks: Vec<BoxHead> = parts.iter().filter(|part| part.kind == *b"trak").copied().take(MOST_TRACKS).collect();
    // The tracks with the chapters' names are no subtitles.
    let mut names = Vec::new();
    for track in &tracks {
        if let Some(list) = movie.within(track, &[b"tref", b"chap"]) {
            names.extend(movie.body(&list).as_chunks().0.iter().map(|id| u32::from_be_bytes(*id)));
        }
    }
    let mut streams = Vec::new();
    for (index, track) in tracks.iter().enumerate() {
        if let Some(stream) = stream(&mut movie, track, laid.as_ref(), &names) {
            streams.push(RawStream { index: index as i64, ..stream });
        }
    }
    let mut said = Said::default();
    if let Some(told) = of(b"udta") {
        read_told(&mut movie, &told, &mut said);
    }
    for (nth, codec) in said.covers.iter().enumerate() {
        streams.push(RawStream {
            index: (tracks.len() + nth) as i64,
            codec_type: Some("video".into()),
            codec_name: Some((*codec).into()),
            disposition: [("attached_pic".to_owned(), 1)].into(),
            ..Default::default()
        });
    }
    // (µs, as many as a number holds.)
    let lasts = Some(lasts as f64 * 1e6 / scale as f64).filter(|lasts| (1.0..1e15).contains(lasts));
    Ok(RawOutput {
        streams,
        format: Some(RawFormat {
            format_name: Some("mov,mp4,m4a,3gp,3g2,mj2".into()),
            duration: lasts.map(|lasts| seconds(lasts as i64, (1, 1_000_000))),
            bit_rate: lasts.map(|lasts| ((window.len() as f64 * 8e6 / lasts) as i64).to_string()),
            size: Some(window.len().to_string()),
            tags: said.tags.into_map(),
            ..Default::default()
        }),
        chapters: shown_chapters(said.chapters, lasts.unwrap_or(0.0) as i64).unwrap_or_default(),
        ..Default::default()
    })
}

/// The movie box, wherever in the file it is.
fn movie_box(window: &mut Window) -> Sure<Vec<u8>> {
    let none = Unsure("a file without its movie");
    let mut at = 0;
    for _ in 0..MOST_BOXES {
        let head = window.up_to(at, 16).filter(|head| head.len() >= 8).ok_or(none)?;
        let (kind, long) = (&head[4..8] == b"moov", head.get(8..16).and_then(|size| size.try_into().ok()));
        let (size, header) = match u32::from_be_bytes([head[0], head[1], head[2], head[3]]) {
            0 => (window.len() - at, 8),
            1 => (u64::from_be_bytes(long.ok_or(none)?), 16),
            size => (u64::from(size), 8),
        };
        let inside = size.checked_sub(header).ok_or(none)?;
        if kind {
            let inside = usize::try_from(inside).map_err(|_| none)?;
            return window.bytes(at + header, inside).map(<[u8]>::to_vec).ok_or(none);
        }
        at = at.checked_add(size).ok_or(none)?;
    }
    Err(none)
}

/// The ticks in a second and how many something lasts, as its header says
/// (`mvhd`, `mdhd`). One that isn't known is all ones.
fn length(header: &[u8]) -> Sure<(u64, u64)> {
    let mut fields = Fields::new(header);
    let long = fields.take::<4>()?[0] == 1;
    fields.skip(if long { 16 } else { 8 })?;
    let scale = read_scale(&mut fields)?;
    let lasts = if long { fields.u64()? } else { u64::from(fields.u32()?) };
    Ok((scale, if lasts == u64::MAX || (!long && lasts == u64::from(u32::MAX)) { 0 } else { lasts }))
}

impl Movie<'_> {
    /// The first box in `of` along `path`, each within the one before.
    fn within(&mut self, of: &BoxHead, path: &[&[u8; 4]]) -> Option<BoxHead> {
        path.iter().try_fold(*of, |of, kind| self.children(&of).ok()?.into_iter().find(|part| part.kind == **kind))
    }
}

/// The stream FFmpeg makes of a track, unless it has the chapters' `names`.
fn stream(movie: &mut Movie, track: &BoxHead, movies: Option<&Header>, names: &[u32]) -> Option<RawStream> {
    let head = movie.within(track, &[b"tkhd"]).and_then(|part| TrackHead::read(movie.body(&part)).ok());
    if head.as_ref().is_some_and(|head| names.contains(&head.id)) {
        return None;
    }
    let media = movie.within(track, &[b"mdia"])?;
    let header = movie.within(&media, &[b"mdhd"]).map(|part| movie.body(&part))?;
    let handler = movie.within(&media, &[b"hdlr"]).map(|part| movie.body(&part))?;
    let handler: [u8; 4] = handler.get(8..12)?.try_into().ok()?;
    let tables = movie.within(&media, &[b"minf", b"stbl"])?;
    let list = movie.within(&tables, &[b"stsd"])?;
    let entry = *movie.children_after(&list, 8).ok()?.first()?;
    let mut stream = match &handler {
        b"vide" => {
            let mut stream = picture(movie, &entry);
            let sizes = movie.within(&tables, &[b"stsz"]).map(|part| movie.body(&part));
            let count = sizes.and_then(|sizes| Some(u32::from_be_bytes(sizes.get(8..12)?.try_into().ok()?)));
            if let (Some(count @ 1..), Ok((scale, lasts @ 1..))) = (count, length(header)) {
                let (num, den) = reduce(u64::from(count) * scale, lasts, i32::MAX as u64);
                stream.avg_frame_rate = Some(format!("{num}/{den}"));
            }
            let laid = head.as_ref().zip(movies).map(|(head, movies)| head.laid(movies));
            stream.side_data_list.extend(laid.filter(|laid| *laid != UPRIGHT).and_then(|laid| shown_laid(&laid)));
            stream
        }
        b"soun" => sound(movie, &entry),
        b"sbtl" | b"subt" | b"text" | b"clcp" | b"subp" => {
            let codec = match &entry.kind {
                b"tx3g" | b"text" => Some("mov_text"),
                b"wvtt" => Some("webvtt"),
                b"stpp" => Some("ttml"),
                b"c608" => Some("eia_608"),
                b"mp4s" => Some("dvd_subtitle"),
                _ => None,
            };
            RawStream {
                codec_type: Some("subtitle".into()),
                codec_name: codec.map(str::to_owned),
                ..Default::default()
            }
        }
        _ => return None,
    };
    let mut tags = Tags::default();
    let code = header.get(if header.first() == Some(&1) { 32..34 } else { 20..22 });
    let code = code.map(|code| u16::from_be_bytes([code[0], code[1]]));
    tags.set("language", code.and_then(|code| language(code).ok().flatten()).filter(|language| language != "und"));
    stream.tags = tags.into_map();
    stream.disposition.insert("default".into(), i64::from(head.is_some_and(|head| head.enabled)));
    Some(stream)
}

fn picture(movie: &mut Movie, entry: &BoxHead) -> RawStream {
    let (codec, own) = match &entry.kind {
        b"avc1" | b"avc3" | b"dva1" | b"dvav" => (Some("h264"), b"avcC"),
        b"hvc1" | b"hev1" | b"dvh1" | b"dvhe" => (Some("hevc"), b"hvcC"),
        b"av01" | b"dav1" => (Some("av1"), b"av1C"),
        b"vp08" => (Some("vp8"), b"vpcC"),
        b"vp09" => (Some("vp9"), b"vpcC"),
        b"mp4v" => (movies_codec(movie, entry), b"esds"),
        b"jpeg" => (Some("mjpeg"), b"    "),
        b"png " => (Some("png"), b"    "),
        _ => (None, b"    "),
    };
    if let Some(codec) = codec
        && let Ok(Described { private, shown, .. }) = Described::video(movie, entry, codec, own)
    {
        return headers::video(Some(codec), &private, shown.as_ref());
    }
    let parts = movie.children_after(entry, 78).unwrap_or_default();
    let of = |kind: &[u8; 4]| parts.iter().find(|part| part.kind == *kind).map(|part| movie.body(part));
    let private = of(own).unwrap_or_default();
    let record = of(b"dvcC").or_else(|| of(b"dvvC")).and_then(|record| record.get(2..5));
    let colors = of(b"colr").and_then(|body| {
        let ranged = body.starts_with(b"nclx");
        let mut fields = Fields::new(body.strip_prefix(b"nclx").or_else(|| body.strip_prefix(b"nclc"))?);
        read_colors(&mut fields, ranged).ok()
    });
    let none = Colors { primaries: UNSPECIFIED, transfer: UNSPECIFIED, matrix: UNSPECIFIED };
    let (colors, full_range) = colors.unwrap_or((none, false));
    let size = movie.body(entry).get(24..28);
    let shown = size.map(|size| Shown {
        width: u64::from(u16::from_be_bytes([size[0], size[1]])),
        height: u64::from(u16::from_be_bytes([size[2], size[3]])),
        shape: None,
        colors,
        full_range,
        progressive: false,
        mastering: None,
        light: None,
        dovi: record.map(|record| {
            let both = u16::from_be_bytes([record[0], record[1]]);
            [(both >> 9) as u8, (both >> 3 & 0x3F) as u8, record[2] >> 4]
        }),
    });
    headers::video(codec, private, shown.as_ref())
}

/// What a video that only says it is one of MPEG's is.
fn movies_codec(movie: &mut Movie, entry: &BoxHead) -> Option<&'static str> {
    let parts = movie.children_after(entry, 78).ok()?;
    let described = parts.iter().find(|part| part.kind == *b"esds").map(|part| movie.body(part))?;
    match read_description(described).ok()?.0 {
        0x20 => Some("mpeg4"),
        0x60..=0x65 => Some("mpeg2video"),
        0x6A => Some("mpeg1video"),
        _ => None,
    }
}

fn sound(movie: &mut Movie, entry: &BoxHead) -> RawStream {
    let body = movie.body(entry);
    let number = |at: usize| body.get(at..at + 2).map(|n| u64::from(u16::from_be_bytes([n[0], n[1]])));
    let more = match number(8) {
        Some(1) => 16,
        Some(2) => 36,
        _ => 0,
    };
    let mut parts = movie.children_after(entry, 28 + more).unwrap_or_default();
    // QuickTime has them in a box of their own.
    if let Some(wave) = parts.iter().find(|part| part.kind == *b"wave").copied() {
        parts.extend(movie.children(&wave).unwrap_or_default());
    }
    let of = |kind: &[u8; 4]| parts.iter().find(|part| part.kind == *kind).map(|part| movie.body(part));
    let described = of(b"esds").and_then(|body| read_description(body).ok());
    let codec = match &entry.kind {
        b"mp4a" => described.and_then(|(kind, _)| match kind {
            0x40 | 0x66..=0x68 => Some("aac"),
            0x69 | 0x6B => Some("mp3"),
            0xA9 => Some("dts"),
            _ => None,
        }),
        b"ac-3" => Some("ac3"),
        b"ec-3" => Some("eac3"),
        b"dtsc" | b"dtsh" | b"dtsl" | b"dtse" => Some("dts"),
        b"mlpa" => Some("truehd"),
        b"Opus" => Some("opus"),
        b"fLaC" => Some("flac"),
        b"alac" => Some("alac"),
        b".mp3" => Some("mp3"),
        b"sowt" => Some("pcm_s16le"),
        b"twos" => Some("pcm_s16be"),
        _ => None,
    };
    let dolby = [b"dac3", b"dec3"].into_iter().find_map(|kind| headers::dolby_channels(kind, of(kind)?));
    headers::sound(codec, described.map_or(&[][..], |(_, private)| private), number(24), dolby.or_else(|| number(16)))
}

/// What the file says of itself: each thing that can be read.
fn read_told(movie: &mut Movie, told: &BoxHead, said: &mut Said) {
    for part in movie.children(told).unwrap_or_default().iter().take(MOST_TAGS) {
        let body = movie.body(part);
        match &part.kind {
            b"chpl" if read_chapter_list(body, &mut said.chapters).is_err() => said.chapters.clear(),
            b"meta" => {
                let skip = if body.get(4..8) == Some(b"hdlr") { 0 } else { 4 };
                let lists = movie.children_after(part, skip).unwrap_or_default();
                let Some(list) = lists.iter().find(|part| part.kind == *b"ilst") else { continue };
                for item in movie.children(list).unwrap_or_default().iter().take(MOST_TAGS) {
                    _ = read_item(movie, item, said);
                }
            }
            kind => {
                if let Some((name, Written::Text)) = tag_name(kind) {
                    _ = read_text(name, body, &mut said.tags);
                }
            }
        }
    }
}
