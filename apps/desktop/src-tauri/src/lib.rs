//! pley for Windows, macOS and Linux: a window on a pley server's web app.
//!
//! It opens on a server picker (the page in `../src`), which finds servers on
//! the local network and remembers the ones opened, then shows the chosen
//! server's web app in the same window. That web app leads back to the picker
//! through `/__app/servers`, which the window catches; links to other sites
//! open in the browser (web links only: no other kind of address is handed
//! to the system). Pages from servers may only tell the app the theme they
//! show: its other commands are the picker's, bundled with the app. The
//! files a server's page downloads are fetched by the app, to play while
//! the server is away
//! (`downloads`), and the system's notifications tell of requests while the
//! window isn't in front (`notices`), in the language of the server's pages
//! (`words`). Before the app opens a server, and
//! before its own requests with the window's session, the server proves it
//! is the one the window signed in to (`proofs`); the server's pages in the
//! window send the session themselves, so on another network the window
//! leaves a plain-http server at once and opens it again through a proof.
//! What the app writes for the picker (why a server didn't answer, why a
//! download failed) goes by key, which the picker says in the computer's
//! language (`said`). The window's title bar and its icon follow the theme
//! the server's pages show, and are Midnight while the picker, outside any
//! profile, shows (`theme`).

mod discovery;
mod downloads;
mod notices;
mod proofs;
mod said;
mod servers;
mod theme;
mod words;

use std::sync::Mutex;

use tauri::webview::{DownloadEvent, NewWindowResponse};
use tauri::{AppHandle, Manager, Runtime, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tauri_plugin_opener::OpenerExt;
use url::Url;

/// Where the web app sends people who want another server.
const SWITCH_SERVER: &str = "/__app/servers";
/// Tells the web app it runs in this app (src/lib/shell.ts over there), and
/// gives it a way to tell the app the theme it shows ([`theme_picked`]). The
/// server's Content-Security-Policy allows connections to the server alone,
/// so Tauri's own channel is refused on a page's first call, with one CSP
/// warning in its console, and the call goes over Tauri's other one: the
/// policy stays as narrow as a browser's.
const INIT_SCRIPT: &str = "window.__PLEY_APP__ = 'desktop';
window.__PLEY_DESKTOP__ = Object.freeze({
  theme(theme, accent) {
    const args = { theme: String(theme), accent: accent == null ? null : String(accent) };
    window.__TAURI_INTERNALS__?.invoke('theme_picked', args).catch(() => {});
  },
});";

/// Where the window is.
#[derive(Debug, Default)]
struct Places {
    /// The picker's address, once it has loaded (the dev server's, while
    /// developing).
    picker: Option<Url>,
    /// The server shown now.
    server: Option<Url>,
    /// The address of this computer the server was reached from when it
    /// opened (see [`network_changed`]).
    route: Option<std::net::IpAddr>,
    /// When the server's page went to its sign-in provider's (see
    /// [`provider_sign_in`]), and the origin of the provider's sign-in page
    /// the server named: until the window is back at the server, that
    /// site's pages show in it, and no other's.
    signing_in: Option<(std::time::Instant, Url)>,
}

#[derive(Default)]
struct Pages(Mutex<Places>);

fn same_origin(a: &Url, b: &Url) -> bool {
    a.origin() == b.origin()
}

/// Where the server's sign-in provider sends people back to it.
const PROVIDER_CALLBACK: &str = "/api/auth/provider/callback";
/// How long the provider's pages may show in the window (the server waits
/// as long for its answer).
const SIGN_IN_TIME: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// Whether `url` looks like the start of a sign-in at `server`'s OpenID
/// Connect provider: an authorization request that sends the answer back
/// to the server's own callback. Any site can make such an address, so the
/// server is asked next whether `url` is its provider's ([`provider_page`]).
fn provider_sign_in(url: &Url, server: &Url) -> bool {
    if !matches!(url.scheme(), "https" | "http") {
        return false;
    }
    let mut code = false;
    let mut back_here = false;
    for (name, value) in url.query_pairs() {
        match name.as_ref() {
            "response_type" => code = value == "code",
            "redirect_uri" => {
                back_here =
                    Url::parse(&value).is_ok_and(|to| same_origin(&to, server) && to.path() == PROVIDER_CALLBACK)
            }
            _ => {}
        }
    }
    code && back_here
}

/// The origin of the provider's sign-in page, when `url` is on it: `said`
/// is where `server` says its provider's sign-in page is
/// (`sign_in_provider_origin` in its `/api/server`). Plain HTTP only for a
/// server that is itself plain HTTP.
fn provider_page(url: &Url, server: &Url, said: Option<&str>) -> Option<Url> {
    let origin = Url::parse(said?).ok()?;
    let secure_enough = origin.scheme() == "https" || server.scheme() == "http";
    (same_origin(&origin, url) && secure_enough).then_some(origin)
}

/// Where `server` says its sign-in provider's page is, if anywhere.
async fn provider_origin(server: Url) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Info {
        sign_in_provider_origin: Option<String>,
    }
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()?;
    let info: Info = client.get(server.join("/api/server").ok()?).send().await.ok()?.json().await.ok()?;
    info.sign_in_provider_origin
}

/// Shows `url`, the start of a sign-in at the provider, in the window when
/// the server says its provider's sign-in page is there; elsewhere, the
/// browser opens it.
async fn sign_in_at_provider<R: Runtime>(window: WebviewWindow<R>, url: Url) {
    let Some(server) = window.state::<Pages>().0.lock().unwrap().server.clone() else { return };
    let said = provider_origin(server.clone()).await;
    match provider_page(&url, &server, said.as_deref()) {
        Some(origin) => {
            let pages = window.state::<Pages>();
            let mut places = pages.0.lock().unwrap();
            // Still at that server.
            if places.server.as_ref() != Some(&server) {
                return;
            }
            places.signing_in = Some((std::time::Instant::now(), origin));
            drop(places);
            let _ = window.navigate(url);
        }
        None => open_in_browser(window.app_handle(), &url),
    }
}

/// What the window does with a navigation to `url`.
#[derive(Debug, PartialEq)]
enum Navigation {
    Allow,
    /// Perhaps the start of a sign-in at the server's provider: the server
    /// is asked ([`sign_in_at_provider`]).
    SignIn,
    /// Back to the picker.
    Picker,
    /// Another site: the browser opens it.
    Browser,
    /// Nothing to do with it (another kind of address).
    Deny,
}

/// Whether `url` is one of the app's own pages: Tauri serves them from
/// `tauri://localhost` (`http://tauri.localhost` on Windows), or from the
/// dev server while developing (the picker's address then).
fn is_app_page(url: &Url, picker: Option<&Url>) -> bool {
    let bundled = matches!(
        (url.scheme(), url.host_str(), url.port()),
        ("tauri", Some("localhost"), None) | ("http" | "https", Some("tauri.localhost"), None)
    );
    bundled || picker.is_some_and(|p| same_origin(p, url))
}

/// What to do with a navigation to `url`, following the window from the
/// picker to a server (see [`Places`]).
fn navigation(url: &Url, places: &mut Places) -> Navigation {
    if is_app_page(url, places.picker.as_ref()) {
        // The first of the app's pages is the picker: where "Switch server" leads.
        if places.picker.is_none() {
            let mut picker = url.clone();
            picker.set_query(None);
            places.picker = Some(picker);
        }
        return Navigation::Allow;
    }
    if places.server.as_ref().is_some_and(|server| same_origin(server, url)) {
        // Back from the provider, or never left.
        places.signing_in = None;
        if url.path().starts_with(SWITCH_SERVER) {
            return Navigation::Picker;
        }
        return Navigation::Allow;
    }
    if matches!(url.scheme(), "http" | "https") {
        let at_provider = places
            .signing_in
            .as_ref()
            .is_some_and(|(since, provider)| since.elapsed() < SIGN_IN_TIME && same_origin(provider, url));
        if at_provider {
            return Navigation::Allow;
        }
        if places.server.as_ref().is_some_and(|server| provider_sign_in(url, server)) {
            return Navigation::SignIn;
        }
    }
    match url.scheme() {
        "http" | "https" | "mailto" => Navigation::Browser,
        _ if url.as_str() == "about:blank" => Navigation::Allow,
        _ => Navigation::Deny,
    }
}

fn show_picker<R: Runtime>(window: &WebviewWindow<R>) {
    let picker = window.state::<Pages>().0.lock().unwrap().picker.clone();
    leave_for(
        window,
        picker.map(|mut picker| {
            picker.set_query(Some("pick"));
            picker
        }),
    );
}

/// Takes the window from `server` back to the picker, which says that
/// another device answers there now (see [`proofs`]).
pub(crate) fn not_yours<R: Runtime>(app: &AppHandle<R>, server: &Url) {
    let Some(window) = app.get_webview_window("main") else { return };
    let pages = window.state::<Pages>();
    let picker = {
        let places = pages.0.lock().unwrap();
        if !places.server.as_ref().is_some_and(|shown| same_origin(shown, server)) {
            return;
        }
        places.picker.clone()
    };
    leave_for(
        &window,
        picker.map(|mut picker| {
            picker.query_pairs_mut().append_key_only("pick").append_pair("not-yours", server.as_str());
            picker
        }),
    );
}

/// The computer's addresses changed, or it slept: every server proves
/// itself again. A plain-http server shown leaves the window for the
/// picker, which opens it again once it proves itself there, when the way
/// to it changed (another network) or the computer slept (it may have woken
/// on another). An https server is safe where it is, its address checked by
/// its certificate, and so is one on this computer.
fn network_changed<R: Runtime>(app: &AppHandle<R>, slept: bool) {
    app.state::<proofs::Proofs>().doubt_all();
    let Some(window) = app.get_webview_window("main") else { return };
    let (shown, route, picker) = {
        let pages = window.state::<Pages>();
        let places = pages.0.lock().unwrap();
        let Some(shown) = places.server.clone() else { return };
        (shown, places.route, places.picker.clone())
    };
    let on_this_computer = match shown.host() {
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    };
    if shown.scheme() != "http" || on_this_computer {
        return;
    }
    if slept {
        leave_for(&window, picker);
        return;
    }
    tauri::async_runtime::spawn(async move {
        let changed = route_to(shown.clone()).await != route;
        // Unless the window went elsewhere while the name resolved.
        let still = window.state::<Pages>().0.lock().unwrap().server.as_ref() == Some(&shown);
        if changed && still {
            leave_for(&window, picker);
        }
    });
}

/// [`proofs::route_to`], off the window's thread and the async runtime's:
/// resolving a name can take seconds, the more so on another network.
async fn route_to(server: Url) -> Option<std::net::IpAddr> {
    tauri::async_runtime::spawn_blocking(move || proofs::route_to(&server)).await.ok().flatten()
}

fn leave_for<R: Runtime>(window: &WebviewWindow<R>, picker: Option<Url>) {
    {
        let pages = window.state::<Pages>();
        let mut places = pages.0.lock().unwrap();
        places.server = None;
        places.signing_in = None;
    }
    window.state::<notices::Notices>().follow(None);
    // The picker is outside any profile: Midnight, whatever the server's pages showed.
    show(window, theme::Pick::default());
    if let Some(picker) = picker {
        let _ = window.navigate(picker);
    }
}

fn title_bar(pick: &theme::Pick) -> tauri::Theme {
    match pick.kind() {
        theme::Kind::Dark => tauri::Theme::Dark,
        theme::Kind::Light => tauri::Theme::Light,
    }
}

/// The window's icon in `pick`: the app's own in Pley's own look, the logo
/// drawn in the theme's colors otherwise, as the web app's tab icon is.
fn icon<R: Runtime>(window: &WebviewWindow<R>, pick: &theme::Pick) {
    let icon = if pick.is_own() {
        let Some(own) = window.app_handle().default_window_icon() else { return };
        tauri::image::Image::new_owned(own.rgba().to_vec(), own.width(), own.height())
    } else {
        pick.logo(64)
    };
    let _ = window.set_icon(icon);
}

/// Draws the window around its pages in `pick`: its background before a
/// page draws, its title bar and its icon.
fn show<R: Runtime>(window: &WebviewWindow<R>, pick: theme::Pick) {
    if !window.state::<theme::Shown>().change(pick.clone()) {
        return;
    }
    let _ = window.set_background_color(Some(pick.background()));
    let _ = window.set_theme(Some(title_bar(&pick)));
    icon(window, &pick);
}

/// The theme and accent the server's pages show: a profile's pick, or
/// Midnight outside a profile. Only the server shown tells it; ids the app
/// doesn't know are Midnight and the theme's own accent.
#[tauri::command]
fn theme_picked(window: WebviewWindow, theme: String, accent: Option<String>) {
    let shown = window.state::<Pages>().0.lock().unwrap().server.clone();
    if !window.url().is_ok_and(|url| shown.is_some_and(|shown| same_origin(&shown, &url))) {
        return;
    }
    show(&window, theme::Pick::new(&theme, accent.as_deref()));
}

/// Opens a web or mail link in the browser; any other kind of address (a
/// file, a program's protocol) isn't handed to the system.
fn open_in_browser<R: Runtime>(app: &AppHandle<R>, url: &Url) {
    if !matches!(url.scheme(), "http" | "https" | "mailto") {
        return;
    }
    if let Err(err) = app.opener().open_url(url.as_str(), None::<&str>) {
        eprintln!("cannot open {url}: {err}");
    }
}

/// Shows the server at `url` in the window (the picker calls this once the
/// server answered), with the computer's `languages` as its web view has
/// them, for the notices.
#[tauri::command]
async fn open_server(window: WebviewWindow, url: String, languages: Vec<String>) -> Result<(), said::Said> {
    let origin = servers::server_origin(&url)?;
    window.state::<notices::Notices>().languages_are(languages);
    let route = route_to(origin.clone()).await;
    // The network may have changed since the picker checked it.
    let proofs = window.state::<proofs::Proofs>();
    if !proofs.may_open(&origin) {
        return Err(said::Said::NetworkChanged);
    }
    // The window's cookies go to every port of the host: a server proven at
    // another port keeps its session, which one without a key doesn't get.
    if proofs.host_keyed_elsewhere(&origin) {
        servers::sign_out(&window, &origin);
    }
    {
        let pages = window.state::<Pages>();
        let mut places = pages.0.lock().unwrap();
        places.server = Some(origin.clone());
        places.route = route;
        places.signing_in = None;
    }
    window.state::<notices::Notices>().follow(Some(origin.clone()));
    window.navigate(origin).map_err(|e| e.to_string().into())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .manage(Pages::default())
        .manage(notices::Notices::default())
        .invoke_handler(tauri::generate_handler![
            servers::saved_servers,
            servers::save_server,
            servers::forget_server,
            servers::check_server,
            discovery::discover,
            open_server,
            downloads::downloads,
            downloads::play_download,
            downloads::show_download,
            downloads::remove_download,
            downloads::retry_download,
            theme_picked
        ])
        .setup(|app| {
            // While developing, the picker comes from Vite's dev server.
            if cfg!(dev) {
                app.state::<Pages>().0.lock().unwrap().picker = app.config().build.dev_url.clone();
            }
            // On this computer only (not a roaming profile's folder).
            app.manage(proofs::Proofs::load(app.path().app_local_data_dir()?.join("proofs.json")));
            let list = app.path().app_data_dir()?.join("downloads.json");
            app.manage(downloads::Downloads::load(list, downloads::folder(app.handle())));
            app.manage(theme::Shown::default());
            let handle = app.handle().clone();
            let opener = app.handle().clone();
            // The picker's address is known once it loads (see `navigation`):
            // until then, the window's address is about:blank. It opens on
            // the picker, outside any profile: in Midnight.
            let midnight = theme::Pick::default();
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("Pley")
                .inner_size(1280.0, 800.0)
                .min_inner_size(720.0, 480.0)
                .background_color(midnight.background())
                .theme(Some(title_bar(&midnight)))
                .initialization_script(INIT_SCRIPT)
                .on_navigation(move |url| {
                    let decision = navigation(url, &mut handle.state::<Pages>().0.lock().unwrap());
                    match decision {
                        Navigation::Allow => true,
                        Navigation::Picker => {
                            if let Some(window) = handle.get_webview_window("main") {
                                show_picker(&window);
                            }
                            false
                        }
                        Navigation::Browser => {
                            open_in_browser(&handle, url);
                            false
                        }
                        Navigation::SignIn => {
                            if let Some(window) = handle.get_webview_window("main") {
                                tauri::async_runtime::spawn(sign_in_at_provider(window, url.clone()));
                            }
                            false
                        }
                        Navigation::Deny => false,
                    }
                })
                // Links that open a new window (`target="_blank"`) go to the browser.
                .on_new_window(move |url, _features| {
                    open_in_browser(&opener, &url);
                    NewWindowResponse::Deny
                })
                .on_download(|webview, event| {
                    let app = webview.app_handle();
                    let (server, signing_in) = {
                        let pages = app.state::<Pages>();
                        let places = pages.0.lock().unwrap();
                        (places.server.clone(), places.signing_in.is_some())
                    };
                    match event {
                        // The provider's pages download nothing.
                        DownloadEvent::Requested { url, .. }
                            if signing_in && server.as_ref().is_none_or(|s| !same_origin(s, &url)) =>
                        {
                            false
                        }
                        DownloadEvent::Requested { url, destination } => {
                            downloads::requested(app, server.as_ref(), &url, destination)
                        }
                        DownloadEvent::Finished { url, path, success } => {
                            downloads::finished(app, server.as_ref(), &url, path.as_deref(), success);
                            true
                        }
                        _ => true,
                    }
                })
                .build()?;
            // After the window: downloads and notices use its cookies (the
            // servers' sessions).
            tauri::async_runtime::spawn(downloads::run(app.handle().clone()));
            tauri::async_runtime::spawn(notices::run(app.handle().clone()));
            let watching = app.handle().clone();
            tauri::async_runtime::spawn(proofs::watch_network(move |slept| network_changed(&watching, slept)));
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Pley could not start");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn at_server(picker: &str, server: &str) -> Places {
        Places { picker: Some(url(picker)), server: Some(url(server)), ..Places::default() }
    }

    #[test]
    fn the_window_keeps_to_the_server_and_its_picker() {
        let mut places = at_server("http://tauri.localhost/index.html", "http://192.168.1.20:7539");
        let mut at = |u: &str| navigation(&url(u), &mut places);
        assert_eq!(at("http://tauri.localhost/index.html?pick"), Navigation::Allow);
        assert_eq!(at("http://192.168.1.20:7539/item/kx7bq2m"), Navigation::Allow);
        assert_eq!(at("http://192.168.1.20:7539/__app/servers"), Navigation::Picker);
        assert_eq!(at("https://www.themoviedb.org/movie/603"), Navigation::Browser);
        assert_eq!(at("https://www.themoviedb.org/tv/1399"), Navigation::Browser);
        assert_eq!(at("https://www.imdb.com/title/tt0113277/"), Navigation::Browser);
        // Discover and requests are the server's pages.
        for page in ["/discover?q=heat", "/discover/movie/603", "/discover/show/1399", "/requests?status=pending"] {
            assert_eq!(at(&format!("http://192.168.1.20:7539{page}")), Navigation::Allow, "{page}");
        }
        assert_eq!(at("http://192.168.1.20:8080/"), Navigation::Browser, "another port is another site");
        assert_eq!(at("about:blank"), Navigation::Allow);
        // Other kinds of addresses go nowhere: not to the system either.
        for other in
            ["file:///C:/Windows/System32/calc.exe", "search-ms:query=x", "ms-word:ofe|u|x", "javascript:alert(1)"]
        {
            assert_eq!(at(other), Navigation::Deny, "{other}");
        }
        // Only the app's own origins are its pages.
        assert_eq!(at("http://tauri.localhost:8080/"), Navigation::Browser);
        // Before a server is open, only the picker is at home, even before
        // the app knows its address (the first page is loading).
        let mut picking = Places { picker: Some(url("http://tauri.localhost/")), ..Places::default() };
        assert_eq!(navigation(&url("http://192.168.1.20:7539/"), &mut picking), Navigation::Browser);
        let mut loading = Places::default();
        assert_eq!(navigation(&url("http://tauri.localhost/index.html"), &mut loading), Navigation::Allow);
        assert_eq!(navigation(&url("tauri://localhost/index.html"), &mut loading), Navigation::Allow);
        assert_eq!(
            navigation(&url("http://192.168.1.20:7539/__app/servers"), &mut picking),
            Navigation::Browser,
            "only the open server can lead back"
        );
    }

    #[test]
    fn the_first_app_page_is_the_picker_switch_server_leads_to() {
        let mut places = Places::default();
        assert_eq!(navigation(&url("http://tauri.localhost/?pick"), &mut places), Navigation::Allow);
        assert_eq!(places.picker.as_ref().map(Url::as_str), Some("http://tauri.localhost/"));
        places.server = Some(url("http://192.168.1.20:7539"));
        assert_eq!(navigation(&url("http://192.168.1.20:7539/__app/servers"), &mut places), Navigation::Picker);
        // A page of the app elsewhere doesn't move it.
        assert_eq!(navigation(&url("tauri://localhost/index.html"), &mut places), Navigation::Allow);
        assert_eq!(places.picker.as_ref().map(Url::as_str), Some("http://tauri.localhost/"));
    }

    #[test]
    fn another_site_after_a_sign_in_page_opens_in_the_browser() {
        let mut places = at_server("http://tauri.localhost/index.html", "http://192.168.1.20:7539");
        for page in ["http://192.168.1.20:7539/login?next=%2F", "http://192.168.1.20:7539/api/auth/login"] {
            assert_eq!(navigation(&url(page), &mut places), Navigation::Allow, "{page}");
            // Signing in happens on the server's own pages: other sites, and
            // other addresses of the server, open in the browser.
            for other in [
                "https://auth.example.com/authorize?client_id=pley",
                "https://pley.example.com/api/auth/login",
                "https://pley.example.com/",
            ] {
                assert_eq!(navigation(&url(other), &mut places), Navigation::Browser, "{other} after {page}");
            }
        }
        assert_eq!(places.server.as_ref().map(Url::as_str), Some("http://192.168.1.20:7539/"));
    }

    #[test]
    fn the_providers_pages_show_in_the_window_during_a_sign_in_it_started() {
        let server = "https://pley.example.com";
        let mut places = at_server("http://tauri.localhost/index.html", server);
        let start = "https://id.example.com/authorize?response_type=code&client_id=pley&redirect_uri=\
                     https%3A%2F%2Fpley.example.com%2Fapi%2Fauth%2Fprovider%2Fcallback&state=s";
        assert_eq!(navigation(&url("https://pley.example.com/login"), &mut places), Navigation::Allow);
        // The server is asked whether that is its provider's sign-in page.
        assert_eq!(navigation(&url(start), &mut places), Navigation::SignIn);
        assert_eq!(places.signing_in, None);
        let provider = provider_page(&url(start), &url(server), Some("https://id.example.com")).unwrap();
        places.signing_in = Some((std::time::Instant::now(), provider));
        // The provider's own pages only: any other site opens in the browser.
        assert_eq!(navigation(&url(start), &mut places), Navigation::Allow);
        assert_eq!(navigation(&url("https://id.example.com/login?next=x"), &mut places), Navigation::Allow);
        assert_eq!(navigation(&url("https://accounts.example.net/mfa"), &mut places), Navigation::Browser);
        assert_eq!(navigation(&url("http://id.example.com/login"), &mut places), Navigation::Browser);
        // Back at the server: the provider's site opens in the browser again.
        let back = "https://pley.example.com/api/auth/provider/callback?state=s&code=c";
        assert_eq!(navigation(&url(back), &mut places), Navigation::Allow);
        assert_eq!(places.signing_in, None);
        assert_eq!(navigation(&url("https://id.example.com/account"), &mut places), Navigation::Browser);
        assert_eq!(navigation(&url("https://www.themoviedb.org/movie/603"), &mut places), Navigation::Browser);

        // Not a sign-in that comes back to this server: the browser, unasked.
        for other in [
            "https://id.example.com/authorize?response_type=code&redirect_uri=https%3A%2F%2Fevil.example%2Fapi%2Fauth%2Fprovider%2Fcallback",
            "https://id.example.com/authorize?response_type=code&redirect_uri=https%3A%2F%2Fpley.example.com%2Fsomewhere",
            "https://id.example.com/authorize?response_type=token&redirect_uri=https%3A%2F%2Fpley.example.com%2Fapi%2Fauth%2Fprovider%2Fcallback",
            "https://id.example.com/authorize?redirect_uri=http%3A%2F%2Fpley.example.com%2Fapi%2Fauth%2Fprovider%2Fcallback&response_type=code",
        ] {
            assert_eq!(navigation(&url(other), &mut places), Navigation::Browser, "{other}");
        }
        // Not other kinds of addresses, even during one.
        places.signing_in = Some((std::time::Instant::now(), url("https://id.example.com")));
        assert_eq!(navigation(&url("file:///etc/passwd"), &mut places), Navigation::Deny);
        // Nor once it took too long.
        places.signing_in = Some((std::time::Instant::now() - SIGN_IN_TIME, url("https://id.example.com")));
        assert_eq!(navigation(&url("https://id.example.com/login"), &mut places), Navigation::Browser);
    }

    #[test]
    fn only_the_page_the_server_names_is_its_providers() {
        let https = url("https://pley.example.com");
        let start = url("https://id.example.com/authorize?response_type=code");
        assert_eq!(provider_page(&start, &https, Some("https://id.example.com")), Some(url("https://id.example.com")));
        // A page anywhere else that made such an address, or nothing named.
        assert_eq!(provider_page(&start, &https, Some("https://other.example.com")), None);
        assert_eq!(provider_page(&start, &https, Some("https://id.example.com:8443")), None);
        assert_eq!(provider_page(&start, &https, None), None);
        assert_eq!(provider_page(&start, &https, Some("not an address")), None);
        // Plain HTTP only for a server that is plain HTTP itself.
        let plain = url("http://id.lan:9000/authorize?response_type=code");
        assert_eq!(provider_page(&plain, &https, Some("http://id.lan:9000")), None);
        let lan = url("http://192.168.1.20:7539");
        assert_eq!(provider_page(&plain, &lan, Some("http://id.lan:9000")), Some(url("http://id.lan:9000")));
    }
}
