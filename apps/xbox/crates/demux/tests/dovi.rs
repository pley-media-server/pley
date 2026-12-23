//! Dolby Vision: profile 7 made over as 8.1, with metadata the `dolby_vision` crate generates.

mod common;

use std::sync::Arc;

use common::*;
use dolby_vision::rpu::ConversionMode;
use dolby_vision::rpu::dovi_rpu::DoviRpu;
use dolby_vision::rpu::extension_metadata::blocks::{ExtMetadataBlock, ExtMetadataBlockLevel1, ExtMetadataBlockLevel2};
use dolby_vision::rpu::generate::GenerateConfig;
use pley_demux::*;

/// Profile 7's metadata of picture `n`; with a full enhancement layer, or one of nothing.
fn rpu(n: usize, full: bool) -> Vec<u8> {
    let level1 = ExtMetadataBlockLevel1 { min_pq: 0, max_pq: 2_000 + n as u16, avg_pq: 900 };
    let level2 = ExtMetadataBlockLevel2 { target_max_pq: 2_081, ..Default::default() };
    let config = GenerateConfig {
        default_metadata_blocks: vec![ExtMetadataBlock::Level1(level1), ExtMetadataBlock::Level2(level2)],
        ..Default::default()
    };
    let mut rpu = DoviRpu::profile81_config(&config).unwrap();
    rpu.convert_with_mode(ConversionMode::ToMel).unwrap();
    if full {
        let mapping = rpu.rpu_data_mapping.as_mut().unwrap();
        let nlq = mapping.nlq.as_mut().unwrap();
        nlq.nlq_offset = [512; 3];
        nlq.linear_deadzone_slope = [2_048; 3];
    }
    rpu.write_hevc_unspec62_nalu().unwrap()
}

/// A clip's pictures as a Blu-ray remux has them: each with its enhancement (one unit of its own
/// kind, or of another layer) and its metadata.
fn dual_layer(full: bool) -> Vec<(Sample, Vec<Vec<u8>>)> {
    let samples = all(&mut *play("mkv-hdr10.mkv"));
    let pictures = samples.into_iter().filter(|s| s.track == 1).enumerate();
    let units = |(n, sample): (usize, Sample)| {
        let mut units: Vec<Vec<u8>> = nals(&sample.data).into_iter().map(<[u8]>::to_vec).collect();
        units.push([&[0x7E, 0x01][..], &vec![n as u8 | 1; 700]].concat());
        // The same slice again, of layer 1.
        units.push([&[0x02, 0x09][..], &[9; 50]].concat());
        units.push(rpu(n, full));
        (sample, units)
    };
    pictures.map(units).collect()
}

fn with_codes<'a>(units: impl IntoIterator<Item = &'a Vec<u8>>) -> Vec<u8> {
    units.into_iter().flat_map(|unit| [&[0, 0, 0, 1][..], unit].concat()).collect()
}

/// `dvcC`: profile 7, level 6, with metadata, enhancement and base layers.
const RECORD: [u8; 24] = {
    let mut record = [0; 24];
    (record[0], record[2], record[3], record[4]) = (1, 7 << 1, 6 << 3 | 0b111, 6 << 4);
    record
};

fn check(what: &str, demuxer: &mut dyn Demuxer, pictures: &[(Sample, Vec<Vec<u8>>)], full: bool) {
    let info = demuxer.info().clone();
    let (id, video) = videos(&info)[0];
    assert_eq!(videos(&info).len(), 1, "{what}");
    assert_eq!(video.dovi, Some(Dovi { profile: 8, level: 6, compatibility: 1, source_profile: 7 }), "{what}");
    assert_eq!((video.color.transfer, video.bit_depth, video.hdr10.unwrap().max_cll), (16, 10, 1000), "{what}");
    let samples = all(demuxer);
    let samples = of(&samples, id);
    assert_eq!(samples.len(), pictures.len(), "{what}");
    for (n, (got, (base, _))) in samples.iter().zip(pictures).enumerate() {
        let units = nals(&got.data);
        let (made, rest) = units.split_last().unwrap();
        // The base layer is as it was.
        assert_eq!(rest, nals(&base.data), "{what}, {n}");
        assert_eq!(got.keyframe, base.keyframe);
        let mut made = DoviRpu::parse_unspec62_nalu(made).unwrap();
        assert_eq!((made.dovi_profile, made.el_type.take()), (8, None), "{what}, {n}");
        let mapping = made.rpu_data_mapping.as_ref().unwrap();
        assert!(mapping.nlq.is_none() && made.header.disable_residual_flag, "{what}, {n}, {full}");
        let data = made.vdr_dm_data.unwrap();
        let level1 = data.get_block(1).unwrap();
        assert!(matches!(level1, ExtMetadataBlock::Level1(l) if l.max_pq == 2_000 + n as u16), "{what}, {n}");
        assert!(data.get_block(2).is_some());
    }
}

fn open(data: Vec<u8>, options: Options) -> Box<dyn Demuxer> {
    open_with(&Arc::new(Server::with("a", data)), "a", Kind::File, options).unwrap()
}

fn in_matroska(pictures: &[(Sample, Vec<Vec<u8>>)]) -> Vec<u8> {
    let header = nals(&pictures[0].0.data).into_iter().filter(|unit| matches!(unit[0] >> 1, 32..=34));
    // `hvcC` with the parameter sets, each in an array of its own.
    let mut private =
        [&[1, 2, 0x20, 0, 0, 0, 0x90, 0, 0, 0, 0, 0, 30][..], &[0xF0, 0, 0xFC, 0xFD, 0xFA, 0xFA, 0, 0, 0x0F, 3]]
            .concat();
    for set in header {
        private.extend([0x80 | set[0] >> 1, 0, 1, (set.len() >> 8) as u8, set.len() as u8]);
        private.extend_from_slice(set);
    }
    let mapping = [element(0x41E7, b"dvcC"), element(0x41ED, &RECORD)].concat();
    let entry = vec![
        element(0x83, &[1]),
        element(0x86, b"V_MPEGH/ISO/HEVC"),
        element(0x63A2, &private),
        element(0xE0, &[element(0xB0, &[128]), element(0xBA, &[72])].concat()),
        element(0x41E4, &mapping),
    ];
    let blocks = pictures.iter().map(|(sample, units)| {
        let prefixed: Vec<u8> =
            units.iter().flat_map(|unit| [&(unit.len() as u32).to_be_bytes()[..], unit].concat()).collect();
        let time = (sample.pts / 10_000) as i16;
        element(0xA3, &block(1, time, if sample.keyframe { 0x80 } else { 0 }, &prefixed))
    });
    matroska(&[entry], &[(0, blocks.collect())])
}

#[test]
fn profile_7_in_matroska() {
    for full in [false, true] {
        let pictures = dual_layer(full);
        check("mkv", &mut *open(in_matroska(&pictures), Options::default()), &pictures, full);
    }
}

fn in_mpeg_ts(pictures: &[(Sample, Vec<Vec<u8>>)]) -> Vec<u8> {
    let units: Vec<Unit> = pictures
        .iter()
        .enumerate()
        .map(|(n, (sample, units))| {
            let time = |t: Ticks| 126_000 + t * 9 / 1000;
            let dts = 126_000 + n as i64 * 3_754 - 7_508;
            Unit { pid: 0x100, times: Some((time(sample.pts), dts)), data: with_codes(units) }
        })
        .collect();
    let about = [&[0x05, 4][..], b"HDMV", &[0xB0, 5], &RECORD[..5]].concat();
    mux(&[(0x24, 0x100, &about)], &units)
}

#[test]
fn profile_7_in_mpeg_ts() {
    let pictures = dual_layer(true);
    check("ts", &mut *open(in_mpeg_ts(&pictures), Options::default()), &pictures, true);
}

/// A segment's own table may not say it: the master playlist does.
#[test]
fn profile_7_said_by_a_playlist() {
    let pictures = dual_layer(false);
    let units: Vec<Unit> = pictures
        .iter()
        .enumerate()
        .map(|(n, (sample, units))| {
            let dts = 118_492 + n as i64 * 3_754;
            Unit { pid: 0x100, times: Some((126_000 + sample.pts * 9 / 1000, dts)), data: with_codes(units) }
        })
        .collect();
    let server = Arc::new(Server::with("0.ts", mux(&[(0x24, 0x100, &[])], &units)));
    server.put("index.m3u8", b"#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXTINF:3.0,\n0.ts\n#EXT-X-ENDLIST\n".to_vec());
    let master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1,CODECS=\"dvh1.07.06\",VIDEO-RANGE=PQ\nindex.m3u8\n";
    server.put("master.m3u8", master.into());
    let mut demuxer = open_with(&server, "master.m3u8", Kind::Hls, Options::default()).unwrap();
    check("hls", &mut *demuxer, &pictures, false);
}

/// Left alone when asked to be, and where there is nothing to make over.
#[test]
fn what_is_left_as_it_is() {
    let pictures = dual_layer(true);
    let options = Options { dovi7_to_81: false, ..Options::default() };
    let mut demuxer = open(in_matroska(&pictures), options);
    let dovi = videos(demuxer.info())[0].1.dovi;
    assert_eq!(dovi, Some(Dovi { profile: 7, level: 6, compatibility: 6, source_profile: 7 }));
    for (got, (_, units)) in all(&mut *demuxer).iter().zip(&pictures) {
        assert_eq!(got.data, with_codes(units));
    }
}

/// Metadata nobody can read is left out: its picture shows without.
#[test]
fn damaged_metadata_is_passed_over() {
    let mut pictures = dual_layer(true);
    for (n, (_, units)) in pictures.iter_mut().enumerate() {
        let metadata = units.last_mut().unwrap();
        match n % 5 {
            0 => metadata[30 + n] ^= 0x10,
            1 => metadata.truncate(20 + n),
            2 => metadata.iter_mut().skip(6).for_each(|b| *b = 0xFF),
            3 => metadata.extend(vec![1; 20_000]),
            _ => {}
        }
    }
    let samples = all(&mut *open(in_matroska(&pictures), Options::default()));
    assert_eq!(samples.len(), pictures.len());
    for (n, (got, (base, _))) in samples.iter().zip(&pictures).enumerate() {
        let units = nals(&got.data);
        let with = usize::from(n % 5 == 4);
        assert_eq!(units.len(), nals(&base.data).len() + with, "{n}");
        assert_eq!(units.iter().any(|unit| unit[0] >> 1 == 62), n % 5 == 4, "{n}");
    }
}
