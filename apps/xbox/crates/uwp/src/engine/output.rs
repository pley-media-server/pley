//! What Playback details says of the way out of the console: the mode the TV is in, whether it is
//! sent HDR, and who decodes the sound.

use pley_core::format::{codec_label, dynamic_range_label};
use pley_core::model::DynamicRange;
use pley_demux::AudioCodec;
use pley_i18n::t;

use super::formats;
use crate::display::{Mode, Range};

/// What the player sends the TV.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Output {
    /// The TV's mode before a video had it.
    pub before: Option<Mode>,
    /// The range the video holds, and the one the TV is sent. None without a picture.
    pub ranges: Option<(DynamicRange, Range)>,
    pub sound: Option<AudioCodec>,
}

impl Output {
    /// Labels and values, in the order of Android TV's, on a TV in the mode `now`: none on a
    /// computer, whose screen says nothing of itself.
    pub fn lines(&self, now: Option<Mode>) -> Vec<(String, String)> {
        let mut lines = Vec::new();
        if let (Some((held, sent)), Some(now)) = (self.ranges, now) {
            let mode = t!("player.info.displayMode", width = now.width, height = now.height, hz = hertz(now.hz));
            let switched = self.before.is_some_and(|before| before != now);
            let why = if switched { t!("player.info.displaySwitched") } else { t!("player.info.displayKept") };
            lines.push((t!("player.info.display").into(), format!("{mode} · {why}")));
            let hdr = match (dynamic_range_label(Some(held), None, None, None, None, None), sent) {
                (None, _) => t!("player.info.hdrSdr").into(),
                (Some(held), Range::Sdr) => t!("player.info.hdrUnsupported", range = held),
                (Some(_), sent) => t!("player.info.hdrOn", range = range_name(sent)),
            };
            lines.push((t!("player.info.hdrOutput").into(), hdr));
        }
        if let Some(codec) = self.sound {
            let decoded = if formats::passed_through(codec) {
                t!("player.info.passedThrough", codec = codec_label(formats::audio_name(codec)))
            } else {
                t!("player.info.decodedHere").into()
            };
            lines.push((t!("player.info.audioOutput").into(), decoded));
        }
        lines
    }
}

/// "23.976", "60"; "23,976" in French.
fn hertz(hz: f64) -> String {
    let places = format!("{hz:.3}").trim_end_matches('0').split_once('.').map_or(0, |(_, decimals)| decimals.len());
    pley_i18n::decimal(hz, places)
}

/// The range the TV gets, for Playback details.
pub fn range_name(sent: Range) -> &'static str {
    match sent {
        Range::DolbyVision => "Dolby Vision",
        Range::Hdr10 => "HDR10",
        Range::Sdr => "SDR",
    }
}

#[cfg(test)]
mod tests {
    use pley_base::product::{Product, with_product};

    use super::*;

    fn mode(hz: f64, hdr10: bool) -> Mode {
        Mode { width: 3840, height: 2160, hz, bits_per_pixel: 30, bt2020: hdr10, hdr10, dolby_vision: false }
    }

    fn lines(output: &Output, now: Option<Mode>) -> Vec<String> {
        with_product(Product::Xbox, || output.lines(now)).into_iter().map(|(l, v)| format!("{l}: {v}")).collect()
    }

    #[test]
    fn the_tvs_mode_its_hdr_and_the_sound() {
        let before = Some(mode(60.0, false));
        let ranges = |held, sent| Output { before, ranges: Some((held, sent)), sound: Some(AudioCodec::Eac3) };
        assert_eq!(
            lines(&ranges(DynamicRange::Hdr10, Range::Hdr10), Some(mode(23.976_02, true))),
            [
                "Display: 3840×2160 at 23.976 Hz · Switched to match the video",
                "HDR output: On (HDR10)",
                "Audio output: Decoded by this Xbox",
            ]
        );
        // The TV stayed as it was, whatever was asked of it.
        assert_eq!(
            lines(&ranges(DynamicRange::DolbyVision, Range::Sdr), before)[..2],
            ["Display: 3840×2160 at 60 Hz · Unchanged", "HDR output: Off, Dolby Vision shown as SDR"]
        );
        assert_eq!(lines(&ranges(DynamicRange::Sdr, Range::Sdr), before)[1], "HDR output: Off, the video is SDR");
        assert_eq!(lines(&ranges(DynamicRange::Hdr10Plus, Range::Hdr10), before)[1], "HDR output: On (HDR10)");
    }

    #[test]
    fn sound_alone_and_a_computers_screen() {
        let song = Output { sound: Some(AudioCodec::TrueHd), ..Output::default() };
        assert_eq!(lines(&song, Some(mode(60.0, false))), ["Audio output: Passed through as TrueHD"]);
        let video = Output { ranges: Some((DynamicRange::Sdr, Range::Sdr)), sound: None, ..Output::default() };
        assert!(lines(&video, None).is_empty());
    }
}
