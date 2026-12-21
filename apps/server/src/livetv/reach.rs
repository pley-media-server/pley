//! Where Live TV's requests may go. A provider's lists name the addresses
//! of its channels' streams, their HLS playlists and segments, logos and
//! guides, and its answers redirect: none of that may send the server to an
//! address of this network or computer (an administration page, a cloud's
//! metadata at 169.254.169.254), whose answer a viewer's `stream.ts` would
//! carry back.
//!
//! So Live TV reaches the internet, and of this network only the hosts an
//! administrator typed: a source's address and its guide's, where a
//! Threadfin, a tvheadend or a playlist on a NAS is, SiliconDust's, and the
//! other machines Live TV's settings name (a router that serves a
//! playlist's streams, say).
//! Any port of such a host may be asked, as these programs serve their
//! streams and guides on ports of their own. Whether a host typed is on this
//! network is decided as the source is saved ([`inside`]) and kept with it:
//! a provider's own name that later resolves here, or a guide its playlist
//! names, isn't held, and a name held stays held to this network, so it
//! can't later name a host on the internet that redirects back in.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::RwLock;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use url::Url;

use crate::oauth::fetch::is_public;

/// The most redirects a request is followed through.
const REDIRECTS: usize = 10;

/// How long a typed name is looked up for as a source is saved.
const LOOKUP: Duration = Duration::from_secs(5);

/// Why a request wasn't made.
pub const REFUSED: &str = "the provider named an address on this network that no source has";

/// The host of `address` to hold if it is on this network or computer now:
/// an IP address as written, a name in lowercase whose every address is
/// here; `Some("")` for none (a host on the internet, or no address). `None`
/// for a name that can't be looked up now (a container not started yet),
/// decided again as the server starts or the source is saved.
pub async fn inside(address: &str) -> Option<String> {
    let Ok(url) = Url::parse(address.trim()) else { return Some(String::new()) };
    let here = match url.host() {
        Some(url::Host::Ipv4(ip)) => (!is_public(IpAddr::V4(ip))).then(|| ip.to_string()),
        Some(url::Host::Ipv6(ip)) => (!is_public(IpAddr::V6(ip))).then(|| ip.to_string()),
        Some(url::Host::Domain(name)) => {
            let name = name.to_ascii_lowercase();
            let found: Vec<SocketAddr> =
                tokio::time::timeout(LOOKUP, tokio::net::lookup_host((name.as_str(), 0))).await.ok()?.ok()?.collect();
            (!found.is_empty() && found.iter().all(|addr| !is_public(addr.ip()))).then_some(name)
        }
        None => None,
    };
    Some(here.unwrap_or_default())
}

/// A host an administrator lets Live TV reach (Live TV's settings), as
/// [`Reach`] holds it: an address as written, a name in lowercase. `None`
/// for anything else, such as an address with a scheme, a port or a path.
pub fn host(entry: &str) -> Option<String> {
    let entry = entry.trim();
    let bare = entry.strip_prefix('[').and_then(|inner| inner.strip_suffix(']')).unwrap_or(entry);
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return Some(ip.to_string());
    }
    match url::Host::parse(entry).ok()? {
        url::Host::Domain(name) => (!name.is_empty() && name.len() <= 253).then(|| name.to_ascii_lowercase()),
        url::Host::Ipv4(ip) => Some(ip.to_string()),
        url::Host::Ipv6(ip) => Some(ip.to_string()),
    }
}

/// The hosts of this network or computer Live TV may ask ([`inside`]):
/// those of the sources saved and those the settings name, and those of a
/// source being tried.
#[derive(Default)]
pub struct Reach(RwLock<Hosts>);

#[derive(Default)]
struct Hosts {
    saved: HashSet<String>,
    /// Each host tried, and by how many tries at once.
    tried: HashMap<String, usize>,
}

impl Reach {
    fn holds(&self, host: &str) -> bool {
        let hosts = self.0.read();
        hosts.saved.contains(host) || hosts.tried.contains_key(host)
    }

    /// Whether `url` may be asked. A name is the resolver's to tell, as it
    /// connects ([`Resolver`]); an address written in numbers isn't looked
    /// up, so it is told here.
    pub fn allows(&self, url: &Url) -> bool {
        let ip = match url.host() {
            Some(url::Host::Ipv4(ip)) => IpAddr::V4(ip),
            Some(url::Host::Ipv6(ip)) => IpAddr::V6(ip),
            Some(url::Host::Domain(_)) => return true,
            None => return false,
        };
        is_public(ip) || self.holds(&ip.to_string())
    }

    /// Holds `hosts`, the sources' saved and the settings', in place of
    /// those held before.
    pub fn hold(&self, hosts: HashSet<String>) {
        self.0.write().saved = hosts;
    }

    /// Holds `hosts` while the [`Trying`] lives: a source's being tried
    /// before it's saved.
    pub fn try_hosts(self: &Arc<Self>, hosts: Vec<String>) -> Trying {
        let mut held = self.0.write();
        for host in &hosts {
            *held.tried.entry(host.clone()).or_default() += 1;
        }
        Trying { reach: self.clone(), hosts }
    }
}

/// Hosts held while a source is tried ([`Reach::try_hosts`]).
pub struct Trying {
    reach: Arc<Reach>,
    hosts: Vec<String>,
}

impl Drop for Trying {
    fn drop(&mut self) {
        let mut held = self.reach.0.write();
        for host in &self.hosts {
            if let Some(n) = held.tried.get_mut(host) {
                *n -= 1;
                if *n == 0 {
                    held.tried.remove(host);
                }
            }
        }
    }
}

/// Resolves a name held ([`Reach`]) to this network only, and any
/// other to the internet only. hyper-util connects to exactly the addresses
/// it gives, so a name can't change its answer in between.
struct Resolver(Arc<Reach>);

impl Resolve for Resolver {
    fn resolve(&self, name: Name) -> Resolving {
        let name = name.as_str().to_ascii_lowercase();
        let held = self.0.holds(&name);
        Box::pin(async move {
            let found: Vec<SocketAddr> = tokio::net::lookup_host((name.as_str(), 0))
                .await?
                .filter(|addr| is_public(addr.ip()) != held)
                .collect();
            if found.is_empty() {
                let why = match held {
                    true => format!("{name} is no longer on this network"),
                    false => format!("{name} is on this network, and no source has it"),
                };
                return Err(why.into());
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

/// Live TV's HTTP client: for a provider's addresses, held to where
/// [`Reach`] allows (`reach`), or for an HDHomeRun's, which are pinned to
/// the device elsewhere ([`super::hdhomerun`]) and follow no redirect.
#[derive(Clone)]
pub struct Http {
    client: reqwest::Client,
    reach: Option<Arc<Reach>>,
}

impl Http {
    pub fn provider(reach: &Arc<Reach>) -> reqwest::Result<Self> {
        let allowed = reach.clone();
        let client = reqwest::Client::builder()
            .user_agent(concat!("pley/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::custom(move |attempt| {
                if attempt.previous().len() >= REDIRECTS {
                    attempt.error("too many redirects")
                } else if !allowed.allows(attempt.url()) {
                    attempt.error(REFUSED)
                } else {
                    attempt.follow()
                }
            }))
            .dns_resolver(Arc::new(Resolver(reach.clone())))
            .build()?;
        Ok(Self { client, reach: Some(reach.clone()) })
    }

    pub fn device() -> reqwest::Result<Self> {
        let client = reqwest::Client::builder()
            .user_agent(concat!("pley/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self { client, reach: None })
    }

    /// A GET of `url`, unless it may not be asked.
    pub fn get(&self, url: &str) -> Result<reqwest::RequestBuilder, String> {
        let url = Url::parse(url).map_err(|_| "the provider named a bad address".to_owned())?;
        if self.reach.as_ref().is_some_and(|reach| !reach.allows(&url)) {
            return Err(REFUSED.to_owned());
        }
        Ok(self.client.get(url))
    }

    /// The client itself, for an HDHomeRun's JSON.
    pub fn client(&self) -> &reqwest::Client {
        &self.client
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        s.parse().unwrap()
    }

    fn hosts(hosts: &[&str]) -> HashSet<String> {
        hosts.iter().map(|h| (*h).to_owned()).collect()
    }

    #[tokio::test]
    async fn a_host_is_inside_by_its_address_or_every_address_of_its_name() {
        assert_eq!(inside("http://10.0.0.2:34400/playlist.m3u").await.as_deref(), Some("10.0.0.2"));
        assert_eq!(inside("http://[::1]:8080/").await.as_deref(), Some("::1"));
        assert_eq!(inside("http://LocalHost:8080/list.m3u").await.as_deref(), Some("localhost"));
        assert_eq!(inside("http://203.0.114.7/list.m3u").await.as_deref(), Some(""));
        assert_eq!(inside("not an address").await.as_deref(), Some(""));
        assert_eq!(inside("").await.as_deref(), Some(""));
        assert_eq!(inside("http://pley-no-such-host.invalid/").await, None, "looked up again later");
    }

    #[tokio::test]
    async fn addresses_of_this_network_only_as_saved_or_tried() {
        let reach = Arc::new(Reach::default());
        assert!(reach.allows(&url("http://203.0.114.7/live.ts")));
        assert!(reach.allows(&url("http://provider.example/live.ts")));
        for inside in
            ["http://127.0.0.1:7540/v1/status", "http://169.254.169.254/latest/", "http://[::1]/", "http://10.0.0.2/"]
        {
            assert!(!reach.allows(&url(inside)), "{inside}");
        }
        reach.hold(hosts(&["10.0.0.2"]));
        // Any port of the host saved, nothing else of this network.
        assert!(reach.allows(&url("http://10.0.0.2:5004/auto/v1")));
        assert!(!reach.allows(&url("http://10.0.0.3/")));
        assert!(!reach.allows(&url("http://169.254.169.254/latest/")));
        // Sources changed: what was held goes.
        reach.hold(hosts(&["::1"]));
        assert!(reach.allows(&url("http://[::1]:9/")));
        assert!(!reach.allows(&url("http://10.0.0.2:5004/auto/v1")));
        // A source tried is held while it's tried, by every try of it.
        let one = reach.try_hosts(vec!["10.0.0.3".to_owned()]);
        let two = reach.try_hosts(vec!["10.0.0.3".to_owned()]);
        reach.hold(hosts(&[]));
        assert!(reach.allows(&url("http://10.0.0.3/")));
        drop(one);
        assert!(reach.allows(&url("http://10.0.0.3/")));
        drop(two);
        assert!(!reach.allows(&url("http://10.0.0.3/")));
    }

    #[tokio::test]
    async fn a_name_resolves_to_this_network_only_once_held() {
        let reach = Arc::new(Reach::default());
        let resolver = Resolver(reach.clone());
        assert!(resolver.resolve("localhost".parse().unwrap()).await.is_err());
        reach.hold(hosts(&["localhost"]));
        let found: Vec<SocketAddr> = resolver.resolve("localhost".parse().unwrap()).await.unwrap().collect();
        assert!(!found.is_empty() && found.iter().all(|addr| addr.ip().is_loopback()));
    }

    #[tokio::test]
    async fn requests_and_redirects_stay_where_allowed() {
        let reach = Arc::new(Reach::default());
        let http = Http::provider(&reach).unwrap();
        assert_eq!(http.get("http://127.0.0.1:7540/v1/jobs").unwrap_err(), REFUSED);
        assert!(http.get("http://provider.example/live.ts").is_ok());

        // A source on this computer that redirects to a cloud's metadata.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let app = axum::Router::new().route(
            "/list.m3u",
            axum::routing::get(|| async {
                (axum::http::StatusCode::FOUND, [(axum::http::header::LOCATION, "http://169.254.169.254/latest/")])
            }),
        );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        reach.hold(hosts(&["127.0.0.1"]));
        let err = http.get(&format!("http://127.0.0.1:{port}/list.m3u")).unwrap().send().await.unwrap_err();
        assert!(err.is_redirect(), "{err}");

        // The device client follows nothing and asks where it's told.
        let device = Http::device().unwrap();
        assert!(device.get("http://10.0.0.2/discover.json").is_ok());
    }
}
