//! The server on its owner's Tailscale network, a tailnet: the addresses
//! devices on it reach the server at, which signed-in apps are told with
//! its home ones (`GET /api/server/addresses`), so that an app whose saved
//! address stops answering carries on at another once the server there
//! proves it is the same one (docs/API.md, "The server's other addresses").
//!
//! Pley doesn't join the tailnet itself: Tailscale on the same computer
//! does, and Pley asks it (`tailscaled`'s LocalAPI, a Unix socket or, on
//! Windows, a named pipe) for the computer's MagicDNS name, its tailnet
//! addresses and what Tailscale Serve passes on to Pley with the tailnet's
//! certificate. It only reads: Pley never changes Tailscale's settings.
//! Where nothing answers (no Tailscale, a container without the socket),
//! the tailnet addresses are the network adapters' in 100.64.0.0/10.
//!
//! An address is told only where Pley can be reached at it: its own
//! addresses where the web app listens on them, and a Serve address that
//! passes requests on to a port the web app listens on at this computer's
//! loopback.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::network::Adapter;

/// How long what Tailscale said is kept.
const KEPT: Duration = Duration::from_secs(30);
/// How long Tailscale has to answer.
const ANSWER_TIME: Duration = Duration::from_secs(3);
/// The longest answers read: the computer's status (without its peers),
/// and Serve's settings.
const MAX_STATUS: usize = 1024 * 1024;
const MAX_SERVE: usize = 256 * 1024;
/// The most addresses apps are told.
pub const MAX_ADDRESSES: usize = 16;

/// Where `tailscaled` answers when nothing else is said: its socket on
/// Linux, the open-source daemon's on macOS (Tailscale's Mac apps answer on
/// a port with a password, which Pley doesn't use), and its named pipe on
/// Windows.
pub fn default_socket() -> Option<PathBuf> {
    if cfg!(target_os = "linux") {
        Some(PathBuf::from("/var/run/tailscale/tailscaled.sock"))
    } else if cfg!(target_os = "macos") {
        Some(PathBuf::from("/var/run/tailscaled.socket"))
    } else if cfg!(windows) {
        Some(PathBuf::from(r"\\.\pipe\ProtectedPrefix\Administrators\Tailscale\tailscaled"))
    } else {
        None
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

/// What Tailscale on this computer says it is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// On the tailnet.
    Running,
    /// Waiting for someone to sign it in, or for the tailnet's owner to
    /// approve the computer.
    NeedsLogin,
    /// Turned off, or starting.
    Stopped,
    /// Nothing answered: no Tailscale here, or Pley can't reach it.
    Unavailable,
}

/// An address Tailscale Serve gives the computer, and the port it passes
/// requests on to at this computer's loopback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Served {
    /// An origin: `https://nas.tail1234.ts.net`.
    pub url: String,
    pub port: u16,
}

/// This computer on the tailnet, as Tailscale says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub state: State,
    /// Its MagicDNS name, lowercase, without the final dot.
    pub name: Option<String>,
    /// Its tailnet addresses.
    pub ips: Vec<IpAddr>,
    /// The tailnet gives it HTTPS certificates for its name.
    pub https: bool,
    /// What Tailscale Serve passes on to this computer's loopback.
    pub served: Vec<Served>,
}

impl Node {
    pub fn unavailable() -> Self {
        Self { state: State::Unavailable, name: None, ips: Vec::new(), https: false, served: Vec::new() }
    }
}

/// Tailscale on this computer, asked through its LocalAPI.
pub struct Tailnet {
    socket: Option<PathBuf>,
    /// What it said last, and when: one question at a time.
    seen: tokio::sync::Mutex<Option<(Instant, Arc<Node>)>>,
}

impl Tailnet {
    pub fn new(socket: Option<PathBuf>) -> Self {
        Self { socket, seen: tokio::sync::Mutex::new(None) }
    }

    /// Where Pley asks, if anywhere.
    pub fn socket(&self) -> Option<&Path> {
        self.socket.as_deref()
    }

    /// This computer on the tailnet, as Tailscale said within [`KEPT`].
    pub async fn node(&self) -> Arc<Node> {
        let mut seen = self.seen.lock().await;
        if let Some((at, node)) = seen.as_ref()
            && at.elapsed() < KEPT
        {
            return node.clone();
        }
        let node = Arc::new(self.ask().await);
        *seen = Some((Instant::now(), node.clone()));
        node
    }

    async fn ask(&self) -> Node {
        let Some(socket) = self.socket.as_deref() else { return Node::unavailable() };
        let status = match local_api(socket, "/localapi/v0/status?peers=false", MAX_STATUS).await {
            Ok(body) => body,
            Err(err) => {
                tracing::debug!("Tailscale at {} didn't say its status: {err}", socket.display());
                return Node::unavailable();
            }
        };
        let Some(mut node) = read_status(&status) else {
            tracing::debug!("Tailscale at {} said a status Pley can't read", socket.display());
            return Node::unavailable();
        };
        if node.state == State::Running {
            match local_api(socket, "/localapi/v0/serve-config", MAX_SERVE).await {
                Ok(body) => node.served = read_serve(&body),
                Err(err) => tracing::debug!("Tailscale at {} didn't say what it serves: {err}", socket.display()),
            }
        }
        node
    }
}

#[derive(Deserialize)]
struct Status {
    #[serde(rename = "BackendState", default)]
    state: String,
    #[serde(rename = "Self")]
    me: Option<SelfStatus>,
    /// The names the tailnet gives this computer certificates for.
    #[serde(rename = "CertDomains", default)]
    cert_domains: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct SelfStatus {
    #[serde(rename = "TailscaleIPs", default)]
    ips: Option<Vec<String>>,
    #[serde(rename = "DNSName", default)]
    name: String,
}

/// A DNS name as Tailscale writes one, lowercase and without the final
/// dot, when it is one.
fn dns_name(value: &str) -> Option<String> {
    let name = value.trim().trim_end_matches('.').to_ascii_lowercase();
    let fine = !name.is_empty()
        && name.len() <= 253
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        });
    fine.then_some(name)
}

/// This computer from Tailscale's status: its state, its tailnet addresses
/// (only those in Tailscale's ranges), its MagicDNS name, and whether the
/// tailnet gives it certificates.
pub fn read_status(body: &[u8]) -> Option<Node> {
    let status: Status = serde_json::from_slice(body).ok()?;
    let state = match status.state.as_str() {
        "Running" => State::Running,
        "NeedsLogin" | "NeedsMachineAuth" => State::NeedsLogin,
        _ => State::Stopped,
    };
    let me = status.me;
    let mut ips: Vec<IpAddr> = me
        .iter()
        .flat_map(|me| me.ips.iter().flatten())
        .filter_map(|a| a.parse::<IpAddr>().ok())
        .map(|ip| ip.to_canonical())
        .filter(|ip| in_tailnet(*ip))
        .collect();
    ips.dedup();
    let name = me.as_ref().and_then(|me| dns_name(&me.name));
    let https = name.as_ref().is_some_and(|name| {
        status.cert_domains.iter().flatten().any(|domain| dns_name(domain).as_deref() == Some(name.as_str()))
    });
    Some(Node { state, name, ips, https, served: Vec::new() })
}

/// Tailscale Serve's settings (Tailscale's `ipn.ServeConfig`), the parts
/// that say what is served over HTTP(S).
#[derive(Deserialize, Default)]
struct ServeConfig {
    /// By port: whether Serve answers HTTPS or HTTP there.
    #[serde(rename = "TCP", default)]
    tcp: Option<HashMap<String, TcpHandler>>,
    /// By `host:port`: what each path is passed on to.
    #[serde(rename = "Web", default)]
    web: Option<HashMap<String, WebServer>>,
    /// What a `tailscale serve` running in a terminal serves, by session.
    #[serde(rename = "Foreground", default)]
    foreground: Option<HashMap<String, ServeConfig>>,
}

#[derive(Deserialize)]
struct TcpHandler {
    #[serde(rename = "HTTPS", default)]
    https: bool,
    #[serde(rename = "HTTP", default)]
    http: bool,
}

#[derive(Deserialize)]
struct WebServer {
    #[serde(rename = "Handlers", default)]
    handlers: Option<HashMap<String, Handler>>,
}

#[derive(Deserialize)]
struct Handler {
    #[serde(rename = "Proxy", default)]
    proxy: String,
}

/// The addresses Tailscale Serve answers at whose whole site (`/`) it
/// passes on over plain HTTP to a port of this computer's loopback, as
/// `tailscale serve 7539` sets it up. Pley sits at a site's root, so a
/// path of its own isn't one of them.
pub fn read_serve(body: &[u8]) -> Vec<Served> {
    let Ok(config) = serde_json::from_slice::<Option<ServeConfig>>(body) else { return Vec::new() };
    let mut served = Vec::new();
    if let Some(config) = config {
        collect_served(&config, &mut served);
        for nested in config.foreground.iter().flat_map(|sessions| sessions.values()) {
            collect_served(nested, &mut served);
        }
    }
    served.sort_by(|a, b| a.url.cmp(&b.url));
    served.dedup();
    served
}

fn collect_served(config: &ServeConfig, served: &mut Vec<Served>) {
    for (host_port, site) in config.web.iter().flatten() {
        let Some((host, port)) = host_port.rsplit_once(':') else { continue };
        let (Some(host), Ok(port)) = (dns_name(host), port.parse::<u16>()) else { continue };
        let Some(tcp) = config.tcp.as_ref().and_then(|tcp| tcp.get(&port.to_string())) else { continue };
        let scheme = if tcp.https {
            "https"
        } else if tcp.http {
            "http"
        } else {
            continue;
        };
        let Some(root) = site.handlers.as_ref().and_then(|handlers| handlers.get("/")) else { continue };
        let Some(to) = loopback_port(&root.proxy) else { continue };
        let Ok(url) = url::Url::parse(&format!("{scheme}://{host}:{port}")) else { continue };
        served.push(Served { url: url.origin().ascii_serialization(), port: to });
    }
}

/// The port of a Serve target on this computer's loopback, over plain
/// HTTP: `http://127.0.0.1:7539`, `http://localhost:7539`, or `7539` and
/// `localhost:7539` as Tailscale may write them.
fn loopback_port(proxy: &str) -> Option<u16> {
    let proxy = proxy.trim();
    if let Ok(port) = proxy.parse::<u16>() {
        return Some(port);
    }
    let url =
        url::Url::parse(&if proxy.contains("://") { proxy.to_owned() } else { format!("http://{proxy}") }).ok()?;
    let loopback = match url.host()? {
        url::Host::Ipv4(ip) => ip.is_loopback(),
        url::Host::Ipv6(ip) => ip.is_loopback(),
        url::Host::Domain(name) => name.eq_ignore_ascii_case("localhost"),
    };
    (url.scheme() == "http" && loopback && url.path() == "/" && url.query().is_none())
        .then(|| url.port_or_known_default())
        .flatten()
}

/// The kind of network an address is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Network {
    /// The home network: one of the server's adapters' private addresses.
    Local,
    /// The tailnet.
    Tailscale,
}

/// An address apps reach the server at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Address {
    /// An origin: `http://192.168.1.20:7539`.
    pub url: String,
    pub network: Network,
}

/// What the addresses are told from.
pub struct Seen<'a> {
    /// Where the web app listens now.
    pub web: &'a [SocketAddr],
    pub adapters: &'a [Adapter],
    /// Pley is in a container on Docker's own network, whose addresses the
    /// home network can't reach (see [`crate::network::on_container_network`]).
    pub container_network: bool,
    pub node: &'a Node,
    /// The settings' `tailscale` and `tailscale_address`.
    pub tailscale: bool,
    pub tailscale_address: &'a str,
}

/// The port the web app listens on at `ip`, if it does: on `ip` itself, or
/// on every address. `[::]` takes IPv4 too, but on Windows.
fn port_at(web: &[SocketAddr], ip: IpAddr) -> Option<u16> {
    web.iter()
        .find(|addr| {
            addr.ip() == ip
                || (addr.ip().is_unspecified()
                    && (addr.is_ipv4() == ip.is_ipv4() || (addr.is_ipv6() && ip.is_ipv4() && !cfg!(windows))))
        })
        .map(|addr| addr.port())
}

/// Whether the web app listens on `port` at this computer's loopback.
fn on_loopback(web: &[SocketAddr], port: u16) -> bool {
    web.iter().any(|addr| addr.port() == port && (addr.ip().is_loopback() || addr.ip().is_unspecified()))
}

fn origin(scheme: &str, ip: IpAddr, port: u16) -> Option<String> {
    let url = url::Url::parse(&format!("{scheme}://{}", SocketAddr::new(ip, port))).ok()?;
    Some(url.origin().ascii_serialization())
}

/// Whether `adapter` is Tailscale's own: its 100.64.0.0/10 addresses are
/// then the tailnet's, not a carrier's shared ones (CGNAT).
fn tailscales(adapter: &Adapter) -> bool {
    let name = adapter.name.to_ascii_lowercase();
    let described = adapter.description.as_deref().is_some_and(|d| d.to_ascii_lowercase().contains("tailscale"));
    // macOS names every tunnel utun: Tailscale's app has one.
    name.starts_with("tailscale") || name.starts_with("utun") || described
}

/// Whether `adapter` is a virtual machine's, container's or VPN's network
/// on this computer rather than the home network: apps aren't told its
/// addresses.
fn virtual_network(adapter: &Adapter) -> bool {
    let name = adapter.name.to_ascii_lowercase();
    let names = ["docker", "br-", "veth", "virbr", "vmnet", "vboxnet", "cni", "flannel", "wg", "tun", "tap", "zt"];
    let description = adapter.description.as_deref().unwrap_or_default().to_ascii_lowercase();
    let kinds = ["hyper-v", "virtualbox", "vmware", "wireguard", "openvpn", "tap-windows", "wintun", "zerotier"];
    names.iter().any(|n| name.starts_with(n))
        || name.starts_with("vethernet")
        || kinds.iter().any(|k| description.contains(k))
        || tailscales(adapter)
}

/// The addresses apps are told, at most [`MAX_ADDRESSES`]: the home
/// network's first, then the tailnet's (the one an administrator gave, a
/// Serve address, the MagicDNS name, then the addresses themselves).
pub fn addresses(seen: &Seen) -> Vec<Address> {
    let mut found: Vec<Address> = Vec::new();
    let mut add = |url: Option<String>, network: Network| {
        if let Some(url) = url
            && !found.iter().any(|a| a.url == url)
        {
            found.push(Address { url, network });
        }
    };
    if !seen.container_network {
        let home = seen.adapters.iter().filter(|a| a.up && !virtual_network(a));
        for ip in home.flat_map(|a| &a.addresses) {
            if ip.is_private() && !crate::setup::is_shared_address(*ip) {
                let ip = IpAddr::V4(*ip);
                add(port_at(seen.web, ip).and_then(|port| origin("http", ip, port)), Network::Local);
            }
        }
    }
    if seen.tailscale {
        if !seen.tailscale_address.is_empty() {
            add(Some(seen.tailscale_address.to_owned()), Network::Tailscale);
        }
        // Serve answers only while Tailscale runs.
        let running = seen.node.state == State::Running;
        for served in seen.node.served.iter().filter(|served| running && on_loopback(seen.web, served.port)) {
            add(Some(served.url.clone()), Network::Tailscale);
        }
        let ips: Vec<IpAddr> = match seen.node.state {
            // Tailscale's, where they are this computer's own: in a container
            // on a network of its own, the host's tailnet addresses aren't.
            State::Running => {
                let own = |ip: &IpAddr| match ip {
                    IpAddr::V4(v4) => seen.adapters.iter().any(|a| a.up && a.addresses.contains(v4)),
                    IpAddr::V6(_) => false,
                };
                // The adapters show IPv4 alone: IPv6 goes with it.
                let here = seen.node.ips.iter().any(own);
                seen.node.ips.iter().filter(|ip| own(ip) || (here && ip.is_ipv6())).copied().collect()
            }
            // Without Tailscale to ask, its adapter's addresses.
            State::Unavailable => seen
                .adapters
                .iter()
                .filter(|a| a.up && tailscales(a))
                .flat_map(|a| &a.addresses)
                .filter(|ip| crate::setup::is_shared_address(**ip))
                .map(|ip| IpAddr::V4(*ip))
                .collect(),
            State::NeedsLogin | State::Stopped => Vec::new(),
        };
        let reached: Vec<(IpAddr, u16)> =
            ips.into_iter().filter_map(|ip| port_at(seen.web, ip).map(|port| (ip, port))).collect();
        if let (Some(name), Some((_, port))) = (&seen.node.name, reached.iter().find(|(ip, _)| ip.is_ipv4())) {
            add(
                url::Url::parse(&format!("http://{name}:{port}")).ok().map(|u| u.origin().ascii_serialization()),
                Network::Tailscale,
            );
        }
        for (ip, port) in reached {
            add(origin("http", ip, port), Network::Tailscale);
        }
    }
    found.truncate(MAX_ADDRESSES);
    found
}

/// This computer on the tailnet and the addresses apps are told, now.
pub async fn of(state: &crate::state::AppState) -> anyhow::Result<(Arc<Node>, Vec<Address>, Vec<SocketAddr>)> {
    let (adapters, contained) =
        tokio::task::spawn_blocking(|| (crate::network::adapters(), crate::network::in_container())).await?;
    let web: Vec<SocketAddr> = state
        .network
        .listeners()
        .into_iter()
        .filter(|l| l.kind == crate::network::Kind::Web && l.error.is_none())
        .map(|l| l.address)
        .collect();
    let settings = state.settings.get();
    let node = state.tailnet.node().await;
    let found = addresses(&Seen {
        web: &web,
        adapters: &adapters,
        container_network: crate::network::on_container_network(contained, &adapters),
        node: &node,
        tailscale: settings.tailscale,
        tailscale_address: &settings.tailscale_address,
    });
    Ok((node, found, web))
}

/// The port Tailscale Serve should pass requests on to: the web app's at
/// this computer's loopback, if it listens there.
pub fn serve_port(web: &[SocketAddr]) -> Option<u16> {
    web.iter().find(|addr| addr.ip().is_loopback() || addr.ip().is_unspecified()).map(|addr| addr.port())
}

/// `GET path` from the LocalAPI at `socket`, at most `max` bytes of it,
/// within [`ANSWER_TIME`].
async fn local_api(socket: &Path, path: &str, max: usize) -> Result<Vec<u8>, String> {
    let call = async {
        let io = connect(socket).await.map_err(|err| err.to_string())?;
        get(io, path, max).await
    };
    tokio::time::timeout(ANSWER_TIME, call).await.map_err(|_| "it took too long".to_owned())?
}

#[cfg(unix)]
async fn connect(socket: &Path) -> std::io::Result<tokio::net::UnixStream> {
    tokio::net::UnixStream::connect(socket).await
}

#[cfg(windows)]
async fn connect(socket: &Path) -> std::io::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
    tokio::net::windows::named_pipe::ClientOptions::new().open(socket)
}

#[cfg(not(any(unix, windows)))]
async fn connect(_socket: &Path) -> std::io::Result<tokio::io::DuplexStream> {
    Err(std::io::Error::other("Pley asks Tailscale over a Unix socket or a named pipe only"))
}

/// `GET path` over `io`, an HTTP/1.1 connection to the LocalAPI.
async fn get<T>(io: T, path: &str, max: usize) -> Result<Vec<u8>, String>
where
    T: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    use axum::http::header;
    use hyper_util::rt::TokioIo;

    let (mut sender, connection) =
        hyper::client::conn::http1::handshake(TokioIo::new(io)).await.map_err(|err| err.to_string())?;
    let _driver = Driver(tokio::spawn(connection));
    let request = axum::http::Request::get(path)
        // The LocalAPI answers only this name, against DNS rebinding.
        .header(header::HOST, "local-tailscaled.sock")
        .body(axum::body::Body::empty())
        .map_err(|err| err.to_string())?;
    let response = sender.send_request(request).await.map_err(|err| err.to_string())?;
    if !response.status().is_success() {
        return Err(format!("it answered {}", response.status().as_u16()));
    }
    let body =
        axum::body::to_bytes(axum::body::Body::new(response.into_body()), max).await.map_err(|err| err.to_string())?;
    Ok(body.to_vec())
}

/// The task driving a connection to the LocalAPI, ended with it.
struct Driver<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for Driver<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, Ipv6Addr};

    use super::*;

    fn adapter(name: &str, up: bool, addresses: &[&str]) -> Adapter {
        Adapter {
            name: name.into(),
            description: None,
            up,
            addresses: addresses.iter().map(|a| a.parse().unwrap()).collect(),
            network: None,
        }
    }

    fn web(addresses: &[&str]) -> Vec<SocketAddr> {
        addresses.iter().map(|a| a.parse().unwrap()).collect()
    }

    fn running() -> Node {
        Node {
            state: State::Running,
            name: Some("nas.tail1234.ts.net".into()),
            ips: vec!["100.101.102.103".parse().unwrap(), "fd7a:115c:a1e0::1".parse().unwrap()],
            https: true,
            served: vec![Served { url: "https://nas.tail1234.ts.net".into(), port: 7539 }],
        }
    }

    fn urls(found: &[Address]) -> Vec<(&str, Network)> {
        found.iter().map(|a| (a.url.as_str(), a.network)).collect()
    }

    #[test]
    fn tailnet_addresses_are_tailscales_ranges() {
        assert!(in_tailnet(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1))));
        assert!(in_tailnet(IpAddr::V4(Ipv4Addr::new(100, 127, 255, 255))));
        assert!(!in_tailnet(IpAddr::V4(Ipv4Addr::new(100, 128, 0, 1))));
        assert!(!in_tailnet(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 2))));
        assert!(in_tailnet("fd7a:115c:a1e0::1".parse().unwrap()));
        assert!(in_tailnet("::ffff:100.101.1.2".parse().unwrap()), "as a dual-stack socket writes it");
        assert!(!in_tailnet("fd7a:115c:a1e1::1".parse().unwrap()));
        assert!(!in_tailnet(IpAddr::V6(Ipv6Addr::LOCALHOST)));
    }

    #[test]
    fn the_status_says_the_name_addresses_and_certificates() {
        let body = br#"{
            "BackendState": "Running",
            "Self": { "DNSName": "NAS.tail1234.ts.net.",
                      "TailscaleIPs": ["100.101.102.103", "fd7a:115c:a1e0::1", "192.168.1.20", "nonsense"] },
            "CertDomains": ["nas.tail1234.ts.net"]
        }"#;
        let node = read_status(body).unwrap();
        assert_eq!(node.state, State::Running);
        assert_eq!(node.name.as_deref(), Some("nas.tail1234.ts.net"));
        assert_eq!(node.ips, running().ips, "only the tailnet's");
        assert!(node.https);

        let off = read_status(
            br#"{"BackendState":"NeedsLogin","Self":{"DNSName":"","TailscaleIPs":null},"CertDomains":null}"#,
        )
        .unwrap();
        assert_eq!((off.state, off.name, off.ips.len(), off.https), (State::NeedsLogin, None, 0, false));
        assert_eq!(read_status(br#"{"BackendState":"Stopped"}"#).unwrap().state, State::Stopped);
        assert_eq!(read_status(br#"{"BackendState":"Starting"}"#).unwrap().state, State::Stopped);
        let odd = read_status(br#"{"BackendState":"Running","Self":{"DNSName":"bad name.ts.net."}}"#).unwrap();
        assert_eq!(odd.name, None, "not a DNS name");
        assert!(read_status(b"not json").is_none());
    }

    #[test]
    fn serve_is_read_for_what_it_passes_on_to_this_computer() {
        let body = br#"{
            "TCP": { "443": { "HTTPS": true }, "8443": { "HTTPS": true }, "80": { "HTTP": true }, "10000": {} },
            "Web": {
                "nas.tail1234.ts.net:443": { "Handlers": { "/": { "Proxy": "http://127.0.0.1:7539" } } },
                "nas.tail1234.ts.net:8443": { "Handlers": { "/": { "Proxy": "http://localhost:8080" } } },
                "nas.tail1234.ts.net:80": { "Handlers": { "/": { "Proxy": "7539" } } },
                "nas.tail1234.ts.net:10000": { "Handlers": { "/": { "Proxy": "http://127.0.0.1:7539" } } },
                "other.tail1234.ts.net:443": { "Handlers": { "/pley": { "Proxy": "http://127.0.0.1:7539" } } },
                "third.tail1234.ts.net:443": { "Handlers": { "/": { "Proxy": "http://192.168.1.5:7539" } } },
                "fourth.tail1234.ts.net:443": { "Handlers": { "/": { "Path": "/srv/files" } } }
            },
            "Foreground": {
                "session": { "TCP": { "443": { "HTTPS": true } },
                             "Web": { "fifth.tail1234.ts.net:443": { "Handlers": { "/": { "Proxy": "localhost:7539" } } } } }
            }
        }"#;
        let served = read_serve(body);
        assert_eq!(
            served,
            vec![
                Served { url: "http://nas.tail1234.ts.net".into(), port: 7539 },
                Served { url: "https://fifth.tail1234.ts.net".into(), port: 7539 },
                Served { url: "https://nas.tail1234.ts.net".into(), port: 7539 },
                Served { url: "https://nas.tail1234.ts.net:8443".into(), port: 8080 },
            ],
            "the whole site passed on to this computer, over HTTP(S) on a port Serve says it answers"
        );
        assert!(read_serve(b"null").is_empty(), "nothing served");
        assert!(read_serve(b"{}").is_empty());
        assert!(read_serve(b"{\"Web\":null,\"TCP\":null}").is_empty());
        assert!(read_serve(b"garbage").is_empty());
        assert_eq!(loopback_port("http://[::1]:7539"), Some(7539));
        assert_eq!(loopback_port("https://127.0.0.1:7539"), None, "Pley speaks plain HTTP");
        assert_eq!(loopback_port("http://127.0.0.1:7539/web"), None, "not Pley's root");
        assert_eq!(loopback_port("http://localhost"), Some(80));
    }

    #[test]
    fn home_and_tailnet_addresses_where_pley_listens() {
        let adapters = [
            adapter("Ethernet", true, &["192.168.1.20"]),
            adapter("Wi-Fi", false, &["192.168.1.40"]),
            adapter("Tailscale", true, &["100.101.102.103"]),
            adapter("WAN", true, &["203.0.113.9"]),
        ];
        let node = running();
        let every = web(&["0.0.0.0:7539"]);
        let seen = Seen {
            web: &every,
            adapters: &adapters,
            container_network: false,
            node: &node,
            tailscale: true,
            tailscale_address: "",
        };
        assert_eq!(
            urls(&addresses(&seen)),
            [
                ("http://192.168.1.20:7539", Network::Local),
                ("https://nas.tail1234.ts.net", Network::Tailscale),
                ("http://nas.tail1234.ts.net:7539", Network::Tailscale),
                ("http://100.101.102.103:7539", Network::Tailscale),
            ],
            "not a public address, nor an adapter that isn't connected; IPv6 only where Pley listens on it"
        );

        let dual = web(&["[::]:7539"]);
        let found = addresses(&Seen { web: &dual, ..seen });
        let v6 = found.iter().any(|a| a.url == "http://[fd7a:115c:a1e0::1]:7539");
        assert!(v6, "[::] takes IPv6");
        assert_eq!(
            found.iter().any(|a| a.url == "http://192.168.1.20:7539"),
            !cfg!(windows),
            "and IPv4 but on Windows"
        );

        let off = addresses(&Seen { tailscale: false, ..seen });
        assert_eq!(urls(&off), [("http://192.168.1.20:7539", Network::Local)], "the tailnet turned off");

        let given = addresses(&Seen { tailscale_address: "https://pley.example.ts.net", ..seen });
        assert_eq!(given[1].url, "https://pley.example.ts.net", "the administrator's first on the tailnet");
    }

    #[test]
    fn a_server_on_loopback_has_only_what_serve_passes_on() {
        let adapters = [adapter("eth0", true, &["192.168.1.20"]), adapter("tailscale0", true, &["100.101.102.103"])];
        let node = running();
        let local = web(&["127.0.0.1:7539"]);
        let seen = Seen {
            web: &local,
            adapters: &adapters,
            container_network: false,
            node: &node,
            tailscale: true,
            tailscale_address: "",
        };
        assert_eq!(urls(&addresses(&seen)), [("https://nas.tail1234.ts.net", Network::Tailscale)]);
        let elsewhere = web(&["127.0.0.1:8000"]);
        assert!(addresses(&Seen { web: &elsewhere, ..seen }).is_empty(), "Serve passes on to another port");
        assert_eq!(serve_port(&local), Some(7539));
        assert_eq!(serve_port(&web(&["192.168.1.20:7539"])), None);
    }

    #[test]
    fn listening_on_chosen_addresses_tells_those_alone() {
        let adapters = [
            adapter("eth0", true, &["192.168.1.20"]),
            adapter("eth1", true, &["10.0.0.5"]),
            adapter("tailscale0", true, &["100.101.102.103"]),
        ];
        let node = running();
        let chosen = web(&["127.0.0.1:7539", "10.0.0.5:7539", "100.101.102.103:8080"]);
        let seen = Seen {
            web: &chosen,
            adapters: &adapters,
            container_network: false,
            node: &node,
            tailscale: true,
            tailscale_address: "",
        };
        assert_eq!(
            urls(&addresses(&seen)),
            [
                ("http://10.0.0.5:7539", Network::Local),
                ("https://nas.tail1234.ts.net", Network::Tailscale),
                ("http://nas.tail1234.ts.net:8080", Network::Tailscale),
                ("http://100.101.102.103:8080", Network::Tailscale),
            ]
        );
    }

    #[test]
    fn without_tailscale_to_ask_its_adapters_addresses() {
        let adapters = [adapter("eth0", true, &["172.17.0.2"]), adapter("utun4", true, &["100.101.102.103"])];
        let node = Node::unavailable();
        let every = web(&["0.0.0.0:7539"]);
        let seen = Seen {
            web: &every,
            adapters: &adapters,
            container_network: true,
            node: &node,
            tailscale: true,
            tailscale_address: "",
        };
        assert_eq!(
            urls(&addresses(&seen)),
            [("http://100.101.102.103:7539", Network::Tailscale)],
            "no home address on Docker's own network"
        );
        let stopped = Node { state: State::Stopped, ..running() };
        let found = addresses(&Seen { node: &stopped, container_network: false, ..seen });
        assert_eq!(urls(&found), [("http://172.17.0.2:7539", Network::Local)], "Tailscale is off");
    }

    #[test]
    fn a_carriers_shared_address_and_virtual_networks_arent_told() {
        let adapters = [
            adapter("eth0", true, &["192.168.1.20"]),
            adapter("docker0", true, &["172.17.0.1"]),
            adapter("wg0", true, &["10.8.0.1"]),
            adapter("vEthernet (WSL)", true, &["172.29.0.1"]),
            // An LTE modem behind the carrier's NAT.
            adapter("wwan0", true, &["100.70.1.2"]),
        ];
        let node = Node::unavailable();
        let every = web(&["0.0.0.0:7539"]);
        let seen = Seen {
            web: &every,
            adapters: &adapters,
            container_network: false,
            node: &node,
            tailscale: true,
            tailscale_address: "",
        };
        assert_eq!(urls(&addresses(&seen)), [("http://192.168.1.20:7539", Network::Local)]);
        let windows = [Adapter {
            description: Some("Tailscale Tunnel".into()),
            ..adapter("Tailscale", true, &["100.101.102.103"])
        }];
        let found = addresses(&Seen { adapters: &windows, ..seen });
        assert_eq!(urls(&found), [("http://100.101.102.103:7539", Network::Tailscale)]);
    }

    #[test]
    fn the_hosts_tailnet_isnt_a_containers() {
        // Docker's bridge, with the host's socket mounted.
        let adapters = [adapter("eth0", true, &["172.17.0.2"])];
        let node = running();
        let every = web(&["0.0.0.0:7539"]);
        let seen = Seen {
            web: &every,
            adapters: &adapters,
            container_network: true,
            node: &node,
            tailscale: true,
            tailscale_address: "",
        };
        assert_eq!(
            urls(&addresses(&seen)),
            [("https://nas.tail1234.ts.net", Network::Tailscale)],
            "only what Serve on the host passes on to the published port"
        );
    }

    #[test]
    fn at_most_sixteen() {
        let many: Vec<String> = (1..=40).map(|i| format!("10.0.0.{i}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let adapters = [adapter("eth0", true, &many)];
        let node = running();
        let every = web(&["0.0.0.0:7539"]);
        let found = addresses(&Seen {
            web: &every,
            adapters: &adapters,
            container_network: false,
            node: &node,
            tailscale: true,
            tailscale_address: "",
        });
        assert_eq!(found.len(), MAX_ADDRESSES);
    }

    /// A LocalAPI that answers each question from `answers` by path, as
    /// `tailscaled` would, at `socket`.
    async fn fake_tailscaled(socket: &Path, answers: &'static [(&'static str, &'static str)]) {
        use axum::extract::Request;

        let app = axum::Router::new().fallback(move |request: Request| async move {
            assert_eq!(request.headers()["host"], "local-tailscaled.sock");
            let path = request.uri().path_and_query().map(|p| p.as_str().to_owned()).unwrap_or_default();
            match answers.iter().find(|(p, _)| *p == path) {
                Some((_, body)) => (axum::http::StatusCode::OK, *body).into_response(),
                None => axum::http::StatusCode::NOT_FOUND.into_response(),
            }
        });
        serve_at(socket, app).await;
    }

    use axum::response::IntoResponse;

    #[cfg(unix)]
    async fn serve_at(socket: &Path, app: axum::Router) {
        let listener = tokio::net::UnixListener::bind(socket).unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    }

    #[cfg(windows)]
    async fn serve_at(socket: &Path, app: axum::Router) {
        use hyper_util::rt::TokioIo;
        use tokio::net::windows::named_pipe::ServerOptions;

        let name = socket.to_owned();
        let mut server = ServerOptions::new().first_pipe_instance(true).create(&name).unwrap();
        tokio::spawn(async move {
            loop {
                server.connect().await.unwrap();
                let connected = server;
                server = ServerOptions::new().create(&name).unwrap();
                let service = hyper::service::service_fn({
                    let app = app.clone();
                    move |request: hyper::Request<hyper::body::Incoming>| {
                        let app = app.clone();
                        async move {
                            use tower::ServiceExt;
                            app.oneshot(request.map(axum::body::Body::new)).await
                        }
                    }
                });
                tokio::spawn(
                    hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(connected), service),
                );
            }
        });
    }

    fn test_socket() -> (Option<tempfile::TempDir>, PathBuf) {
        if cfg!(windows) {
            (None, PathBuf::from(format!(r"\\.\pipe\pley-test-tailscaled-{}", uuid::Uuid::new_v4().simple())))
        } else {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("tailscaled.sock");
            (Some(dir), path)
        }
    }

    #[tokio::test]
    async fn tailscale_is_asked_through_its_local_api() {
        let (_dir, socket) = test_socket();
        fake_tailscaled(
            &socket,
            &[
                (
                    "/localapi/v0/status?peers=false",
                    r#"{"BackendState":"Running","Self":{"DNSName":"nas.tail1234.ts.net.","TailscaleIPs":["100.101.102.103"]},"CertDomains":["nas.tail1234.ts.net"]}"#,
                ),
                (
                    "/localapi/v0/serve-config",
                    r#"{"TCP":{"443":{"HTTPS":true}},"Web":{"nas.tail1234.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:7539"}}}}}"#,
                ),
            ],
        )
        .await;
        let tailnet = Tailnet::new(Some(socket.clone()));
        let node = tailnet.node().await;
        assert_eq!(node.state, State::Running);
        assert_eq!(node.name.as_deref(), Some("nas.tail1234.ts.net"));
        assert_eq!(node.served, [Served { url: "https://nas.tail1234.ts.net".into(), port: 7539 }]);
        assert!(Arc::ptr_eq(&node, &tailnet.node().await), "kept for a while");

        let (_other, nowhere) = test_socket();
        assert_eq!(Tailnet::new(Some(nowhere)).node().await.state, State::Unavailable);
        assert_eq!(Tailnet::new(None).node().await.state, State::Unavailable);
    }
}
