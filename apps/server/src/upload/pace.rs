//! Sending no faster than a rate. A player fills its buffer as fast as it is
//! sent to, so a stream that takes 4 Mbps on average still fills the whole
//! upload in bursts, and everyone else's stream waits meanwhile.
//!
//! A [`Bucket`] is paid for what was sent, after it was: whoever sends next
//! waits until that is made up for. Everything that shares one shares its
//! rate, however many connections it comes over.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::{Body, Bytes};
use hyper::body::{Body as HttpBody, Frame, SizeHint};
use parking_lot::Mutex;
use tokio::time::{Instant, Sleep};

/// What may be sent at once after a pause. Short, so that a player
/// measuring how fast its segments come finds about its rate.
const BURST: Duration = Duration::from_millis(250);
/// The longest wait what was sent already can cause: a download held up by
/// streams goes on soon after they end.
const LONGEST_DEBT: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub struct Bucket(Mutex<Level>);

#[derive(Debug)]
struct Level {
    /// kbps; `None`: as fast as it goes.
    rate: Option<u32>,
    /// When what was sent so far is made up for.
    clear_at: Instant,
    /// Bytes sent for free first, so that a stream starts at once.
    head_start: u64,
}

impl Bucket {
    pub fn new(rate: Option<u32>, head_start: u64) -> Self {
        Self(Mutex::new(Level { rate, clear_at: Instant::now(), head_start }))
    }

    pub fn set(&self, rate: Option<u32>) {
        self.0.lock().rate = rate;
    }

    /// When more may be sent, if not now.
    fn wait_until(&self, now: Instant) -> Option<Instant> {
        let level = self.0.lock();
        level.rate.and(Some(level.clear_at)).filter(|at| *at > now)
    }

    fn sent(&self, bytes: u64, now: Instant) {
        let mut level = self.0.lock();
        let free = bytes.min(level.head_start);
        level.head_start -= free;
        let Some(rate) = level.rate.filter(|kbps| *kbps > 0) else { return };
        let from = level.clear_at.max(now.checked_sub(BURST).unwrap_or(now));
        let takes = Duration::from_secs_f64((bytes - free) as f64 * 8.0 / (f64::from(rate) * 1000.0));
        level.clear_at = (from + takes).min(now + LONGEST_DEBT);
    }
}

/// A body sent at its buckets' pace.
pub struct Paced {
    inner: Body,
    /// Waits for each of these, and counts in them.
    waits: Vec<Arc<Bucket>>,
    /// Only counts in these: what waits for them gets what this leaves.
    counts: Vec<Arc<Bucket>>,
    /// Bytes sent, added up.
    totals: Vec<Arc<AtomicU64>>,
    sleep: Option<Pin<Box<Sleep>>>,
}

impl Paced {
    pub fn new(inner: Body, waits: Vec<Arc<Bucket>>, counts: Vec<Arc<Bucket>>, totals: Vec<Arc<AtomicU64>>) -> Self {
        Self { inner, waits, counts, totals, sleep: None }
    }
}

impl HttpBody for Paced {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        loop {
            let now = Instant::now();
            let Some(at) = self.waits.iter().filter_map(|bucket| bucket.wait_until(now)).max() else {
                self.sleep = None;
                break;
            };
            let sleep = match &mut self.sleep {
                Some(sleep) => {
                    if sleep.deadline() != at {
                        sleep.as_mut().reset(at);
                    }
                    sleep
                }
                none => none.insert(Box::pin(tokio::time::sleep_until(at))),
            };
            if sleep.as_mut().poll(cx).is_pending() {
                return Poll::Pending;
            }
            self.sleep = None;
        }
        let polled = Pin::new(&mut self.inner).poll_frame(cx);
        if let Poll::Ready(Some(Ok(frame))) = &polled
            && let Some(data) = frame.data_ref()
        {
            let (bytes, now) = (data.len() as u64, Instant::now());
            for bucket in self.waits.iter().chain(&self.counts) {
                bucket.sent(bytes, now);
            }
            for total in &self.totals {
                total.fetch_add(bytes, Ordering::Relaxed);
            }
        }
        polled
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A body of `chunks` pieces of 10 kB.
    fn body(chunks: usize) -> Body {
        let pieces = (0..chunks).map(|_| Ok::<_, std::io::Error>(Bytes::from(vec![0u8; 10_000])));
        Body::from_stream(futures::stream::iter(pieces))
    }

    async fn seconds(paced: Paced) -> f64 {
        let began = Instant::now();
        axum::body::to_bytes(Body::new(paced), usize::MAX).await.unwrap();
        began.elapsed().as_secs_f64()
    }

    fn bucket(kbps: u32) -> Arc<Bucket> {
        Arc::new(Bucket::new(Some(kbps), 0))
    }

    #[tokio::test(start_paused = true)]
    async fn a_body_takes_the_time_its_rate_says() {
        // 1 MB at 8 Mbps is a second, less the burst and the last piece.
        let sent = Arc::new(AtomicU64::new(0));
        let took = seconds(Paced::new(body(100), vec![bucket(8_000)], vec![], vec![sent.clone()])).await;
        assert!((0.7..=1.0).contains(&took), "{took}");
        assert_eq!(sent.load(Ordering::Relaxed), 1_000_000);
        // Without a rate, at once.
        let free = Arc::new(Bucket::new(None, 0));
        assert_eq!(seconds(Paced::new(body(100), vec![free], vec![], vec![])).await, 0.0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_stream_starts_at_once() {
        let bucket = Arc::new(Bucket::new(Some(8_000), 1_000_000));
        assert_eq!(seconds(Paced::new(body(100), vec![bucket.clone()], vec![], vec![])).await, 0.0);
        assert!(seconds(Paced::new(body(100), vec![bucket], vec![], vec![])).await > 0.7, "once only");
    }

    #[tokio::test(start_paused = true)]
    async fn connections_share_a_rate() {
        let bucket = bucket(8_000);
        let one = || Paced::new(body(100), vec![bucket.clone()], vec![], vec![]);
        let (a, b) = tokio::join!(seconds(one()), seconds(one()));
        assert!((1.6..=2.0).contains(&a.max(b)), "{a} {b}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_download_gets_what_streams_leave() {
        let total = bucket(10_000);
        // A stream of 8 of the 10 Mbps for 10 s, next to 1 MB to download.
        let stream = Paced::new(body(1_000), vec![bucket(8_000)], vec![total.clone()], vec![]);
        let download = Paced::new(body(100), vec![total], vec![], vec![]);
        let (stream, download) = tokio::join!(seconds(stream), seconds(download));
        assert!((9.5..=10.1).contains(&stream), "the stream is not held up: {stream}");
        assert!((3.0..=5.0).contains(&download), "{download}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_rate_counts_at_once() {
        let bucket = bucket(8);
        let paced = Paced::new(body(100), vec![bucket.clone()], vec![], vec![]);
        let (took, ()) = tokio::join!(seconds(paced), async {
            tokio::time::sleep(Duration::from_secs(5)).await;
            bucket.set(None);
        });
        assert!(took < 5.0 + LONGEST_DEBT.as_secs_f64(), "{took}");
    }
}
