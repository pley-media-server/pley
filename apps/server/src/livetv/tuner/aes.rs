//! Whole HLS segments encrypted with an identity key (RFC 8216, section 5).

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Instant;

use aws_lc_rs::cipher::{AES_128, DecryptionContext, PaddedBlockDecryptingKey, UnboundCipherKey};

use super::{ENCRYPTED, Part, Segments, Tuner, audio, get_segment};

#[derive(Debug, PartialEq)]
pub(super) struct Key {
    uri: String,
    pub(super) iv: Option<[u8; 16]>,
}

/// Each format stays in force until replaced. An unsupported key still
/// marks the segment as encrypted when there's no identity key to use.
#[derive(Default)]
pub(super) struct PlaylistKeys<'a>(HashMap<&'a str, Option<Arc<Key>>>);

impl<'a> PlaylistKeys<'a> {
    pub(super) fn update(&mut self, mut attrs: &'a str) -> Result<(), &'static str> {
        if attrs.trim_end().ends_with(',') {
            return Err(ENCRYPTED);
        }
        let (mut method, mut uri, mut iv, mut format, mut versions) = (None, None, None, None, None);
        while !attrs.is_empty() {
            let (name, value, next) = audio::split_attribute(attrs).ok_or(ENCRYPTED)?;
            attrs = next;
            let field = match name {
                "METHOD" => &mut method,
                "URI" => &mut uri,
                "IV" => &mut iv,
                "KEYFORMAT" => &mut format,
                "KEYFORMATVERSIONS" => &mut versions,
                "" => return Err(ENCRYPTED),
                _ if name.contains(',') => return Err(ENCRYPTED),
                _ => continue,
            };
            if field.replace(value).is_some() {
                return Err(ENCRYPTED);
            }
        }
        let method = method.filter(|v| !v.is_empty()).ok_or(ENCRYPTED)?;
        if method == "NONE" {
            if uri.or(iv).or(format).or(versions).is_some() {
                return Err(ENCRYPTED);
            }
            self.0.clear();
            return Ok(());
        }
        let uri = uri.filter(|v| !v.is_empty()).ok_or(ENCRYPTED)?;
        let iv = iv.map(|v| parse_iv(v).ok_or(ENCRYPTED)).transpose()?;
        let format = format.unwrap_or("identity");
        let supported = format == "identity"
            && method == "AES-128"
            && versions.is_none_or(|list| list.split('/').any(|v| v == "1"));
        self.0.insert(format, supported.then(|| Arc::new(Key { uri: uri.to_owned(), iv })));
        Ok(())
    }

    pub(super) fn current(&self) -> Result<Option<Arc<Key>>, &'static str> {
        match self.0.get("identity") {
            Some(Some(key)) => Ok(Some(key.clone())),
            None if self.0.is_empty() => Ok(None),
            _ => Err(ENCRYPTED),
        }
    }
}

impl Key {
    fn iv(&self, sequence: u64) -> [u8; 16] {
        self.iv.unwrap_or_else(|| u128::from(sequence).to_be_bytes())
    }
}

fn parse_iv(text: &str) -> Option<[u8; 16]> {
    let hex = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X"))?;
    if hex.len() > 32 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u128::from_str_radix(hex, 16).ok().map(u128::to_be_bytes)
}

/// A few recent keys per rendition, kept across playlist refreshes.
#[derive(Default)]
pub(super) struct Keys(VecDeque<(url::Url, [u8; 16])>);

pub(super) struct Cipher {
    key: [u8; 16],
    iv: [u8; 16],
}

impl Segments {
    pub(super) async fn cipher(
        &mut self,
        tuner: &Tuner,
        http: &reqwest::Client,
        key: Option<&Key>,
        sequence: u64,
        by: Instant,
    ) -> Result<Option<Cipher>, String> {
        let Some(key) = key else { return Ok(None) };
        let url = self.at(&key.uri)?;
        let keys = &mut self.keys.0;
        let bytes = if let Some((_, bytes)) = keys.iter().find(|(at, _)| *at == url) {
            *bytes
        } else {
            let wait = by.saturating_duration_since(Instant::now());
            let mut coming = get_segment(tuner, http, url.clone(), Part::Key, wait).await?;
            let mut bytes = [0; 16];
            let mut used = 0;
            while let Some(chunk) = coming.chunk().await? {
                let end = used + chunk.len();
                bytes.get_mut(used..end).ok_or(ENCRYPTED)?.copy_from_slice(&chunk);
                used = end;
            }
            if used != bytes.len() {
                return Err(ENCRYPTED.into());
            }
            if keys.len() == 8 {
                keys.pop_front();
            }
            keys.push_back((url, bytes));
            bytes
        };
        Ok(Some(Cipher { key: bytes, iv: key.iv(sequence) }))
    }
}

impl Cipher {
    pub(super) fn decrypt(self, data: &mut Vec<u8>) -> Result<(), String> {
        let context = DecryptionContext::Iv128(self.iv.into());
        let len = UnboundCipherKey::new(&AES_128, &self.key)
            .and_then(PaddedBlockDecryptingKey::cbc_pkcs7)
            .and_then(|key| key.decrypt(data, context))
            .map_err(|_| ENCRYPTED)?
            .len();
        data.truncate(len);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_iv_is_at_most_128_bits_in_hex() {
        assert_eq!(parse_iv("0Xabc"), Some(0xabcu128.to_be_bytes()));
        assert_eq!(
            parse_iv("0xFFEEDDCCBBAA99887766554433221100"),
            Some(0xffeeddccbbaa99887766554433221100u128.to_be_bytes())
        );
        for bad in ["", "0x", "12", "0x+1", "0xgg", "0x000000000000000000000000000000000"] {
            assert_eq!(parse_iv(bad), None);
        }
    }

    #[test]
    fn without_an_iv_the_sequence_is_big_endian() {
        let mut keys = PlaylistKeys::default();
        keys.update(r#"METHOD=AES-128,URI="key""#).unwrap();
        let key = keys.current().unwrap().unwrap();
        assert_eq!(key.iv(0x0102030405060708), [0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8]);
    }
}
