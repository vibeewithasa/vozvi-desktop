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
use std::time::Duration;

pub trait ChunkConsumer: Send + 'static {
    /// Takes ownership of one chunk. Called in sequence order on the consumer thread.
    fn consume(&mut self, chunk: AudioChunk);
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
    fn consume(&mut self, chunk: AudioChunk) {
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
pub struct ConsumerRunner {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
    queue: Arc<ChunkQueue>,
}

impl ConsumerRunner {
    pub fn spawn(
        queue: Arc<ChunkQueue>,
        mut consumer: impl ChunkConsumer,
    ) -> std::io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let (q, s) = (Arc::clone(&queue), Arc::clone(&stop));
        let join = std::thread::Builder::new()
            .name("vozvi-audio-consumer".into())
            .spawn(move || {
                while !s.load(Ordering::SeqCst) {
                    match q.pop() {
                        Some(chunk) => consumer.consume(chunk),
                        None => std::thread::sleep(IDLE_POLL),
                    }
                }
            })?;
        Ok(ConsumerRunner {
            stop,
            join: Some(join),
            queue,
        })
    }

    /// Stops the thread (within one poll interval plus the current `consume` call), joins it
    /// and releases any audio left in the queue.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
        self.queue.clear();
    }
}

impl Drop for ConsumerRunner {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::super::queue::tests::chunk;
    use super::*;
    use std::time::Instant;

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
        c.consume(chunk(0));
        let mut gap = chunk(2);
        gap.loss_before = true;
        c.consume(gap);
        let mut disc = chunk(3);
        disc.discontinuity = true;
        c.consume(disc);
        c.consume(chunk(3)); // repeated sequence number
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
            fn consume(&mut self, _chunk: AudioChunk) {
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
