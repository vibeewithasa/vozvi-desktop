# 0005. Pause releases the native capture resources

Status: Accepted and implemented in F1-04.

## Context

The capture session needs a pause. Two designs were possible: keep the WASAPI stream, worker and pipeline alive and merely stop forwarding audio, or release everything and rebuild on resume.

## Decision

Pause **releases** the native capture: the worker is stopped, the audio client is released on the thread that owns it, the consumer is ended, queued audio is discarded and the pipeline is dropped. Only non-sensitive counters survive. Resume re-resolves the originally selected output, creates a new capture segment with a fresh pipeline and flags its first chunk as following a discontinuity. The Rust session controller is the single authority on the state; pause is reported only after the worker and consumer are verified gone.

## Consequences

- While paused, Vozvi holds no audio device, collects no audio and keeps no audio in memory. No fake silence is inserted for the paused interval.
- Resume costs a stream start (tens of milliseconds) and can fail if the device changed meanwhile; that is a recoverable error, never a silent switch to another device.
- Consumers see segment boundaries explicitly (`segment` number, discontinuity flag, sequence restart) instead of one continuous stream.
- A worker or consumer that does not end in time is reported as incomplete cleanup and keeps blocking new captures; it is never detached or terminated. The only exception, abandoning a stuck worker when a controller is dropped, is explicit and counted.

## Open questions

- Whether a future STT consumer needs state carried across segments (for example to continue a sentence); that would be an explicit design, not an implicit stream.
- Automatic recovery when the device changes while paused or capturing (F1-05).
