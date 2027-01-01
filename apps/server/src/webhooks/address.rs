//! Where webhooks may go: an `http` or `https` address of any host, the home
//! network's included (Home Assistant, a script on the same computer), but
//! never one where a cloud answers for the machine itself, nor one that
//! isn't a host's. An address typed in is checked as it is saved and before
//! each delivery; a name, on every address it resolves to, as it is
//! connected to ([`Resolver`]), so a name that resolves elsewhere later
//! changes nothing.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use url::{Host, Url};

/// The longest address taken: Discord's and Slack's are about 120 bytes.
pub const MAX_URL: usize = 2048;

/// Why an address isn't taken, in the words the settings show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// `text` as an address webhooks may go to: trimmed, `http` or `https`, with
/// a host that isn't [`forbidden`]; a `#fragment`, which is never sent, is
/// left out.
pub fn check(text: &str) -> Result<Url, Refused> {
    let text = text.trim();
    if text.is_empty() {
        return Err(Refused("give the address to send to".into()));
    }
    if text.len() > MAX_URL {
        return Err(Refused(format!("the address is longer than {MAX_URL} characters")));
    }
    let mut url = Url::parse(text).map_err(|_| Refused("that isn't an address: start it with https://".into()))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(Refused("the address must start with https:// or http://".into()));
    }
    match url.host() {
        None => return Err(Refused("the address has no host".into())),
        Some(Host::Domain(name)) if name.trim_end_matches('.').is_empty() => {
            return Err(Refused("the address has no host".into()));
        }
        Some(Host::Ipv4(ip)) if forbidden(IpAddr::V4(ip)) => return Err(not_there(IpAddr::V4(ip))),
        Some(Host::Ipv6(ip)) if forbidden(IpAddr::V6(ip)) => return Err(not_there(IpAddr::V6(ip))),
        Some(_) => {}
    }
    url.set_fragment(None);
    Ok(url)
}

fn not_there(ip: IpAddr) -> Refused {
    Refused(format!("Pley doesn't send webhooks to {ip}: no service listens there"))
}

/// An address's scheme, host and port, without its user name and password,
/// path and query: what the settings list (from the sealed address, as
/// some services put their key in the host name).
pub fn origin(url: &Url) -> String {
    url.origin().ascii_serialization()
}

/// An address's host for the log: a name of three labels or more without
/// its first (`….m.pipedream.net`), where some services put their key; a
/// name of two and an address written as numbers whole.
pub fn host_for_log(url: &Url) -> String {
    match url.host() {
        Some(url::Host::Domain(name)) => match name.split_once('.') {
            Some((_, rest)) if rest.contains('.') => format!("….{rest}"),
            _ => name.to_owned(),
        },
        Some(host) => host.to_string(),
        None => String::new(),
    }
}

/// Whether Pley never sends a webhook to `ip`, whatever names it:
///
/// - link-local addresses (169.254.0.0/16, fe80::/10), where clouds answer
///   for the machine itself (169.254.169.254) with its credentials, and the
///   other addresses of clouds' metadata services (AWS's in fd00:ec2::/32,
///   Google's fd20:ce::254, Oracle's fd00:c1::a9fe:a9fe and 192.0.0.192 in
///   the IETF's 192.0.0.0/24, Scaleway's fd00:42::42, Azure's 168.63.129.16,
///   Alibaba's 100.100.100.200);
/// - addresses that aren't a host's: unspecified (0.0.0.0/8, which reaches
///   this computer on Linux, and `::`), multicast, broadcast and the
///   reserved 240.0.0.0/4;
/// - IPv6 addresses that carry one of those (IPv4-mapped, -compatible and
///   -translated, NAT64's 64:ff9b::/96 and 64:ff9b:1::/48, and 6to4's
///   2002::/16), and Teredo's 2001::/32, which carries two and which no
///   service listens on.
///
/// The home network and this computer are allowed: that is where Home
/// Assistant and scripts are, and administrators reach them anyway.
pub fn forbidden(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => forbidden_v4(ip),
        IpAddr::V6(ip) => forbidden_v6(ip),
    }
}

fn forbidden_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    a == 0
        || ip.is_link_local()
        || ip.is_multicast()
        || a >= 240
        || ip == Ipv4Addr::new(100, 100, 100, 200)
        || ip == Ipv4Addr::new(168, 63, 129, 16)
        || (a, b, c) == (192, 0, 0)
}

fn forbidden_v6(ip: Ipv6Addr) -> bool {
    let [first, second, ..] = ip.segments();
    ip.is_unspecified()
        || ip.is_multicast()
        || (first & 0xffc0) == 0xfe80
        || (first, second) == (0xfd00, 0xec2)
        || (first, second) == (0x2001, 0)
        || ip == Ipv6Addr::new(0xfd00, 0x42, 0, 0, 0, 0, 0, 0x42)
        || ip == Ipv6Addr::new(0xfd20, 0xce, 0, 0, 0, 0, 0, 0x254)
        || ip == Ipv6Addr::new(0xfd00, 0xc1, 0, 0, 0, 0, 0xa9fe, 0xa9fe)
        || carried_v4(ip).is_some_and(forbidden_v4)
}

/// The IPv4 address an IPv6 one carries: IPv4-mapped (`::ffff:a.b.c.d`),
/// IPv4-compatible (`::a.b.c.d`, but `::` and `::1`), IPv4-translated
/// (`::ffff:0:a.b.c.d`), NAT64's well-known prefix (`64:ff9b::a.b.c.d`) and
/// its local-use one (`64:ff9b:1:…:a.b.c.d`, read as a /96), or 6to4
/// (`2002:aabb:ccdd::`).
fn carried_v4(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    let s = ip.segments();
    let v4 = |hi: u16, lo: u16| Ipv4Addr::from((u32::from(hi) << 16) | u32::from(lo));
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return Some(mapped);
    }
    match s {
        [0, 0, 0, 0, 0, 0, hi, lo] if (hi, lo) > (0, 1) => Some(v4(hi, lo)),
        [0, 0, 0, 0, 0xffff, 0, hi, lo] => Some(v4(hi, lo)),
        [0x64, 0xff9b, 0, 0, 0, 0, hi, lo] | [0x64, 0xff9b, 1, _, _, _, hi, lo] => Some(v4(hi, lo)),
        [0x2002, hi, lo, ..] => Some(v4(hi, lo)),
        _ => None,
    }
}

/// The addresses a name resolved to were all [`forbidden`]: told apart from
/// other failures to connect, which may pass.
#[derive(Debug)]
pub struct ForbiddenName(String);

impl std::fmt::Display for ForbiddenName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} resolves only to addresses Pley doesn't send webhooks to", self.0)
    }
}

impl std::error::Error for ForbiddenName {}

/// Resolves the names webhooks go to without the [`forbidden`] addresses,
/// failing with [`ForbiddenName`] when none is left: the address connected
/// to is one of those checked.
pub struct Resolver;

impl Resolve for Resolver {
    fn resolve(&self, name: Name) -> Resolving {
        let name = name.as_str().to_owned();
        Box::pin(async move {
            let addrs: Vec<SocketAddr> =
                tokio::net::lookup_host((name.as_str(), 0)).await?.filter(|addr| !forbidden(addr.ip())).collect();
            if addrs.is_empty() {
                return Err(Box::new(ForbiddenName(name)) as Box<dyn std::error::Error + Send + Sync>);
            }
            Ok(Box::new(addrs.into_iter()) as Addrs)
        })
    }
}

/// Whether `err` (or what caused it) is [`ForbiddenName`].
pub fn is_forbidden_name(err: &(dyn std::error::Error + 'static)) -> bool {
    let mut source = Some(err);
    while let Some(err) = source {
        if err.is::<ForbiddenName>() {
            return true;
        }
        source = err.source();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clouds_metadata_and_non_hosts_are_never_sent_to() {
        for ip in [
            "169.254.169.254",
            "169.254.0.1",
            "100.100.100.200",
            "192.0.0.192",
            "0.0.0.0",
            "0.1.2.3",
            "224.0.0.251",
            "255.255.255.255",
            "240.0.0.1",
            "fe80::1",
            "fd00:ec2::254",
            "fd00:ec2::23",
            "fd00:42::42",
            "2001:0:4136:e378:8000:63bf:3fff:fdd2",
            "fd20:ce::254",
            "fd00:c1::a9fe:a9fe",
            "168.63.129.16",
            "::ffff:0:a9fe:a9fe",
            "64:ff9b:1::a9fe:a9fe",
            "64:ff9b:1:ab::a9fe:a9fe",
            "::",
            "ff02::1",
            "::ffff:169.254.169.254",
            "::169.254.169.254",
            "64:ff9b::a9fe:a9fe",
            "2002:a9fe:a9fe::1",
            "::ffff:0.0.0.0",
        ] {
            assert!(forbidden(ip.parse().unwrap()), "{ip}");
        }
        // Home Assistant at home, a script on this computer, a service on
        // the internet, a tailnet's.
        for ip in [
            "127.0.0.1",
            "::1",
            "192.168.1.20",
            "10.0.0.5",
            "172.16.4.4",
            "100.101.102.103",
            "fd00::5",
            "162.159.135.232",
            "2606:4700::6810:84e5",
            "::ffff:192.168.1.20",
            "64:ff9b::c0a8:114",
        ] {
            assert!(!forbidden(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn the_log_names_a_host_without_what_may_be_a_key() {
        let host = |url: &str| host_for_log(&url.parse().unwrap());
        assert_eq!(host("https://eo1abc2def3.m.pipedream.net/"), "….m.pipedream.net");
        assert_eq!(host("https://hooks.slack.com/services/T/B/x"), "….slack.com");
        assert_eq!(host("https://discord.com/api/webhooks/1/x"), "discord.com");
        assert_eq!(host("http://homeassistant.local:8123/api/webhook/x"), "homeassistant.local");
        assert_eq!(host("http://192.168.1.20:8123/x"), "192.168.1.20");
        assert_eq!(host("http://[fd00::5]/x"), "[fd00::5]");
    }

    #[test]
    fn addresses_are_checked_as_typed() {
        let url = check("  https://discord.com/api/webhooks/1/abc#frag ").unwrap();
        assert_eq!(url.as_str(), "https://discord.com/api/webhooks/1/abc");
        assert_eq!(origin(&url), "https://discord.com");
        let url = check("http://user:pass@homeassistant.local:8123/api/webhook/x?y=1").unwrap();
        assert_eq!(origin(&url), "http://homeassistant.local:8123", "no user name or password");
        assert!(check("http://127.0.0.1:9000/hook").is_ok());
        assert!(check("http://[::1]:9000/hook").is_ok());
        for refused in [
            "",
            "discord.com/api/webhooks/1/abc",
            "ftp://example.com/x",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "http://169.254.169.254/latest/meta-data/",
            // The same address, written as browsers and the URL standard read it.
            "http://2852039166/",
            "http://0xa9.0xfe.0xa9.0xfe/",
            "http://0251.0376.0251.0376/",
            "http://[::ffff:a9fe:a9fe]/",
            "http://[fe80::1]/",
            "http://0.0.0.0:7539/",
            "http://",
            "https://:443/hook",
        ] {
            assert!(check(refused).is_err(), "{refused:?}");
        }
        assert!(check(&format!("https://example.com/{}", "a".repeat(MAX_URL))).is_err());
    }

    #[tokio::test]
    async fn names_resolve_only_to_addresses_webhooks_may_go_to() {
        for ip in ["169.254.169.254", "fe80::1", "::ffff:169.254.1.1", "0.0.0.0"] {
            let err = Resolver.resolve(ip.parse().unwrap()).await.err().unwrap();
            assert!(is_forbidden_name(&*err), "{ip}");
        }
        let resolved: Vec<SocketAddr> = Resolver.resolve("localhost".parse().unwrap()).await.unwrap().collect();
        assert!(!resolved.is_empty() && resolved.iter().all(|a| a.ip().is_loopback()), "{resolved:?}");
    }
}
