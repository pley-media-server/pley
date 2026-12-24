//! Checking what a browser hands over from a passkey (W3C Web
//! Authentication, Level 2 and 3): a new credential's attestation, and an
//! assertion signed with one. Pure functions: [`super::passkeys`] keeps the
//! challenges and credentials.
//!
//! * Attestation is asked as `none` and its statement isn't read: Pley
//!   needs to know a key, not who made the authenticator.
//! * Keys are ES256 (COSE -7: EC2 on P-256, a point checked to be on the
//!   curve) and RS256 (COSE -257: RSA of 2048 to 8192 bits). Signatures
//!   are checked with ring: DER ECDSA or PKCS #1 v1.5 over
//!   `authenticatorData ‖ SHA-256(clientDataJSON)`.
//! * The page's origin must be one of the server's public addresses, and
//!   the RP ID its host ([`crate::sign_in`]); `crossOrigin` must be false.
//! * Authenticator data is read to its last byte: its flags, counter,
//!   attested credential and extensions, nothing more after them.

use num_bigint::BigUint;
use ring::signature::{self, UnparsedPublicKey};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::cbor::{self, Value};

/// COSE algorithm ES256: ECDSA on P-256 with SHA-256.
pub const ES256: i64 = -7;
/// COSE algorithm RS256: RSASSA-PKCS1-v1_5 with SHA-256.
pub const RS256: i64 = -257;
/// The algorithms Pley asks for, in its order of preference.
pub const ALGORITHMS: [i64; 2] = [ES256, RS256];

/// The longest credential id (WebAuthn Level 3, §5.8.3).
pub const MAX_CREDENTIAL_ID: usize = 1023;
/// What a client hands over is read up to these sizes (bytes, decoded).
const MAX_CLIENT_DATA: usize = 4096;
const MAX_AUTHENTICATOR_DATA: usize = 16 * 1024;
const MAX_ATTESTATION: usize = 64 * 1024;
const MAX_SIGNATURE: usize = 1024;

// Authenticator data flags (§6.1).
const UP: u8 = 0x01;
const UV: u8 = 0x04;
const BE: u8 = 0x08;
const BS: u8 = 0x10;
const AT: u8 = 0x40;
const ED: u8 = 0x80;

/// Why a passkey's answer was refused, for the log and the tests; the person
/// is told only that the passkey didn't work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub &'static str);

impl From<cbor::Error> for Refused {
    fn from(err: cbor::Error) -> Self {
        Refused(err.0)
    }
}

/// A public key, as read from its COSE form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublicKey {
    /// The uncompressed point, `04 ‖ x ‖ y`.
    Es256([u8; 65]),
    /// The modulus and exponent, big-endian without leading zeros.
    Rs256 { n: Vec<u8>, e: Vec<u8> },
}

impl PublicKey {
    /// The COSE algorithm.
    pub fn algorithm(&self) -> i64 {
        match self {
            PublicKey::Es256(_) => ES256,
            PublicKey::Rs256 { .. } => RS256,
        }
    }

    /// The key in a COSE_Key (`cose`, CBOR), which must be ES256 or RS256
    /// and well formed: its `kty`, `alg` and `crv` agree, an EC2 point is on
    /// P-256, an RSA modulus has 2048 to 8192 bits.
    pub fn from_cose(cose: &Value) -> Result<PublicKey, Refused> {
        let int = |label: i64| cose.get_int(label).and_then(Value::as_i64);
        let bytes = |label: i64| cose.get_int(label).and_then(Value::as_bytes);
        if !matches!(cose, Value::Map(_)) {
            return Err(Refused("the public key isn't a COSE key"));
        }
        match (int(1), int(3)) {
            // kty EC2, alg ES256: crv P-256 (-1), x (-2), y (-3).
            (Some(2), Some(ES256)) => {
                if int(-1) != Some(1) {
                    return Err(Refused("an ES256 key must be on P-256"));
                }
                let (Some(x), Some(y)) = (bytes(-2), bytes(-3)) else {
                    return Err(Refused("an EC2 key needs x and y"));
                };
                if x.len() != 32 || y.len() != 32 {
                    return Err(Refused("a P-256 coordinate is 32 bytes"));
                }
                let mut point = [0u8; 65];
                point[0] = 4;
                point[1..33].copy_from_slice(x);
                point[33..].copy_from_slice(y);
                if !on_p256(x, y) {
                    return Err(Refused("the key's point isn't on P-256"));
                }
                Ok(PublicKey::Es256(point))
            }
            // kty RSA, alg RS256: n (-1), e (-2).
            (Some(3), Some(RS256)) => {
                let (Some(n), Some(e)) = (bytes(-1), bytes(-2)) else {
                    return Err(Refused("an RSA key needs n and e"));
                };
                Ok(rsa_key(n, e)?)
            }
            (Some(2 | 3), _) => Err(Refused("the key's type and algorithm don't agree")),
            _ => Err(Refused("only ES256 and RS256 keys are taken")),
        }
    }

    /// Whether `signature` signs `message` under this key.
    pub fn verifies(&self, message: &[u8], signature: &[u8]) -> bool {
        match self {
            PublicKey::Es256(point) => {
                UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_ASN1, point).verify(message, signature).is_ok()
            }
            PublicKey::Rs256 { n, e } => signature::RsaPublicKeyComponents { n, e }
                .verify(&signature::RSA_PKCS1_2048_8192_SHA256, message, signature)
                .is_ok(),
        }
    }
}

/// An RSA key from its modulus and exponent: 2048 to 8192 bits, an odd
/// exponent from 3 to 2³³ − 1 (what ring verifies with).
pub fn rsa_key(n: &[u8], e: &[u8]) -> Result<PublicKey, Refused> {
    let strip = |b: &[u8]| b.iter().position(|&x| x != 0).map_or_else(Vec::new, |i| b[i..].to_vec());
    let (n, e) = (strip(n), strip(e));
    let bits = n.first().map_or(0, |b| n.len() * 8 - b.leading_zeros() as usize);
    if !(2048..=8192).contains(&bits) {
        return Err(Refused("an RSA key must have 2048 to 8192 bits"));
    }
    let exponent = e.iter().try_fold(0u64, |acc, &b| if e.len() > 5 { None } else { Some(acc << 8 | u64::from(b)) });
    if !exponent.is_some_and(|x| (3..(1 << 33)).contains(&x) && x % 2 == 1) {
        return Err(Refused("an RSA exponent must be odd and from 3 to 2^33"));
    }
    Ok(PublicKey::Rs256 { n, e })
}

/// Whether (x, y) is a point of P-256: both below p, and y² = x³ − 3x + b.
pub fn on_p256(x: &[u8], y: &[u8]) -> bool {
    let p = BigUint::parse_bytes(b"ffffffff00000001000000000000000000000000ffffffffffffffffffffffff", 16).unwrap();
    let b = BigUint::parse_bytes(b"5ac635d8aa3a93e7b3ebbd55769886bc651d06b0cc53b0f63bce3c3e27d2604b", 16).unwrap();
    let (x, y) = (BigUint::from_bytes_be(x), BigUint::from_bytes_be(y));
    if x >= p || y >= p {
        return false;
    }
    let left = (&y * &y) % &p;
    let three_x = (BigUint::from(3u8) * &x) % &p;
    let right = ((&x * &x % &p) * &x % &p + &p - three_x + &b) % &p;
    left == right
}

/// Authenticator data (§6.1), read to its end.
#[derive(Debug, Clone)]
pub struct AuthenticatorData {
    pub rp_id_hash: [u8; 32],
    pub flags: u8,
    pub sign_count: u32,
    /// With a new credential (the AT flag).
    pub credential: Option<AttestedCredential>,
}

impl AuthenticatorData {
    pub fn user_present(&self) -> bool {
        self.flags & UP != 0
    }
    pub fn user_verified(&self) -> bool {
        self.flags & UV != 0
    }
    pub fn backup_eligible(&self) -> bool {
        self.flags & BE != 0
    }
    pub fn backed_up(&self) -> bool {
        self.flags & BS != 0
    }
}

/// A new credential in authenticator data.
#[derive(Debug, Clone)]
pub struct AttestedCredential {
    pub id: Vec<u8>,
    /// The COSE key as the authenticator wrote it, kept as is.
    pub public_key_cose: Vec<u8>,
    pub public_key: PublicKey,
}

/// Reads authenticator data: 32 bytes of RP ID hash, the flags, a 4-byte
/// counter, then an attested credential when AT is set (16 bytes of AAGUID,
/// a 2-byte length, the id, its COSE key) and extensions when ED is set,
/// and nothing after them. A backup state without backup eligibility is
/// refused.
pub fn authenticator_data(bytes: &[u8]) -> Result<AuthenticatorData, Refused> {
    if bytes.len() < 37 || bytes.len() > MAX_AUTHENTICATOR_DATA {
        return Err(Refused("authenticator data of the wrong length"));
    }
    let rp_id_hash: [u8; 32] = bytes[..32].try_into().unwrap();
    let flags = bytes[32];
    let sign_count = u32::from_be_bytes(bytes[33..37].try_into().unwrap());
    if flags & BS != 0 && flags & BE == 0 {
        return Err(Refused("backed up but not backup eligible"));
    }
    let mut rest = &bytes[37..];
    let credential = if flags & AT != 0 {
        if rest.len() < 18 {
            return Err(Refused("attested credential data cut short"));
        }
        let length = usize::from(u16::from_be_bytes([rest[16], rest[17]]));
        rest = &rest[18..];
        if length == 0 || length > MAX_CREDENTIAL_ID || rest.len() < length {
            return Err(Refused("a credential id of the wrong length"));
        }
        let id = rest[..length].to_vec();
        rest = &rest[length..];
        let (cose, used) = cbor::decode_prefix(rest)?;
        let public_key_cose = rest[..used].to_vec();
        rest = &rest[used..];
        Some(AttestedCredential { id, public_key: PublicKey::from_cose(&cose)?, public_key_cose })
    } else {
        None
    };
    if flags & ED != 0 {
        let (extensions, used) = cbor::decode_prefix(rest)?;
        if !matches!(extensions, Value::Map(_)) {
            return Err(Refused("extensions must be a map"));
        }
        rest = &rest[used..];
    }
    if !rest.is_empty() {
        return Err(Refused("bytes after the authenticator data"));
    }
    Ok(AuthenticatorData { rp_id_hash, flags, sign_count, credential })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClientData {
    #[serde(rename = "type")]
    kind: String,
    challenge: String,
    origin: String,
    #[serde(default)]
    cross_origin: Option<bool>,
    #[serde(default)]
    top_origin: Option<String>,
}

/// Checks `clientDataJSON` (§5.8.1) for a ceremony of `kind`
/// (`webauthn.create` or `webauthn.get`) with `challenge`, at `origin`
/// exactly; JSON naming a member twice is refused.
fn client_data(json: &[u8], kind: &str, challenge: &[u8], origin: &str) -> Result<(), Refused> {
    if json.len() > MAX_CLIENT_DATA {
        return Err(Refused("client data too long"));
    }
    let data: ClientData = serde_json::from_slice(json).map_err(|_| Refused("client data isn't the JSON expected"))?;
    if data.kind != kind {
        return Err(Refused("client data of another ceremony"));
    }
    if base64url(&data.challenge).as_deref() != Some(challenge) {
        return Err(Refused("another challenge"));
    }
    if data.origin != origin {
        return Err(Refused("another origin"));
    }
    if data.cross_origin.unwrap_or(false) || data.top_origin.is_some() {
        return Err(Refused("a page in another site's frame"));
    }
    Ok(())
}

/// Base64url without padding, as WebAuthn's JSON writes bytes: `None` for
/// anything else (padding, `+`, `/`, white space).
pub fn base64url(text: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(text).ok()
}

/// What a new credential's ceremony must match.
pub struct Expected<'a> {
    pub challenge: &'a [u8],
    /// The public address the ceremony began at.
    pub origin: &'a str,
    /// Its host.
    pub rp_id: &'a str,
}

/// A credential to keep.
#[derive(Debug, Clone)]
pub struct NewCredential {
    pub id: Vec<u8>,
    pub public_key_cose: Vec<u8>,
    pub algorithm: i64,
    pub sign_count: u32,
    pub backup_eligible: bool,
    pub backed_up: bool,
}

/// Checks a new credential (§7.1): `client_data_json` and
/// `attestation_object` as the browser gave them, the credential's `id`
/// as the browser named it. The person was present and verified.
pub fn registration(
    id: &[u8],
    client_data_json: &[u8],
    attestation_object: &[u8],
    expected: &Expected<'_>,
) -> Result<NewCredential, Refused> {
    client_data(client_data_json, "webauthn.create", expected.challenge, expected.origin)?;
    if attestation_object.len() > MAX_ATTESTATION {
        return Err(Refused("attestation object too long"));
    }
    let object = cbor::decode(attestation_object)?;
    if object.get_text("fmt").and_then(Value::as_text).is_none()
        || !matches!(object.get_text("attStmt"), Some(Value::Map(_)))
    {
        return Err(Refused("not an attestation object"));
    }
    let auth_data = object.get_text("authData").and_then(Value::as_bytes).ok_or(Refused("no authenticator data"))?;
    let data = authenticator_data(auth_data)?;
    if data.rp_id_hash != sha256(expected.rp_id.as_bytes()) {
        return Err(Refused("made for another RP ID"));
    }
    if !data.user_present() || !data.user_verified() {
        return Err(Refused("the person wasn't present and verified"));
    }
    let credential = data.credential.as_ref().ok_or(Refused("no credential"))?;
    if credential.id != id {
        return Err(Refused("the credential isn't the one named"));
    }
    Ok(NewCredential {
        id: credential.id.clone(),
        public_key_cose: credential.public_key_cose.clone(),
        algorithm: credential.public_key.algorithm(),
        sign_count: data.sign_count,
        backup_eligible: data.backup_eligible(),
        backed_up: data.backed_up(),
    })
}

/// A credential as kept, for an assertion.
pub struct Stored<'a> {
    pub public_key_cose: &'a [u8],
    pub rp_id: &'a str,
    pub backup_eligible: bool,
}

/// What an assertion tells once checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asserted {
    pub sign_count: u32,
    pub backed_up: bool,
}

/// Checks an assertion (§7.2) of `stored`: the client data, at the
/// ceremony's origin, whose host must be the credential's RP ID; the
/// authenticator data for that RP ID, the person present and verified,
/// backup eligibility unchanged and no new credential in it; and the
/// signature. The counter is the caller's, against what it keeps.
pub fn assertion(
    client_data_json: &[u8],
    authenticator_data_bytes: &[u8],
    signature: &[u8],
    stored: &Stored<'_>,
    expected: &Expected<'_>,
) -> Result<Asserted, Refused> {
    if expected.rp_id != stored.rp_id {
        return Err(Refused("the passkey is for another address"));
    }
    client_data(client_data_json, "webauthn.get", expected.challenge, expected.origin)?;
    if signature.is_empty() || signature.len() > MAX_SIGNATURE {
        return Err(Refused("a signature of the wrong length"));
    }
    let data = authenticator_data(authenticator_data_bytes)?;
    if data.rp_id_hash != sha256(stored.rp_id.as_bytes()) {
        return Err(Refused("signed for another RP ID"));
    }
    if data.credential.is_some() {
        return Err(Refused("an assertion carries no new credential"));
    }
    if !data.user_present() || !data.user_verified() {
        return Err(Refused("the person wasn't present and verified"));
    }
    if data.backup_eligible() != stored.backup_eligible {
        return Err(Refused("backup eligibility changed"));
    }
    let key = PublicKey::from_cose(&cbor::decode(stored.public_key_cose)?)?;
    let mut message = authenticator_data_bytes.to_vec();
    message.extend_from_slice(&sha256(client_data_json));
    if !key.verifies(&message, signature) {
        return Err(Refused("the signature doesn't verify"));
    }
    Ok(Asserted { sign_count: data.sign_count, backed_up: data.backed_up() })
}

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair};

    use crate::sign_in::cbor::{encode, int};

    pub const ORIGIN: &str = "https://media.example.com";
    pub const RP_ID: &str = "media.example.com";

    /// A software authenticator holding one P-256 key.
    pub struct Authenticator {
        pub key: EcdsaKeyPair,
        pub id: Vec<u8>,
        pub flags: u8,
        pub count: u32,
    }

    impl Authenticator {
        pub fn new() -> Self {
            let rng = SystemRandom::new();
            let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
            let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).unwrap();
            Authenticator { key, id: vec![9; 16], flags: UP | UV, count: 0 }
        }

        pub fn cose(&self) -> Vec<u8> {
            let point = self.key.public_key().as_ref();
            encode(&Value::Map(vec![
                (int(1), int(2)),
                (int(3), int(ES256)),
                (int(-1), int(1)),
                (int(-2), Value::Bytes(point[1..33].to_vec())),
                (int(-3), Value::Bytes(point[33..].to_vec())),
            ]))
        }

        pub fn client_data(kind: &str, challenge: &[u8], origin: &str) -> Vec<u8> {
            use base64::Engine;
            let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(challenge);
            format!(r#"{{"type":"{kind}","challenge":"{challenge}","origin":"{origin}","crossOrigin":false}}"#)
                .into_bytes()
        }

        /// `(clientDataJSON, attestationObject)` of a new credential.
        pub fn register(&self, challenge: &[u8], origin: &str, rp_id: &str) -> (Vec<u8>, Vec<u8>) {
            let mut data = sha256(rp_id.as_bytes()).to_vec();
            data.push(self.flags | AT);
            data.extend(self.count.to_be_bytes());
            data.extend([0u8; 16]);
            data.extend((self.id.len() as u16).to_be_bytes());
            data.extend(&self.id);
            data.extend(self.cose());
            let object = Value::Map(vec![
                (Value::Text("fmt".into()), Value::Text("none".into())),
                (Value::Text("attStmt".into()), Value::Map(vec![])),
                (Value::Text("authData".into()), Value::Bytes(data)),
            ]);
            (Self::client_data("webauthn.create", challenge, origin), encode(&object))
        }

        /// `(clientDataJSON, authenticatorData, signature)` of an assertion.
        pub fn assert(&self, challenge: &[u8], origin: &str, rp_id: &str) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
            let client = Self::client_data("webauthn.get", challenge, origin);
            let mut data = sha256(rp_id.as_bytes()).to_vec();
            data.push(self.flags);
            data.extend(self.count.to_be_bytes());
            let signature = self.sign(&data, &client);
            (client, data, signature)
        }

        pub fn sign(&self, data: &[u8], client: &[u8]) -> Vec<u8> {
            let mut message = data.to_vec();
            message.extend(sha256(client));
            self.key.sign(&SystemRandom::new(), &message).unwrap().as_ref().to_vec()
        }
    }

    fn expected(challenge: &[u8]) -> Expected<'_> {
        Expected { challenge, origin: ORIGIN, rp_id: RP_ID }
    }

    fn registered(authenticator: &Authenticator) -> NewCredential {
        let (client, object) = authenticator.register(&[1; 32], ORIGIN, RP_ID);
        registration(&authenticator.id, &client, &object, &expected(&[1; 32])).unwrap()
    }

    #[test]
    fn a_new_passkey_is_checked_and_kept() {
        let authenticator = Authenticator::new();
        let new = registered(&authenticator);
        assert_eq!((new.algorithm, new.id.as_slice()), (ES256, authenticator.id.as_slice()));
        assert_eq!(new.public_key_cose, authenticator.cose());

        let (client, object) = authenticator.register(&[1; 32], ORIGIN, RP_ID);
        let refused = |client: &[u8], object: &[u8], expected: &Expected<'_>| {
            registration(&authenticator.id, client, object, expected).unwrap_err()
        };
        // Another challenge, origin, RP ID or ceremony.
        assert_eq!(refused(&client, &object, &expected(&[2; 32])), Refused("another challenge"));
        let other = Expected { challenge: &[1; 32], origin: "https://evil.example", rp_id: RP_ID };
        assert_eq!(refused(&client, &object, &other), Refused("another origin"));
        let other = Expected { challenge: &[1; 32], origin: ORIGIN, rp_id: "evil.example" };
        assert_eq!(refused(&client, &object, &other), Refused("made for another RP ID"));
        let get = Authenticator::client_data("webauthn.get", &[1; 32], ORIGIN);
        assert_eq!(refused(&get, &object, &expected(&[1; 32])), Refused("client data of another ceremony"));
        // Another credential named.
        assert!(registration(&[1; 16], &client, &object, &expected(&[1; 32])).is_err());
        // A frame of another site.
        let framed = String::from_utf8(client.clone()).unwrap().replace("false", "true");
        assert!(refused(framed.as_bytes(), &object, &expected(&[1; 32])).0.contains("frame"));
        // A member twice.
        let twice = String::from_utf8(client.clone()).unwrap().replace("{", r#"{"type":"webauthn.create","#);
        assert!(registration(&authenticator.id, twice.as_bytes(), &object, &expected(&[1; 32])).is_err());
        // Without user verification.
        let mut lazy = Authenticator::new();
        lazy.flags = UP;
        let (client, object) = lazy.register(&[1; 32], ORIGIN, RP_ID);
        assert!(registration(&lazy.id, &client, &object, &expected(&[1; 32])).is_err());
        // Trailing bytes, cut short.
        let (client, object) = authenticator.register(&[1; 32], ORIGIN, RP_ID);
        assert!(
            registration(&authenticator.id, &client, &[object.clone(), vec![0]].concat(), &expected(&[1; 32])).is_err()
        );
        assert!(registration(&authenticator.id, &client, &object[..object.len() - 1], &expected(&[1; 32])).is_err());
    }

    #[test]
    fn an_assertion_is_checked_against_its_passkey() {
        let mut authenticator = Authenticator::new();
        let new = registered(&authenticator);
        let stored = Stored { public_key_cose: &new.public_key_cose, rp_id: RP_ID, backup_eligible: false };
        authenticator.count = 5;
        let (client, data, signature) = authenticator.assert(&[3; 32], ORIGIN, RP_ID);
        let asserted = assertion(&client, &data, &signature, &stored, &expected(&[3; 32])).unwrap();
        assert_eq!(asserted, Asserted { sign_count: 5, backed_up: false });

        let check = |client: &[u8], data: &[u8], signature: &[u8]| {
            assertion(client, data, signature, &stored, &expected(&[3; 32])).unwrap_err()
        };
        // A bad signature, another challenge, origin, type.
        let mut bad = signature.clone();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        assert_eq!(check(&client, &data, &bad), Refused("the signature doesn't verify"));
        let other = Authenticator::client_data("webauthn.get", &[4; 32], ORIGIN);
        assert_eq!(check(&other, &data, &authenticator.sign(&data, &other)), Refused("another challenge"));
        let other = Authenticator::client_data("webauthn.get", &[3; 32], "https://evil.example");
        assert_eq!(check(&other, &data, &authenticator.sign(&data, &other)), Refused("another origin"));
        let other = Authenticator::client_data("webauthn.create", &[3; 32], ORIGIN);
        assert_eq!(
            check(&other, &data, &authenticator.sign(&data, &other)),
            Refused("client data of another ceremony")
        );
        // Another RP ID: as stored, and as signed.
        let elsewhere = Expected { challenge: &[3; 32], origin: "https://pley.example.net", rp_id: "pley.example.net" };
        assert!(assertion(&client, &data, &signature, &stored, &elsewhere).is_err());
        let (client2, data2, signature2) = authenticator.assert(&[3; 32], ORIGIN, "evil.example");
        assert_eq!(check(&client2, &data2, &signature2), Refused("signed for another RP ID"));
        // Without user verification, or presence.
        for flags in [UP, UV] {
            authenticator.flags = flags;
            let (client, data, signature) = authenticator.assert(&[3; 32], ORIGIN, RP_ID);
            assert_eq!(check(&client, &data, &signature), Refused("the person wasn't present and verified"));
        }
        // Backup eligibility changed; backed up without it.
        authenticator.flags = UP | UV | BE;
        let (client, data, signature) = authenticator.assert(&[3; 32], ORIGIN, RP_ID);
        assert_eq!(check(&client, &data, &signature), Refused("backup eligibility changed"));
        authenticator.flags = UP | UV | BS;
        let (client, data, signature) = authenticator.assert(&[3; 32], ORIGIN, RP_ID);
        assert_eq!(check(&client, &data, &signature), Refused("backed up but not backup eligible"));
        // Truncated or trailing authenticator data.
        authenticator.flags = UP | UV;
        let (client, data, _) = authenticator.assert(&[3; 32], ORIGIN, RP_ID);
        let longer = [data.clone(), vec![0]].concat();
        assert_eq!(
            check(&client, &longer, &authenticator.sign(&longer, &client)),
            Refused("bytes after the authenticator data")
        );
        let shorter = &data[..36];
        assert!(check(&client, shorter, &authenticator.sign(shorter, &client)).0.contains("length"));
    }

    #[test]
    fn keys_are_es256_on_the_curve_or_rs256_of_2048_bits() {
        // RFC 7515, Appendix A.3's key is on P-256; moved by one, it isn't.
        let x = base64url("f83OJ3D2xF1Bg8vub9tLe1gHMzV76e8Tus9uPHvRVEU").unwrap();
        let y = base64url("x_FEzRu9m36HLN_tue659LNpXW6pCyStikYjKIWI5a0").unwrap();
        assert!(on_p256(&x, &y));
        let mut off = y.clone();
        off[31] ^= 1;
        assert!(!on_p256(&x, &off));
        let ec = |kty: i64, alg: i64, crv: i64, y: &[u8]| {
            Value::Map(vec![
                (int(1), int(kty)),
                (int(3), int(alg)),
                (int(-1), int(crv)),
                (int(-2), Value::Bytes(x.clone())),
                (int(-3), Value::Bytes(y.to_vec())),
            ])
        };
        assert!(matches!(PublicKey::from_cose(&ec(2, ES256, 1, &y)), Ok(PublicKey::Es256(_))));
        assert!(PublicKey::from_cose(&ec(2, ES256, 1, &off)).is_err(), "off the curve");
        assert!(PublicKey::from_cose(&ec(2, ES256, 2, &y)).is_err(), "P-384");
        assert!(PublicKey::from_cose(&ec(2, RS256, 1, &y)).is_err(), "type and algorithm disagree");
        assert!(PublicKey::from_cose(&ec(2, -8, 1, &y)).is_err(), "EdDSA isn't taken");
        assert!(PublicKey::from_cose(&ec(1, ES256, 1, &y)).is_err(), "OKP");

        // RFC 7515, Appendix A.2's key has 2048 bits; one of 1024 is refused.
        let n = base64url(RFC7515_N).unwrap();
        let rsa = |n: &[u8]| {
            Value::Map(vec![
                (int(1), int(3)),
                (int(3), int(RS256)),
                (int(-1), Value::Bytes(n.to_vec())),
                (int(-2), Value::Bytes(vec![1, 0, 1])),
            ])
        };
        assert!(matches!(PublicKey::from_cose(&rsa(&n)), Ok(PublicKey::Rs256 { .. })));
        assert_eq!(PublicKey::from_cose(&rsa(&n[..128])), Err(Refused("an RSA key must have 2048 to 8192 bits")));
        assert!(rsa_key(&n, &[2]).is_err(), "an even exponent");
        assert!(rsa_key(&n, &[1]).is_err(), "an exponent of 1");
        assert!(rsa_key(&n, &[]).is_err(), "no exponent");
        assert!(rsa_key(&n, &[1, 0, 0, 0, 0, 1]).is_err(), "an exponent over 2^33");
        for nothing in [&[][..], &[0], &[0; 256]] {
            assert_eq!(rsa_key(nothing, &[1, 0, 1]), Err(Refused("an RSA key must have 2048 to 8192 bits")));
        }
    }

    /// RFC 7515, Appendix A.2: the RSA key's modulus.
    pub const RFC7515_N: &str = "ofgWCuLjybRlzo0tZWJjNiuSfb4p4fAkd_wWJcyQoTbji9k0l8W26mPddxHmfHQp-Vaw-4qPCJrcS2mJPMEzP1Pt0Bm4d4QlL-yRT-SFd2lZS-pCgNMsD1W_YpRPEwOWvG6b32690r2jZ47soMZo9wGzjb_7OMg0LOL-bSf63kpaSHSXndS5z5rexMdbBYUsLA9e-KXBdQOS-UTo7WTBEMa2R2CapHg665xsmtdVMTBQY4uDZlxvb3qCo5ZwKh9kG4LT6_I5IhlJH7aGhyxXFvUK-DWNmoudF8NAco9_h9iaGNj8q2ethFkMLs91kzk2PAcDTW9gb54h4FRWyuXpoQ";

    #[test]
    fn known_answers_verify() {
        // RFC 7515, Appendix A.2: RS256 over the JWS signing input.
        let input = b"eyJhbGciOiJSUzI1NiJ9.eyJpc3MiOiJqb2UiLA0KICJleHAiOjEzMDA4MTkzODAsDQogImh0dHA6Ly9leGFtcGxlLmNvbS9pc19yb290Ijp0cnVlfQ";
        let signature = base64url("cC4hiUPoj9Eetdgtv3hF80EGrhuB__dzERat0XF9g2VtQgr9PJbu3XOiZj5RZmh7AAuHIm4Bh-0Qc_lF5YKt_O8W2Fp5jujGbds9uJdbF9CUAr7t1dnZcAcQjbKBYNX4BAynRFdiuB--f_nZLgrnbyTyWzO75vRK5h6xBArLIARNPvkSjtQBMHlb1L07Qe7K0GarZRmB_eSN9383LcOLn6_dO--xi12jzDwusC-eOkHWEsqtFZESc6BfI7noOPqvhJ1phCnvWh6IeYI2w9QOYEUipUTI8np6LbgGY9Fs98rqVt5AXLIhWkWywlVmtVrBp0igcN_IoypGlUPQGe77Rw").unwrap();
        let key = rsa_key(&base64url(RFC7515_N).unwrap(), &[1, 0, 1]).unwrap();
        assert!(key.verifies(input, &signature));
        assert!(!key.verifies(b"another input", &signature));

        // RFC 6979, A.2.5: P-256, SHA-256, "sample", as DER.
        let x = hex::decode("60fed4ba255a9d31c961eb74c6356d68c049b8923b61fa6ce669622e60f29fb6").unwrap();
        let y = hex::decode("7903fe1008b8bc99a41ae9e95628bc64f2f1b20c2d7e9f5177a3c294d4462299").unwrap();
        assert!(on_p256(&x, &y));
        let r = hex::decode("efd48b2aacb6a8fd1140dd9cd45e81d69d2c877b56aaf991c34d0ea84eaf3716").unwrap();
        let s = hex::decode("f7cb1c942d657c41d436c7a1b6e29f65f3e900dbb9aff4064dc4ab2f843acda8").unwrap();
        let der = der_signature(&r, &s);
        let mut point = [4u8; 65];
        point[1..33].copy_from_slice(&x);
        point[33..].copy_from_slice(&y);
        let key = PublicKey::Es256(point);
        assert!(key.verifies(b"sample", &der));
        assert!(!key.verifies(b"test", &der));
    }

    #[test]
    fn any_answer_reads() {
        use crate::fuzz::{self, Bytes};
        let authenticator = Authenticator::new();
        let (_, object) = authenticator.register(&[1; 32], ORIGIN, RP_ID);
        let (_, data, _) = authenticator.assert(&[1; 32], ORIGIN, RP_ID);
        let cose = authenticator.cose();
        let input = move |rng: &mut fuzz::Rng| {
            Bytes(match rng.below(4) {
                0 => rng.bytes(2048),
                1 => rng.mutate(&object),
                2 => rng.mutate(&data),
                _ => rng.mutate(&cose),
            })
        };
        let limit = |input: &Bytes| (1 << 20) + 64 * input.0.len();
        fuzz::check("passkey answers", 3000, input, limit, |input| {
            let _ = cbor::decode(&input.0);
            let _ = authenticator_data(&input.0);
            if let Ok(value) = cbor::decode(&input.0) {
                let _ = PublicKey::from_cose(&value);
                if let Some(data) = value.get_text("authData").and_then(Value::as_bytes) {
                    let _ = authenticator_data(data);
                }
            }
            let stored = Stored { public_key_cose: &input.0, rp_id: RP_ID, backup_eligible: false };
            let client = Authenticator::client_data("webauthn.get", &[1; 32], ORIGIN);
            let _ = assertion(&client, &input.0, &input.0, &stored, &expected(&[1; 32]));
        });
    }

    /// An ECDSA signature (r, s) in DER.
    fn der_signature(r: &[u8], s: &[u8]) -> Vec<u8> {
        let integer = |v: &[u8]| {
            let mut v = v.to_vec();
            if v[0] & 0x80 != 0 {
                v.insert(0, 0);
            }
            [vec![0x02, v.len() as u8], v].concat()
        };
        let body = [integer(r), integer(s)].concat();
        [vec![0x30, body.len() as u8], body].concat()
    }
}
