//! An OpenID Connect provider for tests, on this computer over plain HTTP
//! (which Pley allows only for an issuer on a private address): discovery,
//! a JWK set, and a token endpoint that checks what a provider checks
//! (the code, once; the PKCE verifier; the return address; the client's
//! secret). Signing in at it is the test's: [`Provider::sign_in`] makes the
//! code the provider would send back.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::extract::{Form, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use parking_lot::Mutex;
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;

pub const CLIENT_ID: &str = "pley";
pub const CLIENT_SECRET: &str = "provider-test-secret";

/// A P-256 signing key and its id.
pub struct Key {
    pair: EcdsaKeyPair,
    pub kid: String,
}

impl Key {
    pub fn new(kid: &str) -> Self {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).unwrap();
        Key { pair, kid: kid.to_owned() }
    }

    pub fn jwk(&self) -> Value {
        let point = self.pair.public_key().as_ref();
        json!({"kty": "EC", "crv": "P-256", "use": "sig", "alg": "ES256", "kid": self.kid,
               "x": URL_SAFE_NO_PAD.encode(&point[1..33]), "y": URL_SAFE_NO_PAD.encode(&point[33..])})
    }

    pub fn sign(&self, header: &Value, claims: &Value) -> String {
        let input =
            format!("{}.{}", URL_SAFE_NO_PAD.encode(header.to_string()), URL_SAFE_NO_PAD.encode(claims.to_string()));
        let signature = self.pair.sign(&SystemRandom::new(), input.as_bytes()).unwrap();
        format!("{input}.{}", URL_SAFE_NO_PAD.encode(signature.as_ref()))
    }
}

/// A sign-in at the provider, waiting for its code to be exchanged.
struct Grant {
    subject: String,
    nonce: String,
    challenge: String,
    redirect_uri: String,
}

/// A change to a JSON document the provider answers.
pub type Change = Box<dyn Fn(&mut Value) + Send + Sync>;

/// What a test changes about the provider.
pub struct Behavior {
    /// The key that signs ID tokens.
    pub signing: Arc<Key>,
    /// The keys its JWK set lists.
    pub listed: Vec<Arc<Key>>,
    /// A JWK set to answer instead, as is.
    pub jwks_override: Option<String>,
    /// Changes to an ID token's claims, or its header.
    pub claims: Option<Change>,
    pub header: Option<Value>,
    /// Discovery's changes.
    pub discovery: Option<Change>,
}

struct Shared {
    issuer: String,
    behavior: Mutex<Behavior>,
    grants: Mutex<HashMap<String, Grant>>,
    jwks_fetches: AtomicUsize,
    token_requests: AtomicUsize,
}

pub struct Provider {
    shared: Arc<Shared>,
    pub issuer: String,
}

impl Provider {
    /// A provider listening on 127.0.0.1.
    pub async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let issuer = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let key = Arc::new(Key::new("k1"));
        let shared = Arc::new(Shared {
            issuer: issuer.clone(),
            behavior: Mutex::new(Behavior {
                signing: key.clone(),
                listed: vec![key],
                jwks_override: None,
                claims: None,
                header: None,
                discovery: None,
            }),
            grants: Mutex::new(HashMap::new()),
            jwks_fetches: AtomicUsize::new(0),
            token_requests: AtomicUsize::new(0),
        });
        let router = Router::new()
            .route("/.well-known/openid-configuration", get(discovery))
            .route("/jwks", get(jwks))
            .route("/token", post(token))
            .with_state(shared.clone());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Provider { shared, issuer }
    }

    pub fn behave(&self, change: impl FnOnce(&mut Behavior)) {
        change(&mut self.shared.behavior.lock());
    }

    pub fn jwks_fetches(&self) -> usize {
        self.shared.jwks_fetches.load(Ordering::SeqCst)
    }

    pub fn token_requests(&self) -> usize {
        self.shared.token_requests.load(Ordering::SeqCst)
    }

    /// `subject` signs in at the provider's page that `authorization_url`
    /// opened: the query Pley's callback gets back (`state`, `code`, `iss`).
    pub fn sign_in(&self, authorization_url: &str, subject: &str) -> String {
        let url = Url::parse(authorization_url).unwrap();
        let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
        assert_eq!(url.path(), "/authorize");
        assert_eq!(query["response_type"], "code");
        assert_eq!(query["client_id"], CLIENT_ID);
        assert_eq!(query["code_challenge_method"], "S256");
        assert_eq!(query["response_mode"], "query");
        assert!(query["scope"].split(' ').any(|s| s == "openid"));
        let code = format!("code-{}", self.shared.grants.lock().len());
        self.shared.grants.lock().insert(
            code.clone(),
            Grant {
                subject: subject.to_owned(),
                nonce: query["nonce"].clone(),
                challenge: query["code_challenge"].clone(),
                redirect_uri: query["redirect_uri"].clone(),
            },
        );
        let mut answer = url::form_urlencoded::Serializer::new(String::new());
        answer.append_pair("state", &query["state"]).append_pair("code", &code).append_pair("iss", &self.issuer);
        answer.finish()
    }
}

async fn discovery(State(shared): State<Arc<Shared>>) -> Json<Value> {
    let issuer = &shared.issuer;
    let mut document = json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/authorize"),
        "token_endpoint": format!("{issuer}/token"),
        "jwks_uri": format!("{issuer}/jwks"),
        "response_types_supported": ["code"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["ES256"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["client_secret_basic"],
        "authorization_response_iss_parameter_supported": true,
    });
    if let Some(change) = &shared.behavior.lock().discovery {
        change(&mut document);
    }
    Json(document)
}

async fn jwks(State(shared): State<Arc<Shared>>) -> Response {
    shared.jwks_fetches.fetch_add(1, Ordering::SeqCst);
    let behavior = shared.behavior.lock();
    let body = match &behavior.jwks_override {
        Some(body) => body.clone(),
        None => json!({"keys": behavior.listed.iter().map(|k| k.jwk()).collect::<Vec<_>>()}).to_string(),
    };
    ([(header::CONTENT_TYPE, "application/json")], body).into_response()
}

fn token_error(error: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({"error": error}))).into_response()
}

async fn token(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    shared.token_requests.fetch_add(1, Ordering::SeqCst);
    let basic = format!("Basic {}", STANDARD.encode(format!("{CLIENT_ID}:{CLIENT_SECRET}")));
    if headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) != Some(basic.as_str()) {
        return (StatusCode::UNAUTHORIZED, Json(json!({"error": "invalid_client"}))).into_response();
    }
    if form.get("grant_type").map(String::as_str) != Some("authorization_code") {
        return token_error("unsupported_grant_type");
    }
    // A code is exchanged once.
    let Some(grant) = form.get("code").and_then(|code| shared.grants.lock().remove(code)) else {
        return token_error("invalid_grant");
    };
    let verifier = form.get("code_verifier").cloned().unwrap_or_default();
    if URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())) != grant.challenge {
        return token_error("invalid_grant");
    }
    if form.get("redirect_uri") != Some(&grant.redirect_uri) {
        return token_error("invalid_grant");
    }
    let now = pley::util::now();
    let mut claims = json!({
        "iss": shared.issuer, "sub": grant.subject, "aud": CLIENT_ID, "exp": now + 300, "iat": now,
        "nonce": grant.nonce, "preferred_username": format!("{}@id", grant.subject),
    });
    let behavior = shared.behavior.lock();
    if let Some(change) = &behavior.claims {
        change(&mut claims);
    }
    let header =
        behavior.header.clone().unwrap_or_else(|| json!({"alg": "ES256", "typ": "JWT", "kid": behavior.signing.kid}));
    let id_token = behavior.signing.sign(&header, &claims);
    Json(json!({"access_token": "at", "token_type": "Bearer", "expires_in": 300, "id_token": id_token})).into_response()
}
