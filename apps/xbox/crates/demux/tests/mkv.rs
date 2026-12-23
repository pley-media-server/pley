//! Matroska and WebM against what ffprobe says of the same files.

mod common;

use std::sync::Arc;

use common::*;
use pley_demux::*;

#[test]
fn h264_and_aac_with_all_the_file_says() {
    let mut demuxer = play("mkv-h264.mkv");
    let info = demuxer.info().clone();
    assert_eq!(info.container, "mkv");
    assert!((seconds(info.duration.unwrap()) - 3.0).abs() < 0.1, "{:?}", info.duration);
    assert_eq!(info.tracks.len(), 2, "the subtitles are left out");
    let (video, v) = videos(&info)[0];
    assert_eq!((v.codec, v.width, v.height, v.par, v.fps), (VideoCodec::H264, 128, 72, (1, 1), Some((24000, 1001))));
    assert_eq!((v.profile, v.bit_depth, v.interlaced), (Some(100), 8, false));
    assert!(v.header.starts_with(&[0, 0, 0, 1, 0x67]));
    let (audio, a) = audios(&info)[0];
    assert_eq!((a.codec, a.sample_rate, a.channels, a.ordinal), (AudioCodec::Aac, 48_000, 1, 0));
    assert_eq!((a.language.as_deref(), a.title.as_deref()), (Some("fre"), Some("Commentary")));
    assert_eq!(a.header.len(), 5);

    let samples = all(&mut *demuxer);
    same("video", &of(&samples, video), &packets("mkv-h264.mkv", 0), v.header.len(), 0);
    same("audio", &of(&samples, audio), &packets("mkv-h264.mkv", 1), 0, 0);
    for sample in of(&samples, video) {
        assert!(sample.data.starts_with(&[0, 0, 0, 1]));
        assert_eq!(sample.data.starts_with(&v.header), sample.keyframe);
    }
    assert!(samples.iter().all(|s| !s.discontinuity));
}

#[test]
fn hdr10_and_eac3() {
    let mut demuxer = play("mkv-hdr10.mkv");
    let info = demuxer.info().clone();
    let (video, v) = videos(&info)[0];
    assert_eq!((v.codec, v.width, v.height, v.bit_depth), (VideoCodec::Hevc, 128, 72, 10));
    assert_eq!(v.color, Color { primaries: 9, transfer: 16, matrix: 9, full_range: false });
    let hdr10 = Hdr10 {
        red: (34000, 16000),
        green: (13250, 34500),
        blue: (7500, 3000),
        white: (15635, 16450),
        max_luminance: 10_000_000,
        min_luminance: 1,
        max_cll: 1000,
        max_fall: 400,
    };
    assert_eq!((v.hdr10, v.hdr10plus, v.dovi), (Some(hdr10), false, None));
    let (audio, a) = audios(&info)[0];
    assert_eq!((a.codec, a.sample_rate, a.channels, a.atmos), (AudioCodec::Eac3, 48_000, 6, false));
    assert_eq!(a.bitrate, Some(96_000));
    let samples = all(&mut *demuxer);
    same("video", &of(&samples, video), &packets("mkv-hdr10.mkv", 0), v.header.len(), 0);
    same("audio", &of(&samples, audio), &packets("mkv-hdr10.mkv", 1), 0, 0);
}

#[test]
fn every_video_codec() {
    let expected = [
        (VideoCodec::Vp8, None),
        (VideoCodec::Vp9, Some(0)),
        (VideoCodec::Av1, Some(0)),
        (VideoCodec::Mpeg2, Some(4)),
        (VideoCodec::Mpeg4, Some(1)),
        (VideoCodec::H264, Some(100)),
    ];
    let info = play("mkv-videos.mkv").info().clone();
    assert_eq!(info.tracks.len(), expected.len());
    for (n, ((id, v), (codec, profile))) in videos(&info).into_iter().zip(expected).enumerate() {
        assert_eq!((v.codec, v.width, v.height, v.fps), (codec, 128, 72, Some((25, 1))));
        assert_eq!((v.profile, v.bit_depth), (profile, 8), "{codec:?}");
        let mut demuxer = play("mkv-videos.mkv");
        demuxer.select(Some(id), None);
        let samples = all(&mut *demuxer);
        let packets = packets("mkv-videos.mkv", n);
        same(&format!("{codec:?}"), &samples.iter().collect::<Vec<_>>(), &packets, v.header.len(), 0);
    }
}

#[test]
fn every_audio_codec() {
    use AudioCodec::*;
    let expected =
        [Aac, Ac3, Eac3, TrueHd, Dts, Flac, Alac, Mp3, Mp2, Opus, Vorbis, Pcm, Pcm, PcmFloat].into_iter().enumerate();
    let info = play("mkv-sounds.mka").info().clone();
    for ((n, codec), (id, a)) in expected.zip(audios(&info)) {
        assert_eq!((a.codec, a.ordinal, a.channels), (codec, n, 2));
        assert_eq!(a.sample_rate, if n > 10 { 8_000 } else { 48_000 }, "{codec:?}");
        let mut demuxer = play("mkv-sounds.mka");
        demuxer.select(None, Some(id));
        let samples = all(&mut *demuxer);
        let mut packets = packets("mkv-sounds.mka", n);
        if codec == TrueHd {
            // ffprobe calls every one a keyframe.
            let major = |s: &Sample| s.data[4..8] == [0xF8, 0x72, 0x6F, 0xBA];
            assert!(samples.iter().any(|s| !s.keyframe) && samples.iter().all(|s| s.keyframe == major(s)));
            packets.iter_mut().zip(&samples).for_each(|(p, s)| p.keyframe = s.keyframe);
        }
        same(&format!("{codec:?}"), &samples.iter().collect::<Vec<_>>(), &packets, 0, 0);
        assert!(samples.iter().all(|s| s.duration.is_some() || codec == Vorbis), "{codec:?}");
    }
    let header = |n: usize| audios(&info)[n].1.header.clone();
    assert_eq!((&header(5)[..4], header(5).len()), (&b"fLaC"[..], 42));
    assert!(header(9).starts_with(b"OpusHead"));
    assert_eq!(header(10)[0], 2, "three headers");
}

/// Seeks everywhere, in a file and with what it takes for an index, and compares what comes with
/// what ffprobe found from there on.
fn seeks(name: &str, server: &Arc<Server>) {
    let mut demuxer = open_with(server, name, Kind::File, Options::default()).unwrap();
    let info = demuxer.info().clone();
    let (video, audio) = (videos(&info)[0].0, audios(&info)[0].0);
    let (pictures, sounds) = (packets(name, 0), packets(name, 1));
    for to in [2.6, 0.0, 1.4, 0.5005, 0.6, 2.99, 10.0, 0.2] {
        let landed = seconds(demuxer.seek(ticks(to)).unwrap());
        let key = keyframe_before(&pictures, to);
        assert!((landed - key).abs() < 0.0011, "{name}, to {to}: landed at {landed}, not {key}");
        let samples = all(&mut *demuxer);
        let from = pictures.iter().position(|p| p.time == key).unwrap();
        let expected: Vec<Packet> = pictures[from..].iter().copied().filter(|p| p.time >= key).collect();
        let got = of(&samples, video);
        assert_eq!(got.len(), expected.len(), "{name}, to {to}");
        assert!((seconds(got[0].pts) - key).abs() < 0.0011 && got[0].keyframe && got[0].discontinuity);
        let first = of(&samples, audio)[0];
        assert!(first.discontinuity);
        let gap = seconds(first.pts) - key;
        assert!((-0.022..0.044).contains(&gap), "{name}, to {to}: the sound starts {gap} after");
        let last = sounds.last().unwrap().time;
        assert!((seconds(of(&samples, audio).last().unwrap().pts) - last).abs() < 0.0011);
    }
}

#[test]
fn seeking_by_cues() {
    for name in ["mkv-h264.mkv", "mkv-front.mkv"] {
        let server = Arc::new(Server::with(name, read(name)));
        seeks(name, &server);
    }
}

#[test]
fn seeking_without_cues() {
    let server = Arc::new(Server::with("mkv-live.mkv", read("mkv-live.mkv")));
    let demuxer = open_with(&server, "mkv-live.mkv", Kind::File, Options::default()).unwrap();
    let length = seconds(demuxer.info().duration.unwrap());
    assert!((2.0..=3.0).contains(&length), "as far as the last cluster: {length}");
    seeks("mkv-live.mkv", &server);
}

#[test]
fn opening_at_a_time_starts_there() {
    let server = Arc::new(Server::with("a", read("mkv-h264.mkv")));
    let options = Options { start: ticks(1.7), ..Options::default() };
    let mut demuxer = open_with(&server, "a", Kind::File, options).unwrap();
    let samples = all(&mut *demuxer);
    let key = keyframe_before(&packets("mkv-h264.mkv", 0), 1.7);
    assert!((seconds(of(&samples, 1)[0].pts) - key).abs() < 0.001);
    assert!(samples.iter().all(|s| !s.discontinuity));
}

/// A connection that breaks here and there changes nothing of what is read; a server that
/// doesn't answer says so, and reading goes on once it does.
#[test]
fn a_broken_network_is_read_past() {
    let name = "mkv-h264.mkv";
    let whole = all(&mut *play(name));
    for each in [1u64, 100, 3_000, 12_345] {
        let server = Arc::new(Server::with(name, read(name)));
        server.breaks.lock().unwrap().extend(std::iter::repeat_n(each.max(700), 60));
        let mut demuxer = open_with(&server, name, Kind::File, Options::default()).unwrap();
        server.refusals.lock().unwrap().insert(name.into(), [0, 0, 503].into_iter().cycle().take(9).collect());
        let mut samples = Vec::new();
        let mut errors = 0;
        loop {
            match demuxer.next() {
                Ok(Some(sample)) => samples.push(sample),
                Ok(None) => break,
                Err(Error::Network(_) | Error::Status(503)) => errors += 1,
                Err(e) => panic!("{e}"),
            }
            assert!(errors < 100);
        }
        assert!(errors >= 9 || each > 10_000, "{errors}");
        assert!(samples == whole, "{} of {}", samples.len(), whole.len());
    }
}
