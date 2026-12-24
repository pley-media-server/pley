//! Signing in from a device on the server's tailnet, as the person Tailscale
//! says it belongs to: the server asks its own `tailscaled` (its LocalAPI,
//! over the Unix socket) whom the other end of the connection is.
//!
//! * **Only a direct connection.** The question is about the connection's
//!   own address and port, never `X-Forwarded-For` or anything else a
//!   client sends. It is asked only when the connection came to one of the
//!   node's own tailnet addresses from another tailnet address, and carries
//!   no forwarding header. A loopback or private peer is refused, which
//!   covers `tailscale serve`, Funnel, Docker's bridge, userspace networking
//!   and reverse proxies: each of those hides who is on the other end.
//! * **Only the server's tailnet names.** `Host` must be one of the node's
//!   tailnet addresses or its MagicDNS name, at the port the connection
//!   came to, so that another site's name pointed at the server (DNS
//!   rebinding) never signs in.
//! * **People, not machines.** A tagged device belongs to no person and is
//!   refused. An account is linked to a person by the numeric id of their
//!   Tailscale user, never by a login name, and only by the account itself,
//!   after it confirmed who it is.
//! * **Only a device that speaks for itself.** A device that routes others'
//!   traffic into the tailnet (a subnet router, an exit node: routes beyond
//!   its own addresses) makes whoever is behind it look like its owner, and
//!   is refused. A proxy or port forward on a person's device does the same
//!   and can't be seen from here: whoever reaches it signs in as that
//!   person, which SECURITY.md says plainly.
//! * **One factor.** Like a provider, Tailscale is one factor: an account
//!   with two-step sign-in, or on a server that requires it, gives its code
//!   or passkey too. Administrators can't sign in with Tailscale at all.

use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::{HeaderMap, header};
use parking_lot::Mutex;
use serde::Deserialize;

/// Where `tailscaled` listens when nothing else is said: its Linux path,
/// and the open-source daemon's on macOS. Tailscale's Mac apps and Windows
/// answer elsewhere (a port with a password, a named pipe), which Pley
/// doesn't use.
pub fn default_socket() -> Option<PathBuf> {
    if cfg!(target_os = "linux") {
        Some(PathBuf::from("/var/run/tailscale/tailscaled.sock"))
    } else if cfg!(target_os = "macos") {
        Some(PathBuf::from("/var/run/tailscaled.socket"))
    } else {
        None
    }
}

/// How long the node's own addresses and name are kept.
const NODE_KEPT: Duration = Duration::from_secs(60);
/// How long `tailscaled` has to answer.
#[cfg(unix)]
const ANSWER_TIME: Duration = Duration::from_secs(3);
/// The longest answers read: the node's status (without its peers), and a
/// `whois`.
const MAX_STATUS: usize = 1024 * 1024;
const MAX_WHOIS: usize = 256 * 1024;
/// The longest login name kept and shown.
const MAX_LOGIN_NAME: usize = 256;

/// The two ends of a request's connection, as the server's listener saw
/// them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Connection {
    pub peer: SocketAddr,
    pub local: SocketAddr,
}

impl Connection {
    /// The connection a request came over, when it came over one (not in
    /// tests that call the router directly).
    pub fn of(extensions: &axum::http::Extensions) -> Option<Self> {
        let peer = extensions.get::<axum::extract::ConnectInfo<SocketAddr>>()?.0;
        let local = extensions.get::<crate::http::LocalAddr>()?.0;
        Some(Self { peer, local })
    }
}

/// This server's node on the tailnet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub addresses: Vec<IpAddr>,
    /// Its MagicDNS name, lowercase, without the final dot.
    pub name: Option<String>,
}

/// The person a connection comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    /// Their Tailscale user's id: what an account is linked to.
    pub id: i64,
    /// Their login name, only shown.
    pub login_name: String,
}

/// Why a connection isn't signed in by Tailscale. None of these says more
/// than "not here" to a client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The server has no `tailscaled` to ask, or it didn't answer.
    Unavailable,
    /// The connection isn't a direct one between two tailnet addresses, or
    /// to one of the server's tailnet names.
    NotHere,
    /// A tagged device, or one Tailscale doesn't know.
    NoPerson,
    /// A device that routes for others (a subnet router, an exit node), so
    /// that whoever is behind it would look like its owner.
    Relays,
}

impl Refusal {
    pub fn reason(self) -> &'static str {
        match self {
            Refusal::Unavailable => "this server can't ask Tailscale right now",
            Refusal::NotHere => "Tailscale signs in only on the server's own tailnet address, from a device on it",
            Refusal::NoPerson => "this device belongs to no person on the tailnet (a tagged device, say)",
            Refusal::Relays => {
                "this device routes for others on the tailnet (a subnet router or an exit node), so Tailscale can't \
                 say who is behind it"
            }
        }
    }
}

/// The server's `tailscaled`, asked through its LocalAPI.
pub struct Tailscale {
    socket: Option<PathBuf>,
    node: Mutex<Option<(Instant, Arc<Node>)>>,
}

impl Tailscale {
    pub fn new(socket: Option<PathBuf>) -> Self {
        Self { socket, node: Mutex::new(None) }
    }

    /// Where Pley asks, if anywhere.
    pub fn socket(&self) -> Option<&Path> {
        self.socket.as_deref()
    }

    /// The node's own tailnet addresses and name, kept [`NODE_KEPT`].
    pub async fn node(&self) -> Result<Arc<Node>, Refusal> {
        if let Some((at, node)) = self.node.lock().as_ref()
            && at.elapsed() < NODE_KEPT
        {
            return Ok(node.clone());
        }
        let socket = self.socket.as_deref().ok_or(Refusal::Unavailable)?;
        let body = local_api(socket, "/localapi/v0/status?peers=false", MAX_STATUS).await.map_err(|err| {
            tracing::debug!("tailscaled at {} didn't say its status: {err}", socket.display());
            Refusal::Unavailable
        })?;
        let node = Arc::new(read_status(&body).ok_or(Refusal::Unavailable)?);
        *self.node.lock() = Some((Instant::now(), node.clone()));
        Ok(node)
    }

    /// The person on the other end of `connection`, when it is a direct one
    /// from another device on the tailnet to this node, by one of its
    /// tailnet names in `headers`' `Host`.
    pub async fn who(&self, connection: Option<Connection>, headers: &HeaderMap) -> Result<Person, Refusal> {
        let connection = connection.ok_or(Refusal::NotHere)?;
        if !direct(connection, headers) {
            return Err(Refusal::NotHere);
        }
        let node = self.node().await?;
        if !node.addresses.contains(&connection.local.ip().to_canonical()) || !host_is_node(headers, &node, connection)
        {
            return Err(Refusal::NotHere);
        }
        let socket = self.socket.as_deref().ok_or(Refusal::Unavailable)?;
        let peer = SocketAddr::new(connection.peer.ip().to_canonical(), connection.peer.port());
        let path = format!("/localapi/v0/whois?addr={}", encoded(&peer.to_string()));
        match local_api(socket, &path, MAX_WHOIS).await {
            Ok(body) => read_whois(&body),
            Err(LocalApiError::Status(404)) => Err(Refusal::NoPerson),
            Err(err) => {
                tracing::debug!("tailscaled at {} didn't say who {peer} is: {err}", socket.display());
                Err(Refusal::Unavailable)
            }
        }
    }
}

/// Whether `ip` is a tailnet address: 100.64.0.0/10 or fd7a:115c:a1e0::/48,
/// where Tailscale gives its devices theirs.
pub fn in_tailnet(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => crate::setup::is_shared_address(v4),
        IpAddr::V6(v6) => v6.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}

/// Whether the connection is a direct one between two tailnet addresses,
/// with nothing saying a proxy carried it.
fn direct(connection: Connection, headers: &HeaderMap) -> bool {
    const FORWARDING: [&str; 6] = [
        "forwarded",
        "x-forwarded-for",
        "x-forwarded-host",
        "x-forwarded-proto",
        "x-real-ip",
        "x-original-forwarded-for",
    ];
    in_tailnet(connection.peer.ip())
        && in_tailnet(connection.local.ip())
        && connection.peer.ip().to_canonical() != connection.local.ip().to_canonical()
        && !FORWARDING.iter().any(|name| headers.contains_key(*name))
}

/// Whether `headers`' `Host` names `node` (one of its addresses, or its
/// MagicDNS name) at the port the connection came to.
fn host_is_node(headers: &HeaderMap, node: &Node, connection: Connection) -> bool {
    let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else { return false };
    if host.contains(['/', '\\', '?', '#', '@']) {
        return false;
    }
    let Ok(url) = url::Url::parse(&format!("http://{}", host.trim())) else { return false };
    if url.port_or_known_default() != Some(connection.local.port()) {
        return false;
    }
    match url.host() {
        Some(url::Host::Ipv4(ip)) => node.addresses.contains(&IpAddr::V4(ip)),
        Some(url::Host::Ipv6(ip)) => node.addresses.contains(&IpAddr::V6(ip)),
        Some(url::Host::Domain(name)) => node.name.as_deref().is_some_and(|own| own.eq_ignore_ascii_case(name)),
        None => false,
    }
}

fn encoded(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

#[derive(Deserialize)]
struct Status {
    #[serde(rename = "Self")]
    me: Option<SelfStatus>,
}

#[derive(Deserialize)]
struct SelfStatus {
    #[serde(rename = "TailscaleIPs", default)]
    addresses: Vec<String>,
    #[serde(rename = "DNSName", default)]
    name: String,
}

/// The node from `tailscaled`'s status: its tailnet addresses (only those
/// in Tailscale's ranges) and its MagicDNS name.
pub fn read_status(body: &[u8]) -> Option<Node> {
    let status: Status = serde_json::from_slice(body).ok()?;
    let me = status.me?;
    let addresses: Vec<IpAddr> = me
        .addresses
        .iter()
        .filter_map(|a| a.parse::<IpAddr>().ok())
        .map(|ip| ip.to_canonical())
        .filter(|ip| in_tailnet(*ip))
        .collect();
    if addresses.is_empty() {
        return None;
    }
    let name = me.name.trim_end_matches('.').to_ascii_lowercase();
    let name = (!name.is_empty()
        && name.len() <= 253
        && name.split('.').all(|label| {
            !label.is_empty() && label.len() <= 63 && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        }))
    .then_some(name);
    Some(Node { addresses, name })
}

#[derive(Deserialize)]
struct Whois {
    #[serde(rename = "Node")]
    node: Option<WhoisNode>,
    #[serde(rename = "UserProfile")]
    user: Option<WhoisUser>,
}

/// What `whois` says of the device (Tailscale's `tailcfg.Node`).
#[derive(Deserialize)]
struct WhoisNode {
    #[serde(rename = "Tags", default)]
    tags: Option<Vec<String>>,
    /// Its own tailnet addresses, as prefixes (`100.101.0.2/32`).
    #[serde(rename = "Addresses", default)]
    addresses: Option<Vec<String>>,
    /// What the tailnet routes to it: its own addresses, and any subnet or
    /// exit routes. Absent (or null) means its addresses alone.
    #[serde(rename = "AllowedIPs", default)]
    allowed: Option<Vec<String>>,
    /// The subnets it is the router for now.
    #[serde(rename = "PrimaryRoutes", default)]
    primary_routes: Option<Vec<String>>,
    /// A plain WireGuard peer, not a Tailscale device.
    #[serde(rename = "IsWireGuardOnly", default)]
    wireguard_only: bool,
}

impl WhoisNode {
    /// Whether the tailnet routes others' addresses to this device: any
    /// primary subnet route, or an allowed prefix that isn't one of its own
    /// addresses. Prefixes are compared as written by Tailscale, after
    /// parsing, so `100.101.0.2/32` and its canonical form agree.
    fn relays(&self) -> bool {
        if self.primary_routes.as_ref().is_some_and(|routes| !routes.is_empty()) {
            return true;
        }
        let prefix = |value: &String| {
            let (ip, bits) = value.split_once('/')?;
            Some((ip.parse::<IpAddr>().ok()?.to_canonical(), bits.parse::<u8>().ok()?))
        };
        let own: Option<Vec<_>> = self.addresses.iter().flatten().map(prefix).collect();
        let Some(own) = own else { return true };
        self.allowed.iter().flatten().any(|value| prefix(value).is_none_or(|p| !own.contains(&p)))
    }
}

#[derive(Deserialize)]
struct WhoisUser {
    #[serde(rename = "ID", default)]
    id: i64,
    #[serde(rename = "LoginName", default)]
    login_name: String,
}

/// The person from `tailscaled`'s `whois`: refused for a tagged device,
/// which belongs to no person, for one that routes for others, and for an
/// answer without a user id.
pub fn read_whois(body: &[u8]) -> Result<Person, Refusal> {
    let whois: Whois = serde_json::from_slice(body).map_err(|_| Refusal::Unavailable)?;
    let node = whois.node.ok_or(Refusal::NoPerson)?;
    if node.wireguard_only || node.tags.as_ref().is_some_and(|tags| !tags.is_empty()) {
        return Err(Refusal::NoPerson);
    }
    if node.relays() {
        return Err(Refusal::Relays);
    }
    let user = whois.user.ok_or(Refusal::NoPerson)?;
    if user.id <= 0 || user.login_name == "tagged-devices" {
        return Err(Refusal::NoPerson);
    }
    let login_name: String =
        user.login_name.chars().filter(|c| !c.is_control()).take(MAX_LOGIN_NAME).collect::<String>().trim().to_owned();
    Ok(Person { id: user.id, login_name })
}

#[derive(Debug)]
enum LocalApiError {
    // Only a socket answers with a status, and only Unix has the socket.
    #[cfg_attr(not(unix), allow(dead_code))]
    Status(u16),
    Other(String),
}

impl std::fmt::Display for LocalApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LocalApiError::Status(status) => write!(f, "it answered {status}"),
            LocalApiError::Other(err) => f.write_str(err),
        }
    }
}

/// `GET path` from `tailscaled`'s LocalAPI at `socket`, at most `max` bytes
/// of it, within [`ANSWER_TIME`].
#[cfg(unix)]
async fn local_api(socket: &Path, path: &str, max: usize) -> Result<Vec<u8>, LocalApiError> {
    use hyper_util::rt::TokioIo;

    let other = |err: &dyn std::fmt::Display| LocalApiError::Other(err.to_string());
    let call = async {
        let stream = tokio::net::UnixStream::connect(socket).await.map_err(|e| other(&e))?;
        let (mut sender, connection) =
            hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.map_err(|e| other(&e))?;
        let driver = Driver(tokio::spawn(connection));
        let request = axum::http::Request::get(path)
            // The LocalAPI answers only this name, against DNS rebinding.
            .header(header::HOST, "local-tailscaled.sock")
            .body(axum::body::Body::empty())
            .map_err(|e| other(&e))?;
        let response = sender.send_request(request).await.map_err(|e| other(&e))?;
        if !response.status().is_success() {
            return Err(LocalApiError::Status(response.status().as_u16()));
        }
        let body =
            axum::body::to_bytes(axum::body::Body::new(response.into_body()), max).await.map_err(|e| other(&e))?;
        drop(driver);
        Ok(body.to_vec())
    };
    tokio::time::timeout(ANSWER_TIME, call).await.map_err(|_| LocalApiError::Other("it took too long".into()))?
}

#[cfg(not(unix))]
async fn local_api(_socket: &Path, _path: &str, _max: usize) -> Result<Vec<u8>, LocalApiError> {
    Err(LocalApiError::Other("Pley asks tailscaled only over a Unix socket".into()))
}

/// The task driving a connection to `tailscaled`, ended with it.
#[cfg(unix)]
struct Driver<T>(tokio::task::JoinHandle<T>);

#[cfg(unix)]
impl<T> Drop for Driver<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, Ipv6Addr};

    use super::*;

    const fn tailnet_v4(c: u8, d: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(100, 101, c, d))
    }

    const fn tailnet_v6(last: u16) -> IpAddr {
        IpAddr::V6(Ipv6Addr::new(0xfd7a, 0x115c, 0xa1e0, 0, 0, 0, 0, last))
    }

    fn node() -> Node {
        Node { addresses: vec![tailnet_v4(0, 1), tailnet_v6(1)], name: Some("media.tail1234.ts.net".into()) }
    }

    fn connection(peer: &str, local: &str) -> Connection {
        Connection { peer: peer.parse().unwrap(), local: local.parse().unwrap() }
    }

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.insert(header::HeaderName::from_bytes(name.as_bytes()).unwrap(), value.parse().unwrap());
        }
        headers
    }

    #[test]
    fn tailnet_addresses_are_tailscales_ranges() {
        for ip in
            ["100.64.0.1", "100.127.255.254", "fd7a:115c:a1e0::1", "fd7a:115c:a1e0:ab12::99", "::ffff:100.100.1.2"]
        {
            assert!(in_tailnet(ip.parse().unwrap()), "{ip}");
        }
        for ip in
            ["100.63.255.255", "100.128.0.1", "127.0.0.1", "192.168.1.2", "10.0.0.1", "172.17.0.2", "::1", "fd00::1"]
        {
            assert!(!in_tailnet(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn only_a_direct_connection_between_tailnet_addresses() {
        let none = headers(&[]);
        assert!(direct(connection("100.101.0.2:51000", "100.101.0.1:7539"), &none));
        assert!(direct(connection("[fd7a:115c:a1e0::2]:51000", "[fd7a:115c:a1e0::1]:7539"), &none));
        assert!(direct(connection("[::ffff:100.101.0.2]:51000", "[::ffff:100.101.0.1]:7539"), &none));
        // tailscale serve and Funnel, userspace networking, a proxy, Docker's bridge.
        for (peer, local) in [
            ("127.0.0.1:51000", "127.0.0.1:7539"),
            ("[::1]:51000", "[::1]:7539"),
            ("192.168.1.30:51000", "192.168.1.20:7539"),
            ("172.17.0.1:51000", "172.17.0.2:7539"),
            ("100.101.0.2:51000", "192.168.1.20:7539"),
            ("203.0.113.9:51000", "100.101.0.1:7539"),
            // The server itself.
            ("100.101.0.1:51000", "100.101.0.1:7539"),
        ] {
            assert!(!direct(connection(peer, local), &none), "{peer} to {local}");
        }
        for name in ["forwarded", "x-forwarded-for", "x-forwarded-host", "x-forwarded-proto", "x-real-ip"] {
            let forwarded = headers(&[(name, "100.101.0.9")]);
            assert!(!direct(connection("100.101.0.2:51000", "100.101.0.1:7539"), &forwarded), "{name}");
        }
    }

    #[test]
    fn host_names_the_node_at_the_port_the_connection_came_to() {
        let at = connection("100.101.0.2:51000", "100.101.0.1:7539");
        let host = |value: &str| host_is_node(&headers(&[("host", value)]), &node(), at);
        assert!(host("100.101.0.1:7539"));
        assert!(host("media.tail1234.ts.net:7539"));
        assert!(host("MEDIA.tail1234.ts.net:7539"));
        assert!(host("[fd7a:115c:a1e0::1]:7539"));
        for other in [
            "100.101.0.1",
            "100.101.0.1:8096",
            "media.tail1234.ts.net",
            "evil.example:7539",
            "media.tail1234.ts.net.evil.example:7539",
            "100.101.0.2:7539",
            "localhost:7539",
            "user@100.101.0.1:7539",
            "",
        ] {
            assert!(!host(other), "{other}");
        }
        let at_80 = connection("100.101.0.2:51000", "100.101.0.1:80");
        assert!(host_is_node(&headers(&[("host", "media.tail1234.ts.net")]), &node(), at_80));
        assert!(!host_is_node(&headers(&[]), &node(), at_80), "no Host");
    }

    #[test]
    fn status_gives_the_nodes_tailnet_addresses_and_name() {
        let body =
            br#"{"BackendState":"Running","Self":{"ID":"n1","HostName":"media","DNSName":"Media.tail1234.ts.net.",
            "TailscaleIPs":["100.101.0.1","fd7a:115c:a1e0::1","192.168.1.20"]}}"#;
        assert_eq!(read_status(body), Some(node()));
        let nameless = br#"{"Self":{"DNSName":"","TailscaleIPs":["100.101.0.1"]}}"#;
        assert_eq!(read_status(nameless).unwrap().name, None);
        let odd_name = br#"{"Self":{"DNSName":"media/../x.","TailscaleIPs":["100.101.0.1"]}}"#;
        assert_eq!(read_status(odd_name).unwrap().name, None);
        for bad in
            [&br#"{"Self":{"TailscaleIPs":[]}}"#[..], br#"{"Self":{"TailscaleIPs":["10.0.0.1"]}}"#, br"{}", b"<html>"]
        {
            assert_eq!(read_status(bad), None);
        }
    }

    #[test]
    fn whois_gives_a_person_never_a_tagged_device() {
        let person = br#"{"Node":{"ID":5,"Name":"laptop.tail1234.ts.net.","Tags":null},
            "UserProfile":{"ID":123456,"LoginName":"sam@example.com","DisplayName":"Sam"}}"#;
        assert_eq!(read_whois(person), Ok(Person { id: 123456, login_name: "sam@example.com".into() }));
        let untagged = br#"{"Node":{"ID":5},"UserProfile":{"ID":7,"LoginName":"sam\u0007@example.com"}}"#;
        assert_eq!(read_whois(untagged).unwrap().login_name, "sam@example.com");
        for refused in [
            &br#"{"Node":{"Tags":["tag:server"]},"UserProfile":{"ID":123456,"LoginName":"sam@example.com"}}"#[..],
            br#"{"Node":{},"UserProfile":{"ID":999,"LoginName":"tagged-devices"}}"#,
            br#"{"Node":{},"UserProfile":{"ID":0,"LoginName":"sam@example.com"}}"#,
            br#"{"Node":{}}"#,
            br#"{"UserProfile":{"ID":7,"LoginName":"sam@example.com"}}"#,
        ] {
            assert_eq!(read_whois(refused), Err(Refusal::NoPerson), "{}", String::from_utf8_lossy(refused));
        }
        assert_eq!(read_whois(b"not json"), Err(Refusal::Unavailable));
    }

    #[test]
    fn whois_refuses_a_device_that_routes_for_others() {
        let node = |node: &str| {
            format!(r#"{{"Node":{node},"UserProfile":{{"ID":123456,"LoginName":"sam@example.com"}}}}"#).into_bytes()
        };
        // Its own addresses only, said or left implicit.
        for own in [
            r#"{"Addresses":["100.101.0.2/32","fd7a:115c:a1e0::2/128"],"AllowedIPs":["100.101.0.2/32","fd7a:115c:a1e0::2/128"]}"#,
            r#"{"Addresses":["100.101.0.2/32"],"AllowedIPs":null}"#,
            r#"{"Addresses":["100.101.0.2/32"],"PrimaryRoutes":[]}"#,
        ] {
            assert!(read_whois(&node(own)).is_ok(), "{own}");
        }
        // A subnet router, an exit node, routes it was given that aren't
        // primary now, and nonsense.
        for relays in [
            r#"{"Addresses":["100.101.0.2/32"],"AllowedIPs":["100.101.0.2/32","192.168.1.0/24"],"PrimaryRoutes":["192.168.1.0/24"]}"#,
            r#"{"Addresses":["100.101.0.2/32"],"PrimaryRoutes":["10.0.0.0/8"]}"#,
            r#"{"Addresses":["100.101.0.2/32"],"AllowedIPs":["100.101.0.2/32","0.0.0.0/0","::/0"]}"#,
            r#"{"Addresses":["100.101.0.2/32"],"AllowedIPs":["100.101.0.0/24"]}"#,
            r#"{"AllowedIPs":["100.101.0.2/32"]}"#,
            r#"{"Addresses":["nonsense"],"AllowedIPs":[]}"#,
        ] {
            assert_eq!(read_whois(&node(relays)), Err(Refusal::Relays), "{relays}");
        }
        assert_eq!(read_whois(&node(r#"{"IsWireGuardOnly":true}"#)), Err(Refusal::NoPerson));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn asks_tailscaled_over_its_socket() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("ts.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let app = axum::Router::new()
            .route(
                "/localapi/v0/status",
                axum::routing::get(|| async {
                    r#"{"Self":{"DNSName":"media.tail1234.ts.net.","TailscaleIPs":["100.101.0.1","fd7a:115c:a1e0::1"]}}"#
                }),
            )
            .route(
                "/localapi/v0/whois",
                axum::routing::get(
                    |headers: HeaderMap, axum::extract::Query(q): axum::extract::Query<Vec<(String, String)>>| async move {
                        assert_eq!(headers.get(header::HOST).unwrap(), "local-tailscaled.sock");
                        match q.first().map(|(_, v)| v.as_str()) {
                            Some("100.101.0.2:51000") => (
                                axum::http::StatusCode::OK,
                                r#"{"Node":{},"UserProfile":{"ID":42,"LoginName":"sam@example.com"}}"#,
                            ),
                            _ => (axum::http::StatusCode::NOT_FOUND, "no match"),
                        }
                    },
                ),
            );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let tailscale = Tailscale::new(Some(socket));
        let host = headers(&[("host", "media.tail1234.ts.net:7539")]);
        let at = |peer: &str| Some(connection(peer, "100.101.0.1:7539"));
        assert_eq!(
            tailscale.who(at("100.101.0.2:51000"), &host).await,
            Ok(Person { id: 42, login_name: "sam@example.com".into() })
        );
        assert_eq!(tailscale.who(at("100.101.0.3:51000"), &host).await, Err(Refusal::NoPerson));
        assert_eq!(tailscale.who(at("127.0.0.1:51000"), &host).await, Err(Refusal::NotHere));
        assert_eq!(tailscale.who(None, &host).await, Err(Refusal::NotHere));
        // Another of the node's addresses than the one it came to.
        let elsewhere = Some(connection("100.101.0.2:51000", "100.101.0.9:7539"));
        assert_eq!(tailscale.who(elsewhere, &host).await, Err(Refusal::NotHere));

        let nowhere = Tailscale::new(Some(dir.path().join("none.sock")));
        assert_eq!(nowhere.who(at("100.101.0.2:51000"), &host).await, Err(Refusal::Unavailable));
        assert_eq!(Tailscale::new(None).who(at("100.101.0.2:51000"), &host).await, Err(Refusal::Unavailable));
    }
}
