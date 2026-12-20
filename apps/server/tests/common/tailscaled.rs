//! A `tailscaled` for tests: its LocalAPI's status and `whois`, on a Unix
//! socket in a folder of its own. The server's node is at [`NODE_V4`] and
//! [`NODE_NAME`]; each device the test adds is someone's, or tagged.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::Router;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use parking_lot::Mutex;
use serde_json::json;

/// The server's tailnet address and MagicDNS name.
pub const NODE_V4: &str = "100.101.0.1";
pub const NODE_NAME: &str = "media.tail1234.ts.net";
/// The port the server listens at in these tests.
pub const PORT: u16 = 7539;

#[derive(Default)]
struct Devices {
    /// `ip:port` → the answer to `whois`.
    known: HashMap<String, serde_json::Value>,
}

pub struct Tailscaled {
    _dir: tempfile::TempDir,
    pub socket: PathBuf,
    devices: Arc<Mutex<Devices>>,
    pub whois_asked: Arc<AtomicUsize>,
}

impl Tailscaled {
    #[cfg(unix)]
    pub async fn start() -> Self {
        let dir = tempfile::Builder::new().prefix("ts").tempdir_in("/tmp").unwrap();
        let socket = dir.path().join("t.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let devices: Arc<Mutex<Devices>> = Arc::default();
        let whois_asked = Arc::new(AtomicUsize::new(0));
        let app = Router::new()
            .route("/localapi/v0/status", get(status))
            .route("/localapi/v0/whois", get(whois))
            .with_state((devices.clone(), whois_asked.clone()));
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self { _dir: dir, socket, devices, whois_asked }
    }

    /// A device of the person `id` (`login_name`) connecting from `peer`.
    pub fn person(&self, peer: &str, id: i64, login_name: &str) {
        self.router(peer, id, login_name, &[]);
    }

    /// A device of the person `id` connecting from `peer` that the tailnet
    /// also routes `routes` to (a subnet router's, an exit node's).
    pub fn router(&self, peer: &str, id: i64, login_name: &str, routes: &[&str]) {
        let ip: std::net::SocketAddr = peer.parse().unwrap();
        let own = match ip.ip() {
            std::net::IpAddr::V4(v4) => format!("{v4}/32"),
            std::net::IpAddr::V6(v6) => format!("{v6}/128"),
        };
        let mut allowed = vec![own.clone()];
        allowed.extend(routes.iter().map(|r| (*r).to_owned()));
        let primary: Vec<&str> = routes.iter().copied().filter(|r| !r.ends_with("/0")).collect();
        self.devices.lock().known.insert(
            peer.to_owned(),
            json!({"Node": {"ID": 7, "Name": "laptop.tail1234.ts.net.", "Tags": null, "Addresses": [own],
                            "AllowedIPs": allowed, "PrimaryRoutes": primary},
                   "UserProfile": {"ID": id, "LoginName": login_name, "DisplayName": login_name}}),
        );
    }

    /// A tagged device (a server, say) connecting from `peer`.
    pub fn tagged(&self, peer: &str) {
        self.devices.lock().known.insert(
            peer.to_owned(),
            json!({"Node": {"ID": 8, "Name": "nas.tail1234.ts.net.", "Tags": ["tag:server"]},
                   "UserProfile": {"ID": 2147455555_i64, "LoginName": "tagged-devices"}}),
        );
    }

    pub fn path(&self) -> &Path {
        &self.socket
    }
}

type Shared = (Arc<Mutex<Devices>>, Arc<AtomicUsize>);

async fn status(headers: HeaderMap) -> Response {
    if headers.get(header::HOST).is_none_or(|h| h != "local-tailscaled.sock") {
        return StatusCode::FORBIDDEN.into_response();
    }
    axum::Json(json!({
        "BackendState": "Running",
        "Self": {"DNSName": format!("{NODE_NAME}."), "TailscaleIPs": [NODE_V4, "fd7a:115c:a1e0::1"]},
    }))
    .into_response()
}

async fn whois(State((devices, asked)): State<Shared>, Query(query): Query<HashMap<String, String>>) -> Response {
    asked.fetch_add(1, Ordering::SeqCst);
    match query.get("addr").and_then(|addr| devices.lock().known.get(addr).cloned()) {
        Some(answer) => axum::Json(answer).into_response(),
        None => (StatusCode::NOT_FOUND, "no match for IP:port").into_response(),
    }
}
