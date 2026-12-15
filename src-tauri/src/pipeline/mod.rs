//! Streaming audio-processing pipeline (F1-03).
//!
//! WASAPI packets (any supported layout) -> decode to f32 -> downmix to mono -> streaming
//! resample to 16 kHz -> 20 ms chunks -> bounded drop-oldest queue -> consumer.
//!
//! Everything stays in native memory. Audio never crosses IPC, is never logged and is never
//! written to disk; only counters leave this module.
//!
//! The 16 kHz mono f32 contract is a provisional internal standard for interoperability,
//! not a decision about the final STT engine.

pub mod consumer;
pub mod format;
pub mod mix;
pub mod queue;
pub mod resample;

use format::{FormatError, SourceFormat};
use mix::Downmixer;
use queue::{AudioChunk, ChunkQueue};
use resample::StreamResampler;
use serde::Serialize;
use std::sync::Arc;
use std::time::Instant;

/// Normalized output sample rate (provisional).
pub const OUTPUT_RATE: u32 = 16_000;
/// Samples per chunk: 20 ms at 16 kHz.
pub const CHUNK_SAMPLES: usize = 320;
/// Queue capacity in chunks: 400 x 20 ms = 8 s of audio, enough for the consumer to be busy
/// transcribing (up to about 5 s with the larger model) without losing what is said meanwhile.
pub const QUEUE_CAPACITY_CHUNKS: usize = 400;
/// Packets are processed in slices of at most this many frames, so scratch memory stays
/// bounded no matter how large a packet Windows hands over.
const MAX_FRAMES_PER_STEP: usize = 4096;

/// Source flag bits as defined by `AUDCLNT_BUFFERFLAGS_*`.
pub const FLAG_DISCONTINUITY: u32 = 0x1;
pub const FLAG_SILENT: u32 = 0x2;

/// Pipeline counters. No audio.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct PipelineCounters {
    pub input_sample_rate: u32,
    pub output_sample_rate: u32,
    /// Source frames consumed from the device.
    pub source_frames: u64,
    /// Normalized samples produced (before chunking remainder).
    pub output_samples: u64,
    pub chunks_produced: u64,
    pub silent_packets: u64,
    pub source_discontinuities: u64,
    /// Resampler resets caused by discontinuities.
    pub resets: u64,
    /// Non-finite input samples replaced by silence.
    pub sanitized_samples: u64,
    /// Algorithmic latency of the resampler in milliseconds.
    pub resampler_latency_ms: f32,
}

/// Peak magnitudes (scalars only, never samples) seen at two pipeline stages since the last
/// `take_stage_peaks`: the decoded source samples before the downmix, and the 16 kHz output.
/// Diagnostic only: they help tell where a level difference arises.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StagePeaks {
    pub raw: f32,
    pub out: f32,
}

pub struct Pipeline {
    format: SourceFormat,
    mixer: Downmixer,
    resampler: StreamResampler,
    queue: Arc<ChunkQueue>,
    session: u64,
    segment: u32,
    decoded: Vec<f32>,
    mono: Vec<f32>,
    resampled: Vec<f32>,
    accumulator: Vec<f32>,
    seq: u64,
    next_start_sample: u64,
    pending_discontinuity: bool,
    counters: PipelineCounters,
    stage_peaks: StagePeaks,
}

#[derive(Debug)]
pub enum PipelineError {
    Format(FormatError),
    Resampler(String),
}

impl std::fmt::Display for PipelineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PipelineError::Format(e) => e.fmt(f),
            PipelineError::Resampler(e) => e.fmt(f),
        }
    }
}

impl Pipeline {
    /// First segment of a session (no preceding gap). Used by tests; production code builds
    /// every segment with `Pipeline::for_segment`.
    #[cfg(test)]
    pub fn new(
        format: SourceFormat,
        session: u64,
        queue: Arc<ChunkQueue>,
    ) -> Result<Self, PipelineError> {
        Self::for_segment(format, session, 1, queue, false)
    }

    /// Builds a pipeline for one capture segment of `session`. Fails on unsupported or
    /// inconsistent metadata so such audio is never interpreted. `after_gap` marks a segment
    /// that follows an interval in which nothing was captured (a resume): its first chunk is
    /// flagged as a discontinuity even if the source does not report one.
    pub fn for_segment(
        format: SourceFormat,
        session: u64,
        segment: u32,
        queue: Arc<ChunkQueue>,
        after_gap: bool,
    ) -> Result<Self, PipelineError> {
        format.validate().map_err(PipelineError::Format)?;
        let resampler = StreamResampler::new(format.sample_rate, OUTPUT_RATE)
            .map_err(PipelineError::Resampler)?;
        let counters = PipelineCounters {
            input_sample_rate: format.sample_rate,
            output_sample_rate: OUTPUT_RATE,
            resampler_latency_ms: resampler.latency_ms(),
            ..PipelineCounters::default()
        };
        let channels = usize::from(format.channels);
        Ok(Pipeline {
            mixer: Downmixer::new(channels, format.channel_mask),
            resampler,
            queue,
            session,
            segment,
            decoded: Vec::with_capacity(MAX_FRAMES_PER_STEP * channels),
            mono: Vec::with_capacity(MAX_FRAMES_PER_STEP),
            resampled: Vec::with_capacity(MAX_FRAMES_PER_STEP),
            accumulator: Vec::with_capacity(CHUNK_SAMPLES * 2 + MAX_FRAMES_PER_STEP),
            seq: 0,
            next_start_sample: 0,
            pending_discontinuity: after_gap,
            counters,
            stage_peaks: StagePeaks::default(),
            format,
        })
    }

    /// Processes one WASAPI packet and returns the peak level (0..=1) of its mono mix.
    /// `data` is not read when the packet is flagged silent.
    pub fn push_packet(&mut self, data: &[u8], frames: u32, flags: u32) -> f32 {
        if flags & FLAG_DISCONTINUITY != 0 {
            // Do not smear filter state or a partial chunk across a gap in the source.
            self.counters.source_discontinuities += 1;
            self.counters.resets += 1;
            self.resampler.reset();
            self.accumulator.clear();
            self.pending_discontinuity = true;
        }
        let silent = flags & FLAG_SILENT != 0;
        let block = usize::from(self.format.block_align);
        let mut total = frames as usize;
        if !silent {
            total = total.min(data.len() / block);
        }
        if silent {
            self.counters.silent_packets += 1;
        }

        let mut peak = 0.0_f32;
        let mut done = 0;
        while done < total {
            let n = (total - done).min(MAX_FRAMES_PER_STEP);
            self.mono.clear();
            if silent {
                self.mono.resize(n, 0.0);
            } else {
                self.decoded.clear();
                let bad = self.format.decode(
                    &data[done * block..(done + n) * block],
                    n,
                    &mut self.decoded,
                );
                self.counters.sanitized_samples += bad as u64;
                let raw = self.decoded.iter().fold(0.0_f32, |p, s| p.max(s.abs()));
                self.stage_peaks.raw = self.stage_peaks.raw.max(raw);
                self.mixer.mix(&self.decoded, &mut self.mono);
            }
            peak = self.mono.iter().fold(peak, |p, s| p.max(s.abs()));
            self.counters.source_frames += n as u64;
            self.resampled.clear();
            self.resampler.process(&self.mono, &mut self.resampled);
            self.counters.output_samples += self.resampled.len() as u64;
            let out = self.resampled.iter().fold(0.0_f32, |p, s| p.max(s.abs()));
            self.stage_peaks.out = self.stage_peaks.out.max(out);
            self.accumulator.extend_from_slice(&self.resampled);
            self.emit_chunks();
            done += n;
        }
        peak
    }

    fn emit_chunks(&mut self) {
        while self.accumulator.len() >= CHUNK_SAMPLES {
            let samples: Vec<f32> = self.accumulator.drain(..CHUNK_SAMPLES).collect();
            let chunk = AudioChunk {
                session: self.session,
                segment: self.segment,
                seq: self.seq,
                sample_rate: OUTPUT_RATE,
                start_sample: self.next_start_sample,
                source_frames_end: self.counters.source_frames,
                captured_at: Instant::now(),
                discontinuity: std::mem::take(&mut self.pending_discontinuity),
                loss_before: false,
                samples,
            };
            self.seq += 1;
            self.next_start_sample += CHUNK_SAMPLES as u64;
            self.counters.chunks_produced += 1;
            // Never waits: a full queue drops its oldest chunk and counts it.
            self.queue.push(chunk);
        }
    }

    pub fn counters(&self) -> PipelineCounters {
        self.counters
    }

    /// Stage peaks since the previous call; resets them.
    pub fn take_stage_peaks(&mut self) -> StagePeaks {
        std::mem::take(&mut self.stage_peaks)
    }
}

#[cfg(test)]
mod tests {
    use super::format::SampleKind;
    use super::*;
    use std::f32::consts::PI;

    fn float_stereo(rate: u32) -> SourceFormat {
        SourceFormat {
            sample_rate: rate,
            channels: 2,
            kind: SampleKind::Float,
            container_bits: 32,
            valid_bits: 32,
            block_align: 8,
            channel_mask: Some(0b11),
        }
    }

    fn stereo_sine(freq: f32, rate: u32, frames: usize, amp: f32) -> Vec<u8> {
        (0..frames)
            .flat_map(|i| {
                let v = amp * (2.0 * PI * freq * i as f32 / rate as f32).sin();
                [v.to_le_bytes(), v.to_le_bytes()].concat()
            })
            .collect()
    }

    fn drain(q: &ChunkQueue) -> Vec<AudioChunk> {
        std::iter::from_fn(|| q.pop()).collect()
    }

    #[test]
    fn stage_peaks_separate_the_raw_downmixed_and_output_levels() {
        // Left 0.8, right 0.4 (constant): raw peak 0.8, mono mean 0.6, output settles near 0.6.
        let q = Arc::new(ChunkQueue::new(1000));
        let mut p = Pipeline::new(float_stereo(48_000), 1, q).unwrap();
        let data: Vec<u8> = (0..4_800)
            .flat_map(|_| [0.8_f32.to_le_bytes(), 0.4_f32.to_le_bytes()].concat())
            .collect();
        let mono = p.push_packet(&data, 4_800, 0);
        let stage = p.take_stage_peaks();
        assert!((stage.raw - 0.8).abs() < 1e-6, "{stage:?}");
        assert!((mono - 0.6).abs() < 1e-6, "{mono}");
        assert!(stage.out > 0.55 && stage.out < 0.7, "{stage:?}");
        assert_eq!(
            p.take_stage_peaks(),
            StagePeaks::default(),
            "reset after reading"
        );
    }

    #[test]
    fn real_world_rates_produce_ordered_20ms_chunks_at_16khz() {
        for rate in [16_000u32, 44_100, 48_000, 96_000] {
            let q = Arc::new(ChunkQueue::new(1000));
            let mut p = Pipeline::new(float_stereo(rate), 7, Arc::clone(&q)).unwrap();
            let frames = rate as usize * 2; // two seconds
            let data = stereo_sine(1_000.0, rate, frames, 0.5);
            let packet = rate as usize / 100; // 10 ms packets
            for part in data.chunks(packet * 8) {
                p.push_packet(part, (part.len() / 8) as u32, 0);
            }
            let chunks = drain(&q);
            assert!(!chunks.is_empty(), "{rate}");
            // Roughly 100 chunks for 2 s, less the resampler's startup latency.
            assert!(
                chunks.len() >= 90 && chunks.len() <= 100,
                "{rate}: {} chunks",
                chunks.len()
            );
            for (i, c) in chunks.iter().enumerate() {
                assert_eq!(c.seq, i as u64, "sequence is contiguous");
                assert_eq!(c.session, 7);
                assert_eq!(c.sample_rate, 16_000);
                assert_eq!(c.frames(), CHUNK_SAMPLES);
                assert_eq!(c.start_sample, i as u64 * 320);
                assert!(!c.loss_before);
                assert!(c.samples.iter().all(|s| s.abs() <= 1.0));
            }
            assert!(!chunks[0].discontinuity);
            let c = p.counters();
            assert_eq!(c.input_sample_rate, rate);
            assert_eq!(c.output_sample_rate, 16_000);
            assert_eq!(c.source_frames, frames as u64);
            assert_eq!(c.chunks_produced as usize, chunks.len());
        }
    }

    #[test]
    fn a_segment_after_a_gap_flags_its_first_chunk_and_carries_its_segment_number() {
        for rate in [44_100u32, 48_000] {
            let q = Arc::new(ChunkQueue::new(1000));
            let mut p =
                Pipeline::for_segment(float_stereo(rate), 9, 3, Arc::clone(&q), true).unwrap();
            let data = stereo_sine(1_000.0, rate, rate as usize / 2, 0.5);
            // The source itself reports no discontinuity: the marker comes from the resume.
            for part in data.chunks((rate as usize / 100) * 8) {
                p.push_packet(part, (part.len() / 8) as u32, 0);
            }
            let chunks = drain(&q);
            assert!(chunks.len() > 10);
            assert!(chunks[0].discontinuity, "first resumed chunk follows a gap");
            assert!(chunks[1..].iter().all(|c| !c.discontinuity));
            assert!(chunks.iter().all(|c| c.session == 9 && c.segment == 3));
            assert_eq!(chunks[0].seq, 0, "sequence restarts in a new segment");
            assert_eq!(chunks[0].start_sample, 0);
            // A fresh pipeline carries no resampler or accumulator state from before the gap.
            assert_eq!(p.counters().source_discontinuities, 0);
        }
    }

    #[test]
    fn a_first_segment_is_not_flagged_and_defaults_to_segment_one() {
        let q = Arc::new(ChunkQueue::new(1000));
        let mut p = Pipeline::new(float_stereo(48_000), 4, Arc::clone(&q)).unwrap();
        let data = stereo_sine(1_000.0, 48_000, 24_000, 0.5);
        for part in data.chunks(480 * 8) {
            p.push_packet(part, 480, 0);
        }
        let chunks = drain(&q);
        assert!(chunks.iter().all(|c| !c.discontinuity && c.segment == 1));
    }

    #[test]
    fn the_normalized_stream_carries_the_source_tone() {
        let q = Arc::new(ChunkQueue::new(1000));
        let mut p = Pipeline::new(float_stereo(48_000), 1, Arc::clone(&q)).unwrap();
        let data = stereo_sine(1_000.0, 48_000, 48_000, 0.5);
        for part in data.chunks(480 * 8) {
            p.push_packet(part, 480, 0);
        }
        let samples: Vec<f32> = drain(&q).into_iter().flat_map(|c| c.samples).collect();
        let steady = &samples[1_000..samples.len() - 1_000];
        let peak = steady.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!((peak - 0.5).abs() < 0.03, "peak {peak}");
    }

    #[test]
    fn silent_packets_are_not_read_and_still_advance_time() {
        let q = Arc::new(ChunkQueue::new(1000));
        let mut p = Pipeline::new(float_stereo(48_000), 1, Arc::clone(&q)).unwrap();
        // Data is loud, but the flag says silent: it must be treated as zeros and never read.
        let loud = stereo_sine(1_000.0, 48_000, 480, 1.0);
        let mut peak = 1.0;
        for _ in 0..100 {
            peak = p.push_packet(&loud, 480, FLAG_SILENT);
        }
        assert_eq!(peak, 0.0);
        // An empty slice is fine for silent packets (the driver may not provide data).
        p.push_packet(&[], 480, FLAG_SILENT);
        let chunks = drain(&q);
        assert!(
            chunks.len() >= 45,
            "one second of silence still produces about 50 chunks, got {}",
            chunks.len()
        );
        assert!(chunks.iter().all(|c| c.samples.iter().all(|s| *s == 0.0)));
        assert_eq!(p.counters().silent_packets, 101);
    }

    #[test]
    fn a_discontinuity_resets_state_and_flags_the_next_chunk_only() {
        let q = Arc::new(ChunkQueue::new(1000));
        let mut p = Pipeline::new(float_stereo(48_000), 1, Arc::clone(&q)).unwrap();
        let data = stereo_sine(500.0, 48_000, 480, 0.4);
        for _ in 0..30 {
            p.push_packet(&data, 480, 0);
        }
        let before = drain(&q).len();
        p.push_packet(&data, 480, FLAG_DISCONTINUITY);
        for _ in 0..30 {
            p.push_packet(&data, 480, 0);
        }
        let after = drain(&q);
        assert!(before > 0 && !after.is_empty());
        assert!(
            after[0].discontinuity,
            "the first chunk after the gap is flagged"
        );
        assert!(
            after[1..].iter().all(|c| !c.discontinuity),
            "later chunks are not"
        );
        let c = p.counters();
        assert_eq!((c.source_discontinuities, c.resets), (1, 1));
        assert_eq!(
            after[0].seq, before as u64,
            "sequence continues across the gap"
        );
    }

    #[test]
    fn short_and_large_packets_give_the_same_normalized_stream() {
        let data = stereo_sine(900.0, 44_100, 44_100, 0.3);
        let run = |packet_frames: usize| {
            let q = Arc::new(ChunkQueue::new(2000));
            let mut p = Pipeline::new(float_stereo(44_100), 1, Arc::clone(&q)).unwrap();
            for part in data.chunks(packet_frames * 8) {
                p.push_packet(part, (part.len() / 8) as u32, 0);
            }
            drain(&q)
                .into_iter()
                .flat_map(|c| c.samples)
                .collect::<Vec<f32>>()
        };
        let reference = run(441);
        for frames in [1usize, 17, 5000, 44_100] {
            let out = run(frames);
            assert_eq!(out.len(), reference.len(), "packet of {frames} frames");
            let worst = out
                .iter()
                .zip(&reference)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(worst < 1e-5, "{frames}: {worst}");
        }
    }

    #[test]
    fn an_oversized_frame_count_never_reads_beyond_the_data() {
        let q = Arc::new(ChunkQueue::new(1000));
        let mut p = Pipeline::new(float_stereo(48_000), 1, Arc::clone(&q)).unwrap();
        let data = stereo_sine(1_000.0, 48_000, 100, 0.5);
        // Claims far more frames than the slice holds: only the real ones are processed.
        p.push_packet(&data, 1_000_000, 0);
        assert_eq!(p.counters().source_frames, 100);
    }

    #[test]
    fn pcm_and_extensible_layouts_are_decoded_through_the_pipeline() {
        // 24 valid bits in a 32-bit container, mono, 16 kHz: pass-through resampling.
        let fmt = SourceFormat {
            sample_rate: 16_000,
            channels: 1,
            kind: SampleKind::Pcm,
            container_bits: 32,
            valid_bits: 24,
            block_align: 4,
            channel_mask: None,
        };
        let q = Arc::new(ChunkQueue::new(100));
        let mut p = Pipeline::new(fmt, 1, Arc::clone(&q)).unwrap();
        let data: Vec<u8> = (0..640)
            .flat_map(|_| 0x2000_0000_i32.to_le_bytes())
            .collect(); // 0.25
        p.push_packet(&data, 640, 0);
        let chunks = drain(&q);
        assert_eq!(chunks.len(), 2);
        assert!(chunks[0].samples.iter().all(|s| (s - 0.25).abs() < 1e-6));
    }

    #[test]
    fn non_finite_input_is_counted_and_silenced() {
        let q = Arc::new(ChunkQueue::new(100));
        let mut p = Pipeline::new(float_stereo(16_000), 1, Arc::clone(&q)).unwrap();
        let mut data = Vec::new();
        for _ in 0..320 {
            data.extend_from_slice(&f32::NAN.to_le_bytes());
            data.extend_from_slice(&0.5_f32.to_le_bytes());
        }
        p.push_packet(&data, 320, 0);
        assert_eq!(p.counters().sanitized_samples, 320);
        let chunk = q.pop().unwrap();
        assert!(chunk.samples.iter().all(|s| s.is_finite()));
    }

    #[test]
    fn unsupported_or_malformed_formats_are_rejected_before_any_audio_is_read() {
        let q = Arc::new(ChunkQueue::new(10));
        let bad_container = SourceFormat {
            container_bits: 64,
            valid_bits: 64,
            block_align: 16,
            ..float_stereo(48_000)
        };
        assert!(matches!(
            Pipeline::new(bad_container, 1, Arc::clone(&q)),
            Err(PipelineError::Format(_))
        ));
        let bad_align = SourceFormat {
            block_align: 6,
            ..float_stereo(48_000)
        };
        assert!(Pipeline::new(bad_align, 1, Arc::clone(&q)).is_err());
        let bad_rate = SourceFormat {
            sample_rate: 100,
            ..float_stereo(48_000)
        };
        assert!(Pipeline::new(bad_rate, 1, q).is_err());
    }

    #[test]
    fn an_overloaded_consumer_costs_old_audio_but_never_blocks_or_grows_memory() {
        let q = Arc::new(ChunkQueue::new(QUEUE_CAPACITY_CHUNKS));
        let mut p = Pipeline::new(float_stereo(48_000), 1, Arc::clone(&q)).unwrap();
        let data = stereo_sine(300.0, 48_000, 4_800, 0.4);
        let began = Instant::now();
        for _ in 0..300 {
            // 300 x 100 ms = 30 s of audio with no consumer at all.
            p.push_packet(&data, 4_800, 0);
        }
        assert!(began.elapsed() < std::time::Duration::from_secs(10));
        let st = q.stats();
        assert_eq!(st.depth, QUEUE_CAPACITY_CHUNKS);
        assert!(st.dropped > 1_000, "dropped {}", st.dropped);
        assert_eq!(st.pushed, p.counters().chunks_produced);
        let first = q.pop().unwrap();
        assert!(first.loss_before);
    }
}
