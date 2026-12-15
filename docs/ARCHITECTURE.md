# Desktop architecture

Vozvi runs on Windows 11 x64. The Obsidian interface uses React and TypeScript in Tauri WebView2. Native Rust services own capture, speech recognition, settings and provider connections.

```mermaid
flowchart LR
    Audio["Selected Windows playback endpoint"] --> Capture["WASAPI capture and device recovery"]
    Capture --> Queue["Bounded 16 kHz mono queue"]
    Queue --> Speech["Whisper transcription and voice activity detection"]
    Speech --> Session["Session and question handling in Rust"]
    UI["Obsidian WebView2 interface"] <-->|Tauri IPC| Session
    Session <-->|Read and write| Settings["Local settings and context protected by DPAPI"]
    Session -->|Authorized request| Provider["User-selected external provider"]
    Provider -->|Streamed text| Session
```

## Capture and speech

The session controller owns Start, Pause, Resume and Stop. WASAPI opens render endpoints. Explicit device selections and Windows console and communications defaults are supported. The recovery supervisor uses bounded attempts and marks discontinuities when a segment restarts. The frontend receives status and transcribed text through separate paths. See [the audio pipeline](AUDIO_PIPELINE.md), [capture lifecycle](CAPTURE_LIFECYCLE.md), [device recovery](DEVICE_RECOVERY.md) and [speech recognition](SPEECH_RECOGNITION.md).

## Sessions and data

- Rust keeps the live conversation in memory and exposes snapshots to the main and floating windows. See [session history](CONVERSATION_HISTORY.md).
- Local settings, document excerpts and account credentials use Windows DPAPI. The WebView uses browser storage for UI preferences and onboarding progress.
- Users select what context is eligible for sharing. Rust builds requests and handles streaming. The provider receives the authorized text and applies its own data policies.
- The interface language, spoken language and AI response language are separately configurable. The UI ships with English and Spanish translations.
- Vozvi runs as a standalone desktop application. Provider traffic goes directly to the selected provider.

## Source layout

| Location | Responsibility |
| --- | --- |
| `src/shell`, `src/styles`, `src/i18n` | Obsidian UI, onboarding, and English and Spanish resources |
| `src/audio`, `src/assistant`, `src/documents` | Capture controls, answer views, and document import |
| `src-tauri/src/loopback.rs`, `session.rs`, `device_events.rs` | Native capture, segment lifecycle and endpoint recovery |
| `src-tauri/src/local_speech.rs`, `turns.rs`, `conversation.rs` | Transcription, question handling and session state |
| `src-tauri/src/local_settings.rs`, `local_provider.rs`, `chatgpt/` | Local encrypted settings and external connectors |

See [security](SECURITY.md), [testing](TESTING.md), [storage](STORAGE.md) and [architecture decisions](DECISIONS/).
