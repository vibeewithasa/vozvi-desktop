# Capture session lifecycle (F1-04)

Status: **implemented** in the F1-04 branch: a native capture session with explicit start, pause, resume and stop above the WASAPI Loopback capture ([AUDIO_DEVICES.md](AUDIO_DEVICES.md)) and the audio pipeline ([AUDIO_PIPELINE.md](AUDIO_PIPELINE.md)). There is still **no STT**, no persistence and no audio outside native memory. Device-change recovery (F1-05) is described in [DEVICE_RECOVERY.md](DEVICE_RECOVERY.md); F1-06 (authorized call-audio testing) is **not implemented**; neither F1 nor Gate H1 is complete.

## Roadmap

| Activity | Status |
|---|---|
| F1-01 Device discovery and selection | Complete |
| F1-02 Basic WASAPI Loopback | Complete |
| F1-03 Native audio pipeline | Complete after merge |
| F1-04 Session lifecycle | Complete after merge |
| F1-05 Device changes and automatic recovery | Implemented in the F1-05 branch |
| F1-06 Authorized real call-audio testing | Not implemented |

## Concepts

- **Session**: what the user perceives as one capture run. It has a stable numeric `sessionId` that is never reused while the app runs. `start` from idle creates a session; `pause` and `resume` belong to it; `stop` ends it.
- **Segment**: one native capture inside a session: one worker thread, one audio client, one pipeline and one consumer. The first segment is created by `start`, every `resume` creates the next one (`segment` 2, 3, ...), and `pause` ends the current one. Segment numbers only increase; a failed resume attempt consumes a number.
- **Chunk identity**: `(sessionId, segment, seq)`. `seq` and `start_sample` restart at 0 in every segment. `captured_at` is a monotonic `Instant`.
- The **Rust `SessionController`** (`src-tauri/src/session.rs`) is the only authority on the state. The frontend displays what it reports, reconciles by polling, and never decides that audio is or is no longer being captured. The segment engine (`CaptureController` in `src-tauri/src/loopback.rs`) owns at most one worker and knows nothing about pausing.

## State machine

States: `idle`, `starting`, `capturing`, `pausing`, `paused`, `resuming`, `stopping`, `recovering` (F1-05: automatic, bounded recovery of a lost or moved output; `pause` and `stop` cancel it), `error`.

```text
idle --start--> starting --ok--> capturing --pause--> pausing --released--> paused
                   |                 ^  |                |                    |
                   |                 |  +-worker dies--> error <-not released-+   +--resume--> resuming
                   |                 +--------------- ok ---------------------------------------+
                   +-- failed --> idle           resume failed (recoverable) --> paused + error
any state except idle --stop--> stopping --released--> idle
                                         \-- not released --> error (cleanup pending)
```

| Request | Allowed in | Anywhere else |
|---|---|---|
| `start` | `idle` | `alreadyRunning` |
| `pause` | `capturing`; `paused` (idempotent success); `pausing` (waits for that pause and returns its outcome) | `invalidState` |
| `resume` | `paused`; `error` after a worker failure; `capturing` (idempotent success); `resuming` (waits and returns the outcome) | `invalidState`; `shutdownIncomplete` while cleanup is pending |
| `stop` | every state; `idle` and `stopping` are idempotent | never fails |

Illegal requests have no side effects. Pause or resume while a start, pause or resume is in flight and is a different operation returns `invalidState` (the UI disables those buttons anyway); `stop` is the only request that always succeeds in being accepted and it supersedes whatever is running.

## Contracts

### Start

Creates the session, resolves the selected output and starts segment 1. Failure leaves no session (`idle`). A native start that times out and cannot be verified released leaves `error` with cleanup pending until the worker ends, then `idle`.

### Pause

Pause **releases the capture resources**. On success, in this order inside the segment engine: the worker is signalled to stop, the WASAPI stream is stopped and the audio client released **on the worker thread that owns it**, the consumer thread is ended, anything still queued is discarded (counted as `chunksDiscarded`, never processed afterwards), the pipeline and its resampler are dropped, and only counters survive. Only after the worker and the consumer are verified gone does the state become `paused`.

A paused session acquires no frames, keeps no raw audio, and inserts no silence for the paused interval. Pause is not minimizing the window.

If the worker or consumer does not end within the bounds below, the state is **not** `paused`: it is `error` with `shutdownIncomplete`, `cleanup` says what is still pending (`workerPending` or `consumerPending`), new starts and resumes are refused, and the handles stay owned. When the pending thread finally ends, the next status read verifies it and the session settles into `paused` (for an unconfirmed pause or a resume that was slow to end) or `idle` (for a stop or start that was slow to end).

### Resume

Requires a paused session (or an error after a worker failure with clean cleanup). It re-resolves the **originally selected** output: a default role selection resolves the current `eConsole` or `eCommunications` device at that moment, an explicit endpoint is revalidated by ID. It never substitutes another device, never records elsewhere and never creates a second session automatically. It creates a new segment with a fresh pipeline and a reset resampler, and the first chunk is flagged `discontinuity` (`Pipeline::for_segment(..., after_gap = true)`), because the paused interval must never be presented as continuous audio. Only after native initialization succeeds does the state become `capturing`.

If resume fails recoverably (`noDefaultDevice`, `endpointUnavailable`, `startFailed`, `unsupportedFormat`) the session stays `paused` with the error in `status.error` so the user can retry or stop. Automatic hotplug recovery belongs to F1-05.

### Stop

Works from every state, including `starting`, `pausing` and `resuming`. It supersedes the operation that is running (a result that arrives later is discarded), waits for it, then stops the engine until the worker and consumer are verified gone, discards queued audio, drops the session and returns to `idle`. Stop from `paused` does not reopen the device. Repeating stop is safe. If shutdown cannot be verified the state is `error` with cleanup pending, never `idle`.

## Ownership and concurrency

- Ownership chain: controller, then worker thread, then consumer thread. Each owner joins what it created. Nothing is detached or terminated; COM objects are created, used and destroyed on the worker thread.
- The session core is one short-held mutex plus a condition variable. **No lock is held across a blocking engine call.** The lock order is session core, then engine; the engine never calls the session.
- An operation marks itself in flight and runs its blocking engine call outside the lock. `stop` bumps an epoch, so the result of an older operation is ignored, and waits (bounded) until that operation has returned before it reports `idle`. A start or resume that completes after a stop is therefore stopped by the stop itself: no worker can appear after `idle` is reported, and at most one worker owns the device at any time.
- Per-segment data is written only by that segment's worker, so a stale worker can never write into a newer segment or session.

### Timeouts and what is guaranteed

| Wait | Bound |
|---|---|
| Native start until the stream is ready | 10 s |
| Worker end after a stop or pause signal | 3 s |
| Consumer end inside the worker | 1.5 s (half of the above), then reported as pending |
| Waiting for another caller's transition | start + stop + 1 s |

### Consumer shutdown contract

`ChunkConsumer::consume(chunk, &CancelToken)` must return promptly and poll the token inside long operations. `ConsumerRunner::request_stop` raises the stop flag and the token; `stop_within(timeout)` waits and returns `true` only when the thread has ended (then it is joined and the queue emptied). A consumer that ignores cancellation keeps its thread: the runner keeps the `JoinHandle`, the capture worker reports `cleanup: consumerPending` and **keeps waiting for it instead of detaching it**, so the controller sees that worker as not finished and cannot report the segment as released. Dropping a runner joins (blocks) as a last resort after `stop_within` has succeeded; production code never relies on it for a stuck consumer. The diagnostic consumer never blocks.

### Dropping a controller with a stuck worker

`Drop` for the engine stops the worker with the usual bounded wait. A worker still stuck in a driver call after that cannot be joined without risking a hang at exit and cannot be terminated safely, so it is **abandoned explicitly**: the handle is dropped (which detaches the thread), a counter is incremented and the thread keeps its resources until the driver call returns or the process exits. This is the one place the "joined, never detached" rule is given up, and it is recorded rather than silent. In the app the controller lives until the process exits; `RunEvent::Exit` stops the session with the same bounded wait first.

**If an external driver stays blocked forever:** Vozvi cannot interrupt it. It guarantees that it will not report the device released while the worker still owns it, will not start another capture while that is true, and will not terminate the thread. Only the driver returning or the process ending releases it.

## IPC contract

| Command | Argument | Returns |
|---|---|---|
| `start_capture` | `DeviceSelection` | `SessionStatus`, or rejected `{ code, detail }` |
| `pause_capture` | none | `SessionStatus`, or rejected |
| `resume_capture` | none | `SessionStatus`, or rejected |
| `stop_capture` | none | `SessionStatus` |
| `capture_status` | none | `SessionStatus` |

`SessionStatus` = `{ revision, state, session, format, stats, pipeline, outputName, error, recovery, cleanup, devicesRevision, deviceMonitor }` (the last four fields and `session.recoveries` were added by F1-05, see [DEVICE_RECOVERY.md](DEVICE_RECOVERY.md)).

- `revision`: strictly increases with every status the controller builds, in the order they were built under its lock. The frontend applies a status only if its revision is newer than the last applied one, so replies that arrive out of order (poll or command results) can never roll the displayed state back.

- `state`: one of the eight states above.
- `session`: `null` when idle, else `{ id, segment, pauses, resumes, activeMs, pausedMs, totals }`. `totals` are **session totals** (all finished segments plus the live one): `{ sourceFrames, chunksProduced, chunksConsumed, chunksDropped, chunksDiscarded, discontinuities, lossMarkers }`.
- `format`, `stats` and `pipeline` describe the **current segment only** and are empty while no segment runs. `stats.level` is the peak since the previous read.
- `error`: the last recoverable error, kept until the next successful operation.
- `cleanup`: `clean`, `workerPending` or `consumerPending`.
- Error codes: `alreadyRunning`, `noDefaultDevice`, `endpointUnavailable`, `startFailed`, `captureFailed`, `unsupportedFormat`, `shutdownIncomplete`, `invalidState`, `invalidEndpoint`, `deviceLost`, `unsupportedPlatform`.

No audio samples, transcripts, CVs, credentials or **device IDs** cross IPC; the selection is kept privately in the native session.

### Counter semantics

- Every counter is monotonic within a session and never goes backwards across a pause or resume; a new session starts at zero.
- A segment's counters are banked into the session exactly once, when its worker and consumer are verified gone, in the same atomic read that reports the status, so a segment is never counted both as live and as finished.
- `chunksProduced = chunksConsumed + chunksDropped + chunksDiscarded` holds for every finished segment: dropped means lost to overload, discarded means still queued when the segment ended. While a segment is live, `chunksDiscarded` does not include what is queued.
- `activeMs` stops at pause and `pausedMs` stops at resume (monotonic clock, approximate).

## Frontend

The capture panel offers Start, Pause, Resume and Stop with correct enabled states per native state: Start only when idle; Pause only when capturing; Resume when paused (or in a recoverable error); Stop whenever a session or a request exists, even while a request is pending. A pending request shows a transitional label ("Pausing: releasing the audio device...") and never "paused" until the native controller confirms it. Duplicate requests are blocked while one is pending. A superseded request (for example a start cancelled by stop) is ignored when its result arrives. The panel reconciles with `capture_status` on mount and every 500 ms while a session exists or the state is unknown, with at most one request in flight, and applies replies by `revision`. The native state is **unknown** until the first status arrives and again whenever a status request fails: the panel then says so, keeps Stop available (a capture may still be running), keeps Start, Pause and Resume disabled and never assumes idle, and keeps retrying. The output picker stays locked for the whole session, including while paused. Strings are in English and Spanish and the language buttons stay visible.

## Privacy and safety

Unchanged and not widened: full-output loopback only, an explicit user action to start, no microphone endpoint, local processing, no raw audio storage or upload, no STT, no AI call, no per-application isolation. The notice that other system sounds and locally monitored microphone audio routed into the selected output may be captured stays next to the controls. While paused Vozvi collects no new output audio (verified: frame counters do not advance and the native stream, worker and consumer are gone); audio queued before a pause is discarded, not processed afterwards.

## Tests and evidence

Automated (also in CI):

- Rust `session.rs`, deterministic with fake sources: every transition, stop and pause during startup, stop during resume, stale resume result after stop, concurrent pause and stop, concurrent resume and stop (30 iterations each), concurrent duplicate pause and resume, an 8-thread hammer over all operations (never two workers), invalid and duplicate requests, resume without a paused session, restart after stop, native failure during resume (retry with the next segment number), unavailable default and invalid endpoint on resume (original selection only), unsupported format on resume, worker failure then manual resume, session identity and segment numbering, first resumed chunk flagged as a discontinuity, counters across four segments, queued audio discarded at pause and never processed afterwards, active and paused clocks, the status contract (no device ID), a consumer that will not stop (pause reports incomplete, never `paused`; resume and start refused; settles into `paused` or `idle` once released), unresponsive worker at start and at resume, and drop with a stuck worker (bounded, recorded).
- Rust `consumer.rs`: cooperative cancellation, a consumer that ignores cancellation is reported as still running and still owned, release after it returns. Rust `pipeline`: segment identity and the gap marker.
- Frontend `CapturePanel.test.tsx`: controls per state, no premature "paused", failed and interrupted commands, reconciliation (state changes, mount, error, unreadable status), duplicate prevention, stop superseding a start, output lock, localized errors, keyboard use, Spanish.
- Counts: Rust 132 passed, 2 real-hardware tests ignored by default (both pass with `--ignored`); Vitest 55 passed. The Rust suite was run 30 times in a row with no failure.

Manual, real Windows hardware (release build, local DevTools protocol on 127.0.0.1 only for the duration of the run, no OS-level input, generated 1 kHz tone as the only audio; see the PR description for the recorded numbers): start; four pause/resume cycles with frame totals unchanged while paused, the segment diagnostics gone, worker and consumer threads released (process thread count dropped by one while paused; indicative only), tone still playing during the pause; resume giving a new segment with exactly one discontinuity marker and no ordering violation; stop from paused; a new independent session with a new id; explicit endpoint pause and resume at IPC level; typed errors for invalid sequences; closing the window during capture (the process exited immediately with code 0 and nothing was left running); English and Spanish controls; no audio-like files created.

## Known limitations

- Tested on one machine and one endpoint format (48000 Hz, 2 channels, float32). Other formats are covered only by unit tests.
- No sustained (for example 90-minute) run, no end-to-end latency measurement, no real STT consumer.
- Pause and resume of a device that was removed or changed while paused is only exercised with fakes and the error paths; automatic recovery while capturing is F1-05 (see [DEVICE_RECOVERY.md](DEVICE_RECOVERY.md)).
- `activeMs` and `pausedMs` are approximate.
- A driver call that never returns cannot be interrupted (see above).
- The WebView2 runtime process keeps its own outbound HTTPS connections to Microsoft hosts, which exist before any capture; the Tauri `csp: null` configuration does not restrict the page. Both are outside this feature and the CSP issue in [SECURITY.md](SECURITY.md) remains **release-blocking**.
