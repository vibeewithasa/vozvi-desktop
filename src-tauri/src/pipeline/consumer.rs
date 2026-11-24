//! Consumer side of the audio queue.
//!
//! `ChunkConsumer` is the seam for the future STT stage: it receives each normalized chunk
//! with its metadata (session, sequence number, sample rate, timing, discontinuity and loss
//! markers). F1-03 only ships `DiscardConsumer`, a diagnostic consumer that checks ordering,
//! counts what it sees and throws the audio away. It never logs, stores or forwards samples.

use super::queue::{AudioChunk, ChunkQueue};
use serde::Serialize;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Cooperative cancellation flag handed to a consumer on every call.
///
/// The runner sets it when the capture is paused or stopped. A consumer must return from
/// `consume` promptly (well under a second) and should poll this flag inside any long
/// operation. Threads are never killed: a consumer that ignores the flag keeps its thread
/// alive, and shutdown is then reported as incomplete instead of as released.
#[derive(Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    // Part of the consumer contract; the diagnostic consumer never blocks, so only a future
    // STT consumer (and the tests) poll it.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

pub trait ChunkConsumer: Send + 'static {
    /// Takes ownership of one chunk. Called in sequence order on the consumer thread. Must
    /// return promptly; see [`CancelToken`] for the cancellation contract.
    fn consume(&mut self, chunk: AudioChunk, cancel: &CancelToken);
}

impl ChunkConsumer for Box<dyn ChunkConsumer> {
    fn consume(&mut self, chunk: AudioChunk, cancel: &CancelToken) {
        (**self).consume(chunk, cancel);
    }
}

/// What the consumer observed. No audio.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ConsumerStats {
    pub chunks: u64,
    pub samples: u64,
    /// Chunks announced as following dropped audio.
    pub loss_markers: u64,
    /// Chunks announced as following a source discontinuity.
    pub discontinuity_markers: u64,
    /// Chunks whose sequence number did not increase (must stay 0).
    pub order_violations: u64,
}

#[derive(Default)]
struct SharedStats {
    chunks: AtomicU64,
    samples: AtomicU64,
    loss_markers: AtomicU64,
    discontinuity_markers: AtomicU64,
    order_violations: AtomicU64,
}

/// Diagnostic consumer: verifies order and counts, then drops the audio.
pub struct DiscardConsumer {
    stats: Arc<SharedStats>,
    last_seq: Option<u64>,
}

/// Read side of a `DiscardConsumer`'s statistics.
#[derive(Clone)]
pub struct DiscardStats(Arc<SharedStats>);

impl DiscardConsumer {
    pub fn new() -> (Self, DiscardStats) {
        let stats = Arc::new(SharedStats::default());
        (
            DiscardConsumer {
                stats: Arc::clone(&stats),
                last_seq: None,
            },
            DiscardStats(stats),
        )
    }
}

impl DiscardStats {
    pub fn snapshot(&self) -> ConsumerStats {
        let s = &self.0;
        ConsumerStats {
            chunks: s.chunks.load(Ordering::Relaxed),
            samples: s.samples.load(Ordering::Relaxed),
            loss_markers: s.loss_markers.load(Ordering::Relaxed),
            discontinuity_markers: s.discontinuity_markers.load(Ordering::Relaxed),
            order_violations: s.order_violations.load(Ordering::Relaxed),
        }
    }
}

impl ChunkConsumer for DiscardConsumer {
    fn consume(&mut self, chunk: AudioChunk, _cancel: &CancelToken) {
        let s = &self.stats;
        if self.last_seq.is_some_and(|last| chunk.seq <= last) {
            s.order_violations.fetch_add(1, Ordering::Relaxed);
        }
        self.last_seq = Some(chunk.seq);
        s.chunks.fetch_add(1, Ordering::Relaxed);
        s.samples
            .fetch_add(chunk.frames() as u64, Ordering::Relaxed);
        if chunk.loss_before {
            s.loss_markers.fetch_add(1, Ordering::Relaxed);
        }
        if chunk.discontinuity {
            s.discontinuity_markers.fetch_add(1, Ordering::Relaxed);
        }
        // `chunk` (and its samples) is dropped here.
    }
}

/// How often an idle consumer thread looks at the queue and at the stop flag.
const IDLE_POLL: Duration = Duration::from_millis(5);

/// Runs a consumer on its own thread until stopped. Stopping discards what is still queued.
///
/// Shutdown contract: `request_stop` raises the stop flag and the [`CancelToken`];
/// `stop_within` then waits a bounded time and reports honestly whether the thread ended.
/// A thread that has not ended is never detached or terminated: the runner keeps its
/// `JoinHandle`, the caller keeps calling `stop_within` and reports the cleanup as pending.
pub struct ConsumerRunner {
    stop: Arc<AtomicBool>,
    cancel: CancelToken,
    join: Option<JoinHandle<()>>,
    queue: Arc<ChunkQueue>,
}

impl ConsumerRunner {
    pub fn spawn(
        queue: Arc<ChunkQueue>,
        mut consumer: impl ChunkConsumer,
    ) -> std::io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = CancelToken::default();
        let (q, s, c) = (Arc::clone(&queue), Arc::clone(&stop), cancel.clone());
        let join = std::thread::Builder::new()
            .name("vozvi-audio-consumer".into())
            .spawn(move || {
                while !s.load(Ordering::SeqCst) {
                    match q.pop() {
                        Some(chunk) => consumer.consume(chunk, &c),
                        None => std::thread::sleep(IDLE_POLL),
                    }
                }
            })?;
        Ok(ConsumerRunner {
            stop,
            cancel,
            join: Some(join),
            queue,
        })
    }

    /// Asks the thread to finish: no new chunk is taken and the consumer is told to cancel.
    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.cancel.cancel();
    }

    /// Requests a stop and waits up to `timeout`. Returns `true` once the thread has ended
    /// (it is then joined and the queue emptied), `false` if the consumer is still running.
    /// May be called again after a `false`.
    pub fn stop_within(&mut self, timeout: Duration) -> bool {
        self.request_stop();
        let deadline = Instant::now() + timeout;
        while self.join.as_ref().is_some_and(|j| !j.is_finished()) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        if self.join.as_ref().is_some_and(|j| !j.is_finished()) {
            return false;
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
        self.queue.clear();
        true
    }

    /// Releases any audio still queued without waiting for the thread.
    #[cfg(test)]
    pub fn stop(&mut self) {
        while !self.stop_within(Duration::from_secs(5)) {}
    }
}

impl Drop for ConsumerRunner {
    /// Last resort after `stop_within` has already succeeded; otherwise it blocks until the
    /// consumer returns, because a running thread must not be detached.
    fn drop(&mut self) {
        while !self.stop_within(Duration::from_millis(50)) {}
    }
}

#[cfg(test)]
mod tests {
    use super::super::queue::tests::chunk;
    use super::*;

    fn wait_until(mut cond: impl FnMut() -> bool) -> bool {
        for _ in 0..500 {
            if cond() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        false
    }

    #[test]
    fn discard_consumer_counts_checks_order_and_keeps_no_audio() {
        let (mut c, stats) = DiscardConsumer::new();
        c.consume(chunk(0), &CancelToken::default());
        let mut gap = chunk(2);
        gap.loss_before = true;
        c.consume(gap, &CancelToken::default());
        let mut disc = chunk(3);
        disc.discontinuity = true;
        c.consume(disc, &CancelToken::default());
        c.consume(chunk(3), &CancelToken::default()); // repeated sequence number
        let s = stats.snapshot();
        assert_eq!(s.chunks, 4);
        assert_eq!(s.samples, 4 * 320);
        assert_eq!(
            (s.loss_markers, s.discontinuity_markers, s.order_violations),
            (1, 1, 1)
        );
    }

    #[test]
    fn runner_drains_in_order_and_stops_promptly() {
        let q = Arc::new(ChunkQueue::new(150));
        let (consumer, stats) = DiscardConsumer::new();
        let mut runner = ConsumerRunner::spawn(Arc::clone(&q), consumer).unwrap();
        for s in 0..100 {
            q.push(chunk(s));
        }
        assert!(wait_until(|| stats.snapshot().chunks == 100));
        let began = Instant::now();
        runner.stop();
        assert!(began.elapsed() < Duration::from_millis(500));
        assert_eq!(stats.snapshot().order_violations, 0);
    }

    #[test]
    fn stopping_releases_audio_that_was_never_consumed() {
        struct Stalled;
        impl ChunkConsumer for Stalled {
            fn consume(&mut self, _chunk: AudioChunk, _cancel: &CancelToken) {
                std::thread::sleep(Duration::from_millis(30));
            }
        }
        let q = Arc::new(ChunkQueue::new(150));
        let mut runner = ConsumerRunner::spawn(Arc::clone(&q), Stalled).unwrap();
        for s in 0..100 {
            q.push(chunk(s));
        }
        runner.stop();
        assert_eq!(q.stats().depth, 0, "queued audio is released on stop");
    }

    #[test]
    fn a_cooperative_consumer_sees_the_cancel_token_and_stops_within_the_timeout() {
        struct Cooperative(Arc<AtomicBool>);
        impl ChunkConsumer for Cooperative {
            fn consume(&mut self, _chunk: AudioChunk, cancel: &CancelToken) {
                // A long operation that polls the token, as the contract asks.
                while !cancel.is_cancelled() {
                    std::thread::sleep(Duration::from_millis(2));
                }
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let saw_cancel = Arc::new(AtomicBool::new(false));
        let q = Arc::new(ChunkQueue::new(10));
        let mut runner =
            ConsumerRunner::spawn(Arc::clone(&q), Cooperative(Arc::clone(&saw_cancel))).unwrap();
        q.push(chunk(0));
        q.push(chunk(1));
        assert!(wait_until(|| q.stats().popped == 1), "consumer is busy");
        assert!(runner.stop_within(Duration::from_secs(2)));
        assert!(saw_cancel.load(Ordering::SeqCst));
        assert_eq!(
            q.stats().depth,
            0,
            "queued audio is discarded, not processed"
        );
    }

    #[test]
    fn a_consumer_that_ignores_cancellation_is_reported_as_still_running_not_released() {
        struct Stuck(Arc<AtomicBool>);
        impl ChunkConsumer for Stuck {
            fn consume(&mut self, _chunk: AudioChunk, _cancel: &CancelToken) {
                while !self.0.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        }
        let release = Arc::new(AtomicBool::new(false));
        let q = Arc::new(ChunkQueue::new(10));
        let mut runner =
            ConsumerRunner::spawn(Arc::clone(&q), Stuck(Arc::clone(&release))).unwrap();
        q.push(chunk(0));
        q.push(chunk(1));
        assert!(wait_until(|| q.stats().popped == 1));
        assert!(
            !runner.stop_within(Duration::from_millis(60)),
            "a blocked consumer must not be reported as stopped"
        );
        // Still owned: asking again keeps reporting the truth, nothing was detached.
        assert!(!runner.stop_within(Duration::from_millis(20)));
        assert_eq!(
            q.stats().depth,
            1,
            "audio is cleared only after the thread ended"
        );
        release.store(true, Ordering::SeqCst);
        assert!(runner.stop_within(Duration::from_secs(2)));
        assert_eq!(q.stats().depth, 0);
    }

    #[test]
    fn dropping_the_runner_joins_the_thread_and_empties_the_queue() {
        let q = Arc::new(ChunkQueue::new(10));
        {
            let (consumer, _stats) = DiscardConsumer::new();
            let _runner = ConsumerRunner::spawn(Arc::clone(&q), consumer).unwrap();
            q.push(chunk(0));
        }
        assert_eq!(q.stats().depth, 0);
    }

    #[test]
    fn a_new_session_gets_a_fresh_queue_and_consumer() {
        let first = Arc::new(ChunkQueue::new(10));
        let (c1, s1) = DiscardConsumer::new();
        let mut r1 = ConsumerRunner::spawn(Arc::clone(&first), c1).unwrap();
        first.push(chunk(0));
        assert!(wait_until(|| s1.snapshot().chunks == 1));
        r1.stop();
        let second = Arc::new(ChunkQueue::new(10));
        let (c2, s2) = DiscardConsumer::new();
        let mut r2 = ConsumerRunner::spawn(Arc::clone(&second), c2).unwrap();
        second.push(chunk(0)); // sequence restarts at 0 without being flagged as a violation
        assert!(wait_until(|| s2.snapshot().chunks == 1));
        r2.stop();
        assert_eq!(s2.snapshot().order_violations, 0);
        assert_eq!(s1.snapshot().chunks, 1);
    }
}
