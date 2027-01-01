//! Sending one delivery: signed as Standard Webhooks sign theirs
//! (<https://www.standardwebhooks.com>), so the libraries that check those
//! check Pley's; never along a redirect; and the answer read only as far as
//! an error's message, within bounds.

use std::time::{Duration, Instant};

use base64::Engine;
use reqwest::header::{CONTENT_TYPE, HeaderName, HeaderValue, RETRY_AFTER};
use ring::hmac;
use serde::{Deserialize, Serialize};
use url::Url;

use super::address;

/// How long an attempt may take, answer included.
pub const TIMEOUT: Duration = Duration::from_secs(10);
/// How long connecting may take of it.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// What is read of an error's answer at most: only its message is quoted.
const ERROR_MAX: usize = 64 << 10;
/// What an error quotes of an answer at most.
const QUOTE: usize = 300;
/// The longest wait a `Retry-After` is taken for.
const RETRY_AFTER_MAX: u64 = 3600;

/// What went wrong with an attempt, kept with the delivery: the settings
/// word it in the reader's language, and quote what came from elsewhere as
/// it came.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum Failure {
    /// It couldn't be connected to, or the connection broke: why, in the
    /// network's words.
    Unreachable { why: String },
    /// No answer in time.
    Timeout,
    /// Its name resolves only to addresses Pley doesn't send to.
    Forbidden,
    /// It answered with an error: the status, and its own message where it
    /// gave one.
    Refused { status: u16, message: Option<String> },
    /// It answered with a redirect, which Pley doesn't follow.
    Redirected { status: u16 },
    /// The webhook's address or headers can't be opened with this server's
    /// `secret.key` (another one sealed them, or it can't be used).
    Sealed,
    /// Not sent in time for what it tells: a playback event's moment passed.
    Expired,
    /// More deliveries waited for the webhook than it keeps.
    Dropped,
    /// The webhook was turned off, or removed, before it went.
    Disabled,
    /// The webhook was changed before it went, and no longer takes it: it
    /// was made for the format before, or is of events, a library or an
    /// account the webhook isn't sent now.
    Changed,
}

impl Failure {
    /// In English, for the log.
    pub fn describe(&self) -> String {
        match self {
            Failure::Unreachable { why } => format!("couldn't connect: {why}"),
            Failure::Timeout => format!("no answer within {} seconds", TIMEOUT.as_secs()),
            Failure::Forbidden => "its address resolves only to addresses Pley doesn't send to".into(),
            Failure::Refused { status, message: Some(message) } => format!("HTTP {status}: {message}"),
            Failure::Refused { status, message: None } => format!("HTTP {status}"),
            Failure::Redirected { status } => format!("HTTP {status}: a redirect, which isn't followed"),
            Failure::Sealed => "its address can't be read with this server's secret.key".into(),
            Failure::Expired => "too late for what it tells".into(),
            Failure::Dropped => "too many deliveries waited".into(),
            Failure::Disabled => "the webhook was turned off".into(),
            Failure::Changed => "the webhook was changed and no longer takes it".into(),
        }
    }
}

/// How an attempt went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Delivered,
    /// It may go later: the receiver is down, busy or slow. `after`: how
    /// long it asked to be left alone (`Retry-After`).
    Retry {
        failure: Failure,
        after: Option<Duration>,
    },
    /// Sending it again won't help: the address is wrong, or refuses it.
    Failed(Failure),
}

#[derive(Debug, Clone)]
pub struct Attempt {
    pub outcome: Outcome,
    pub status: Option<u16>,
    pub ms: u64,
}

impl Attempt {
    pub fn failure(&self) -> Option<&Failure> {
        match &self.outcome {
            Outcome::Delivered => None,
            Outcome::Retry { failure, .. } | Outcome::Failed(failure) => Some(failure),
        }
    }
}

/// Where a delivery goes, opened for the attempt.
pub struct Target {
    /// Where it is posted: the address, or ntfy's root.
    pub url: Url,
    /// The address as saved, whose parts a quoted answer is cleared of.
    pub address: Url,
    pub headers: Vec<(HeaderName, HeaderValue)>,
    /// The signing secrets (`whsec_…`): the current one, and the one before
    /// a rotation while it still signs. None: the format isn't signed.
    pub secrets: Vec<String>,
}

/// What is sent.
pub struct Message<'a> {
    /// The `webhook-id`: the same at every attempt.
    pub id: &'a str,
    pub body: &'a [u8],
}

/// The client webhooks are sent with: no redirect followed, names resolved
/// to the addresses webhooks may go to ([`address::Resolver`]), no proxy of
/// the system's, and time limits.
pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(concat!("pley/", env!("CARGO_PKG_VERSION")))
        .timeout(TIMEOUT)
        .connect_timeout(CONNECT_TIMEOUT)
        // A proxy would resolve names itself, around the resolver's check.
        .no_proxy()
        // Nothing to decompress, so no compression bombs.
        .no_gzip()
        .redirect(reqwest::redirect::Policy::none())
        .dns_resolver(std::sync::Arc::new(address::Resolver))
        .pool_idle_timeout(Duration::from_secs(30))
        .build()
        .expect("http client")
}

/// The `webhook-signature` of `message` at `timestamp` with each of
/// `secrets`: `v1,` and the base64 HMAC-SHA256 of `{id}.{timestamp}.{body}`
/// under the secret's bytes, space-separated. A secret that isn't one is
/// left out.
pub fn signature(secrets: &[String], message: &Message<'_>, timestamp: i64) -> String {
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut signed = format!("{}.{timestamp}.", message.id).into_bytes();
    signed.extend_from_slice(message.body);
    secrets
        .iter()
        .filter_map(|secret| b64.decode(secret.strip_prefix(super::SECRET_PREFIX)?).ok())
        .map(|key| format!("v1,{}", b64.encode(hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, &key), &signed))))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Sends `message` to `target` once, as JSON.
pub async fn send(http: &reqwest::Client, target: &Target, message: &Message<'_>) -> Attempt {
    let started = Instant::now();
    let timestamp = crate::util::now();
    let mut request = http
        .post(target.url.clone())
        .header(CONTENT_TYPE, "application/json")
        .header("webhook-id", message.id)
        .header("webhook-timestamp", timestamp.to_string());
    if !target.secrets.is_empty() {
        request = request.header("webhook-signature", signature(&target.secrets, message, timestamp));
    }
    for (name, value) in &target.headers {
        request = request.header(name, value);
    }
    let sent = request.body(message.body.to_vec()).send().await;
    let ms = |started: Instant| started.elapsed().as_millis().min(u64::MAX as u128) as u64;
    let response = match sent {
        Ok(response) => response,
        Err(err) => {
            let failure = if err.is_timeout() {
                Failure::Timeout
            } else if address::is_forbidden_name(&err) {
                Failure::Forbidden
            } else {
                Failure::Unreachable { why: quote(&redact(&reason(&err.without_url()), target)) }
            };
            let outcome = match failure {
                Failure::Forbidden => Outcome::Failed(failure),
                failure => Outcome::Retry { failure, after: None },
            };
            return Attempt { outcome, status: None, ms: ms(started) };
        }
    };
    let status = response.status();
    let code = status.as_u16();
    if status.is_success() {
        // Its answer isn't read: dropped, its connection closes.
        return Attempt { outcome: Outcome::Delivered, status: Some(code), ms: ms(started) };
    }
    if status.is_redirection() {
        return Attempt {
            outcome: Outcome::Failed(Failure::Redirected { status: code }),
            status: Some(code),
            ms: ms(started),
        };
    }
    let retry_after = response
        .headers()
        .get(RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(|secs| Duration::from_secs(secs.min(RETRY_AFTER_MAX)));
    let text = crate::util::read_body(response, ERROR_MAX).await.unwrap_or_default();
    // Cleared of what the address and headers hold while whole, then cut.
    let message = message_of(&String::from_utf8_lossy(&text)).map(|m| quote(&redact(&m, target)));
    let failure = Failure::Refused { status: code, message };
    // Busy, slow or down for a moment: it may take it later. Anything else
    // it refused will be refused again.
    let outcome = if matches!(code, 408 | 425 | 429) || status.is_server_error() {
        Outcome::Retry { failure, after: retry_after.filter(|_| code == 429 || code == 503) }
    } else {
        Outcome::Failed(failure)
    };
    Attempt { outcome, status: Some(code), ms: ms(started) }
}

/// The message of an error's answer: a JSON object's `message`, `error`,
/// `description`, `detail` or `error_description` (Discord's, Telegram's,
/// ntfy's, Gotify's), or a short word of plain text (Slack's
/// `invalid_token`); `None` for anything else, whose text isn't quoted: a
/// page, or whatever answers at an address that isn't the service's. Whole:
/// [`redact`], then [`quote`].
fn message_of(text: &str) -> Option<String> {
    let text = text.trim();
    if let Ok(serde_json::Value::Object(object)) = serde_json::from_str::<serde_json::Value>(text) {
        let found = ["message", "description", "error_description", "errorDescription", "detail", "error"]
            .into_iter()
            .find_map(|field| object.get(field)?.as_str().map(str::trim).filter(|m| !m.is_empty()));
        return found.map(str::to_owned);
    }
    let word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ' ' | ':');
    (!text.is_empty() && text.len() <= 100 && text.chars().all(word)).then(|| text.to_owned())
}

/// `text` without the address's path, query and user's details, its host's
/// first label, nor the headers' values: an answer may quote what it was
/// sent, a certificate's error names the host, and the log and the
/// deliveries keep what is said here. Parts shorter than 4 characters (8 for the
/// path's, whose short ones are words such as `hooks`) stay: taking those
/// out would garble the text and keep nothing a guess wouldn't find.
fn redact(text: &str, target: &Target) -> String {
    let url = &target.address;
    let decoded =
        |text: &str| url::form_urlencoded::parse(format!("x={text}").as_bytes()).next().map(|(_, v)| v.into_owned());
    let mut secrets: Vec<String> = vec![url.as_str().to_owned()];
    let segments: Vec<&str> = url.path_segments().into_iter().flatten().collect();
    // ntfy's topic: the address's last segment, which the delivery leaves
    // out (it goes to the root), and the topic's key however short.
    let topic = segments.last().filter(|_| target.url != target.address).filter(|s| s.len() >= 4);
    for segment in segments.iter().filter(|s| s.len() >= 8).chain(topic) {
        secrets.push((*segment).to_owned());
        secrets.extend(decoded(segment));
        // Telegram's token follows `bot` in its address.
        secrets.extend(segment.strip_prefix("bot").filter(|token| token.len() >= 8).map(str::to_owned));
    }
    secrets.extend(url.query().filter(|q| q.len() >= 4).map(str::to_owned));
    secrets.extend(url.query_pairs().map(|(_, v)| v.into_owned()));
    // As written in the address, too.
    secrets
        .extend(url.query().into_iter().flat_map(|q| q.split('&')).filter_map(|p| Some(p.split_once('=')?.1.into())));
    let (user, password) = (url.username(), url.password().unwrap_or_default());
    if !(user.is_empty() && password.is_empty()) {
        // `+` is itself there, unlike in a query.
        let plain = |text: &str| decoded(&text.replace('+', "%2B")).unwrap_or_default();
        secrets.extend([user, password].map(str::to_owned));
        secrets.extend([user, password].map(plain));
        // And as the `Authorization` they are sent in.
        let basic = format!("{}:{}", plain(user), plain(password));
        secrets.push(base64::engine::general_purpose::STANDARD.encode(basic));
    }
    // Where some services put their key: the host as the log names it.
    let named = address::host_for_log(url);
    let host = url.host_str().filter(|host| *host != named).unwrap_or_default();
    secrets.push(host.to_owned());
    secrets.extend(host.split('.').next().filter(|label| label.len() >= 8).map(str::to_owned));
    for value in target.headers.iter().filter_map(|(_, v)| v.to_str().ok()) {
        secrets.push(value.to_owned());
        // A scheme and its credentials (`Bearer …`, `Basic …`, `Bot …`):
        // the credentials are quoted on their own too.
        if let Some((_, credentials)) = value.split_once(' ')
            && !credentials.contains(' ')
        {
            secrets.push(credentials.to_owned());
        }
    }
    secrets.retain(|s| s.len() >= 4);
    // The longest first, so a part of one isn't taken out before it.
    secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
    let mut text = text.to_owned();
    for secret in secrets {
        text = text.replace(&secret, if secret == host { &named } else { "…" });
    }
    text
}

/// What went wrong with a request, without the address: its innermost
/// cause, which says it best ("No such host is known"), where reqwest's own
/// words wrap it ("error sending request: client error (Connect): …").
/// Whole: [`redact`], then [`quote`].
fn reason(err: &reqwest::Error) -> String {
    let mut text = err.to_string();
    let mut source = std::error::Error::source(err);
    while let Some(cause) = source {
        text = cause.to_string();
        source = cause.source();
    }
    text
}

/// At most [`QUOTE`] characters of `text`, on one line and in the order it
/// was written: what an answer says goes in the log, where a line break or
/// a line separator would start a line of its own, and in the settings,
/// where a bidi control would turn it round. Each of those is a space.
fn quote(text: &str) -> String {
    let line: String = text
        .chars()
        .map(|c| if c.is_control() || c.is_whitespace() || crate::oauth::clients::is_format(c) { ' ' } else { c })
        .collect();
    match line.char_indices().nth(QUOTE) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(url: &str) -> Target {
        Target { url: url.parse().unwrap(), address: url.parse().unwrap(), headers: Vec::new(), secrets: Vec::new() }
    }

    #[test]
    fn signatures_are_standard_webhooks_ones() {
        // The example of the specification's reference libraries.
        let secrets = vec!["whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw".to_owned()];
        let body = br#"{"test": 2432232314}"#;
        let message = Message { id: "msg_p5jXN8AQM9LWM0D4loKWxJek", body };
        assert_eq!(signature(&secrets, &message, 1614265330), "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=");
        // Two while the one before a rotation still signs; one that isn't a
        // secret signs nothing.
        let both = vec![secrets[0].clone(), "whsec_AAAA".to_owned(), "not a secret".to_owned()];
        let signed = signature(&both, &message, 1614265330);
        assert_eq!(signed.split(' ').count(), 2);
        assert!(signed.starts_with("v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE= v1,"));
    }

    #[test]
    fn errors_quote_services_messages_only() {
        assert_eq!(message_of(r#"{"message": "Unknown Webhook", "code": 10015}"#).as_deref(), Some("Unknown Webhook"));
        assert_eq!(
            message_of(r#"{"ok":false,"error_code":400,"description":"Bad Request: chat not found"}"#).as_deref(),
            Some("Bad Request: chat not found")
        );
        assert_eq!(message_of(r#"{"code":40301,"http":403,"error":"forbidden"}"#).as_deref(), Some("forbidden"));
        assert_eq!(message_of("invalid_token").as_deref(), Some("invalid_token"));
        assert_eq!(message_of("no_service\n").as_deref(), Some("no_service"));
        assert_eq!(message_of("<html><body>Bad gateway</body></html>"), None);
        assert_eq!(message_of("line one\nline two"), None);
        assert_eq!(message_of(""), None);
        assert_eq!(message_of(r#"{"title": "oops"}"#), None);
        let long = format!(r#"{{"message": "{}"}}"#, "é".repeat(QUOTE + 5));
        assert_eq!(quote(&message_of(&long).unwrap()).chars().count(), QUOTE + 1);
        // A line break or a line separator can't forge a line of the log,
        // nor a bidi control turn the text round.
        for (sent, kept) in [
            (
                r#""nope\n2026-12-10T00:00:00Z  INFO admin added webhook""#,
                "nope 2026-12-10T00:00:00Z  INFO admin added webhook",
            ),
            (r#""nope\u20282026-12-10T00:00:00Z INFO admin""#, "nope 2026-12-10T00:00:00Z INFO admin"),
            (r#""\u202Ekoohbew\u2029done""#, " koohbew done"),
        ] {
            let message = message_of(&format!(r#"{{"message": {sent}}}"#)).unwrap();
            assert_eq!(quote(&message), kept);
        }
    }

    #[test]
    fn quotes_leave_the_address_and_headers_out() {
        let mut to = target("https://hooks.example.com/services/T0001/B0002/abcdefghijkl?token=s3cr3t-value");
        to.headers.push((HeaderName::from_static("authorization"), HeaderValue::from_static("Bearer tk_abcdef")));
        let quoted = redact(
            "no route for POST /services/T0001/B0002/abcdefghijkl?token=s3cr3t-value with Bearer tk_abcdef",
            &to,
        );
        assert!(
            !quoted.contains("abcdefghijkl") && !quoted.contains("s3cr3t") && !quoted.contains("tk_abcdef"),
            "{quoted}"
        );
        // ntfy's topic is the address's, though the delivery goes to the root;
        // Telegram's token, quoted without its `bot`.
        let mut ntfy = target("https://ntfy.sh/");
        ntfy.address = "https://ntfy.sh/my%20private-topic".parse().unwrap();
        assert_eq!(redact("topic my private-topic is reserved", &ntfy), "topic … is reserved");
        let telegram = target("https://api.telegram.org/bot123456:AAH-token-value/sendMessage?chat_id=5");
        assert!(!redact("Unauthorized: 123456:AAH-token-value", &telegram).contains("AAH"), "the token");
        // A token quoted without its scheme, and ntfy's topic however short.
        assert_eq!(redact("invalid token tk_abcdef", &to), "invalid token …");
        let mut alerts = target("https://ntfy.sh/");
        alerts.address = "https://ntfy.sh/alerts".parse().unwrap();
        assert_eq!(redact("topic alerts is reserved", &alerts), "topic … is reserved");
        // Short words of an address aren't taken out of what is said.
        let hooks = target("https://example.com/hooks/abcdefghijkl");
        assert_eq!(redact("no such hooks: abcdefghijkl", &hooks), "no such hooks: …");
    }

    #[test]
    fn quotes_leave_out_a_key_in_the_host_and_who_signs_in() {
        let to = target("https://eo1abc234.m.pipedream.net/");
        assert_eq!(
            redact("certificate not valid for name \"eo1abc234.m.pipedream.net\"", &to),
            "certificate not valid for name \"….m.pipedream.net\""
        );
        assert_eq!(redact("no endpoint eo1abc234", &to), "no endpoint …");
        let to = target("https://ana:p%40ss+w0rd@hooks.example.com/in?key=a%2Fb%2Fc");
        for said in ["p%40ss+w0rd", "p@ss+w0rd", "Basic YW5hOnBAc3MrdzByZA==", "a%2Fb%2Fc", "a/b/c"] {
            let quoted = redact(&format!("refused: {said}"), &to);
            assert!(quoted.ends_with('…') && !quoted.contains(said.trim_start_matches("Basic ")), "{said}: {quoted}");
        }
        // A name of two labels is the service's own.
        assert_eq!(redact("discord.com is busy", &target("https://discord.com/api")), "discord.com is busy");
    }

    #[test]
    fn a_key_across_the_cut_is_taken_out_whole() {
        let to = target("https://hooks.example.com/services/T1/B2/abcdefghijklmnopqrstuvwx");
        let said = format!(
            "{} https://hooks.example.com/services/T1/B2/abcdefghijklmnopqrstuvwx is not valid",
            "x".repeat(QUOTE - 50)
        );
        let quoted = quote(&redact(&said, &to));
        assert!(!quoted.contains("abcdefghij"), "{quoted}");
    }

    async fn answering(head: &'static str) -> (String, tokio::task::JoinHandle<Vec<u8>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let got = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = vec![0; 64 * 1024];
            let n = socket.read(&mut request).await.unwrap();
            socket.write_all(head.as_bytes()).await.unwrap();
            request.truncate(n);
            request
        });
        (format!("http://{addr}/hook"), got)
    }

    #[tokio::test]
    async fn a_delivery_is_signed_and_its_answer_judged() {
        let (url, got) = answering("HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n").await;
        let mut to = target(&url);
        to.secrets = vec!["whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw".to_owned()];
        to.headers.push((HeaderName::from_static("x-extra"), HeaderValue::from_static("yes")));
        let attempt = send(&client(), &to, &Message { id: "msg_1", body: b"{}" }).await;
        assert_eq!((attempt.outcome, attempt.status), (Outcome::Delivered, Some(204)));
        let request = String::from_utf8(got.await.unwrap()).unwrap().to_ascii_lowercase();
        for header in ["webhook-id: msg_1", "webhook-timestamp: ", "webhook-signature: v1,", "x-extra: yes"] {
            assert!(request.contains(header), "{header}: {request}");
        }
        assert!(request.contains("content-type: application/json") && request.ends_with("{}"), "{request}");

        let (url, _) =
            answering("HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/\r\nContent-Length: 0\r\n\r\n").await;
        let attempt = send(&client(), &target(&url), &Message { id: "msg_2", body: b"{}" }).await;
        assert_eq!(attempt.outcome, Outcome::Failed(Failure::Redirected { status: 302 }), "never followed");

        let (url, _) = answering(
            "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: 45\r\n\r\n{\"message\": \"Unknown Webhook\", \"code\": 10015}",
        )
        .await;
        let attempt = send(&client(), &target(&url), &Message { id: "msg_3", body: b"{}" }).await;
        let refused = Failure::Refused { status: 404, message: Some("Unknown Webhook".into()) };
        assert_eq!(attempt.outcome, Outcome::Failed(refused));

        let (url, _) = answering("HTTP/1.1 429 Too Many Requests\r\nRetry-After: 7\r\nContent-Length: 0\r\n\r\n").await;
        let attempt = send(&client(), &target(&url), &Message { id: "msg_4", body: b"{}" }).await;
        let busy = Failure::Refused { status: 429, message: None };
        assert_eq!(attempt.outcome, Outcome::Retry { failure: busy, after: Some(Duration::from_secs(7)) });

        let (url, _) = answering("HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n").await;
        let attempt = send(&client(), &target(&url), &Message { id: "msg_5", body: b"{}" }).await;
        assert!(matches!(attempt.outcome, Outcome::Retry { after: None, .. }));
    }

    #[tokio::test]
    async fn an_address_nobody_listens_at_is_tried_again() {
        let port = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
        let attempt =
            send(&client(), &target(&format!("http://127.0.0.1:{port}/x")), &Message { id: "m", body: b"{}" }).await;
        assert!(matches!(attempt.outcome, Outcome::Retry { failure: Failure::Unreachable { .. }, .. }), "{attempt:?}");
    }
}
