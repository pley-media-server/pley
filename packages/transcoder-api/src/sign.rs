//! Signed requests: how a server proves it holds a transcoder's token
//! without sending it.
//!
//! A transcoder on another computer is reached over the network, often in
//! plain HTTP. A token sent as it is (`Authorization: Bearer`) can be read
//! on the way and used from then on. A signed request carries a MAC made
//! with the token instead:
//!
//! ```text
//! Authorization: Pley-HMAC-SHA256 t=<unix seconds>,n=<nonce>,b=<body's SHA-256>,sig=<MAC>
//! ```
//!
//! The MAC is HMAC-SHA256, keyed with a key derived from the token, over
//! the time, the nonce, the method, the request's target (its path and
//! query) and its body's hash. The transcoder answers one only within
//! [`WINDOW_SECS`] of its own clock, and each nonce once, so a request read
//! on the way can't be sent again. What is sent and answered stays
//! readable: only TLS (a reverse proxy, a VPN) hides that.

use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};

/// The `Authorization` scheme of a signed request.
pub const SCHEME: &str = "Pley-HMAC-SHA256";

/// How far a signed request's time may be from the transcoder's clock, in
/// seconds, either way: computers' clocks differ, and a request takes a
/// moment to arrive.
pub const WINDOW_SECS: u64 = 120;

/// The most a signed request's body may hold: the transcoder reads it
/// whole to check its hash. A job's request with its media's description
/// is some tens of kilobytes.
pub const BODY_MAX: usize = 4 << 20;

/// The label the MAC's key is derived from the token with, so the token
/// itself keys nothing.
const KEY_LABEL: &[u8] = b"pley transcoder request v1";

/// What a signed request's `Authorization` header says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signed {
    /// When it was signed, in unix seconds.
    pub t: u64,
    /// Random, 32 hexadecimal digits: one request's alone.
    pub nonce: String,
    /// The body's SHA-256, in hexadecimal.
    pub body: String,
    /// The MAC, in hexadecimal.
    pub sig: String,
}

/// `body`'s SHA-256, as [`Signed::body`] carries it.
pub fn body_hash(body: &[u8]) -> String {
    hex::encode(Sha256::digest(body))
}

fn mac(token: &str, t: u64, nonce: &str, method: &str, target: &str, body: &str) -> Hmac<Sha256> {
    let mut key = Hmac::<Sha256>::new_from_slice(token.as_bytes()).expect("HMAC takes a key of any length");
    key.update(KEY_LABEL);
    let key = key.finalize().into_bytes();
    let mut mac = Hmac::<Sha256>::new_from_slice(&key).expect("HMAC takes a key of any length");
    // One line each: no part can run into the next.
    for part in ["v1", &t.to_string(), nonce, method, target, body] {
        mac.update(part.as_bytes());
        mac.update(b"\n");
    }
    mac
}

/// The `Authorization` header of a request signed with `token` at `t`
/// (unix seconds): `method` in capitals, `target` its path and query as
/// the transcoder receives them, `body` what it sends (empty for none).
pub fn header(token: &str, t: u64, nonce: [u8; 16], method: &str, target: &str, body: &[u8]) -> String {
    let (nonce, body) = (hex::encode(nonce), body_hash(body));
    let sig = hex::encode(mac(token, t, &nonce, method, target, &body).finalize().into_bytes());
    format!("{SCHEME} t={t},n={nonce},b={body},sig={sig}")
}

/// What `header`, an `Authorization` header, says, when it is a signed
/// request's and well formed: each part once, of the length it has.
pub fn parse(header: &str) -> Option<Signed> {
    let parts = header.strip_prefix(SCHEME)?.strip_prefix(' ')?;
    let (mut t, mut nonce, mut body, mut sig) = (None, None, None, None);
    for part in parts.split(',') {
        let (name, value) = part.split_once('=')?;
        let slot = match name {
            "t" => &mut t,
            "n" => &mut nonce,
            "b" => &mut body,
            "sig" => &mut sig,
            _ => return None,
        };
        if slot.replace(value).is_some() {
            return None;
        }
    }
    let hexadecimal = |value: &str, len: usize| value.len() == len && value.bytes().all(|b| b.is_ascii_hexdigit());
    let (t, nonce, body, sig) = (t?, nonce?, body?, sig?);
    if t.is_empty() || t.len() > 12 || !t.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if !hexadecimal(nonce, 32) || !hexadecimal(body, 64) || !hexadecimal(sig, 64) {
        return None;
    }
    Some(Signed { t: t.parse().ok()?, nonce: nonce.to_owned(), body: body.to_owned(), sig: sig.to_owned() })
}

/// Whether `signed` was made with `token` for this `method` and `target`:
/// the MAC alone, compared in constant time. Its time, its nonce and its
/// body's hash are the caller's to check, after this.
pub fn verify(token: &str, signed: &Signed, method: &str, target: &str) -> bool {
    let Ok(sig) = hex::decode(&signed.sig) else { return false };
    mac(token, signed.t, &signed.nonce, method, target, &signed.body).verify_slice(&sig).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "a-token-of-twenty-chars";

    #[test]
    fn a_signed_request_is_its_own_and_no_other() {
        let header = header(TOKEN, 1_800_000_000, [7; 16], "POST", "/v1/jobs", b"{}");
        let signed = parse(&header).expect("well formed");
        assert_eq!(signed.t, 1_800_000_000);
        assert_eq!(signed.nonce, "07".repeat(16));
        assert_eq!(signed.body, body_hash(b"{}"));
        assert!(verify(TOKEN, &signed, "POST", "/v1/jobs"));
        // Another token, method, target, time, nonce or body: not this request.
        assert!(!verify("another-token-of-chars", &signed, "POST", "/v1/jobs"));
        assert!(!verify(TOKEN, &signed, "DELETE", "/v1/jobs"));
        assert!(!verify(TOKEN, &signed, "POST", "/v1/jobs?x=1"));
        assert!(!verify(TOKEN, &Signed { t: signed.t + 1, ..signed.clone() }, "POST", "/v1/jobs"));
        assert!(!verify(TOKEN, &Signed { nonce: "08".repeat(16), ..signed.clone() }, "POST", "/v1/jobs"));
        assert!(!verify(TOKEN, &Signed { body: body_hash(b"{ }"), ..signed.clone() }, "POST", "/v1/jobs"));
        // The header never carries the token.
        assert!(!header.contains(TOKEN));
    }

    /// The scheme is what both programs speak: a change here is a change
    /// of the protocol.
    #[test]
    fn the_signature_is_the_documented_one() {
        let header = header("0123456789abcdef", 1_700_000_000, [0xab; 16], "GET", "/v1/info", b"");
        assert_eq!(
            header,
            "Pley-HMAC-SHA256 t=1700000000,n=abababababababababababababababab,\
             b=e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855,\
             sig=1c2655657dc6345341e8cd8feb958683d6b8f519f02b5c3c7a81c0704206ceac"
        );
    }

    #[test]
    fn a_malformed_header_is_no_signed_request() {
        let good = header(TOKEN, 1, [1; 16], "GET", "/v1/info", b"");
        assert!(parse(&good).is_some());
        for bad in [
            "Bearer abc".to_owned(),
            good.replace("Pley-HMAC-SHA256 ", "Pley-HMAC-SHA256"),
            good.replace("t=1,", ""),
            good.replace("t=1,", "t=1,t=1,"),
            good.replace("t=1,", "t=-1,"),
            good.replace("t=1,", "t=1,x=2,"),
            good.replace("n=01", "n=0g"),
            format!("{good}00"),
            good[..good.len() - 2].to_owned(),
        ] {
            assert_eq!(parse(&bad), None, "{bad}");
        }
    }
}
