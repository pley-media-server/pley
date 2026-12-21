//! Signing in with Tailscale (src/sign_in/tailscale.rs, src/api/tailscale.rs),
//! with a `tailscaled` on a Unix socket (tests/common/tailscaled.rs) and
//! connections as the server's listener would see them: only a direct one
//! from a person's device to the node's own tailnet names signs in, as the
//! account that linked that person by their Tailscale user's id; and the
//! sign-in page offers it only to such a device.

use crate::common;

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use common::tailscaled::{NODE_NAME, NODE_V4, PORT, Tailscaled};
use common::{Reply, TestApp};

/// A connection's two ends, and headers.
type Case<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)]);

const LOCAL: &str = "100.101.0.1:7539";
/// Sam's laptop, and another person's.
const SAMS: &str = "100.101.0.2:51000";
const ALEXS: &str = "100.101.0.3:52000";
const TAGGED: &str = "100.101.0.4:53000";

fn host() -> String {
    format!("{NODE_NAME}:{PORT}")
}

struct Tailnet {
    app: TestApp,
    tailscaled: Tailscaled,
    admin: String,
}

/// A server on the tailnet with Tailscale sign-in `on` or not, Sam's and
/// Alex's devices, and a tagged one.
async fn tailnet(on: bool) -> Tailnet {
    let tailscaled = Tailscaled::start().await;
    let socket = tailscaled.socket.clone();
    let app = TestApp::with_config(|config| config.tailscale_socket = Some(socket)).await;
    let admin = app.setup_admin().await;
    if on {
        let saved = app.put("/api/settings", &admin, json!({"tailscale_sign_in": true})).await;
        assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
    }
    tailscaled.person(SAMS, 1001, "sam@example.com");
    tailscaled.person(ALEXS, 1002, "alex@example.com");
    tailscaled.tagged(TAGGED);
    Tailnet { app, tailscaled, admin }
}

impl Tailnet {
    /// A call from `peer` to the node's MagicDNS name, from Pley's own page
    /// there; `extra` headers replace those, an empty value leaves one out.
    async fn over(&self, peer: &str, method: Method, uri: &str, token: Option<&str>, body: Option<Value>) -> Reply {
        self.over_with(peer, LOCAL, method, uri, token, body, &[]).await
    }

    #[allow(clippy::too_many_arguments)]
    async fn over_with(
        &self,
        peer: &str,
        local: &str,
        method: Method,
        uri: &str,
        token: Option<&str>,
        body: Option<Value>,
        extra: &[(&str, &str)],
    ) -> Reply {
        let host = host();
        let mut headers: Vec<(&str, &str)> = vec![("host", &host), ("sec-fetch-site", "same-origin")];
        for (name, value) in extra {
            headers.retain(|(n, _)| n != name);
            if !value.is_empty() {
                headers.push((name, value));
            }
        }
        self.app.call_over((peer, local), method, uri, token, body, &headers).await
    }

    async fn sign_in(&self, peer: &str, body: Value) -> Reply {
        self.over(peer, Method::POST, "/api/auth/tailscale", None, Some(body)).await
    }

    /// The ways to sign in Pley's page is offered over a connection from
    /// `peer`.
    async fn offered(&self, peer: &str) -> Value {
        let reply = self.over(peer, Method::POST, "/api/auth/options", None, None).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
        assert!(reply.headers.get("set-cookie").is_none(), "asking signs no one in");
        reply.body["methods"].clone()
    }

    /// What Account shows of Tailscale to the account of `token`, over a
    /// connection from `peer`: null when it shows nothing.
    async fn mine(&self, peer: &str, token: &str) -> Value {
        let mine = self.over(peer, Method::GET, "/api/me/sign-in", Some(token), None).await;
        assert_eq!(mine.status, StatusCode::OK, "{}", mine.text());
        tailscale_of(&mine.body)
    }

    async fn confirm(&self, token: &str) {
        let confirmed = self.app.post("/api/me/confirm", token, json!({"password": "test-pass-1"})).await;
        assert_eq!(confirmed.status, StatusCode::OK, "{}", confirmed.text());
    }

    /// Links the account of `token` to the person at `peer`.
    async fn link(&self, token: &str, peer: &str) -> Reply {
        self.over(peer, Method::POST, "/api/me/tailscale", Some(token), None).await
    }

    async fn linked_sam(&self) -> (String, i64) {
        let (sam, id) = self.app.user(&self.admin, "sam", json!({})).await;
        self.confirm(&sam).await;
        let linked = self.link(&sam, SAMS).await;
        assert_eq!(linked.status, StatusCode::NO_CONTENT, "{}", linked.text());
        (sam, id)
    }
}

/// The `tailscale` entry of a `methods` list, or null.
fn tailscale_of(body: &Value) -> Value {
    let methods = body["methods"].as_array().unwrap();
    methods.iter().find(|method| method["kind"] == "tailscale").cloned().unwrap_or(Value::Null)
}

/// What a page is offered when Tailscale isn't for it.
fn password_only() -> Value {
    json!([{"kind": "password"}])
}

#[tokio::test]
async fn links_and_signs_in_as_the_person_on_the_tailnet() {
    let net = tailnet(true).await;
    // Nobody's account is linked to Sam yet: his device isn't offered it.
    assert_eq!(net.offered(SAMS).await, password_only());
    let nobody = net.sign_in(SAMS, json!({})).await;
    assert_eq!((nobody.status, nobody.body["code"].as_str()), (StatusCode::FORBIDDEN, Some("not_linked")));

    let (sam, sam_id) = net.app.user(&net.admin, "sam", json!({})).await;
    let mine = net.mine(SAMS, &sam).await;
    assert_eq!(mine, json!({"kind": "tailscale", "here": "sam@example.com", "link": null}));
    let unconfirmed = net.link(&sam, SAMS).await;
    assert_eq!(unconfirmed.body["code"], "confirm", "{}", unconfirmed.text());
    net.confirm(&sam).await;
    let linked = net.link(&sam, SAMS).await;
    assert_eq!(linked.status, StatusCode::NO_CONTENT, "{}", linked.text());
    assert_eq!(net.link(&sam, SAMS).await.status, StatusCode::NO_CONTENT, "linking again changes nothing");

    let mine = net.mine(SAMS, &sam).await;
    assert_eq!(mine["link"]["login_name"], "sam@example.com");
    assert_eq!(mine["link"]["here"], true);
    assert_eq!(mine["link"]["last_used_at"], Value::Null);
    let elsewhere = net.mine(ALEXS, &sam).await;
    assert_eq!(elsewhere["link"]["here"], false);
    let me = net.app.get("/api/auth/me", &sam).await;
    assert_eq!(me.body["links"], json!([{"kind": "tailscale", "name": "Tailscale"}]));

    // Linked, Sam's device is offered to sign in as him, first; no other
    // device is.
    let offered = json!([{"kind": "tailscale", "as": "sam@example.com"}, {"kind": "password"}]);
    assert_eq!(net.offered(SAMS).await, offered);
    assert_eq!(net.offered(ALEXS).await, password_only());
    assert_eq!(net.offered(TAGGED).await, password_only());

    let signed_in = net.sign_in(SAMS, json!({})).await;
    assert_eq!(signed_in.status, StatusCode::OK, "{}", signed_in.text());
    assert_eq!(signed_in.body["user"]["id"].as_i64(), Some(sam_id));
    let token = signed_in.body["token"].as_str().unwrap();
    assert_eq!(net.app.get("/api/auth/me", token).await.status, StatusCode::OK);
    let mine = net.mine(SAMS, token).await;
    assert!(mine["link"]["last_used_at"].as_i64().is_some());

    // Someone else on the tailnet isn't Sam.
    let alex = net.sign_in(ALEXS, json!({})).await;
    assert_eq!(alex.body["code"], "not_linked");

    let status = net.app.get("/api/sign-in", &net.admin).await;
    let settings = tailscale_of(&status.body);
    assert_eq!(settings["on"], true, "{}", status.text());
    assert_eq!(settings["reachable"], true);
    assert_eq!(settings["name"], NODE_NAME);
    assert_eq!(settings["addresses"][0], NODE_V4);
    assert_eq!(settings["linked"], 1);
    assert!(!status.mentions("sam@example.com"), "never to whom");
}

#[tokio::test]
async fn only_a_direct_connection_to_the_nodes_tailnet_names() {
    let net = tailnet(true).await;
    net.linked_sam().await;
    let asked = || net.tailscaled.whois_asked.load(std::sync::atomic::Ordering::SeqCst);
    let before = asked();
    // tailscale serve, Funnel and userspace networking (loopback), a reverse
    // proxy or Docker's bridge (private), the server's other address, other
    // names (DNS rebinding), and anything a proxy says.
    let cases: &[Case] = &[
        ("127.0.0.1:51000", "127.0.0.1:7539", &[]),
        ("192.168.1.30:51000", "192.168.1.20:7539", &[]),
        ("172.17.0.1:51000", "172.17.0.2:7539", &[]),
        ("203.0.113.9:51000", LOCAL, &[]),
        (SAMS, "192.168.1.20:7539", &[]),
        (SAMS, "100.101.0.99:7539", &[]),
        (SAMS, LOCAL, &[("host", "evil.example:7539")]),
        (SAMS, LOCAL, &[("host", "media.tail1234.ts.net")]),
        (SAMS, LOCAL, &[("host", "media.tail1234.ts.net:8096")]),
        (SAMS, LOCAL, &[("host", "")]),
        (SAMS, LOCAL, &[("x-forwarded-for", "100.101.0.2")]),
        (SAMS, LOCAL, &[("forwarded", "for=100.101.0.2")]),
        (SAMS, LOCAL, &[("x-real-ip", "100.101.0.2")]),
    ];
    for (peer, local, extra) in cases {
        let refused =
            net.over_with(peer, local, Method::POST, "/api/auth/tailscale", None, Some(json!({})), extra).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{peer} to {local} {extra:?}: {}", refused.text());
        assert_eq!(refused.body["code"], "tailscale_not_here", "{peer} to {local} {extra:?}");
        let offered = net.over_with(peer, local, Method::POST, "/api/auth/options", None, None, extra).await;
        assert_eq!(offered.body["methods"], password_only(), "{peer} to {local} {extra:?}");
    }
    assert_eq!(asked(), before, "nothing asked tailscaled who is on the other end");
    // Without a connection at all.
    let none = net.app.call(Method::POST, "/api/auth/tailscale", None, Some(json!({})), &[("host", &host())]).await;
    assert_eq!(none.body["code"], "tailscale_not_here");
    // The node's address works as well as its name.
    let by_address = net
        .over_with(SAMS, LOCAL, Method::POST, "/api/auth/tailscale", None, Some(json!({})), &[("host", LOCAL)])
        .await;
    assert_eq!(by_address.status, StatusCode::OK, "{}", by_address.text());
}

#[tokio::test]
async fn another_sites_page_never_learns_who_is_on_the_tailnet() {
    let net = tailnet(true).await;
    let (sam, _) = net.linked_sam().await;
    assert_eq!(net.offered(SAMS).await[0]["as"], "sam@example.com");
    let host = host();
    for headers in [
        vec![("host", host.as_str()), ("origin", "null"), ("sec-fetch-site", "cross-site")],
        vec![("host", host.as_str()), ("origin", "null")],
        vec![("host", host.as_str()), ("origin", "http://evil.example"), ("sec-fetch-site", "cross-site")],
    ] {
        let theirs = net.app.call_over((SAMS, LOCAL), Method::POST, "/api/auth/options", None, None, &headers).await;
        assert_eq!(theirs.body["methods"], password_only(), "{headers:?}");
        assert!(!theirs.mentions("sam@example.com"), "{headers:?}");
        assert!(theirs.headers.get("access-control-allow-origin").is_none(), "{headers:?}");
        // Nor with Sam's session, were it to have it.
        let mine = net.app.call_over((SAMS, LOCAL), Method::GET, "/api/me/sign-in", Some(&sam), None, &headers).await;
        assert!(tailscale_of(&mine.body)["here"].is_null(), "{headers:?}");
    }
}

#[tokio::test]
async fn tagged_devices_and_strangers_are_no_one() {
    let net = tailnet(true).await;
    let (sam, _) = net.linked_sam().await;
    for peer in [TAGGED, "100.101.0.77:50000"] {
        let refused = net.sign_in(peer, json!({})).await;
        assert_eq!(refused.body["code"], "tailscale_no_person", "{peer}: {}", refused.text());
        assert_eq!(net.offered(peer).await, password_only());
    }
    let (bob, _) = net.app.user(&net.admin, "bob", json!({})).await;
    net.confirm(&bob).await;
    assert_eq!(net.link(&bob, TAGGED).await.body["code"], "tailscale_no_person");
    // The same port from Sam's laptop but another address is someone else.
    assert_eq!(net.sign_in("100.101.0.2:51001", json!({})).await.body["code"], "tailscale_no_person");
    assert_eq!(net.sign_in(SAMS, json!({})).await.status, StatusCode::OK);

    // Sam's own subnet router or exit node, whose owner is Sam too, speaks
    // for whoever is behind it: refused, linked or not.
    for (peer, routes) in
        [("100.101.0.31:40000", &["192.168.1.0/24"][..]), ("100.101.0.32:40000", &["0.0.0.0/0", "::/0"])]
    {
        net.tailscaled.router(peer, 1001, "sam@example.com", routes);
        let refused = net.sign_in(peer, json!({})).await;
        assert_eq!(refused.body["code"], "tailscale_relays", "{peer}: {}", refused.text());
        assert_eq!(net.offered(peer).await, password_only());
    }
    let _ = sam;
}

#[tokio::test]
async fn one_person_one_account() {
    let net = tailnet(true).await;
    let (sam, _) = net.linked_sam().await;
    let (bob, _) = net.app.user(&net.admin, "bob", json!({})).await;
    net.confirm(&bob).await;
    let taken = net.link(&bob, SAMS).await;
    assert_eq!((taken.status, taken.body["code"].as_str()), (StatusCode::CONFLICT, Some("linked_elsewhere")));
    let other = net.link(&sam, ALEXS).await;
    assert_eq!((other.status, other.body["code"].as_str()), (StatusCode::CONFLICT, Some("already_linked")));
    assert_eq!(net.link(&bob, ALEXS).await.status, StatusCode::NO_CONTENT);
    let bob_in = net.sign_in(ALEXS, json!({})).await;
    assert_eq!(bob_in.body["user"]["username"], "bob");
}

#[tokio::test]
async fn off_until_an_administrator_turns_it_on() {
    let net = tailnet(false).await;
    assert_eq!(net.offered(SAMS).await, password_only());
    assert_eq!(net.sign_in(SAMS, json!({})).await.body["code"], "off");
    let (sam, _) = net.app.user(&net.admin, "sam", json!({})).await;
    net.confirm(&sam).await;
    assert_eq!(net.link(&sam, SAMS).await.body["code"], "off");
    assert_eq!(net.mine(SAMS, &sam).await, Value::Null, "Account shows nothing of it");

    // Turned on, linked, then off again: the link stays, signing in doesn't,
    // and nobody is offered it.
    net.app.put("/api/settings", &net.admin, json!({"tailscale_sign_in": true})).await;
    assert_eq!(net.link(&sam, SAMS).await.status, StatusCode::NO_CONTENT);
    assert_eq!(net.offered(SAMS).await[0]["kind"], "tailscale");
    net.app.put("/api/settings", &net.admin, json!({"tailscale_sign_in": false})).await;
    assert_eq!(net.sign_in(SAMS, json!({})).await.body["code"], "off");
    assert_eq!(net.offered(SAMS).await, password_only());
    assert_eq!(net.mine(SAMS, &sam).await, Value::Null);
    net.app.put("/api/settings", &net.admin, json!({"tailscale_sign_in": true})).await;
    assert_eq!(net.mine(SAMS, &sam).await["link"]["login_name"], "sam@example.com");
}

#[tokio::test]
async fn not_for_administrators() {
    let net = tailnet(true).await;
    net.app.post("/api/me/confirm", &net.admin, json!({"password": "secret-one"})).await;
    let refused = net.link(&net.admin, SAMS).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text());
    assert_eq!(net.mine(SAMS, &net.admin).await, Value::Null, "nor does Account show it");
    // Even one linked (from before this rule, say) isn't offered it, nor
    // signed in.
    sqlx::query(
        "INSERT INTO tailscale_links (user_id, tailscale_user, login_name, created_at) VALUES (1, 1003, 'x', 0)",
    )
    .execute(&net.app.state.db.write)
    .await
    .unwrap();
    net.tailscaled.person("100.101.0.9:50000", 1003, "admin@example.com");
    assert_eq!(net.offered("100.101.0.9:50000").await, password_only());
    assert_eq!(net.sign_in("100.101.0.9:50000", json!({})).await.status, StatusCode::FORBIDDEN);

    // An account linked, then made an administrator: the link goes.
    let (_, sam_id) = net.linked_sam().await;
    let promoted = net.app.patch(&format!("/api/users/{sam_id}"), &net.admin, json!({"is_admin": true})).await;
    assert_eq!(promoted.status, StatusCode::OK, "{}", promoted.text());
    assert_eq!(promoted.body["links"], json!([]));
    assert_eq!(net.sign_in(SAMS, json!({})).await.body["code"], "not_linked");

    // One that signs in only with Tailscale isn't made one until it has another way in.
    let (alex, alex_id) = net.app.user(&net.admin, "alex", json!({})).await;
    net.confirm(&alex).await;
    assert_eq!(net.link(&alex, ALEXS).await.status, StatusCode::NO_CONTENT);
    sqlx::query("UPDATE users SET password_hash = '!provider' WHERE id = ?")
        .bind(alex_id)
        .execute(&net.app.state.db.write)
        .await
        .unwrap();
    let refused = net.app.patch(&format!("/api/users/{alex_id}"), &net.admin, json!({"is_admin": true})).await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.text());
    let with_password = net
        .app
        .patch(&format!("/api/users/{alex_id}"), &net.admin, json!({"is_admin": true, "password": "a-new-pass-9"}))
        .await;
    assert_eq!(with_password.status, StatusCode::OK, "{}", with_password.text());
    assert_eq!(net.sign_in(ALEXS, json!({})).await.body["code"], "not_linked");
}

#[tokio::test]
async fn signing_in_is_a_choice_on_pleys_page() {
    let net = tailnet(true).await;
    net.linked_sam().await;
    for extra in [
        &[("sec-fetch-site", "cross-site")][..],
        &[("sec-fetch-site", "same-site")],
        &[("sec-fetch-site", ""), ("origin", "http://evil.example")],
    ] {
        let refused =
            net.over_with(SAMS, LOCAL, Method::POST, "/api/auth/tailscale", None, Some(json!({})), extra).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{extra:?}");
    }
    let same = net
        .over_with(
            SAMS,
            LOCAL,
            Method::POST,
            "/api/auth/tailscale",
            None,
            Some(json!({})),
            &[("sec-fetch-site", ""), ("origin", &format!("http://{}", host()))],
        )
        .await;
    assert_eq!(same.status, StatusCode::OK, "{}", same.text());
    let get = net.over(SAMS, Method::GET, "/api/auth/tailscale", None, None).await;
    assert_eq!(get.status, StatusCode::METHOD_NOT_ALLOWED, "a GET signs no one in");
}

#[tokio::test]
async fn tailscale_is_one_factor() {
    let net = tailnet(true).await;
    let (sam, _) = net.linked_sam().await;
    let (secret, _) = net.app.turn_on_two_step(&sam, "test-pass-1").await;
    let asked = net.sign_in(SAMS, json!({})).await;
    assert_eq!((asked.status, asked.body["code"].as_str()), (StatusCode::UNAUTHORIZED, Some("two_step")));
    let wrong = net.sign_in(SAMS, json!({"code": "000000"})).await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    // The next code: turning it on used this one.
    let code = pley::two_step::code_at(&secret, pley::util::now() + 30);
    let signed_in = net.sign_in(SAMS, json!({"code": code})).await;
    assert_eq!(signed_in.status, StatusCode::OK, "{}", signed_in.text());

    // A server that requires two-step sign-in has the others set it up.
    let net = tailnet(true).await;
    net.linked_sam().await;
    net.app.turn_on_two_step(&net.admin, "secret-one").await;
    let on = net.app.put("/api/settings", &net.admin, json!({"require_two_step": true})).await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.text());
    let setup = net.sign_in(SAMS, json!({})).await;
    assert_eq!(setup.body["code"], "two_step_setup", "{}", setup.text());

    // Not one with a passkey: it signs in with that, and being on its
    // device never sets up an authenticator app.
    let net = tailnet(true).await;
    let (sam, sam_id) = net.linked_sam().await;
    sqlx::query(
        "INSERT INTO passkeys (user_id, credential_id, public_key, algorithm, rp_id, backup_eligible, backed_up, name,
                               created_at)
         VALUES (?, x'01', x'02', -7, 'pley.example.com', 0, 0, 'Phone', 0)",
    )
    .bind(sam_id)
    .execute(&net.app.state.db.write)
    .await
    .unwrap();
    net.app.turn_on_two_step(&net.admin, "secret-one").await;
    let on = json!({"require_two_step": true, "passkey_sign_in": true});
    let on = net.app.put("/api/settings", &net.admin, on).await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.text());
    assert_eq!(net.app.get("/api/auth/me", &sam).await.status, StatusCode::OK, "his passkey counts");
    for body in [json!({}), json!({"setup_id": "made-up", "code": "000000"})] {
        let refused = net.sign_in(SAMS, body).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text());
        assert_eq!(refused.body["code"], "use_passkey");
        assert!(refused.body.get("token").is_none());
    }
}

#[tokio::test]
async fn disabled_accounts_and_guessing_are_refused() {
    let net = tailnet(true).await;
    let (_, sam_id) = net.linked_sam().await;
    net.app.patch(&format!("/api/users/{sam_id}"), &net.admin, json!({"disabled": true})).await;
    let disabled = net.sign_in(SAMS, json!({})).await;
    assert_eq!(disabled.status, StatusCode::FORBIDDEN, "{}", disabled.text());
    assert_eq!(disabled.body["message"], "this account is disabled");
    assert_eq!(net.offered(SAMS).await, password_only(), "nor is it offered");
    // Someone nobody linked, again and again: a few tries a window.
    for _ in 0..5 {
        assert_eq!(net.sign_in(ALEXS, json!({})).await.body["code"], "not_linked");
    }
    assert_eq!(net.sign_in(ALEXS, json!({})).await.status, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn unlinking_signs_out_elsewhere_and_keeps_a_way_in() {
    let net = tailnet(true).await;
    let (sam, sam_id) = net.linked_sam().await;
    let elsewhere = net.sign_in(SAMS, json!({})).await.body["token"].as_str().unwrap().to_owned();
    // Unconfirmed sessions can't, and confirmations last minutes.
    let unconfirmed = net.over(SAMS, Method::DELETE, "/api/me/tailscale", Some(&elsewhere), None).await;
    assert_eq!(unconfirmed.body["code"], "confirm");

    // Being on the linked device confirms nothing: it is no act of the
    // person's, and no second step.
    let gone = net.over(SAMS, Method::POST, "/api/me/tailscale/confirm", Some(&elsewhere), None).await;
    assert!(gone.status == StatusCode::NOT_FOUND || gone.status == StatusCode::METHOD_NOT_ALLOWED, "{}", gone.text());
    let still = net.over(SAMS, Method::DELETE, "/api/me/tailscale", Some(&elsewhere), None).await;
    assert_eq!(still.body["code"], "confirm");

    // An account with no password, confirmed (with a passkey, say), keeps
    // Tailscale as its last way in.
    sqlx::query("UPDATE users SET password_hash = '!provider' WHERE id = ?")
        .bind(sam_id)
        .execute(&net.app.state.db.write)
        .await
        .unwrap();
    pley::sign_in::confirm(&net.app.state.db, &pley::auth::hash_token(&elsewhere), false).await.unwrap();
    let last = net.over(SAMS, Method::DELETE, "/api/me/tailscale", Some(&elsewhere), None).await;
    assert_eq!(last.status, StatusCode::CONFLICT, "{}", last.text());

    // With a password again, it goes, and every other session with it.
    sqlx::query(
        "UPDATE users SET password_hash = (SELECT password_hash FROM users WHERE username = 'admin') WHERE id = ?",
    )
    .bind(sam_id)
    .execute(&net.app.state.db.write)
    .await
    .unwrap();
    let unlinked = net.over(SAMS, Method::DELETE, "/api/me/tailscale", Some(&elsewhere), None).await;
    assert_eq!(unlinked.status, StatusCode::NO_CONTENT, "{}", unlinked.text());
    assert_eq!(net.app.get("/api/auth/me", &sam).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(net.app.get("/api/auth/me", &elsewhere).await.status, StatusCode::OK);
    assert_eq!(net.sign_in(SAMS, json!({})).await.body["code"], "not_linked");
    let again = net.over(SAMS, Method::DELETE, "/api/me/tailscale", Some(&elsewhere), None).await;
    assert_eq!(again.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn without_tailscaled_nothing_signs_in() {
    let app =
        TestApp::with_config(|config| config.tailscale_socket = Some("/nonexistent/tailscaled.sock".into())).await;
    let admin = app.setup_admin().await;
    app.put("/api/settings", &admin, json!({"tailscale_sign_in": true})).await;
    let host = host();
    let headers = [("host", host.as_str()), ("sec-fetch-site", "same-origin")];
    let refused =
        app.call_over((SAMS, LOCAL), Method::POST, "/api/auth/tailscale", None, Some(json!({})), &headers).await;
    assert_eq!(refused.status, StatusCode::SERVICE_UNAVAILABLE, "{}", refused.text());
    let offered = app.call_over((SAMS, LOCAL), Method::POST, "/api/auth/options", None, None, &headers).await;
    assert_eq!(offered.body["methods"], password_only());
    let status = tailscale_of(&app.get("/api/sign-in", &admin).await.body);
    assert_eq!(status["reachable"], false);
    assert_eq!(status["socket"], "/nonexistent/tailscaled.sock");
}

#[tokio::test]
async fn tailscale_is_a_way_in_only_while_on_and_never_an_administrators() {
    let net = tailnet(true).await;
    let (_, sam_id) = net.linked_sam().await;
    let on = net.app.state.settings.get();
    let mut off = (*on).clone();
    off.tailscale_sign_in = false;
    let mut conn = net.app.state.db.write.acquire().await.unwrap();
    assert_eq!(pley::sign_in::ways_in(&mut conn, sam_id, &on).await.unwrap().count(), 2);
    assert_eq!(pley::sign_in::ways_in(&mut conn, sam_id, &off).await.unwrap().count(), 1);
    drop(conn);
    // Made an administrator from the command line, Sam's link goes, as it
    // does when an administrator makes him one.
    pley::reset_password(net.app.state.config.clone(), "sam", "another-pass-2", true).await.unwrap();
    let links: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tailscale_links WHERE user_id = ?")
        .bind(sam_id)
        .fetch_one(&net.app.state.db.read)
        .await
        .unwrap();
    assert_eq!(links, 0);
}

#[tokio::test]
async fn a_tailscale_session_doesnt_switch_to_an_administrator() {
    let net = tailnet(true).await;
    let (sam, sam_id) = net.linked_sam().await;
    let (_kid, kid_id) = net.app.user(&net.admin, "kid", json!({"max_age": 12})).await;
    let pin = net.app.put("/api/me/pin", &net.admin, json!({"pin": "4321", "password": "secret-one"})).await;
    assert_eq!(pin.status, StatusCode::NO_CONTENT, "{}", pin.text());
    let admin_id = net.app.get("/api/auth/me", &net.admin).await.body["id"].as_i64().unwrap();

    // Signed in with a password, Sam switches to the administrator with
    // the PIN, as any home member does.
    let by_password = net.app.post("/api/auth/switch", &sam, json!({"user_id": admin_id, "pin": "4321"})).await;
    assert_eq!(by_password.status, StatusCode::OK, "{}", by_password.text());

    // Signed in with Tailscale, not, even after switching to another profile.
    let signed_in = net.sign_in(SAMS, json!({})).await;
    let tailscale = signed_in.body["token"].as_str().unwrap().to_owned();
    let refused = net.app.post("/api/auth/switch", &tailscale, json!({"user_id": admin_id, "pin": "4321"})).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text());
    assert_eq!(refused.body["code"], "not_from_tailscale");
    let to_kid = net.app.post("/api/auth/switch", &tailscale, json!({"user_id": kid_id})).await;
    assert_eq!(to_kid.status, StatusCode::OK, "{}", to_kid.text());
    let kid = to_kid.body["token"].as_str().unwrap().to_owned();
    let back = net.app.post("/api/auth/switch", &kid, json!({"user_id": sam_id, "password": "test-pass-1"})).await;
    assert_eq!(back.status, StatusCode::OK, "{}", back.text());
    let sam_again = back.body["token"].as_str().unwrap().to_owned();
    let refused = net.app.post("/api/auth/switch", &sam_again, json!({"user_id": admin_id, "pin": "4321"})).await;
    assert_eq!(refused.body["code"], "not_from_tailscale", "{}", refused.text());

    // Made an administrator, Sam's sessions from Tailscale end; the one
    // from his password doesn't.
    let password_sam = net.app.login("sam", "test-pass-1").await;
    let made = net.app.patch(&format!("/api/users/{sam_id}"), &net.admin, json!({"is_admin": true})).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text());
    assert_eq!(net.app.get("/api/auth/me", &sam_again).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(net.app.get("/api/auth/me", &password_sam).await.status, StatusCode::OK);
}

#[tokio::test]
async fn an_administrator_unlinks_someone_from_the_tailnet() {
    let net = tailnet(true).await;
    let (sam, sam_id) = net.linked_sam().await;
    let (bob, _) = net.app.user(&net.admin, "bob", json!({})).await;
    let path = format!("/api/users/{sam_id}/sign-in-links/tailscale");
    assert_eq!(net.app.delete(&path, &bob).await.status, StatusCode::FORBIDDEN);
    let own = net.app.get("/api/auth/me", &net.admin).await.body["id"].as_i64().unwrap();
    let mine = net.app.delete(&format!("/api/users/{own}/sign-in-links/tailscale"), &net.admin).await;
    assert_eq!(mine.status, StatusCode::BAD_REQUEST);

    let removed = net.app.delete(&path, &net.admin).await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT, "{}", removed.text());
    assert_eq!(net.app.get("/api/auth/me", &sam).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(net.sign_in(SAMS, json!({})).await.body["code"], "not_linked");
    // His password stays.
    let again = net.app.login("sam", "test-pass-1").await;
    assert_eq!(net.app.get("/api/auth/me", &again).await.body["links"], json!([]));
    assert_eq!(net.app.delete(&path, &net.admin).await.status, StatusCode::NOT_FOUND);
}
