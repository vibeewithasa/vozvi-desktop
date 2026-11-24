# Desktop architecture

This document separates what **exists today** from what is **approved but not implemented**. Do not read a planned module as existing code.

The remote backend lives in the sibling repository [vozvi-api](https://github.com/vibeewithasa/vozvi-api).

## Implemented today

| Area | State |
|---|---|
| Shell | Tauri 2 (Rust) with one window titled "Vozvi" |
| Frontend | React 19, TypeScript, Vite |
| Platform baseline | Windows 11 x64 |
| IPC demonstration | Rust command `app_info` returns the app name and version; the frontend shows it as the status line |
| Localization | English (`en`) and Spanish (`es`) interface; first-launch language choice; runtime switching |
| Preference storage | Only the interface locale, in WebView `localStorage` under `vozvi.ui.locale` |
| Audio output devices (F1-01) | Native Core Audio enumeration of active playback endpoints, "System default" (console), "Windows communications default" or explicit device selection (in memory), manual refresh; see [AUDIO_DEVICES.md](AUDIO_DEVICES.md). Discovery only, no audio is captured |
| Loopback capture (F1-02) | Explicit start/stop of a native WASAPI Loopback capture on the selected output (shared mode, dedicated worker thread). Diagnostic only: counters and a coarse level, no audio leaves the native layer; see [AUDIO_DEVICES.md](AUDIO_DEVICES.md) |
| Audio pipeline (F1-03) | Native decode, mono downmix, 16 kHz streaming resampling (rubato), 20 ms chunks and a bounded 3 s drop-oldest queue feeding a diagnostic consumer; see [AUDIO_PIPELINE.md](AUDIO_PIPELINE.md). No STT |
| Capture session lifecycle (F1-04) | A native `SessionController` (idle, starting, capturing, pausing, paused, resuming, stopping, error) above the loopback segment engine: pause releases the native capture and discards queued audio, resume starts a new segment on the originally selected output with a discontinuity marker, stop ends the session; see [CAPTURE_LIFECYCLE.md](CAPTURE_LIFECYCLE.md) |
| Device recovery (F1-05) | A Core Audio endpoint-notification monitor (callbacks only set a flag) wakes a session supervisor that follows a default-role selection while capturing and recovers a lost output with bounded attempts; the resolved endpoint ID stays native and the output-only contract is enforced natively; see [DEVICE_RECOVERY.md](DEVICE_RECOVERY.md) |
| Tests | Vitest (79 tests: localization, device picker, capture panel) and Rust unit tests (189, plus four ignored real-Windows tests) |
| CI | GitHub Actions on a Windows runner (`.github/workflows/ci.yml`) |

Source layout:

- `src/` React app. `src/i18n/` holds the typed translations, storage helper, provider and language picker.
- `src-tauri/` Rust crate, `tauri.conf.json` and the capability file (`core:default`, `main` window only).

There is no audio capture, speech-to-text, database, secret storage, AI connector, authentication, overlay or interview session code.

## Approved but not implemented

- Beyond the diagnostic capture, the audio pipeline, the session lifecycle and device recovery: real call-audio testing (F1-06). Device selection (F1-01), basic loopback acquisition (F1-02), the normalization pipeline (F1-03), the start/pause/resume/stop lifecycle (F1-04) and device-change recovery (F1-05) exist; the selection is not persisted and no STT consumes the audio.
- Local streaming speech-to-text (STT). Moonshine is a **candidate** pending comparative benchmarks; alternatives are also candidates. No engine is selected.
- Local persistence with SQLite (`rusqlite`).
- OS-native secret storage for user-provided credentials.
- User-authorized external AI connectors.
- A floating interview overlay.
- Interview sessions.
- Sign-in against the Vozvi backend (identity is planned on the backend side; see the API repository).

## Planned separation of concerns

```text
Desktop UI (React)            presentation and user controls only
        |  Tauri IPC (typed commands and events)
Native Rust services          orchestration, validation, permissions
   |- Audio capture           WASAPI Loopback on the selected playback device
   |- Local STT               runs on the user's machine
   |- Local persistence       SQLite for sessions and personal context
   |- AI connections          only to providers the user enabled
        |
Remote Vozvi backend          accounts and entitlements only (sibling repository)
```

Rules for the planned design:

1. The UI never touches raw audio or credentials; it talks to Rust through IPC.
2. Audio stays in the native layer. Raw audio is not stored or uploaded by default.
3. External AI traffic is opened only by native services, only after explicit user enablement.
4. The backend receives the minimum needed for accounts and entitlements, not CVs, audio or transcripts.

## Interface language versus interview language

These are two independent preferences.

- **Interface locale** (implemented): the language of Vozvi's own screens. English or Spanish. Stored locally. Missing translations fall back to English.
- **Interview transcription language** (planned): the language spoken in the captured audio, Spanish or English, configured per interview or session. It must never be derived from the interface locale and must not change it.

## Audio and privacy contract (planned, not implemented)

The future capture engine will:

- Use WASAPI Loopback on the **playback device the user selects**.
- Capture the **full output mix** of that device. This can include the interviewer, music, notifications, videos and any other software audio. No per-application isolation is required.
- Not deliberately capture the local microphone. Locally spoken audio can still appear if it is routed into the selected output, for example through monitoring, sidetone or software. Vozvi cannot promise the user's voice will never appear.
- Not store or upload raw audio by default.
- Run STT locally. When the user enables an external AI provider, selected transcript text and authorized context may be sent to that provider.

User controls: explicit start, pause, resume and stop of capture (implemented in F1-04), a clear notice that the output mix is captured and a visible capture state exist; an easy way to disable external AI is planned. Planned failure handling: if the device disappears or capture fails, stop cleanly, tell the user and allow recovery without losing local data.

Data minimization applies throughout: collect and transmit only what a feature needs. Consent notices do not remove legal obligations; recording and consent rules vary by jurisdiction and are the user's responsibility. No legal review has been done.

## Overlay limitation

The planned overlay cannot be guaranteed invisible to screen sharing or recording software. Do not promise invisibility in the product or documentation.

## Architecture decisions

See [docs/DECISIONS](DECISIONS/):

- [0001 Windows-first desktop with Tauri 2 and Rust](DECISIONS/0001-windows-first-tauri-rust.md)
- [0002 Full-output WASAPI Loopback capture contract](DECISIONS/0002-wasapi-loopback-full-output.md)
- [0003 Local STT and local-first sensitive data](DECISIONS/0003-local-stt-and-local-first-data.md)
- [0004 Independent interface localization and interview language](DECISIONS/0004-independent-interface-and-interview-language.md)
- [0005 Pause releases the native capture resources](DECISIONS/0005-pause-releases-capture-resources.md)
- [0006 Bounded, user-intent-first device recovery](DECISIONS/0006-bounded-device-recovery.md)

Related documents: [SECURITY.md](SECURITY.md), [TESTING.md](TESTING.md).
