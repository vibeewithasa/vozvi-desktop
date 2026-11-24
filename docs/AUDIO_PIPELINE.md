# Audio processing pipeline (F1-03)

Status: **implemented** as a native, bounded, in-memory pipeline between the loopback capture ([AUDIO_DEVICES.md](AUDIO_DEVICES.md)) and a future speech-to-text stage. There is **no STT**, no engine selection, no persistence and no audio outside native memory. The capture session lifecycle (start, pause, resume, stop; F1-04) is described in [CAPTURE_LIFECYCLE.md](CAPTURE_LIFECYCLE.md): each capture *segment* builds a fresh pipeline and a pause or stop discards everything still queued. F1-05 (device changes and recovery) and F1-06 (authorized call-audio testing) are **not implemented**; neither F1 nor Gate H1 is complete.

## Data flow

```text
WASAPI packet (any supported layout, any rate)
  -> validate format metadata, decode to f32
  -> downmix to mono
  -> streaming resample to 16 kHz
  -> 20 ms chunks (320 samples)
  -> bounded drop-oldest queue (150 chunks = 3 s)
  -> consumer (diagnostic consumer that checks order and discards)
```

Code: `src-tauri/src/pipeline/` (`format.rs`, `mix.rs`, `resample.rs`, `queue.rs`, `consumer.rs`, `mod.rs`) driven by the capture worker in `src-tauri/src/loopback.rs`. Only counters reach the frontend.

## Internal audio contract (provisional)

| Property | Value |
|---|---|
| Sample rate | 16,000 Hz |
| Channels | 1 (mono) |
| Sample type | f32, nominally -1.0 to +1.0 |
| Chunk | 320 samples (20 ms) |
| Location | native memory only |

This is an initial internal standard for interoperability, not a decision about the final STT engine. The target rate is a single constant (`OUTPUT_RATE`) and can change if benchmarks (see [STT_BENCHMARK.md](STT_BENCHMARK.md)) justify it. The real source format (rate, channels, layout) is preserved and shown as metadata.

## Source formats

Supported (from the endpoint mix format, `WAVEFORMATEX` or `WAVEFORMATEXTENSIBLE`):

- IEEE float, 32-bit container.
- Integer PCM in 16-bit, packed 24-bit and 32-bit containers.
- Extensible formats whose sub-format is PCM or IEEE float, including **valid bits per sample** and the **channel mask**.

Valid bits are honored: a 24-valid-bit sample in a 32-bit container is **not** treated as 32 valid bits. Valid bits are left-justified in the container (the Windows convention), so the unused low bits are masked off instead of leaking in as noise.

Rejected at start with the `unsupportedFormat` error, before any audio is read: other tags or sub-formats, 64-bit float, 8-bit PCM, an extensible header without its extension (`cbSize` < 22), zero rate, channels or block size, sample rates outside 8 kHz to 768 kHz, more than 32 channels, valid bits above the container, a float format whose valid bits are not 32 (the decoder reads full IEEE binary32, so other metadata is rejected instead of reinterpreted), a block size that does not equal channels x container bytes, and a channel mask whose speaker count differs from the channel count. Non-finite float samples are replaced by silence and counted (`sanitizedSamples`).

## Downmix to mono

Deterministic, allocation-free per frame, and always a convex combination (the result never exceeds the largest input magnitude); a final clamp to [-1, 1] only affects float input already above 0 dBFS.

| Input | Rule |
|---|---|
| 1 channel | pass-through |
| 2 channels | arithmetic mean (L + R) / 2 |
| more channels, mask reported | weighted mean of the listed speakers: front center 1.0, front left/right and front-of-center 0.707, side, back and top 0.5, **low-frequency (LFE) excluded**; weights normalized to sum to 1 |
| more channels, no mask | plain mean of all channels |

Identical content on all channels keeps its level; silence stays silence. **Limitation:** out-of-phase content (for example L = -R) cancels to silence in a mean downmix, and quiet one-sided content is halved in level in stereo.

## Resampling

- Library: [`rubato`](https://crates.io/crates/rubato) 5.1.0, license MIT OR Apache-2.0. It adds 13 transitive crates to `Cargo.lock` (versions as locked): `audioadapter` 5.0.0, `audioadapter-buffers` 5.2.0, `audioadapter-sample` 5.2.0, `audio-codec-algorithms` 0.8.1 (0BSD OR Apache-2.0), `num-complex` 0.4.6, `num-integer` 0.1.47, `primal-check` 0.3.4, `realfft` 3.5.1 (MIT), `rustfft` 6.4.1, `strength_reduce` 0.2.4, `transpose` 0.2.3, `visibility` 0.1.1 (Zlib OR MIT OR Apache-2.0) and `windowfunctions` 0.1.1 (MIT); the rest are MIT OR Apache-2.0. Licenses were read from crates.io; no separate legal review was done. Its `Fft` resampler is a synchronous FFT resampler with a Blackman-Harris window that provides the anti-aliasing filter. It is a maintained library, so no custom decimation was written.
- Streaming and stateful: input of any packet size is accumulated into a fixed input chunk (about 10 ms of source, `rate / 100` frames) and filter state persists across packets. Output does not depend on how Windows slices the stream (tested for packet sizes from 1 frame to one second).
- Non-integer ratios (44.1 kHz to 16 kHz) are handled by the FFT resampler's rational ratio. When the source is already 16 kHz the data passes through untouched.
- Group delay is discarded so output aligns with input. Measured by the resampler API: 80 output frames (5 ms) for 44.1 and 48 kHz and 27 frames (1.7 ms) for 96 kHz. **Algorithmic latency** (one input chunk plus that delay): about **15 ms** for 44.1 and 48 kHz and about **11.7 ms** for 96 kHz.
- A segment that follows a pause (a resume) is built with `after_gap`: its first chunk is flagged `discontinuity` even when the source reports none, on a fresh resampler and an empty accumulator, so the paused interval is never presented as continuous audio.
- Discontinuities (`DATA_DISCONTINUITY`): the resampler state and the partially filled chunk (up to 19.9 ms) are discarded, and the next chunk is flagged `discontinuity`. A discontinuity flag also appears on the first packet of a stream.
- Silent packets are never read; they are fed as zeros so time keeps advancing.
- Preallocated scratch buffers are sized for 4096-frame steps; larger packets are processed in slices, so memory does not depend on packet size. A packet claiming more than 1 MiB is rejected as corrupt.

## Bounded queue and overload behavior

- Fixed capacity: **150 chunks = 3 s = 187.5 KiB** of samples (150 x 1280 B), never resized. Each chunk is a 1280 B allocation (one per 20 ms); nothing is allocated per sample.
- **The capture worker never waits for the consumer.** `push` holds a short lock; when the queue is full the **oldest** chunk is discarded so the consumer works on recent audio. Each discard increments `chunksDropped`, and the chunk that now follows the gap carries `loss_before`; sequence numbers keep increasing across drops, so gaps are also visible as jumps. Dropped audio is never reported as delivered.
- Diagnostics: queue depth, high-water mark, capacity, produced, consumed and dropped chunks, loss markers, discontinuity markers and ordering violations (must stay 0).
- On pause or stop the consumer is asked to cancel and is joined (bounded, see below) and anything still queued is released: it is counted as discarded and never processed afterwards. A new segment gets a new queue.

## Consumer interface

`pipeline::consumer::ChunkConsumer::consume(AudioChunk, &CancelToken)` is the seam for the future STT stage. A consumer must return promptly and poll the `CancelToken` inside long operations; a consumer that ignores it keeps its thread, and shutdown is reported as incomplete (`consumerPending`) rather than as released. Threads are never detached or terminated (see [CAPTURE_LIFECYCLE.md](CAPTURE_LIFECYCLE.md#consumer-shutdown-contract)). Each `AudioChunk` carries: session id, segment number (1 for the first capture of a session, plus one per resume), sequence number (restarts per segment), sample rate, index of its first sample on the session timeline, source frames consumed up to its end, capture time, `discontinuity` and `loss_before` flags, and the samples. Chunks are delivered in sequence order on the consumer thread.

F1-03 ships only `DiscardConsumer`: it checks order, counts chunks, samples and markers, and drops the audio. It never logs, stores or forwards sample values, and it never sends audio to React or creates files.

## IPC

`capture_status` now also returns `pipeline`: `{ inputSampleRate, outputSampleRate, chunksProduced, chunksConsumed, chunksDropped, queueDepth, queueHighWater, queueCapacity, lossMarkers, discontinuityMarkers, orderViolations, resets, sanitizedSamples, resamplerLatencyMs, consumerActive }`, or `null` when no capture runs. `format.sampleFormat` is a label such as `float32`, `pcm16` or `pcm24/32`. No sample values, PCM bytes or transcripts are exposed. The UI shows the rates, queue state, dropped chunks, consumer activity, resets and a processing-problem count in English and Spanish.

## Memory and latency expectations

- Memory: bounded by design (queue 187.5 KiB plus a few scratch buffers sized for 4096 frames).
- Latency: the resampler's algorithmic latency is about 15 ms (12 ms at 96 kHz) plus up to one 20 ms chunk and the 10 ms WASAPI polling interval. These are design figures and unit-test measurements, **not** an end-to-end measurement. No STT or end-to-end latency has been measured, and no sustained (for example 90-minute) test has been run.

## Tests performed

Automated (also run in CI):

- Format: float32 (including NaN/Inf), PCM16, packed PCM24 sign extension, PCM32 with 32 versus 24 valid bits, short data, validation of every supported and malformed layout.
- Downmix: mono, stereo, 5.1 and 7.1 masks, LFE exclusion, level preservation, clipping bound, phase cancellation (documented limitation), silence.
- Resampling at 16, 44.1, 48 and 96 kHz: identity at 16 kHz, 1 kHz tone amplitude within 0.03 and no leakage, 12 kHz attenuated below 2 percent RMS (above -34 dB, no aliasing), 6 kHz preserved, packet-split invariance, cumulative frame counts, silence, reset.
- Pipeline: ordered contiguous 20 ms chunks at each rate, silent and discontinuity handling, short and large packets, oversized frame counts, PCM with valid bits, non-finite input, rejection of malformed formats, overload with no consumer (30 s of audio, bounded queue).
- Queue and consumer: capacity, drop-oldest with loss markers, 10,000-chunk overload accounting, non-blocking push, slow consumer with ordering and loss markers, stop and restart, release on stop.
- Controller integration with fake sources: pipeline status, unsupported format rejected at start, fresh pipeline per session, silent device.
- Frontend: diagnostic labels in English and Spanish, consumer waiting state, processing-problem count, unsupported-format error.
- Counts: Rust 87 passed (2 real-hardware tests ignored by default and passing with `--ignored`); Vitest 39 passed.

Manual (Windows hardware, local): see [AUDIO_DEVICES.md](AUDIO_DEVICES.md#manual-windows-verification-f1-01-and-f1-02) and [TESTING.md](TESTING.md). In the F1-03 smoke test the default output ran at 48000 Hz, 2 channels, float32; after about 139,700 source frames, 145 chunks had been produced against about 146 expected, the consumer received all 145 in order with no drops and no ordering violations, and status reads stayed within a few milliseconds.

## Known limitations

- Only the layouts listed above; surround content beyond the mask rules is mixed with the documented policy, not a speech-optimized one.
- No automatic gain, noise suppression or voice-activity detection.
- Overload behavior is verified with the diagnostic consumer and tests, not with a real STT consumer.
- No device-change recovery (F1-05).
- The Tauri `csp: null` issue in [SECURITY.md](SECURITY.md) remains release-blocking.
