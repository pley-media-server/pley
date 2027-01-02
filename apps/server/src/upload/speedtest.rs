//! Measuring the server's upload: random bytes sent to Cloudflare's speed
//! test over several connections for a few seconds, when an administrator
//! asks for it and never otherwise.

use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::Bytes;
use hyper::body::{Body as HttpBody, Frame, SizeHint};
use tokio::time::Instant;

/// Where the bytes go unless the configuration says otherwise.
pub const URL: &str = "https://speed.cloudflare.com/__up";

/// One connection rarely fills a line: each is held back by its own losses.
const CONNECTIONS: usize = 4;
/// When the last bodies are started, from the beginning.
pub const LENGTH: Duration = Duration::from_secs(10);
/// The part of it left out at first, while the connections pick up speed.
const WARM_UP: f64 = 0.2;
/// How long the whole test may take.
const TIMEOUT: Duration = Duration::from_secs(30);
/// A body's size: the first's, then what takes about a second to send.
const FIRST_BODY: u64 = 64 * 1024;
const LARGEST_BODY: u64 = 32 * 1024 * 1024;
const PIECE: usize = 64 * 1024;

/// A body sent: when it began, when its answer came, and its bytes.
#[derive(Debug, Clone, Copy)]
struct Sent {
    from: Duration,
    to: Duration,
    bytes: u64,
}

/// The server's upload in kbps, measured by sending to `url` for `length`
/// ([`LENGTH`]; less in tests). What the server sends people meanwhile
/// (`busy`, a running count of bytes) used the line too, and counts.
pub async fn measure(url: &str, length: Duration, busy: &AtomicU64) -> Result<u32, String> {
    let http = reqwest::Client::builder()
        .user_agent("Pley")
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(|err| err.to_string())?;
    let mut noise = vec![0u8; PIECE];
    getrandom::fill(&mut noise).map_err(|err| err.to_string())?;
    let noise = Bytes::from(noise);
    let warm_up = length.mul_f64(WARM_UP);
    let began = Instant::now();
    let sending =
        futures::future::try_join_all((0..CONNECTIONS).map(|_| send(&http, url, noise.clone(), began, length)));
    let others = async {
        tokio::time::sleep_until(began + warm_up).await;
        let before = busy.load(Ordering::Relaxed);
        tokio::time::sleep_until(began + length).await;
        busy.load(Ordering::Relaxed).saturating_sub(before)
    };
    let (sent, others) = tokio::time::timeout(TIMEOUT, async {
        // An error ends the test, rather than after the whole length of it.
        let others = std::pin::pin!(others);
        let sending = std::pin::pin!(sending);
        match futures::future::select(sending, others).await {
            futures::future::Either::Left((sent, others)) => Ok::<_, String>((sent?, others.await)),
            futures::future::Either::Right((others, sending)) => Ok((sending.await?, others)),
        }
    })
    .await
    .map_err(|_| "the speed test took too long".to_owned())??;
    let sent: Vec<Sent> = sent.into_iter().flatten().collect();
    let kbps = rate(&sent, warm_up, length) + others as f64 * 8.0 / 1000.0 / (length - warm_up).as_secs_f64();
    if kbps < 1.0 {
        return Err("the speed test sent nothing".to_owned());
    }
    Ok(kbps.min(f64::from(super::share::NO_LIMIT)) as u32)
}

/// One connection: a body after the other until `length` is over.
async fn send(
    http: &reqwest::Client,
    url: &str,
    noise: Bytes,
    began: Instant,
    length: Duration,
) -> Result<Vec<Sent>, String> {
    let mut sent = Vec::new();
    let mut size = FIRST_BODY;
    while began.elapsed() < length {
        let from = began.elapsed();
        let body = reqwest::Body::wrap(Noise { piece: noise.clone(), left: size });
        // Without the address: an administrator reads this.
        let answer = http.post(url).body(body).send().await.map_err(|err| err.without_url().to_string())?;
        if !answer.status().is_success() {
            return Err(format!("the speed test answered {}", answer.status()));
        }
        // Read, so that the connection is used again.
        let _ = crate::util::read_body(answer, 64 * 1024).await;
        let to = began.elapsed();
        sent.push(Sent { from, to, bytes: size });
        let took = (to - from).as_secs_f64().max(0.001);
        size = ((size as f64 / took) as u64).clamp(FIRST_BODY, LARGEST_BODY);
    }
    Ok(sent)
}

/// The kbps of `sent` between `from` and `to`. A body counts for the part
/// of its time in between: only its answer says it all arrived, so what the
/// system had merely buffered never counts.
fn rate(sent: &[Sent], from: Duration, to: Duration) -> f64 {
    let bytes: f64 = sent
        .iter()
        .map(|body| {
            let within = body.to.min(to).saturating_sub(body.from.max(from));
            body.bytes as f64 * within.as_secs_f64() / (body.to - body.from).as_secs_f64().max(0.001)
        })
        .sum();
    bytes * 8.0 / 1000.0 / (to - from).as_secs_f64()
}

/// A body of `left` random bytes, its size known ahead.
struct Noise {
    piece: Bytes,
    left: u64,
}

impl HttpBody for Noise {
    type Data = Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        if self.left == 0 {
            return Poll::Ready(None);
        }
        let take = self.left.min(self.piece.len() as u64);
        self.left -= take;
        Poll::Ready(Some(Ok(Frame::data(self.piece.slice(..take as usize)))))
    }

    fn is_end_stream(&self) -> bool {
        self.left == 0
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.left)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_upload_is_measured_by_what_arrives() {
        use axum::http::StatusCode;
        use axum::routing::post;
        // One that takes each body in a tenth of a second, and one that
        // refuses them.
        let takes = |body: Bytes| async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            body.len().to_string()
        };
        let sink = axum::Router::new()
            .route("/up", post(takes).layer(axum::extract::DefaultBodyLimit::disable()))
            .route("/no", post(|_: Bytes| async { StatusCode::TOO_MANY_REQUESTS }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, sink).await.unwrap() });
        let busy = AtomicU64::new(0);
        let length = Duration::from_secs(1);
        let kbps = measure(&format!("http://{address}/up"), length, &busy).await.unwrap();
        assert!(kbps > 1_000, "{kbps}");
        let refused = measure(&format!("http://{address}/no"), length, &busy).await.unwrap_err();
        assert!(refused.contains("429"), "{refused}");
    }

    #[test]
    fn the_rate_leaves_out_the_warm_up_and_what_came_after() {
        let at = Duration::from_secs_f64;
        let body = |from, to, bytes| Sent { from: at(from), to: at(to), bytes };
        // 1 MB a second is 8 Mbps.
        let sent = [body(0.0, 2.0, 1), body(2.0, 3.0, 1_000_000), body(3.0, 4.0, 1_000_000)];
        assert_eq!(rate(&sent, at(2.0), at(4.0)).round(), 8_000.0);
        // One begun before and one that ended after count for their part.
        let sent = [body(1.0, 3.0, 2_000_000), body(3.0, 5.0, 2_000_000)];
        assert_eq!(rate(&sent, at(2.0), at(4.0)).round(), 8_000.0);
        // Connections add up.
        let sent = [body(0.0, 4.0, 4_000_000), body(0.0, 4.0, 4_000_000)];
        assert_eq!(rate(&sent, at(2.0), at(4.0)).round(), 16_000.0);
        assert_eq!(rate(&[], at(2.0), at(4.0)), 0.0);
    }
}
