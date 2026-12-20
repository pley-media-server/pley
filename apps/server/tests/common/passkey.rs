//! A software passkey on P-256, answering the server's options as a
//! browser hands its answers over (`PublicKeyCredential.toJSON()`).

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use pley::sign_in::cbor::{Value as Cbor, encode, int};

pub const UP: u8 = 0x01;
pub const UV: u8 = 0x04;
const AT: u8 = 0x40;

pub struct Passkey {
    key: EcdsaKeyPair,
    pub id: Vec<u8>,
    /// The account's user handle, as the server gave it at registration.
    pub handle: Vec<u8>,
    pub flags: u8,
    pub count: u32,
}

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn sha256(bytes: &[u8]) -> Vec<u8> {
    Sha256::digest(bytes).to_vec()
}

impl Passkey {
    pub fn new() -> Self {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).unwrap();
        let mut id = vec![0u8; 16];
        getrandom::fill(&mut id).unwrap();
        Passkey { key, id, handle: Vec::new(), flags: UP | UV, count: 0 }
    }

    fn cose(&self) -> Vec<u8> {
        let point = self.key.public_key().as_ref();
        encode(&Cbor::Map(vec![
            (int(1), int(2)),
            (int(3), int(-7)),
            (int(-1), int(1)),
            (int(-2), Cbor::Bytes(point[1..33].to_vec())),
            (int(-3), Cbor::Bytes(point[33..].to_vec())),
        ]))
    }

    fn client_data(kind: &str, challenge: &str, origin: &str) -> Vec<u8> {
        format!(r#"{{"type":"{kind}","challenge":"{challenge}","origin":"{origin}","crossOrigin":false}}"#).into_bytes()
    }

    /// The answer to `options` (`PublicKeyCredentialCreationOptions`) from a
    /// page at `origin`: `{challenge, credential}`. Keeps the user handle.
    pub fn register(&mut self, options: &Value, origin: &str) -> Value {
        let challenge = options["challenge"].as_str().unwrap();
        let rp_id = options["rp"]["id"].as_str().unwrap();
        self.handle = URL_SAFE_NO_PAD.decode(options["user"]["id"].as_str().unwrap()).unwrap();
        let mut data = sha256(rp_id.as_bytes());
        data.push(self.flags | AT);
        data.extend(self.count.to_be_bytes());
        data.extend([0u8; 16]);
        data.extend((self.id.len() as u16).to_be_bytes());
        data.extend(&self.id);
        data.extend(self.cose());
        let object = Cbor::Map(vec![
            (Cbor::Text("fmt".into()), Cbor::Text("none".into())),
            (Cbor::Text("attStmt".into()), Cbor::Map(vec![])),
            (Cbor::Text("authData".into()), Cbor::Bytes(data)),
        ]);
        json!({
            "challenge": challenge,
            "credential": {
                "id": b64(&self.id),
                "rawId": b64(&self.id),
                "type": "public-key",
                "response": {
                    "clientDataJSON": b64(&Self::client_data("webauthn.create", challenge, origin)),
                    "attestationObject": b64(&encode(&object)),
                },
            },
        })
    }

    /// The answer to `options` (`PublicKeyCredentialRequestOptions`) from a
    /// page at `origin`, signed for `rp_id`; the counter goes up first when
    /// it isn't 0.
    pub fn assert_for(&mut self, options: &Value, origin: &str, rp_id: &str) -> Value {
        if self.count > 0 {
            self.count += 1;
        }
        let challenge = options["challenge"].as_str().unwrap();
        let client = Self::client_data("webauthn.get", challenge, origin);
        let mut data = sha256(rp_id.as_bytes());
        data.push(self.flags);
        data.extend(self.count.to_be_bytes());
        let mut message = data.clone();
        message.extend(sha256(&client));
        let signature = self.key.sign(&SystemRandom::new(), &message).unwrap();
        json!({
            "challenge": challenge,
            "credential": {
                "id": b64(&self.id),
                "rawId": b64(&self.id),
                "type": "public-key",
                "response": {
                    "clientDataJSON": b64(&client),
                    "authenticatorData": b64(&data),
                    "signature": b64(signature.as_ref()),
                    "userHandle": b64(&self.handle),
                },
            },
        })
    }

    pub fn assert(&mut self, options: &Value, origin: &str) -> Value {
        let rp_id = options["rpId"].as_str().unwrap().to_owned();
        self.assert_for(options, origin, &rp_id)
    }
}
