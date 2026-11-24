//! Strictly bounded hand-off between the capture worker and the audio consumer.
//!
//! Design: a fixed-capacity `VecDeque` behind a short mutex. The capture worker only ever
//! holds the lock for one push, and `push` never waits for the consumer: when the queue is
//! full the **oldest** chunk is discarded so the consumer always works on the most recent
//! audio. Every discard is counted and the chunk that now follows the gap is flagged
//! (`loss_before`), so lost audio is never presented as delivered. Sequence numbers keep
//! increasing across drops, which lets the consumer detect gaps too.
//!
//! Memory bound: `capacity` chunks of `CHUNK_SAMPLES` f32 samples (150 x 1280 B = 187.5 KiB
//! at the defaults). The queue is never resized.

use serde::Serialize;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Instant;

/// One chunk of normalized mono audio. Contains audio: it never leaves the native layer.
/// The metadata fields are the contract for the future STT consumer; the diagnostic consumer
/// in this increment reads only some of them.
#[derive(Debug)]
#[allow(dead_code)]
pub struct AudioChunk {
    /// Capture session this chunk belongs to.
    pub session: u64,
    /// Capture segment within the session: 1 for the first capture, plus one per resume.
    /// `(session, segment, seq)` identifies a chunk; `seq` and `start_sample` restart per segment.
    pub segment: u32,
    /// Increases by one per chunk within a segment, including chunks later dropped.
    pub seq: u64,
    pub sample_rate: u32,
    /// Index of the first sample on the segment's output timeline.
    pub start_sample: u64,
    /// Source frames consumed from the device in this segment up to the end of this chunk.
    pub source_frames_end: u64,
    /// When the chunk was completed.
    pub captured_at: Instant,
    /// The source reported a discontinuity (or the resampler was reset) just before this chunk.
    pub discontinuity: bool,
    /// Older audio was dropped from the queue just before this chunk (consumer overload).
    pub loss_before: bool,
    pub samples: Vec<f32>,
}

impl AudioChunk {
    pub fn frames(&self) -> usize {
        self.samples.len()
    }
}

/// Queue counters. No audio.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct QueueStats {
    pub capacity: usize,
    pub depth: usize,
    pub high_water: usize,
    pub pushed: u64,
    pub popped: u64,
    /// Chunks discarded because the consumer fell behind.
    pub dropped: u64,
}

struct Inner {
    chunks: VecDeque<AudioChunk>,
    pushed: u64,
    popped: u64,
    dropped: u64,
    high_water: usize,
}

pub struct ChunkQueue {
    capacity: usize,
    inner: Mutex<Inner>,
}

impl ChunkQueue {
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        ChunkQueue {
            capacity,
            inner: Mutex::new(Inner {
                chunks: VecDeque::with_capacity(capacity),
                pushed: 0,
                popped: 0,
                dropped: 0,
                high_water: 0,
            }),
        }
    }

    /// Adds a chunk without ever waiting. Returns `true` if an older chunk had to be dropped.
    pub fn push(&self, chunk: AudioChunk) -> bool {
        let mut q = self.lock();
        let mut dropped = false;
        if q.chunks.len() == self.capacity {
            q.chunks.pop_front();
            q.dropped += 1;
            dropped = true;
        }
        q.chunks.push_back(chunk);
        q.pushed += 1;
        if dropped && let Some(front) = q.chunks.front_mut() {
            // The oldest remaining chunk now follows a gap.
            front.loss_before = true;
        }
        q.high_water = q.high_water.max(q.chunks.len());
        dropped
    }

    /// Removes the oldest chunk, if any.
    pub fn pop(&self) -> Option<AudioChunk> {
        let mut q = self.lock();
        let chunk = q.chunks.pop_front();
        if chunk.is_some() {
            q.popped += 1;
        }
        chunk
    }

    /// Discards everything still buffered (used on stop). Not counted as overload drops.
    pub fn clear(&self) {
        self.lock().chunks.clear();
    }

    pub fn stats(&self) -> QueueStats {
        let q = self.lock();
        QueueStats {
            capacity: self.capacity,
            depth: q.chunks.len(),
            high_water: q.high_water,
            pushed: q.pushed,
            popped: q.popped,
            dropped: q.dropped,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        // Plain counters and chunks: a poisoned lock is still consistent.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    pub(crate) fn chunk(seq: u64) -> AudioChunk {
        AudioChunk {
            session: 1,
            segment: 1,
            seq,
            sample_rate: 16_000,
            start_sample: seq * 320,
            source_frames_end: (seq + 1) * 960,
            captured_at: Instant::now(),
            discontinuity: false,
            loss_before: false,
            samples: vec![seq as f32; 320],
        }
    }

    #[test]
    fn preserves_order_and_counts_within_capacity() {
        let q = ChunkQueue::new(4);
        for s in 0..3 {
            assert!(!q.push(chunk(s)));
        }
        assert_eq!(q.stats().depth, 3);
        let seqs: Vec<u64> = std::iter::from_fn(|| q.pop()).map(|c| c.seq).collect();
        assert_eq!(seqs, vec![0, 1, 2]);
        let st = q.stats();
        assert_eq!(
            (st.pushed, st.popped, st.dropped, st.depth, st.high_water),
            (3, 3, 0, 0, 3)
        );
    }

    #[test]
    fn at_capacity_the_oldest_chunk_is_dropped_and_the_gap_is_marked() {
        let q = ChunkQueue::new(3);
        for s in 0..3 {
            q.push(chunk(s));
        }
        assert!(q.push(chunk(3)), "reports that something was dropped");
        let st = q.stats();
        assert_eq!((st.depth, st.dropped, st.pushed), (3, 1, 4));
        let drained: Vec<_> = std::iter::from_fn(|| q.pop()).collect();
        assert_eq!(
            drained.iter().map(|c| c.seq).collect::<Vec<_>>(),
            vec![1, 2, 3],
            "newest audio kept, in order"
        );
        assert!(drained[0].loss_before, "the chunk after the gap is flagged");
        assert!(!drained[1].loss_before && !drained[2].loss_before);
    }

    #[test]
    fn capacity_one_flags_the_surviving_chunk() {
        let q = ChunkQueue::new(1);
        q.push(chunk(0));
        q.push(chunk(1));
        let c = q.pop().unwrap();
        assert_eq!(c.seq, 1);
        assert!(c.loss_before);
        assert!(q.pop().is_none());
    }

    #[test]
    fn sustained_overload_never_exceeds_capacity_and_accounts_for_every_chunk() {
        let q = ChunkQueue::new(150);
        for s in 0..10_000 {
            q.push(chunk(s));
            assert!(q.stats().depth <= 150);
        }
        let st = q.stats();
        assert_eq!(st.depth, 150);
        assert_eq!(st.high_water, 150);
        assert_eq!(st.pushed, 10_000);
        assert_eq!(
            st.dropped,
            10_000 - 150,
            "pushed = dropped + still queued + popped"
        );
        // Memory-bound invariant: the backing storage was never reallocated beyond capacity.
        assert!(q.lock().chunks.capacity() <= 150 * 2);
        let first = q.pop().unwrap();
        assert_eq!(first.seq, 10_000 - 150);
    }

    #[test]
    fn clear_releases_buffered_audio_without_counting_drops() {
        let q = ChunkQueue::new(8);
        for s in 0..5 {
            q.push(chunk(s));
        }
        q.clear();
        let st = q.stats();
        assert_eq!((st.depth, st.dropped), (0, 0));
        assert!(q.pop().is_none());
    }

    #[test]
    fn the_producer_never_waits_for_a_stalled_consumer() {
        let q = Arc::new(ChunkQueue::new(150));
        // A "consumer" that holds nothing and never pops: the queue alone must absorb the burst.
        let began = Instant::now();
        for s in 0..50_000 {
            q.push(chunk(s));
        }
        assert!(
            began.elapsed() < Duration::from_secs(2),
            "push must be non-blocking"
        );
        assert_eq!(q.stats().depth, 150);
    }

    #[test]
    fn a_slow_consumer_sees_ordered_audio_with_explicit_loss_markers() {
        let q = Arc::new(ChunkQueue::new(20));
        let done = Arc::new(AtomicBool::new(false));
        let consumer = {
            let (q, done) = (Arc::clone(&q), Arc::clone(&done));
            std::thread::spawn(move || {
                let mut seen = Vec::new();
                loop {
                    match q.pop() {
                        Some(c) => {
                            seen.push((c.seq, c.loss_before));
                            std::thread::sleep(Duration::from_millis(2)); // slower than the producer
                        }
                        None if done.load(Ordering::SeqCst) => break,
                        None => std::thread::sleep(Duration::from_millis(1)),
                    }
                }
                seen
            })
        };
        for s in 0..400 {
            q.push(chunk(s));
            std::thread::sleep(Duration::from_micros(200));
        }
        done.store(true, Ordering::SeqCst);
        let seen = consumer.join().unwrap();
        assert!(
            seen.windows(2).all(|w| w[0].0 < w[1].0),
            "sequence numbers strictly increase"
        );
        let st = q.stats();
        assert_eq!(st.pushed, 400);
        assert_eq!(st.popped as usize, seen.len());
        assert_eq!(st.popped + st.dropped + st.depth as u64, 400);
        assert!(st.dropped > 0, "the consumer was slow enough to overflow");
        // Every gap in the sequence is announced by a loss marker on the chunk after it.
        for w in seen.windows(2) {
            if w[1].0 != w[0].0 + 1 {
                assert!(w[1].1, "gap before seq {} not flagged", w[1].0);
            }
        }
    }
}
