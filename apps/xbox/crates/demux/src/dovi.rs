//! Dolby Vision: the configuration record files carry, and profile 7's metadata made over as
//! 8.1, for decoders that take the base layer alone.

use std::panic::{AssertUnwindSafe, catch_unwind};

use dolby_vision::rpu::ConversionMode;
use dolby_vision::rpu::dovi_rpu::DoviRpu;

use crate::Dovi;
use crate::bits::Bits;

/// The names a configuration record goes by.
pub(crate) fn is_record(name: &[u8]) -> bool {
    matches!(name, b"dvcC" | b"dvvC" | b"dvwC")
}

/// Reads a `DOVIDecoderConfigurationRecord` (`dvcC`, `dvvC`, `dvwC`), and whether the track holds
/// a base layer: one that doesn't is only the enhancement of another.
pub(crate) fn record(data: &[u8]) -> Option<(Dovi, bool)> {
    let mut bits = Bits::new(data);
    bits.skip(16)?;
    let profile = bits.read(7)? as u8;
    let level = bits.read(6)? as u8;
    // Whether the metadata and an enhancement layer are there.
    bits.skip(2)?;
    let base = bits.flag()?;
    let compatibility = bits.read(4)? as u8;
    (profile <= 10).then_some((Dovi { profile, level, compatibility, source_profile: profile }, base))
}

/// `dovi` as it plays: profile 7 made over is 8.1.
pub(crate) fn as_played(dovi: Dovi, to_81: bool) -> Dovi {
    if to_81 && dovi.source_profile == 7 { Dovi { profile: 8, compatibility: 1, ..dovi } } else { dovi }
}

/// Rewrites the metadata (RPU) of each picture of profile 7 for profile 8.1.
#[derive(Default)]
pub(crate) struct Rpu81 {
    /// The last one and what became of it: a scene's pictures often share theirs.
    last: Option<(Vec<u8>, Option<Vec<u8>>)>,
}

impl Rpu81 {
    /// `unit` (NAL type 62, with its header) made over; none when it can't be read, and its
    /// picture then shows as the base layer.
    pub fn make_over(&mut self, unit: &[u8]) -> Option<Vec<u8>> {
        if let Some((_, made)) = self.last.as_ref().filter(|(from, _)| from == unit) {
            return made.clone();
        }
        // Hundreds of bytes: far more is no metadata. The crate checks the checksum only after
        // reading everything, so what is damaged must not take the app down with it.
        let made = if unit.len() > 16 << 10 {
            None
        } else {
            catch_unwind(AssertUnwindSafe(|| {
                let mut rpu = DoviRpu::parse_unspec62_nalu(unit).ok()?;
                rpu.convert_with_mode(ConversionMode::To81).ok()?;
                rpu.write_hevc_unspec62_nalu().ok()
            }))
            .ok()
            .flatten()
        };
        self.last = Some((unit.to_vec(), made.clone()));
        made
    }
}
