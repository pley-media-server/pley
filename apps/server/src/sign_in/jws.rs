//! Checking an OpenID Connect ID token (a JWS in compact form, RFC 7515,
//! with JWT claims, RFC 7519) against the provider's keys (a JWK set, RFC
//! 7517), strictly:
//!
//! * Three segments of base64url without padding, nothing else; JSON that
//!   names a member twice is refused, at any depth.
//! * `alg` is RS256 or ES256, fixed here: never `none`, never HS* (which
//!   would turn a public key into a shared secret). A `crit` header is
//!   refused (Pley understands no extension), and so are `jku`, `x5u`, `jwk`
//!   and `x5c`: keys come only from the provider's own JWK set.
//! * The key: the one `kid` names, or the set's only key for the algorithm.
//!   Its `kty`, `crv` and `alg` agree with the header's `alg`, its `use` is
//!   `sig` when given; RSA keys have 2048 bits or more, EC points are on
//!   P-256. ES256 signatures are r ‖ s, 64 bytes.
//! * Claims: `iss` exactly the issuer, `aud` the client id (or a list that
//!   holds it, with `azp` the client id when the list has several), `exp`
//!   and `iat` numbers, with 60 seconds of leeway, `nbf` too when given, and
//!   the `nonce` of this sign-in, compared in constant time.

use std::collections::BTreeMap;

use ring::signature::{self, UnparsedPublicKey};
use serde::Deserialize;
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

use super::webauthn::{PublicKey, base64url, on_p256, rsa_key};

/// How far clocks may disagree.
pub const LEEWAY: i64 = 60;
/// The longest ID token read.
pub const MAX_TOKEN: usize = 16 * 1024;

/// Why an ID token was refused, for the log (never with the token's claims).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub &'static str);

/// What a sign-in expects of its ID token.
pub struct Expected<'a> {
    pub issuer: &'a str,
    pub client_id: &'a str,
    pub nonce: &'a str,
    pub now: i64,
}

/// What Pley reads of a checked ID token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claims {
    pub subject: String,
    /// What the person is shown as at the provider, for the account's owner
    /// to recognize the link: a username, a name or an email address.
    pub shown_as: Option<String>,
}

/// The header of a token, before its key is chosen.
#[derive(Debug, Clone)]
pub struct Header {
    pub alg: Alg,
    pub kid: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alg {
    Rs256,
    Es256,
}

/// A token split and decoded, not yet checked.
pub struct Parsed {
    pub header: Header,
    claims: Value,
    signing_input: Vec<u8>,
    signature: Vec<u8>,
}

/// Splits and decodes `token`, and reads its header.
pub fn parse(token: &str) -> Result<Parsed, Refused> {
    if token.len() > MAX_TOKEN {
        return Err(Refused("the token is too long"));
    }
    let parts: Vec<&str> = token.split('.').collect();
    let [header, payload, signature] = parts.as_slice() else {
        return Err(Refused("a token has three parts"));
    };
    let decode = |part: &str| {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
            return Err(Refused("a part isn't base64url"));
        }
        base64url(part).ok_or(Refused("a part isn't base64url"))
    };
    let header_json = strict_json(&decode(header)?)?;
    let claims = strict_json(&decode(payload)?)?;
    let signature = decode(signature)?;
    let Value::Object(fields) = &header_json else { return Err(Refused("the header isn't an object")) };
    for refused in ["crit", "jku", "x5u", "jwk", "x5c"] {
        if fields.contains_key(refused) {
            return Err(Refused("the header names its own keys or extensions"));
        }
    }
    let alg = match fields.get("alg").and_then(Value::as_str) {
        Some("RS256") => Alg::Rs256,
        Some("ES256") => Alg::Es256,
        _ => return Err(Refused("only RS256 and ES256 are taken")),
    };
    if let Some(typ) = fields.get("typ")
        && !typ.as_str().is_some_and(|t| t.eq_ignore_ascii_case("JWT"))
    {
        return Err(Refused("the token isn't a JWT"));
    }
    let kid = match fields.get("kid") {
        None => None,
        Some(Value::String(kid)) => Some(kid.clone()),
        Some(_) => return Err(Refused("kid isn't text")),
    };
    if !matches!(claims, Value::Object(_)) {
        return Err(Refused("the claims aren't an object"));
    }
    let signing_input = token.as_bytes()[..header.len() + 1 + payload.len()].to_vec();
    Ok(Parsed { header: Header { alg, kid }, claims, signing_input, signature })
}

/// A key of a JWK set, read for one algorithm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Jwk {
    pub kid: Option<String>,
    pub alg: Alg,
    key: PublicKey,
}

/// The keys of a JWK set (`{"keys": [...]}`) that can verify RS256 or
/// ES256 signatures; others (encryption keys, other curves) are left out.
/// A key that claims to be RSA or P-256 but isn't well formed refuses the
/// set.
pub fn jwk_set(bytes: &[u8]) -> Result<Vec<Jwk>, Refused> {
    let set = strict_json(bytes)?;
    let keys = set.get("keys").and_then(Value::as_array).ok_or(Refused("a JWK set has keys"))?;
    let mut out = Vec::new();
    for key in keys {
        let text = |name: &str| key.get(name).and_then(Value::as_str);
        if text("use").is_some_and(|u| u != "sig") {
            continue;
        }
        let kid = text("kid").map(str::to_owned);
        let bytes = |name: &str| text(name).and_then(base64url).ok_or(Refused("a key's member isn't base64url"));
        match text("kty") {
            Some("RSA") => {
                if text("alg").is_some_and(|a| a != "RS256") {
                    continue;
                }
                let key = rsa_key(&bytes("n")?, &bytes("e")?).map_err(|why| Refused(why.0))?;
                out.push(Jwk { kid, alg: Alg::Rs256, key });
            }
            Some("EC") => {
                if text("crv") != Some("P-256") || text("alg").is_some_and(|a| a != "ES256") {
                    continue;
                }
                let (x, y) = (bytes("x")?, bytes("y")?);
                if x.len() != 32 || y.len() != 32 || !on_p256(&x, &y) {
                    return Err(Refused("an EC key isn't a point of P-256"));
                }
                let mut point = [0u8; 65];
                point[0] = 4;
                point[1..33].copy_from_slice(&x);
                point[33..].copy_from_slice(&y);
                out.push(Jwk { kid, alg: Alg::Es256, key: PublicKey::Es256(point) });
            }
            _ => {}
        }
    }
    Ok(out)
}

/// The key of `keys` for `header`: the one its `kid` names, else the only
/// one for its algorithm. `None` when there is none (the set may have
/// changed: fetch it again).
pub fn key_for<'a>(keys: &'a [Jwk], header: &Header) -> Option<&'a Jwk> {
    let mut candidates = keys.iter().filter(|k| k.alg == header.alg);
    match &header.kid {
        Some(kid) => candidates.find(|k| k.kid.as_deref() == Some(kid.as_str())),
        None => {
            let first = candidates.next()?;
            candidates.next().is_none().then_some(first)
        }
    }
}

/// Checks the signature of `parsed` with `key`, then its claims.
pub fn verify(parsed: &Parsed, key: &Jwk, expected: &Expected<'_>) -> Result<Claims, Refused> {
    if key.alg != parsed.header.alg {
        return Err(Refused("the key is for another algorithm"));
    }
    let good = match (&key.key, parsed.header.alg) {
        (PublicKey::Rs256 { .. }, Alg::Rs256) => key.key.verifies(&parsed.signing_input, &parsed.signature),
        (PublicKey::Es256(point), Alg::Es256) => {
            parsed.signature.len() == 64
                && UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_FIXED, point)
                    .verify(&parsed.signing_input, &parsed.signature)
                    .is_ok()
        }
        _ => false,
    };
    if !good {
        return Err(Refused("the signature doesn't verify"));
    }
    claims(&parsed.claims, expected)
}

fn claims(claims: &Value, expected: &Expected<'_>) -> Result<Claims, Refused> {
    let text = |name: &str| claims.get(name).and_then(Value::as_str);
    let number = |name: &str| match claims.get(name) {
        None => Ok(None),
        Some(value) => value.as_f64().map(|n| Some(n as i64)).ok_or(Refused("a time claim isn't a number")),
    };
    if text("iss") != Some(expected.issuer) {
        return Err(Refused("another issuer"));
    }
    let audiences: Vec<&str> = match claims.get("aud") {
        Some(Value::String(aud)) => vec![aud.as_str()],
        Some(Value::Array(list)) => {
            list.iter().map(|a| a.as_str().ok_or(Refused("aud isn't text"))).collect::<Result<_, _>>()?
        }
        _ => return Err(Refused("no audience")),
    };
    if !audiences.contains(&expected.client_id) {
        return Err(Refused("for another client"));
    }
    match text("azp") {
        Some(azp) if azp != expected.client_id => return Err(Refused("authorized for another client")),
        None if audiences.len() > 1 => return Err(Refused("several audiences and no azp")),
        _ => {}
    }
    let exp = number("exp")?.ok_or(Refused("no expiry"))?;
    if exp.saturating_add(LEEWAY) <= expected.now {
        return Err(Refused("expired"));
    }
    let iat = number("iat")?.ok_or(Refused("no issue time"))?;
    if iat.saturating_sub(LEEWAY) > expected.now {
        return Err(Refused("issued in the future"));
    }
    if number("nbf")?.is_some_and(|nbf| nbf.saturating_sub(LEEWAY) > expected.now) {
        return Err(Refused("not valid yet"));
    }
    let nonce = text("nonce").ok_or(Refused("no nonce"))?;
    if !same(nonce.as_bytes(), expected.nonce.as_bytes()) {
        return Err(Refused("another nonce"));
    }
    let subject = text("sub").filter(|s| !s.is_empty() && s.len() <= 255).ok_or(Refused("no subject"))?;
    let shown_as = ["preferred_username", "email", "name"]
        .iter()
        .find_map(|name| text(name).map(str::trim).filter(|s| !s.is_empty()))
        .map(|s| s.chars().filter(|c| !c.is_control()).take(128).collect());
    Ok(Claims { subject: subject.to_owned(), shown_as })
}

/// Equality that takes as long whatever the bytes.
pub fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// JSON that names no member twice, at any depth.
pub fn strict_json(bytes: &[u8]) -> Result<Value, Refused> {
    let strict: Strict = serde_json::from_slice(bytes).map_err(|_| Refused("not JSON, or a member named twice"))?;
    Ok(strict.0)
}

struct Strict(Value);

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(StrictVisitor).map(Strict)
    }
}

struct StrictVisitor;

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("JSON")
    }
    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_f64<E>(self, v: f64) -> Result<Value, E> {
        Ok(serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number))
    }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(Value::String(v.to_owned()))
    }
    fn visit_string<E>(self, v: String) -> Result<Value, E> {
        Ok(Value::String(v))
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(Strict(item)) = seq.next_element()? {
            items.push(item);
        }
        Ok(Value::Array(items))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut members = BTreeMap::new();
        while let Some(key) = map.next_key::<String>()? {
            let Strict(value) = map.next_value()?;
            if members.insert(key, value).is_some() {
                return Err(de::Error::custom("a member named twice"));
            }
        }
        Ok(Value::Object(members.into_iter().collect()))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use ring::rand::SystemRandom;
    use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
    use serde_json::json;

    use crate::sign_in::webauthn::tests::RFC7515_N;

    pub const ISSUER: &str = "https://id.example.com";
    pub const CLIENT: &str = "pley";
    pub const NONCE: &str = "n-0S6_WzA2Mj";
    pub const NOW: i64 = 1_800_000_000;

    /// A provider's P-256 signing key.
    pub struct Signer {
        key: EcdsaKeyPair,
        pub kid: String,
    }

    impl Signer {
        pub fn new(kid: &str) -> Self {
            let rng = SystemRandom::new();
            let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
            let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).unwrap();
            Signer { key, kid: kid.to_owned() }
        }

        pub fn jwk(&self) -> Value {
            let point = self.key.public_key().as_ref();
            json!({"kty": "EC", "crv": "P-256", "use": "sig", "alg": "ES256", "kid": self.kid,
                   "x": URL_SAFE_NO_PAD.encode(&point[1..33]), "y": URL_SAFE_NO_PAD.encode(&point[33..])})
        }

        pub fn sign(&self, header: &Value, claims: &Value) -> String {
            let input = format!(
                "{}.{}",
                URL_SAFE_NO_PAD.encode(header.to_string()),
                URL_SAFE_NO_PAD.encode(claims.to_string())
            );
            let signature = self.key.sign(&SystemRandom::new(), input.as_bytes()).unwrap();
            format!("{input}.{}", URL_SAFE_NO_PAD.encode(signature.as_ref()))
        }

        pub fn token(&self, claims: &Value) -> String {
            self.sign(&json!({"alg": "ES256", "typ": "JWT", "kid": self.kid}), claims)
        }
    }

    pub fn good_claims() -> Value {
        json!({"iss": ISSUER, "aud": CLIENT, "sub": "248289761001", "exp": NOW + 300, "iat": NOW, "nonce": NONCE,
               "preferred_username": "sam"})
    }

    fn expected() -> Expected<'static> {
        Expected { issuer: ISSUER, client_id: CLIENT, nonce: NONCE, now: NOW }
    }

    fn check(token: &str, keys: &[Jwk]) -> Result<Claims, Refused> {
        let parsed = parse(token)?;
        let key = key_for(keys, &parsed.header).ok_or(Refused("no key"))?;
        verify(&parsed, key, &expected())
    }

    #[test]
    fn a_good_token_is_read() {
        let signer = Signer::new("k1");
        let keys = jwk_set(json!({"keys": [signer.jwk()]}).to_string().as_bytes()).unwrap();
        let claims = check(&signer.token(&good_claims()), &keys).unwrap();
        assert_eq!(claims, Claims { subject: "248289761001".into(), shown_as: Some("sam".into()) });
    }

    #[test]
    fn claims_are_checked() {
        let signer = Signer::new("k1");
        let keys = jwk_set(json!({"keys": [signer.jwk()]}).to_string().as_bytes()).unwrap();
        let with = |change: &dyn Fn(&mut Value)| {
            let mut claims = good_claims();
            change(&mut claims);
            check(&signer.token(&claims), &keys).unwrap_err()
        };
        assert_eq!(with(&|c| c["iss"] = json!("https://id.example.com/")), Refused("another issuer"));
        assert_eq!(with(&|c| c["aud"] = json!("someone-else")), Refused("for another client"));
        assert_eq!(with(&|c| c["aud"] = json!([CLIENT, "other"])), Refused("several audiences and no azp"));
        assert_eq!(with(&|c| c["azp"] = json!("other")), Refused("authorized for another client"));
        assert_eq!(with(&|c| c["exp"] = json!(NOW - 61)), Refused("expired"));
        assert_eq!(with(&|c| c["exp"] = json!("tomorrow")), Refused("a time claim isn't a number"));
        assert_eq!(with(&|c| c["iat"] = json!(NOW + 61)), Refused("issued in the future"));
        assert_eq!(with(&|c| drop(c.as_object_mut().unwrap().remove("iat"))), Refused("no issue time"));
        assert_eq!(with(&|c| c["nbf"] = json!(NOW + 120)), Refused("not valid yet"));
        assert_eq!(with(&|c| c["nonce"] = json!("another")), Refused("another nonce"));
        assert_eq!(with(&|c| drop(c.as_object_mut().unwrap().remove("nonce"))), Refused("no nonce"));
        assert_eq!(with(&|c| c["sub"] = json!("")), Refused("no subject"));
        // Within the leeway, and several audiences with azp.
        let mut claims = good_claims();
        claims["exp"] = json!(NOW - 30);
        claims["aud"] = json!([CLIENT, "other"]);
        claims["azp"] = json!(CLIENT);
        assert!(check(&signer.token(&claims), &keys).is_ok());
        // Times no clock reaches are far away, on their side of now.
        assert_eq!(with(&|c| c["exp"] = json!(-1e300)), Refused("expired"));
        assert_eq!(with(&|c| c["iat"] = json!(1e300)), Refused("issued in the future"));
        assert_eq!(with(&|c| c["nbf"] = json!(1e300)), Refused("not valid yet"));
        let mut claims = good_claims();
        claims["exp"] = json!(1e300);
        claims["iat"] = json!(-1e300);
        claims["nbf"] = json!(-1e300);
        assert!(check(&signer.token(&claims), &keys).is_ok());
    }

    #[test]
    fn headers_and_keys_are_checked() {
        let signer = Signer::new("k1");
        let keys = jwk_set(json!({"keys": [signer.jwk()]}).to_string().as_bytes()).unwrap();
        let claims = good_claims();
        let header = |h: Value| check(&signer.sign(&h, &claims), &keys).unwrap_err();
        // none, HS256 and others; extensions and keys of its own.
        assert_eq!(header(json!({"alg": "none", "kid": "k1"})), Refused("only RS256 and ES256 are taken"));
        assert_eq!(header(json!({"alg": "HS256", "kid": "k1"})), Refused("only RS256 and ES256 are taken"));
        assert_eq!(header(json!({"alg": "ES384", "kid": "k1"})), Refused("only RS256 and ES256 are taken"));
        for own in ["crit", "jku", "x5u", "jwk", "x5c"] {
            let refused = header(json!({"alg": "ES256", "kid": "k1", own: ["x"]}));
            assert_eq!(refused, Refused("the header names its own keys or extensions"), "{own}");
        }
        assert_eq!(header(json!({"alg": "ES256", "kid": "k1", "typ": "at+jwt"})), Refused("the token isn't a JWT"));
        // A kid the set doesn't have; RS256 with an EC key (alg confusion).
        assert_eq!(header(json!({"alg": "ES256", "kid": "k2"})), Refused("no key"));
        assert_eq!(header(json!({"alg": "RS256", "kid": "k1"})), Refused("no key"));
        // Another key's signature.
        let other = Signer::new("k1");
        assert_eq!(check(&other.token(&claims), &keys), Err(Refused("the signature doesn't verify")));
        // A DER signature where r ‖ s is expected.
        let token = signer.token(&claims);
        let (input, _) = token.rsplit_once('.').unwrap();
        let der = URL_SAFE_NO_PAD.encode([0x30u8; 70]);
        assert_eq!(check(&format!("{input}.{der}"), &keys), Err(Refused("the signature doesn't verify")));
        // Without a kid, the only key for the algorithm; with two, none.
        let no_kid = signer.sign(&json!({"alg": "ES256"}), &claims);
        assert!(check(&no_kid, &keys).is_ok());
        let two = jwk_set(json!({"keys": [signer.jwk(), Signer::new("k2").jwk()]}).to_string().as_bytes()).unwrap();
        assert_eq!(check(&no_kid, &two), Err(Refused("no key")));
    }

    #[test]
    fn tokens_are_read_strictly() {
        let signer = Signer::new("k1");
        let keys = jwk_set(json!({"keys": [signer.jwk()]}).to_string().as_bytes()).unwrap();
        let token = signer.token(&good_claims());
        for bad in [
            format!("{token}."),
            token.replacen('.', "..", 1),
            format!("{token}="),
            // Base64's own alphabet, not the URL's.
            format!("{token}+"),
            token.replacen('.', ".+", 1),
            format!(" {token}"),
            token.split('.').take(2).collect::<Vec<_>>().join("."),
        ] {
            assert!(check(&bad, &keys).is_err(), "{bad}");
        }
        // A member named twice, in the header or the claims.
        let twice = r#"{"alg":"ES256","kid":"k1","alg":"none"}"#;
        let input = format!("{}.{}", URL_SAFE_NO_PAD.encode(twice), URL_SAFE_NO_PAD.encode(good_claims().to_string()));
        assert_eq!(parse(&format!("{input}.AAAA")).err(), Some(Refused("not JSON, or a member named twice")));
        assert!(strict_json(br#"{"a":{"b":1,"b":2}}"#).is_err());
        assert!(strict_json(br#"{"a":[{"b":1},{"b":2}]}"#).is_ok());
        assert!(parse(&"a".repeat(MAX_TOKEN + 1)).is_err());
    }

    #[test]
    fn jwk_sets_keep_only_good_signing_keys() {
        let n = RFC7515_N;
        let short = URL_SAFE_NO_PAD.encode(&base64url(n).unwrap()[..128]);
        let set = |keys: Value| jwk_set(json!({"keys": keys}).to_string().as_bytes());
        assert_eq!(set(json!([{"kty": "RSA", "n": n, "e": "AQAB", "kid": "r"}])).unwrap().len(), 1);
        assert_eq!(
            set(json!([{"kty": "RSA", "n": short, "e": "AQAB"}])),
            Err(Refused("an RSA key must have 2048 to 8192 bits"))
        );
        // Encryption keys, other curves and algorithms are left out.
        let skipped = set(json!([
            {"kty": "RSA", "n": n, "e": "AQAB", "use": "enc"},
            {"kty": "RSA", "n": n, "e": "AQAB", "alg": "RS512"},
            {"kty": "EC", "crv": "P-384", "x": "AA", "y": "AA"},
            {"kty": "oct", "k": "c2VjcmV0"},
        ]));
        assert_eq!(skipped.unwrap().len(), 0);
        // A point off the curve refuses the set.
        let mut jwk = Signer::new("k").jwk();
        jwk["y"] = json!(URL_SAFE_NO_PAD.encode([1u8; 32]));
        assert_eq!(set(json!([jwk])), Err(Refused("an EC key isn't a point of P-256")));
        assert!(jwk_set(b"{\"keys\": [], \"keys\": []}").is_err());
    }

    #[test]
    fn known_answers_verify() {
        // RFC 7515, Appendix A.3: ES256 in r ‖ s form, and A.2: RS256.
        let es = "eyJhbGciOiJFUzI1NiJ9.eyJpc3MiOiJqb2UiLA0KICJleHAiOjEzMDA4MTkzODAsDQogImh0dHA6Ly9leGFtcGxlLmNvbS9pc19yb290Ijp0cnVlfQ.DtEhU3ljbEg8L38VWAfUAqOyKAM6-Xx-F4GawxaepmXFCgfTjDxw5djxLa8ISlSApmWQxfKTUJqPP3-Kg6NU1Q";
        let ec = json!({"keys": [{"kty": "EC", "crv": "P-256", "x": "f83OJ3D2xF1Bg8vub9tLe1gHMzV76e8Tus9uPHvRVEU",
                                   "y": "x_FEzRu9m36HLN_tue659LNpXW6pCyStikYjKIWI5a0"}]});
        let parsed = parse(es).unwrap();
        let keys = jwk_set(ec.to_string().as_bytes()).unwrap();
        // The example's claims aren't an ID token's: its signature is what is checked.
        assert_eq!(
            verify(&parsed, key_for(&keys, &parsed.header).unwrap(), &expected()),
            Err(Refused("another issuer"))
        );
        let rs = "eyJhbGciOiJSUzI1NiJ9.eyJpc3MiOiJqb2UiLA0KICJleHAiOjEzMDA4MTkzODAsDQogImh0dHA6Ly9leGFtcGxlLmNvbS9pc19yb290Ijp0cnVlfQ.cC4hiUPoj9Eetdgtv3hF80EGrhuB__dzERat0XF9g2VtQgr9PJbu3XOiZj5RZmh7AAuHIm4Bh-0Qc_lF5YKt_O8W2Fp5jujGbds9uJdbF9CUAr7t1dnZcAcQjbKBYNX4BAynRFdiuB--f_nZLgrnbyTyWzO75vRK5h6xBArLIARNPvkSjtQBMHlb1L07Qe7K0GarZRmB_eSN9383LcOLn6_dO--xi12jzDwusC-eOkHWEsqtFZESc6BfI7noOPqvhJ1phCnvWh6IeYI2w9QOYEUipUTI8np6LbgGY9Fs98rqVt5AXLIhWkWywlVmtVrBp0igcN_IoypGlUPQGe77Rw";
        let parsed = parse(rs).unwrap();
        let keys =
            jwk_set(json!({"keys": [{"kty": "RSA", "n": RFC7515_N, "e": "AQAB"}]}).to_string().as_bytes()).unwrap();
        assert_eq!(
            verify(&parsed, key_for(&keys, &parsed.header).unwrap(), &expected()),
            Err(Refused("another issuer"))
        );
        // One bit changed, and the signature fails first.
        let flipped = rs.replace("cC4h", "cC4i");
        let parsed = parse(&flipped).unwrap();
        assert_eq!(
            verify(&parsed, key_for(&keys, &parsed.header).unwrap(), &expected()),
            Err(Refused("the signature doesn't verify"))
        );
    }

    #[test]
    fn any_token_reads() {
        use crate::fuzz::{self, Bytes};
        let signer = Signer::new("k1");
        let token = signer.token(&good_claims());
        let set = json!({"keys": [signer.jwk()]}).to_string();
        let input = move |rng: &mut fuzz::Rng| {
            Bytes(match rng.below(3) {
                0 => rng.bytes(2048),
                1 => rng.mutate(token.as_bytes()),
                _ => rng.mutate(set.as_bytes()),
            })
        };
        let limit = |input: &Bytes| (1 << 20) + 64 * input.0.len();
        let keys = jwk_set(json!({"keys": [signer.jwk()]}).to_string().as_bytes()).unwrap();
        fuzz::check("ID tokens", 3000, input, limit, move |input| {
            let _ = jwk_set(&input.0);
            if let Ok(text) = std::str::from_utf8(&input.0)
                && let Ok(parsed) = parse(text)
                && let Some(key) = key_for(&keys, &parsed.header)
            {
                let _ = verify(&parsed, key, &expected());
            }
        });
    }
}
