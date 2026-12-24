//! The servers the app has opened (kept in `servers.json` in its config
//! folder) and the check that a server is there.
//!
//! A server tells the app its other addresses, on the home network and on
//! its owner's tailnet (Tailscale), once the window is signed in there
//! (`GET /api/server/addresses`). When the saved address doesn't answer,
//! the app tries those, and moves the server to the first where it proves
//! it holds the window's key (docs/API.md, "The server's other addresses").

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use url::Url;

use crate::proofs::Proofs;
use crate::said::Said;

/// A server opened before.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedServer {
    pub url: String,
    pub name: String,
    pub id: Option<String>,
    /// When it was last opened (Unix ms), as the app noted it.
    #[serde(default)]
    pub last_used: i64,
    /// Its other addresses, as it told them (see [`keep`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub addresses: Vec<String>,
}

/// The most addresses kept of a server.
const MAX_ADDRESSES: usize = 16;
/// How long another address gets to answer.
const OTHER_WAIT: Duration = Duration::from_secs(3);

/// Whether `url` is on a tailnet: its host is in 100.64.0.0/10 or
/// fd7a:115c:a1e0::/48, or a name under `ts.net`.
pub fn on_tailnet(url: &str) -> bool {
    let Ok(url) = Url::parse(url) else { return false };
    match url.host() {
        Some(url::Host::Ipv4(ip)) => {
            let [a, b, ..] = ip.octets();
            a == 100 && (64..128).contains(&b)
        }
        Some(url::Host::Ipv6(ip)) => ip.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
        Some(url::Host::Domain(name)) => name.to_ascii_lowercase().ends_with(".ts.net"),
        None => false,
    }
}

/// The addresses to keep of the server saved at `saved` from its answer to
/// `/api/server/addresses`: the home network's and the tailnet's, as
/// origins, without `saved` itself or the same one twice, at most
/// [`MAX_ADDRESSES`]. Anything unreadable: none.
pub fn keep(saved: &str, answer: &serde_json::Value) -> Vec<String> {
    let saved = server_origin(saved).ok().map(|u| u.origin().ascii_serialization());
    let mut kept: Vec<String> = Vec::new();
    for entry in answer.get("addresses").and_then(|a| a.as_array()).into_iter().flatten() {
        let (Some(url), Some(network)) =
            (entry.get("url").and_then(|u| u.as_str()), entry.get("network").and_then(|n| n.as_str()))
        else {
            continue;
        };
        if !matches!(network, "local" | "tailscale") {
            continue;
        }
        let Ok(parsed) = Url::parse(url) else { continue };
        if !parsed.username().is_empty() || parsed.password().is_some() {
            continue;
        }
        let Ok(origin) = server_origin(url) else { continue };
        let origin = origin.origin().ascii_serialization();
        if Some(&origin) != saved.as_ref() && !kept.contains(&origin) {
            kept.push(origin);
        }
    }
    kept.truncate(MAX_ADDRESSES);
    kept
}

/// The order to try `kept` in when `failed` doesn't answer: those on the
/// other kind of network first (a home address that doesn't answer means
/// the computer is away, a tailnet one that Tailscale is off here).
pub fn try_order(failed: &str, kept: &[String]) -> Vec<String> {
    let failed_origin = server_origin(failed).ok().map(|u| u.origin().ascii_serialization());
    let tailnet = on_tailnet(failed);
    let others = kept.iter().filter(|url| Some(*url) != failed_origin.as_ref());
    let (same, other): (Vec<&String>, Vec<&String>) = others.partition(|url| on_tailnet(url) == tailnet);
    other.into_iter().chain(same).cloned().collect()
}

/// What a server's `/api/server` says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub setup_required: bool,
}

/// The origin of a server's address, for http and https only.
pub fn server_origin(url: &str) -> Result<Url, Said> {
    let parsed = Url::parse(url).map_err(|_| Said::NotAnAddress { address: url.to_owned() })?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(Said::NotAWebAddress { address: url.to_owned() });
    }
    Url::parse(&parsed.origin().ascii_serialization()).map_err(|e| e.to_string().into())
}

/// `servers` with `server` in it: it replaces an entry with the same address
/// or the same id (a server found at a new address).
pub fn with_server(mut servers: Vec<SavedServer>, server: SavedServer) -> Vec<SavedServer> {
    let mut server = server;
    // A server opened again at its address keeps the others it told.
    if server.addresses.is_empty()
        && let Some(before) = servers.iter().find(|s| s.url == server.url)
    {
        server.addresses = before.addresses.clone();
    }
    servers.retain(|s| s.url != server.url && (server.id.is_none() || s.id != server.id));
    servers.push(server);
    servers
}

/// `server` moved to `to`, one of its other addresses: the address it moved
/// from joins them, first.
pub fn moved(server: &SavedServer, to: &str) -> SavedServer {
    let mut addresses = vec![server.url.clone()];
    addresses.extend(server.addresses.iter().filter(|a| *a != to && **a != server.url).cloned());
    addresses.truncate(MAX_ADDRESSES);
    SavedServer { url: to.to_owned(), addresses, ..server.clone() }
}

fn store<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    Ok(dir.join("servers.json"))
}

pub(crate) fn load(app: &AppHandle) -> Vec<SavedServer> {
    load_from(app)
}

fn load_from<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Vec<SavedServer> {
    store(app)
        .ok()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn save(app: &AppHandle, servers: &[SavedServer]) -> Result<(), String> {
    save_to(app, servers)
}

fn save_to<R: tauri::Runtime>(app: &tauri::AppHandle<R>, servers: &[SavedServer]) -> Result<(), String> {
    let path = store(app)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let bytes = serde_json::to_vec_pretty(servers).map_err(|e| e.to_string())?;
    // Written whole, then moved over the old file.
    let partial = path.with_extension("json.part");
    std::fs::write(&partial, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&partial, &path).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn saved_servers(app: AppHandle) -> Vec<SavedServer> {
    load(&app)
}

/// Remembers `server`, opened now (the app notes when: the page can't make
/// a server open by itself at every start).
#[tauri::command]
pub fn save_server(app: AppHandle, server: SavedServer) -> Result<(), Said> {
    let origin = server_origin(&server.url)?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    let server = SavedServer { url: origin.as_str().trim_end_matches('/').to_owned(), last_used: now, ..server };
    Ok(save(&app, &with_server(load(&app), server))?)
}

/// Forgets a server, and the window's session there: a server is forgotten
/// when another device answers at its address, and that device would get
/// the session next, with no key left to check it (async: on Windows,
/// cookies read on the main thread deadlock).
#[tauri::command]
pub async fn forget_server(app: AppHandle, url: String) -> Result<(), Said> {
    if let Ok(origin) = server_origin(&url) {
        // The session goes first, so that nothing finds it without the key.
        if let Some(window) = app.get_webview_window("main") {
            sign_out(&window, &origin);
        }
        app.state::<Proofs>().forget(&origin);
    }
    let servers: Vec<SavedServer> = load(&app).into_iter().filter(|s| s.url != url).collect();
    Ok(save(&app, &servers)?)
}

/// Deletes the window's cookies for `server`'s host, which go to each of
/// its ports (not on the main thread: on Windows, cookies read there
/// deadlock).
pub(crate) fn sign_out<R: tauri::Runtime>(window: &tauri::WebviewWindow<R>, server: &Url) {
    for cookie in window.cookies_for_url(server.clone()).unwrap_or_default() {
        if let Err(err) = window.delete_cookie(cookie) {
            eprintln!("cannot sign out of {server}: {err}");
        }
    }
}

/// Whether a pley server answers at `url`, and what it says about itself.
/// Where the window's session has a key, the server proves it holds it
/// (see [`crate::proofs`]). No session goes with it.
#[tauri::command]
pub async fn check_server(app: AppHandle, url: String) -> Result<ServerInfo, Said> {
    check(&server_origin(&url)?, &app.state::<Proofs>()).await
}

async fn check(origin: &Url, proofs: &Proofs) -> Result<ServerInfo, Said> {
    let body = crate::proofs::ask(origin, proofs).await.map_err(crate::proofs::Refused::said)?;
    serde_json::from_value(body).map_err(|_| Said::NotPley)
}

/// Where a server was reached, and what it says about itself.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Reached {
    pub url: String,
    pub info: ServerInfo,
}

/// The server saved at `url`, checked as [`check_server`] does; when
/// nothing answers there, at the first of its other addresses where it
/// proves it holds the window's key, which it moves to.
#[tauri::command]
pub async fn reach_server(window: tauri::WebviewWindow, url: String) -> Result<Reached, Said> {
    let app = window.app_handle();
    let origin = server_origin(&url)?;
    let servers = load(app);
    let saved = servers.iter().find(|s| s.url == url.trim_end_matches('/')).cloned();
    let elsewhere: Vec<String> =
        servers.iter().filter(|s| s.url != url.trim_end_matches('/')).map(|s| s.url.clone()).collect();
    let (to, info) = reach(&origin, saved.as_ref(), &elsewhere, &app.state::<Proofs>()).await?;
    let reached = to.origin().ascii_serialization();
    if let Some(saved) = saved.filter(|s| s.url != reached) {
        // The window's cookies on the new host can't be this server's
        // session, which stayed with the old one: none go to it.
        if to.host_str() != origin.host_str() {
            sign_out(&window, &to);
        }
        save(app, &with_server(load(app), moved(&saved, &reached)))?;
    }
    Ok(Reached { url: reached, info })
}

/// Whether `url` is plain http beyond the home network, where the window
/// opens no server (the picker's rule, `unencrypted` in servers.ts).
fn unencrypted(url: &Url) -> bool {
    if url.scheme() != "http" {
        return false;
    }
    match url.host() {
        Some(url::Host::Ipv4(ip)) => {
            let [a, b, ..] = ip.octets();
            !(ip.is_private() || ip.is_loopback() || ip.is_link_local() || (a == 100 && (64..128).contains(&b)))
        }
        Some(url::Host::Ipv6(ip)) => {
            let first = ip.segments()[0];
            !(ip.is_loopback() || first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80)
        }
        Some(url::Host::Domain(name)) => {
            let name = name.to_ascii_lowercase();
            let home = [".local", ".lan", ".home", ".internal", ".localdomain", ".home.arpa", ".ts.net"];
            !(name == "localhost" || !name.contains('.') || home.iter().any(|end| name.ends_with(end)))
        }
        None => true,
    }
}

/// The server at `origin`, or where it moved: one of the saved server's
/// other addresses that proves it holds its key. Never the host of another
/// saved server or of another server's key (the window's session there
/// would go along), nor plain http beyond the home network.
async fn reach(
    origin: &Url,
    saved: Option<&SavedServer>,
    elsewhere: &[String],
    proofs: &Proofs,
) -> Result<(Url, ServerInfo), Said> {
    let failed = match crate::proofs::ask(origin, proofs).await {
        Ok(body) => return Ok((origin.clone(), serde_json::from_value(body).map_err(|_| Said::NotPley)?)),
        Err(refused @ crate::proofs::Refused::Unreachable(_)) => refused,
        // Something else answers there: the window keeps away, as ever.
        Err(refused) => return Err(refused.said()),
    };
    // Only a server that gave the window a key can prove itself elsewhere.
    let (Some(saved), Some(key)) = (saved, proofs.key(origin)) else { return Err(failed.said()) };
    for other in try_order(origin.as_str(), &saved.addresses) {
        let Ok(other) = server_origin(&other) else { continue };
        let theirs = elsewhere.iter().any(|url| Url::parse(url).is_ok_and(|url| url.host_str() == other.host_str()));
        if theirs || proofs.host_keyed_by_another(&other, &key) || unencrypted(&other) {
            continue;
        }
        let Ok(body) = crate::proofs::ask_with(&other, Some(key.clone()), proofs, OTHER_WAIT).await else { continue };
        let Ok(info) = serde_json::from_value::<ServerInfo>(body) else { continue };
        proofs.keep(&other, key);
        return Ok((other, info));
    }
    Err(failed.said())
}

/// Asks the server at `server` for its other addresses with the window's
/// session there, once it proved itself, and keeps them with the saved
/// server. Nothing when the window isn't signed in there (yet).
pub async fn learn_addresses<R: tauri::Runtime>(app: &tauri::AppHandle<R>, server: &Url) -> bool {
    let proofs = app.state::<Proofs>();
    let session = crate::downloads::cookies(app, server);
    let Ok(Some(session)) = crate::proofs::session(server, &proofs, session).await else { return false };
    let Ok(url) = server.join("/api/server/addresses") else { return false };
    let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).timeout(OTHER_WAIT).build();
    let Ok(client) = client else { return false };
    let Ok(response) = client.get(url).header(reqwest::header::COOKIE, session).send().await else { return false };
    match response.status().as_u16() {
        200 => {}
        // A server from before them: none to keep.
        404 => return true,
        _ => return false,
    }
    let Ok(answer) = response.json::<serde_json::Value>().await else { return false };
    let address = server.origin().ascii_serialization();
    let kept = keep(&address, &answer);
    let mut servers = load_from(app);
    let Some(saved) = servers.iter_mut().find(|s| s.url == address) else { return true };
    if saved.addresses != kept {
        saved.addresses = kept;
        if let Err(err) = save_to(app, &servers) {
            eprintln!("cannot keep {address}'s other addresses: {err}");
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(url: &str, id: Option<&str>, last_used: i64) -> SavedServer {
        SavedServer { url: url.into(), name: url.into(), id: id.map(Into::into), last_used, addresses: Vec::new() }
    }

    /// The rules every Pley app shares, as packages/tv's fixture has them.
    fn fixture() -> serde_json::Value {
        serde_json::from_str(include_str!("../../../../packages/tv/test/fixtures/other-addresses.json")).unwrap()
    }

    #[test]
    fn other_addresses_follow_the_shared_rules() {
        let fixture = fixture();
        for case in fixture["onTailnet"].as_array().unwrap() {
            let url = case["in"].as_str().unwrap();
            assert_eq!(on_tailnet(url), case["out"].as_bool().unwrap(), "onTailnet {url}");
        }
        for case in fixture["keep"].as_array().unwrap() {
            let saved = case["saved"].as_str().unwrap();
            let out: Vec<String> = serde_json::from_value(case["out"].clone()).unwrap();
            assert_eq!(keep(saved, &case["answer"]), out, "keep {}", case["answer"]);
        }
        for case in fixture["tryOrder"].as_array().unwrap() {
            let failed = case["failed"].as_str().unwrap();
            let kept: Vec<String> = serde_json::from_value(case["kept"].clone()).unwrap();
            let out: Vec<String> = serde_json::from_value(case["out"].clone()).unwrap();
            assert_eq!(try_order(failed, &kept), out, "tryOrder {failed}");
        }
        for case in fixture["mayMove"].as_array().unwrap() {
            let to = case["to"].as_str().unwrap();
            assert_eq!(!unencrypted(&Url::parse(to).unwrap()), case["out"].as_bool().unwrap(), "mayMove {to}");
        }
    }

    #[test]
    fn a_move_keeps_the_address_left() {
        let mut nas = server("http://192.168.1.20:7539", Some("1"), 1);
        nas.addresses = vec!["http://100.101.102.103:7539".into(), "http://10.0.0.5:7539".into()];
        let moved = moved(&nas, "http://100.101.102.103:7539");
        assert_eq!(moved.url, "http://100.101.102.103:7539");
        assert_eq!(moved.addresses, ["http://192.168.1.20:7539", "http://10.0.0.5:7539"]);
        // Saved again at its address, a server keeps what it told.
        let list = with_server(vec![moved.clone()], server("http://100.101.102.103:7539", Some("1"), 2));
        assert_eq!(list[0].addresses, moved.addresses);
    }

    #[test]
    fn addresses_are_origins_of_web_urls() {
        assert_eq!(server_origin("http://nas:7539/library/x").unwrap().as_str(), "http://nas:7539/");
        assert_eq!(server_origin("https://pley.example.com").unwrap().as_str(), "https://pley.example.com/");
        for bad in ["file:///C:/x", "ftp://nas", "nas", "javascript:alert(1)", "http://"] {
            assert!(server_origin(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn saving_replaces_the_same_address_or_id() {
        let list = vec![server("http://a:7539", Some("1"), 1), server("http://b:7539", None, 2)];
        let list = with_server(list, server("http://b:7539", None, 3));
        assert_eq!(
            list.iter().map(|s| (s.url.as_str(), s.last_used)).collect::<Vec<_>>(),
            [("http://a:7539", 1), ("http://b:7539", 3)]
        );
        // The same server at a new address.
        let list = with_server(list, server("http://192.168.1.5:7539", Some("1"), 4));
        assert_eq!(
            list.iter().map(|s| s.url.as_str()).collect::<Vec<_>>(),
            ["http://b:7539", "http://192.168.1.5:7539"]
        );
    }

    /// A one-request HTTP server that answers `body` with `status`.
    async fn answering(status: &str, body: &'static str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let head = format!(
            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            body.len()
        );
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 1024];
            let _ = socket.read(&mut request).await;
            socket.write_all(head.as_bytes()).await.unwrap();
            socket.write_all(body.as_bytes()).await.unwrap();
        });
        format!("http://{addr}")
    }

    /// What the check says, in English.
    async fn check_server(url: String) -> Result<ServerInfo, String> {
        check(&server_origin(&url).map_err(|e| e.to_string())?, &Proofs::in_memory()).await.map_err(|e| e.to_string())
    }

    /// A server answering `/api/server` as the one with the tests' key
    /// would at the address it listens on, `times` times.
    async fn proving(times: usize, prove: bool) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let at = address.clone();
        tokio::spawn(async move {
            for _ in 0..times {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = [0u8; 2048];
                let read = socket.read(&mut request).await.unwrap();
                let line = String::from_utf8_lossy(&request[..read]).lines().next().unwrap_or_default().to_owned();
                let challenge = line.split("challenge=").nth(1).and_then(|c| c.split('&').next()).unwrap_or_default();
                let proof = if prove { crate::proofs::tests::proof_for(&at, challenge) } else { "AAAA".into() };
                let body = format!(
                    r#"{{"id":"{}","name":"Den","version":"0.1.0","setup_required":false,"proof":"{proof}","address":"{at}"}}"#,
                    crate::proofs::tests::key().server_id
                );
                let head = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                socket.write_all(head.as_bytes()).await.unwrap();
                socket.write_all(body.as_bytes()).await.unwrap();
            }
        });
        address
    }

    #[tokio::test]
    async fn a_server_that_doesnt_answer_is_reached_where_it_proves_itself() {
        let gone = format!(
            "http://127.0.0.1:{}",
            std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
        );
        let impostor = proving(1, false).await;
        let tailnet = proving(1, true).await;
        let saved_origin = server_origin(&gone).unwrap();
        let proofs = Proofs::for_tests(&saved_origin, false);
        let mut saved = server(&gone, Some("1"), 1);
        saved.addresses = vec![impostor.clone(), tailnet.clone()];
        let (reached, info) = reach(&saved_origin, Some(&saved), &[], &proofs).await.unwrap();
        assert_eq!(reached.origin().ascii_serialization(), tailnet, "the impostor's answer proves nothing");
        assert_eq!(info.name, "Den");
        assert_eq!(proofs.key(&reached), Some(crate::proofs::tests::key()), "the key goes with the server");

        // Without a key, nothing can prove itself elsewhere.
        let unkeyed = Proofs::in_memory();
        assert_eq!(
            reach(&saved_origin, Some(&saved), &[], &unkeyed).await.unwrap_err().to_string(),
            "nothing answers there"
        );
    }

    #[tokio::test]
    async fn a_server_never_moves_where_another_ones_session_is() {
        let gone = format!(
            "http://127.0.0.1:{}",
            std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
        );
        let tailnet = proving(1, true).await;
        let saved_origin = server_origin(&gone).unwrap();
        let mut saved = server(&gone, Some("1"), 1);
        saved.addresses = vec![tailnet.clone()];

        // Another saved server's host.
        let proofs = Proofs::for_tests(&saved_origin, false);
        let refused = reach(&saved_origin, Some(&saved), std::slice::from_ref(&tailnet), &proofs).await;
        assert_eq!(refused.unwrap_err().to_string(), "nothing answers there");

        // A host where the window holds another server's key: that
        // server's session would go along.
        let theirs = crate::proofs::Key { server_id: "another".into(), ..crate::proofs::tests::key() };
        proofs.keep(&server_origin("http://127.0.0.1:1").unwrap(), theirs);
        let refused = reach(&saved_origin, Some(&saved), &[], &proofs).await;
        assert_eq!(refused.unwrap_err().to_string(), "nothing answers there");
    }

    #[test]
    fn plain_http_is_opened_only_at_home_and_on_the_tailnet() {
        let open = |url: &str| !unencrypted(&Url::parse(url).unwrap());
        for home in [
            "http://192.168.1.20:7539",
            "http://10.0.0.5:7539",
            "http://100.101.102.103:7539",
            "http://[fd7a:115c:a1e0::1]:7539",
            "http://[fe80::1]:7539",
            "http://nas.tail1234.ts.net:7539",
            "http://nas.local:7539",
            "http://nas:7539",
            "https://pley.example.com",
        ] {
            assert!(open(home), "{home}");
        }
        for away in ["http://203.0.113.7:7539", "http://pley.example.com", "http://[2001:db8::1]:7539"] {
            assert!(!open(away), "{away}");
        }
    }

    #[tokio::test]
    async fn checks_say_what_answered() {
        let pley = answering("200 OK", r#"{"name":"Den","version":"0.1.0","setup_required":false}"#).await;
        let info = check_server(pley).await.unwrap();
        assert_eq!((info.name.as_str(), info.version.as_str()), ("Den", "0.1.0"));

        let other = answering("200 OK", "<html>router</html>").await;
        assert_eq!(check_server(other).await.unwrap_err(), "that isn't a Pley server");
        let missing = answering("404 Not Found", "{}").await;
        assert!(check_server(missing).await.unwrap_err().contains("HTTP 404"));

        // Nothing listens on a port that was just freed.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        assert_eq!(check_server(format!("http://127.0.0.1:{port}")).await.unwrap_err(), "nothing answers there");
    }
}
