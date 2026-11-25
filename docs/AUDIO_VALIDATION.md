# Audio validation protocol and evidence (F1-06)

Status: **in progress.** The physical device scenarios H01–H06 were run with a tester on real hardware and are recorded below. The authorized real call (C01/C02b) and the optional microphone-exclusion test (P01b) have **not** been run, because no consenting participant was available; they are **PENDING** and are not reported as passed. Gate H1 is assessed at the end; it is **not** declared passed.

There is no STT, no WER and no AI latency in F1; nothing here is a benchmark.

## Rules for every test

- Only generated tones, prepared non-sensitive speech and consenting participants. **Never a real interview.** Vozvi does not record, transcribe, persist or upload audio; the observer below stores counters only.
- No audio setting, privacy permission, driver or device is changed unless the tester does it for a named test. Original settings are noted first and restored afterwards.
- No raw endpoint IDs, personal data, recordings or transcripts are written to Git. Endpoints are described by category.
- A result is **PASS**, **FAIL** or **PENDING/NOT TESTED** (with the reason). A test that was only partly exercised says so.

## Tools (all local, no network, nothing shipped)

| Script | Purpose |
|---|---|
| `scripts/audio-validation/lifecycle.mjs` | Drives the release exe through its own WebView2 DevTools port: repeated pause/resume, stop, close during capture, residual processes and debug port, TCP connections of the main process, microphone-consent registry entry, audio-type files written. Plays a quiet generated tone (amplitude 0.05) and deletes it. |
| `scripts/audio-validation/endpoints.mjs` | Starts and stops a capture on both default roles and on every output endpoint, changing no setting. |
| `scripts/audio-validation/observer.mjs` | **Passive** observer for the manual sessions: launches the release exe with a local DevTools port (a free port, bound to loopback and verified to be owned by the app's own process tree) and records only non-sensitive counters (state, session and segment IDs, recoveries, frame and chunk counts, queue depth and high-water, order violations, coarse peak levels) plus process CPU and working set. It never starts, pauses or stops anything; the tester uses the app buttons. Every request has a timeout, pending requests are cleaned up, a lost channel or failed poll still writes a summary (marked incomplete when it is), the app exit is confirmed rather than assumed, and an existing evidence file is never overwritten. |
| `scripts/audio-validation/observer.selftest.mjs` | Local self-test of the observer against the release exe (normal close, interrupted channel, partial evidence after a hard kill, refusal to write inside the repository, no process left behind). Not part of CI. Last run: all pass. |
| `scripts/audio-validation/amplitude.mjs`, `tone.ps1` | Bounded, streaming amplitude comparison with a generated tone sent to one chosen endpoint without changing any Windows setting. Prints scalar peaks only. |
| `scripts/audio-validation/probe.ps1` | Process facts for the observer (port owner, CPU and memory of the app and, separately, its WebView2 children). |

Measurement notes: CPU is the process `TotalProcessorTime` delta divided by wall time and logical cores (so 100 % means all 16 logical cores); memory is the working set. The observer samples the Vozvi process and its WebView2 child processes **separately**; the figures below keep them separate. Both are **sampled observations, not benchmark results**.

Counter invariant for a completed segment, and for the session totals after a stop or pause: `chunksProduced = chunksConsumed + chunksDropped + chunksDiscarded`. Silence is delivered as ordinary chunks (it is not dropped). The resampler has a fixed start-up delay (about 15 ms), so a live segment can momentarily show produced above consumed; chunks still queued when a segment ends are counted as *discarded*.

## Environment of the evidence below

| Item | Value |
|---|---|
| Windows | 11 Home, build 26200, x64 |
| CPU / RAM | 8-core desktop CPU (16 logical), 31 GB |
| App | Vozvi 0.1.0, release build (`tauri build --no-bundle`) |
| Tested commit | Earlier automated evidence (sweeps, lifecycle, privacy): `2c7a588`. Amplitude investigation and hardware scenarios H01–H06: release exe built from `f2284bc` (SHA-256 prefix `f6f0bd27228c167d`); the amplitude work used an exe built from the same source except for the recovery schedule (`f2cd82a546235aa9`). H01 and the first H03/H04 attempts ran on that earlier exe; H03–H06 were repeated or completed on the `f2284bc` exe. |
| Output endpoints (active, render) | 4: a USB headset with a virtual-surround driver (Windows console default), a USB audio device with a headphone/speaker output, and two virtual audio cable endpoints (2-channel and 16-channel). The communications default is a different endpoint from the console default. |
| Source format | 48 kHz, 2 channels, float32 on every endpoint (shared-mode mix format) |
| Not available | A Bluetooth output and HDMI/monitor audio were **not** used: Bluetooth hardware is not present, so Bluetooth is NOT TESTED |

## Results

### Automated (CI) and local gates

| Check | Result |
|---|---|
| Rust unit tests | **PASS**: 192 passed, 4 real-hardware tests ignored by default |
| The 4 ignored real-Windows tests (`--ignored`) | **PASS**: enumeration, one-second loopback start/stop, input endpoint rejected without activating a client, monitor registers and unregisters |
| Vitest | **PASS**: 79 passed. One test (`CapturePanel › announces a recovered capture…`) failed 2 times out of about 12 full runs locally, always the first run after a pause, and passed in the other runs and in 8 runs under CPU load; the cause is **not found** (open item, see Remaining risks) |
| lint, typecheck, build, `cargo fmt --check`, `clippy -D warnings`, native release build | **PASS** |

### A01 Output-only guard — PASS (this machine)

`IMMEndpoint::GetDataFlow` is read before any audio client exists. The ignored real-Windows test enumerates the active **capture** endpoints (a property read), takes the **first** one and asserts that the production resolver rejects it as not-a-render-endpoint, and that a malformed ID is rejected, without activating any audio client on it. Only one input endpoint is exercised per run, and the test passes vacuously on a machine with none (this machine has several). This is metadata only: no microphone was opened. One hardware configuration is not a universal guarantee.

### A02/A03 Native capture, normalization, lifecycle — PASS (generated tone, short runs)

- Source format read from the endpoint: 48000 Hz, 2 ch, float32; normalized to 16 kHz mono in 320-sample chunks.
- Start, Pause, Resume (twice), Stop: states `capturing → paused → capturing → … → idle`, cleanup `clean` after every release, same session ID, segment number increasing with each resume.
- 20 pause/resume cycles in about 8 s (`lifecycle.mjs`, two runs): 0 failures, session ID unchanged, 21 segments, 21 discontinuity markers, 0 recoveries, 0 order violations, 0 dropped chunks, queue high-water 1 of 150. Session totals in the last run: 447 produced = 439 consumed + 0 dropped + 8 discarded (identity holds).
- Output-name privacy: the status carries the friendly name only (never the endpoint ID); covered by automated tests and the F1-05 review.

### Endpoint sweep (`endpoints.mjs`) — PASS for start/stop, with a loopback caveat

Both default roles and all 4 explicit render endpoints started, reported the 48 kHz/2 ch/float32 format and released cleanly (`idle`, cleanup `clean`). Four of the six runs delivered frames; two (an idle non-default endpoint, also resolved by the communications default) delivered **no packets because nothing was rendering on them**, which is normal WASAPI loopback behaviour: a loopback stream only produces data while the endpoint's audio engine is rendering. A call test therefore needs audio actually playing on the selected output.

### H06 Lifecycle and shutdown — PASS (automated part)

- Stop during active capture: `idle`, cleanup `clean`.
- Closing the window **while capturing** (`CloseMainWindow`, release build, two runs plus the smoke run): the process exited with code 0 in roughly 0.3–0.4 s each time; no `vozvi-desktop` process remained; the DevTools port had no listener afterwards; no Vozvi-owned WebView2 process for that port remained.
- Limitation: native resource release is verified through the controller's own `cleanup: clean` status, process exit and the automated fake-device tests; no handle-level inspection tool was used.

### P01 Microphone and privacy — PASS (technical evidence), with limits

- Code review: no file-system writes, no sockets or HTTP client, no `tauri-plugin-fs/http/shell`, no `getUserMedia`/`MediaRecorder`/`AudioContext`/`fetch`/`WebSocket` in the frontend; the only browser storage is the interface-language choice. The only capture API used is WASAPI **loopback** on a render endpoint.
- Runtime: the main Vozvi process owned no TCP connection while capturing; 20 pause/resume cycles produced no audio-type file (`wav, pcm, raw, flac, mp3, ogg, opus, m4a, aac, webm`) in the app-data folder, temp, Documents, Desktop, Downloads or the repository (generated tone excluded); only WebView2 profile files in the app-data folder changed (about 2 MB, none audio-type).
- Windows' microphone-consent registry for non-packaged apps has **no entry** for the Vozvi executable before or after the runs, which is consistent with no microphone access.
- Distinction: the WebView2 runtime (`msedgewebview2.exe`, a child process) has its own networking and can contact Microsoft hosts; this was not measured here and must not be read as "the whole process is network-isolated". Tauri's `csp: null` remains a **public-release blocker** (see `SECURITY.md`).
- Not done: the stronger optional test (silent playback, microphone monitoring off, the consenting tester speaks) — **PENDING**, see the procedure.

### C02 Mixed-output contract and notice

- Notice: the English and Spanish notices state that the whole output mix of the selected device is captured (including other app sounds), that other sounds can affect later transcription and suggestions so unrelated playback should be paused or closed, that a locally monitored voice routed to the output can appear indirectly, and that the microphone is not captured. Asserted by Vitest in both languages. (The "other sounds affect later transcription / control unrelated playback" sentences were added during F1-06 because the previous notice did not say it.)
- Generated tones only: a steady tone plus a 1.5 s second tone on the same output; capture stayed `capturing`, frames and chunks kept advancing (393 chunks in 8 s), no order violations and no drops. The peak-level readout could not separate the two sounds: it was already near full scale. **Inconclusive for level discrimination; the real call-audio part of C02 is PENDING.**
- Level discrepancy: see the amplitude investigation below.

### Amplitude investigation — gain is upstream of Vozvi on one endpoint; cause not proven

Method: a generated sine tone of known amplitude is played with `waveOut` to one chosen endpoint (no Windows setting changed) while Vozvi captures that endpoint explicitly. Vozvi reports **scalar** peaks of three stages, read since the previous status read: the decoded source packets (`raw`), the mono downmix (`level`, the value the interface meter shows) and the 16 kHz output (`out`). No sample values are logged or stored. Single measurements, not a benchmark.

| Endpoint (category) | Generated | Raw packet peak | Mono peak | 16 kHz peak | Gain vs generated |
|---|---|---|---|---|---|
| USB audio device (headphone/speaker output) | 0.05 | 0.050 | 0.050 | 0.050 | 1.0× |
| Virtual audio cable (2 ch) | 0.05 | 0.050 | 0.050 | 0.050 | 1.0× |
| USB headset with virtual surround (console default) | 0.01 | 0.100 | 0.100 | 0.100 | 10× |
| same | 0.05 | 0.499 | 0.499 | 0.499 | 10× |
| same | 0.2 | 0.986 | 0.986 | 0.986 | 4.9× (near full scale) |
| Default endpoint, Media Foundation player (`MediaPlayer`) | 0.05 | 0.249 | 0.249 | 0.249 | 5× |

Conclusions that the evidence supports:

- The three Vozvi stages agree with each other on every endpoint, so downmix, resampling and the frontend meter add no gain (this also matches the unit tests, which assert unity).
- Two of three endpoints return the generated amplitude unchanged; on the headset endpoint the audio is already about 10× louder, with limiting near full scale, in the packets Windows hands to the loopback client. The amplification therefore happens **before Vozvi decodes the packet**, on that endpoint's path (driver or Windows audio processing for that device, and/or the player). The headset endpoint is the one with a vendor virtual-surround processing entry; the virtual cable endpoints have none. That is circumstantial: **no enhancement was disabled and no driver was isolated, so the driver is not proven to be the cause**.
- The 5× obtained with a different player on the same endpoint is **unexplained** (possibly a different per-application volume); not investigated further within the agreed time budget.

Uncertainty and impact: on that endpoint, loud speech can reach the captured stream near full scale or clipped, which could degrade later STT; on the other endpoints it does not. Vozvi applies no AGC and no correction. Whether STT accuracy is affected is **not measured** (there is no STT in F1).

An earlier version of the amplitude script waited forever for the exit event of a tone process that had already ended (the listener was registered after the process could exit) and buffered its output. Every wait in the current scripts is bounded and progress is streamed.

### Real-hardware device scenarios H01–H06 (tester present)

Original Windows settings were recorded locally before the session (console default: the USB headset; communications default: the USB audio device) and are to be restored by the tester. Endpoints are described by category. Evidence stays outside the repository; only aggregates are committed. The USB audio device was unplugged and replugged by hand; its output was idle, so on it WASAPI loopback delivered **no packets** (see the endpoint sweep): state, session, segment and attempt behaviour is verified there, but **data continuity across a recovery was not exercised on that device**.

| ID | Scenario | Result | Evidence |
|---|---|---|---|
| H01 | Console default changed from the headset to a virtual cable endpoint while capturing the system default | **PASS** | Same session, segment 1 → 2, `recoveries` 0 → 1, one discontinuity marker, the screen named the new output and showed the "Capture recovered" notice. Session totals: 11,552 chunks produced = 11,551 consumed + 0 dropped + 1 discarded; 0 order violations; queue high-water 2 of 150. The recovery was faster than the 0.5 s sampling, so the intermediate state was not sampled |
| H02 | Communications default selected; the communications role was changed | **PASS (with a note)** | Capture followed the communications default to the headset. Two recoveries were recorded within about 8 s: the tester probably used both the main "set default" button and the communications entry, so the second event is likely the second role change; not confirmed. Totals: 12,060 produced = 12,060 consumed, 0 dropped, 0 order violations |
| H03 | Explicit USB endpoint unplugged and replugged | **PASS** on the final build; **defect found and fixed** on the first | Replug after about 1 s: recovered on the same endpoint. Replug after about 5 s on the first build: error after 4.1 s, before the device was back (see Defects). Final build, replug after about 5 s: attempt 1 at 0 s, attempt 2 at +3 s, recovered at attempt 3 (+10 s) on the same endpoint, same session, new segment, `recoveries` 1. Never a fallback to another endpoint |
| H04 | Exhaustion, no automatic restart, manual Retry | **PASS** | Unplugged and left: error `endpointUnavailable` 10.3 s after the loss, after attempt 3. Replugged: no restart for about 30 s (no event). Retry: capture resumed on the same endpoint, same session, `resumes` +1, new segment. Also confirmed on the first build |
| H05 | Pause and Stop during recovery, English and Spanish | **PASS** | English: Pause during recovery → `paused`; replug and wait: stayed paused (no event for 37 s); Resume → capturing, new segment, same session. Spanish: Stop during recovery → `idle`, cleanup `clean`; replug: stayed idle, no new worker |
| H06 | Close the window during a recovery | **PASS** | The process exited with code 0 (confirmed by the observer), no Vozvi or Vozvi-owned WebView2 process remained, 761 polls without a failure, summary complete |

Segment numbers jump during recovery (for example 1 → 4) because each attempt takes the next number whether or not it succeeds; they only increase and are never reused (by design, not a defect).

Resources sampled during the sessions (separately, not a benchmark): Vozvi process working set about 30 MB (maximum 30.6 MB) and CPU below 0.4 % of all logical cores; WebView2 child processes (measured, not assumed) about 360 MB working set (maximum 375 MB) and CPU below 0.7 %. Long idle stretches dominate those averages; the real call was not run, so no CPU/RAM figure exists for a 15-minute call.

### Defects found by the hardware tests

1. **Recovery gave up before a USB endpoint was back** — the three attempts (0, 1 s, 3 s) all ran within 4 s while a USB endpoint needed about 5 s. Fixed: attempts at 0, +3 s and +10 s after the loss, still three attempts and still bounded by the 20 s deadline; regression test `the_default_schedule_outlasts_a_usb_reconnect_and_stays_bounded`; `DEVICE_RECOVERY.md` and ADR 0006 updated. Re-verified on hardware (H03).
2. **Flaky Vitest test** — recorded above and below; open.

### Pending — NOT reported as passed

| ID | Scenario | Why it is pending |
|---|---|---|
| C01 | Authorized real call-audio test, target 15 min | No consenting participant was available; the session was stopped before any call. **Not run; no duration, counters or CPU/RAM exist for it** |
| C02b | Call audio plus an extra system sound on a real call, one Pause/Resume on the call | With C01 |
| P01b | Optional: voice of the tester with monitoring off, silent playback | Not run (stopped by the tester) |

## User-assisted procedure (one session)

Steps 2 to 5 and 8 were run (see above). Steps 6 and 7 (C01/C02b and P01b) remain to be run.

Open the release exe only through `observer.mjs` so counters are recorded without touching the app:

```text
node scripts/audio-validation/observer.mjs src-tauri/target/release/vozvi-desktop.exe <output-prefix>
```

1. Note and keep the current Windows default output and communications default (Settings → System → Sound). Restore them at the end.
2. **H01:** select *System default*, press Start, play a generated or prepared test sound on the console default. Change the Windows console default to another **output** device. Expect: Recovering, then Capturing on the new output, same session number, a new segment, `Automatic recoveries: 1`. Change it back.
3. **H02:** select *Communications default*, Start; change only the **console** default (ignored) and then only the **communications** default (followed).
4. **H03/H04:** select a removable USB output explicitly, Start; unplug it. Expect Recovering with attempts 1 to 3, then an error asking for Retry; no other output is opened. Plug it back in: capture must **not** restart by itself. Press Retry: capture resumes on the same endpoint. Repeat once, plugging it back in **during** recovery (the first seconds): it should recover without Retry.
5. **H05:** during a recovery, press Pause (no restart while paused), Resume; during another recovery press Stop (no late revival). Repeat in Spanish.
6. **C01/C02b:** with all participants informed and agreeing, run a call (prepared English and Spanish sentences, questions, pauses, technical terms, silence) with the call audio on the selected output; Start before speaking; about 15 minutes; once, play one short extra system sound; Pause/Resume once; Stop at the end. Vozvi records nothing; no real interview, no private content.
7. **P01b (optional):** playback silent, microphone monitoring off, speak locally for 30 s: the counters must show silence; no setting is changed.
8. Close the app from its window while capturing once; confirm the observer prints its summary.

Report: the observer's `.summary.json` values (elapsed seconds, events list, totals, queue high-water, CPU/RAM samples) and what was seen on screen. Participants' names and call content are **not** recorded.

## Remaining risks

- Real device changes were exercised with one removable USB endpoint (idle, so without audio data) and the default-role changes between a USB headset and a virtual cable; data continuity across a recovery with a flowing stream was observed only for the default-role change (H01).
- The authorized real call, the extra-system-sound check on a call and the optional microphone-exclusion test were not run.
- Bluetooth, HDMI and other endpoint categories are untested.
- The ~10× level on the USB headset endpoint is located upstream of Vozvi but its cause is not proven; the STT impact is unknown.
- A Vitest UI test is intermittently failing locally (unreproduced under load); CI has passed on every run so far.
- `csp: null` and the WebView2 runtime's own networking are unchanged and remain public-release concerns.
- F2 (STT selection and benchmark) has not started.

## Gate H1 assessment

| Criterion | Verdict | Evidence |
|---|---|---|
| 1. Stable captured audio stream | **PENDING** | Generated-tone runs and the device-change sessions (about 11,500 and 12,000 chunks with real audio, no drops, no order violations, bounded queue, clean lifecycle, recoveries as designed) are stable; the required authorized real call-audio test (target 15 min) has **not** been run |
| 2. No direct microphone capture | **PASS** (technical) | Native output-only guard on real hardware, loopback-only capture API, no microphone API in code, no microphone-consent entry; optional tester-voice test pending |
| 3. No persistent recording by default | **PASS** | No file or network code in the Rust layer; no audio-type files and no Vozvi-owned connections observed in the runs |
| 4. Clear warning about mixed output audio | **PASS** | Bilingual notice beside the controls, asserted by tests |

| F1 activity | Status |
|---|---|
| F1-01, F1-02, F1-03, F1-04 | Complete (merged) |
| F1-05 Device recovery | Merged; validated on real hardware in F1-06 (H01–H06 pass; one defect fixed in this PR) |
| F1-06 Authorized call-audio testing | **PENDING**: needs a real authorized call; generated tones and fakes are not sufficient |

**Gate H1: PENDING (not passed).** Criteria 2, 3 and 4 pass; criterion 1 lacks its real-call evidence. Technical readiness cannot be declared until that call has been run, and formal F1 completion also requires this PR to be reviewed and merged.
