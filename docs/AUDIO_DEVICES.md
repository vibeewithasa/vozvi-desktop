# Audio output devices and loopback capture (F1-01, F1-02)

## Roadmap status

| Activity | Scope | Status |
|---|---|---|
| F1-01 | Output device enumeration and selection | Complete |
| F1-02 | Basic native WASAPI Loopback acquisition (explicit start/stop, counters only) | Complete |
| F1-03 | Processing, resampling and buffer pipeline (16 kHz mono, bounded queue; see [AUDIO_PIPELINE.md](AUDIO_PIPELINE.md)) | Complete after merge, no STT |
| F1-04 | Complete capture lifecycle (start, pause, resume, stop; see [CAPTURE_LIFECYCLE.md](CAPTURE_LIFECYCLE.md)) | Complete after merge |
| F1-05 | Device hot-plug, disconnect and automatic recovery (see [DEVICE_RECOVERY.md](DEVICE_RECOVERY.md)) | Implemented in the F1-05 branch |
| F1-06 | Testing with real, authorized call audio | Not implemented |

Gate H1 has not been evaluated.

## Device discovery and selection (F1-01)

Discovery and selection never open, stream, capture or store audio; capture is the separate F1-02 feature below.

## Scope

- Lists active Windows playback (render) endpoints, shows which one Windows treats as the default, lets the user choose "System default", "Windows communications default" or one explicit device, and refreshes on demand.
- Output endpoints only. Capture endpoints (microphones) are not listed and no audio client is ever activated on one. The output-only contract is enforced at the native boundary: esolve_device reads IMMEndpoint::GetDataFlow and the device state **before** handing a device out, and rejects anything that is not an active eRender endpoint (invalidEndpoint for an input endpoint, endpointUnavailable for an inactive or missing one). Malformed endpoint IDs (empty, blank, control characters, over 512 characters) are rejected before any native call and also return invalidEndpoint. There is never a fallback to another endpoint. One ignored real-Windows test enumerates an input endpoint ID (a property read only) and checks that the resolver rejects it without activating anything.
- The selection lives in frontend memory and is lost on restart. There is no persistence (no SQLite or settings file) until a separate design decision.
- The interface language, this selection and the future interview transcription language are three independent settings.

## Windows API and roles

Native Rust through the `windows` crate (Core Audio): `IMMDeviceEnumerator::EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)` for the list, `GetDefaultAudioEndpoint(eRender, role)` for defaults, `IMMDevice::GetId` for the endpoint ID and the `PKEY_Device_FriendlyName` property for the name. COM is initialized per call on a worker thread (multithreaded apartment) and released afterwards; genuine initialization failures are returned as errors, and `RPC_E_CHANGED_MODE` (thread already in another apartment mode) is tolerated without uninitializing COM that this call did not initialize. Unsafe code is limited to those interop calls in `src-tauri/src/audio_devices.rs`; no COM pointer crosses IPC.

Windows has separate default roles, and the development machine has different console and communications endpoints, so both are offered explicitly:

- **System default** uses the **`eConsole`** role: the device Windows sound settings call "Default Device".
- **Windows communications default** uses the **`eCommunications`** role ("Default Communications Device"). It is reported separately and never assumed equal to the console default. If Windows has no communications device, the option is shown as unavailable (disabled) and the console device is never substituted.
- `eMultimedia` is not queried; Windows normally keeps it equal to the console default.

Meeting applications do not always use the Windows communications default (many follow their own output setting). The UI therefore tells the user to select the output the meeting app actually plays through; selecting an explicit device is the unambiguous choice.
## IPC contract

Commands are registered in `src-tauri/src/lib.rs`. No raw audio, filesystem or network access is exposed, and the Tauri capability stays `core:default`.

| Command | Argument | Returns |
|---|---|---|
| `list_output_devices` | none | `{ devices: [{ id, name, isDefault }], defaultId, communicationsId }` (`defaultId` and `communicationsId` are `null` when not an active device) |
| `validate_device_selection` | `{ kind: "systemDefault" }`, `{ kind: "communicationsDefault" }` or `{ kind: "endpoint", id }` | `systemDefaultAvailable`, `systemDefaultUnavailable`, `communicationsDefaultAvailable`, `communicationsDefaultUnavailable`, `endpointAvailable` or `endpointUnavailable` |

Both are async and run enumeration on a worker thread, so the UI never blocks. Errors are returned as English developer-facing strings; the UI shows a localized generic message instead.

## Selection semantics

- **System default** (`eConsole`) and **communications default** (`eCommunications`): "use whatever Windows' default for that role is when a capture session starts". Resolved IDs are shown for information only and are never stored as the selection.
- **Explicit endpoint**: a specific endpoint ID, validated against the currently active devices. If the chosen device disappears the UI keeps it selected, labelled unavailable, until the user chooses another output; there is no silent fallback to System default.
- A default that is not an active device is treated as no default (`systemDefaultUnavailable`).
- Windows device-change notifications refresh the list in place ([DEVICE_RECOVERY.md](DEVICE_RECOVERY.md)); the user can still refresh manually. An explicit device that disappears stays selected and is shown as unavailable until another output is chosen; it is no longer replaced by the system default.

## Loopback capture (F1-02, diagnostic increment)

An explicit **Start capture** button begins a WASAPI Loopback capture of the selected output; **Pause**, **Resume** and **Stop** control the session (see [CAPTURE_LIFECYCLE.md](CAPTURE_LIFECYCLE.md), which supersedes the lifecycle and IPC description below where they differ). Nothing runs before the click and there is no background recorder. It is a diagnostic: it proves frames arrive and reports counters, nothing more. There is no STT, no AI call, no persistence and no microphone.

### Native implementation (`src-tauri/src/loopback.rs`)

- A dedicated worker thread owns all COM objects: it initializes COM (MTA), resolves the endpoint, activates `IAudioClient`, reads the real mix format with `GetMixFormat`, calls `Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 200 ms)` on the render endpoint, takes `IAudioCaptureClient` and starts the stream. Only `eRender` endpoints are used; `eCapture` and the microphone are never opened.
- **Endpoint resolution at start:** `systemDefault` resolves `eConsole`, `communicationsDefault` resolves `eCommunications`, `endpoint` resolves the ID with `IMMDeviceEnumerator::GetDevice` and requires it to be active. It never falls back to another device: failures are returned as `noDefaultDevice`, `endpointUnavailable` or `startFailed`.
- **Format:** the real endpoint mix format is read and validated before the stream is created (including valid bits and channel mask for extensible formats). Unsupported or inconsistent layouts fail the start with `unsupportedFormat` instead of being interpreted; supported layouts, downmix and resampling are in [AUDIO_PIPELINE.md](AUDIO_PIPELINE.md).
- **Reading:** the worker polls every 10 ms (so a stop request is noticed even when the device is silent, because loopback delivers no packets while nothing plays). Each packet is read with `GetBuffer`/`ReleaseBuffer` in matched pairs, flagged `SILENT` buffers are not read and count as zero level, and `DATA_DISCONTINUITY` buffers are counted.
- **Processing:** each packet goes through the native pipeline (decode, downmix, 16 kHz resampling, 20 ms chunks, bounded queue, diagnostic consumer) and is discarded; only counters and a peak level are kept. Audio is never stored, logged, uploaded or sent through IPC.
- **Lifecycle and concurrency (segment engine):** `CaptureController` owns one capture *segment* and is driven by the session controller in `src-tauri/src/session.rs`; it keeps a small state machine (`Idle`, `Starting`, `Active`, `Stopping`, `Lingering`) under one short-held lock; the long waits (stream readiness, joining the worker) happen outside it, so `stop` is never blocked behind initialization. Every start creates a fresh per-session record that only its own worker writes to, so a stale worker can never overwrite a newer session. At most one worker owns the device: a second or concurrent start returns `alreadyRunning`, concurrent stops are safe and idempotent, and a stop during initialization cancels the start. A failure after the stream is ready makes the worker release everything itself and the status shows `error` until the user acts.
- **Bounded shutdown:** a stop signals the worker and waits at most 3 s (start waits at most 10 s for readiness). If the worker is stuck in a driver call and does not return, the controller does **not** claim the device is released: the status is `error` with `shutdownIncomplete`, no new capture can start, and the handle is kept (never detached or force-terminated, because the worker thread must free its own COM objects). It is reaped as soon as the driver call returns; if it never does, only ending the process releases it. The one exception is dropping the controller itself with a worker still stuck, which abandons the thread explicitly and counts it (see [CAPTURE_LIFECYCLE.md](CAPTURE_LIFECYCLE.md#dropping-a-controller-with-a-stuck-worker)). App exit also stops the worker with the same bounded wait.
- **Buffer safety:** the mix-format metadata is validated before any byte is interpreted (non-zero rate, channels and block size, block size consistent with channels and sample size); packet sizes are checked and capped; every `GetBuffer` is released exactly once through a drop guard, so an early return or panic cannot leak a packet; non-finite float samples are ignored.

### IPC

Commands `start_capture`, `pause_capture`, `resume_capture`, `stop_capture` and `capture_status` return a `SessionStatus`; the full contract (states, session and segment metadata, counters, error codes) is in [CAPTURE_LIFECYCLE.md](CAPTURE_LIFECYCLE.md#ipc-contract). `stats.level` is the peak (0..1) of the mono mix since the previous read, or `null` when no audio arrived since then. `PipelineStatus` is described in [AUDIO_PIPELINE.md](AUDIO_PIPELINE.md). The UI polls `capture_status` every 500 ms while a session exists. While a session exists (including paused), the device list is locked.

### Privacy and the mixed-audio notice

Loopback captures the **entire output mix** of the device: the interviewer, music, notifications, videos and any other app sound, and also the user''s own voice if it is routed to that output (for example monitoring, sidetone or conferencing software). The UI shows this notice in English and Spanish next to the controls. Nothing here claims the microphone can never appear indirectly.

### Known limitations of the diagnostic

- A silent endpoint delivers no frames, so frame counts stay at 0 until something plays on it.
- Counters and level are not a quality measurement and say nothing about intelligibility.
- Capture follows the endpoint chosen at start (and re-resolves it on resume); during an active session a default-role selection follows its Windows role and a lost output is recovered with bounded attempts (F1-05, see [DEVICE_RECOVERY.md](DEVICE_RECOVERY.md)).
- The WASAPI buffer is 200 ms and the worker polls every 10 ms; no end-to-end latency has been measured.
## Tests

- Rust, loopback (`loopback.rs`): buffer analysis (float32, PCM16/24/32, silent and discontinuity flags, unsupported format, out-of-bounds safety, non-finite samples), statistics accounting and saturation, format-metadata validation and the controller lifecycle with fake sources: start, duplicate and concurrent starts (exactly one capture, never two workers), concurrent stops, stop during initialization, start timeout with an unresponsive worker (`shutdownIncomplete`, no new start until it ends), stale-session isolation, restart, start failures, failure after ready, drop. One real-hardware test is `#[ignore]`.
- Rust (`audio_devices.rs`): mapping, default detection, missing default, inactive default, empty list, explicit and invalid IDs, console versus communications (different, same, and no communications device), JSON contract. One real-Windows test is `#[ignore]` because its result depends on the machine: `cargo test --manifest-path src-tauri/Cargo.toml -- --ignored`.
- Frontend (`src/audio/CapturePanel.test.tsx`): explicit start only, selection sent, live counters and level, unavailable level, stop, localized recoverable errors, recovery, native failure, Spanish and keyboard use.
- Frontend (`src/audio/OutputDevicePicker.test.tsx`): loading, default marking, explicit selection and return to default, keyboard operation, refresh, vanished device, empty and error states, calls-device note, Spanish rendering. Translation completeness is covered in `src/App.test.tsx`.
- CI runs the Rust tests (without the ignored one) and the frontend tests. CI does not exercise real audio devices.

## Manual Windows verification (F1-01 and F1-02)

1. Build and run: `powershell -File scripts\dev\vozvi.ps1 build -Variant vulkan -Publish`, then open `..\dist-local\vozvi-desktop.exe` (see [STORAGE.md](STORAGE.md)).
2. The language buttons are at the top right, visible without scrolling at the default window size. The "Audio output" section lists your active playback devices; "System default" and "Windows communications default" name the current device for each role (they may differ), and the console default device also shows "(Windows default)".
3. Choose another device, then return to "System default". Use the arrow keys on the radio group to confirm keyboard operation.
4. Change the Windows default in Sound settings, press "Refresh devices" and confirm the label follows it.
5. Disable the device you selected in Sound settings, press "Refresh devices" and confirm the notice and the fall back to System default.
6. Switch the interface language and confirm the section is translated.
7. Capture check (F1-02, F1-04): select the output that will play authorized test audio, press "Start capture", play a short known sound, and confirm the frame count rises and the signal level responds; press "Pause capture", confirm the state reads paused and the session frame total stops rising while the sound keeps playing; press "Resume capture" and confirm a new segment with the total rising again; press "Stop capture" and confirm it returns to "Not capturing". Press start and stop again. Confirm the app is absent from the Windows microphone-use indicator. Do not use real interview audio.

Machines with a single playback device can only verify steps 2, 3 (default only) and 6.

## Known limitations

- Windows only; other platforms return an error and are unsupported.
- No persistence of the selection.
- Friendly names come from the driver and may be long or duplicated.
- The `csp: null` issue in [SECURITY.md](SECURITY.md) is unrelated to this feature and remains release-blocking.
