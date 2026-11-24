# Audio validation protocol and evidence (F1-06)

Status: **in progress.** Everything that could be verified without another person or a change to the machine's audio settings is recorded below with real results. The scenarios that need the tester to change a Windows audio setting, unplug a device or run a consenting call are **PENDING** and are not reported as passed. Gate H1 is assessed at the end; it is **not** declared passed.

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
| `scripts/audio-validation/observer.mjs` | **Passive** observer for the manual sessions: launches the release exe with a local DevTools port and records only non-sensitive counters (state, segment, recoveries, frame and chunk counts, queue high-water, order violations) plus approximate process CPU and working set every 10 s. It never starts, pauses or stops anything; the tester uses the app buttons. |

Measurement notes: CPU is the app process's `TotalProcessorTime` delta divided by wall time and logical cores; memory is its working set. Both are **sampled observations, not benchmark results**, and exclude the WebView2 child processes.

Counter invariant for a completed segment, and for the session totals after a stop or pause: `chunksProduced = chunksConsumed + chunksDropped + chunksDiscarded`. Silence is delivered as ordinary chunks (it is not dropped). The resampler has a fixed start-up delay (about 15 ms), so a live segment can momentarily show produced above consumed; chunks still queued when a segment ends are counted as *discarded*.

## Environment of the evidence below

| Item | Value |
|---|---|
| Windows | 11 Home, build 26200, x64 |
| CPU / RAM | 8-core desktop CPU (16 logical), 31 GB |
| App | Vozvi 0.1.0, release build (`tauri build --no-bundle`) |
| Tested commit | `2c7a588` (release exe built from it; later commits only add this document) |
| Output endpoints (active, render) | 4: a USB headset with a virtual-surround driver (Windows console default), a USB audio device with a headphone/speaker output, and two virtual audio cable endpoints (2-channel and 16-channel). The communications default is a different endpoint from the console default. |
| Source format | 48 kHz, 2 channels, float32 on every endpoint (shared-mode mix format) |
| Not available | A Bluetooth output and HDMI/monitor audio were **not** used: Bluetooth hardware is not present, so Bluetooth is NOT TESTED |

## Results

### Automated (CI) and local gates

| Check | Result |
|---|---|
| Rust unit tests | **PASS**: 189 passed, 4 real-hardware tests ignored by default |
| The 4 ignored real-Windows tests (`--ignored`) | **PASS**: enumeration, one-second loopback start/stop, input endpoint rejected without activating a client, monitor registers and unregisters |
| Vitest | **PASS**: 79 passed |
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
- Observation to explain, not a verdict: on the default endpoint the captured peak was about ten times the generated amplitude (0.01 → 0.10, 0.05 → 0.50, 0.2 → clipped at 0.99) and scaled consistently across those three. The pipeline applies no gain (unit tests assert unity), so the factor comes from upstream of Vozvi (the endpoint's driver or Windows audio processing, or the generating player). It does not affect the structural checks above; compare on another endpoint during H01.

### Pending (needs the tester) — NOT reported as passed

| ID | Scenario | Why it is pending |
|---|---|---|
| H01 | Console default change while capturing | Requires changing the Windows console default |
| H02 | Communications default follows only its role | Same |
| H03 | Explicit removable endpoint disconnect / reconnect | Requires unplugging a USB endpoint not used by anything else |
| H04 | Exhaustion, reconnect, no automatic restart, manual Retry | Same |
| H05 | Pause / Stop during recovery, English and Spanish | Needs a real recovery in progress |
| C01 | Authorized real call-audio test, target 15 min | Needs a conferencing application and consenting participants |
| C02b | Call audio plus an extra system sound on a real call | With C01 |
| P01b | Optional: voice of the tester with monitoring off, silent playback | Needs the tester |

## User-assisted procedure (one session)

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

- Hardware recovery paths are verified with a fake device world and, so far, not with real device changes.
- Bluetooth, HDMI and other endpoint categories are untested.
- The unexplained input-level factor on the default endpoint (above) is an observation, not understood.
- `csp: null` and the WebView2 runtime's own networking are unchanged and remain public-release concerns.
- F2 (STT selection and benchmark) has not started.

## Gate H1 assessment

| Criterion | Verdict | Evidence |
|---|---|---|
| 1. Stable captured audio stream | **PENDING** | Generated-tone runs are stable (no drops, no order violations, bounded queue, clean lifecycle); the required authorized real call-audio test (target 15 min) and the physical device-change tests have not been run |
| 2. No direct microphone capture | **PASS** (technical) | Native output-only guard on real hardware, loopback-only capture API, no microphone API in code, no microphone-consent entry; optional tester-voice test pending |
| 3. No persistent recording by default | **PASS** | No file or network code in the Rust layer; no audio-type files and no Vozvi-owned connections observed in the runs |
| 4. Clear warning about mixed output audio | **PASS** | Bilingual notice beside the controls, asserted by tests |

| F1 activity | Status |
|---|---|
| F1-01, F1-02, F1-03, F1-04 | Complete (merged) |
| F1-05 Device recovery | Merged; real hotplug/default-change not yet validated on hardware (H01–H05 pending) |
| F1-06 Authorized call-audio testing | **PENDING**: needs a real authorized call; generated tones and fakes are not sufficient |

**Gate H1: not passed.** Technical readiness cannot be declared until criterion 1 has its real-call evidence. Formal completion also requires this PR to be reviewed and merged.
