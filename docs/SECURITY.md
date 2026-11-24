# Desktop security notes

Status: bootstrap application. **Not suitable for distribution.** This document records current facts and planned controls; planned controls are not implemented unless stated.

## Known issue: Tauri CSP is `null`

`src-tauri/tauri.conf.json` sets `app.security.csp` to `null`. This is a temporary limitation of the bootstrap app, **not an approved production policy**.

During F0-04 a restrictive policy was tried (`default-src 'self'`, `connect-src ipc: http://ipc.localhost`, `img-src 'self' data:`, `style-src 'self' 'unsafe-inline'`, plus a development policy for Vite HMR). In the release build the app rendered and IPC worked, but the language buttons stopped responding to clicks. The same build with `csp: null` worked. The cause was not diagnosed and the issue is **unresolved**.

Mitigating facts today: the frontend loads no remote scripts or pages (the only URL is the local dev server at `http://localhost:1420`), and the only capability is `core:default` for the `main` window.

Acceptance criteria for a future fix. All must hold:

1. A restrictive policy suited to the app, without `unsafe-eval` and with no remote script origins.
2. React interactions work (language selection and switching).
3. Tauri IPC works (`app_info`).
4. The production build (`tauri build --no-bundle`) works.
5. The development experience (`tauri dev` with HMR) works.
6. Relevant tests or a reproducible smoke verification are documented, including a click-through of the language buttons.

This is a **release-blocking** security concern: a CSP fix is required before any public release.

## Data and trust boundaries

- **Local-first personal data.** CVs, professional profiles and transcripts are intended to stay on the user's machine by default. Retention and deletion policies are not designed yet.
- **Raw audio** is processed locally and is not persisted or uploaded by default.
- **External AI providers** are a trust boundary. Only after the user enables a provider may selected transcript text and authorized context be sent to it. The provider's own terms and retention apply. Users must be able to see what is sent and turn the provider off.
- **Vozvi backend** (planned) receives only account and entitlement data. See the API repository's security notes.
- **Credentials.** User-provided API keys are planned to live in OS-native secure storage (Windows Credential Manager or equivalent), never in `localStorage`, plain files or source control. Not implemented.
- **Authentication and authorization.** Not implemented. Planned assumptions: identity is verified by the backend through WorkOS AuthKit, subject to verifying the native-client flow; the desktop treats backend responses as untrusted input and validates them.

## Audio device discovery (F1-01) and loopback capture (F1-02)

Device discovery only lists playback endpoints and validates a selection. Loopback capture is a separate, explicit, diagnostic action:

- It starts only after the user presses "Start capture" and stops on "Stop capture", on error or when the app exits. "Pause capture" ends the current native capture and discards queued audio; "Resume capture" re-resolves the originally selected output and never switches devices. There is no background recorder (lifecycle: [CAPTURE_LIFECYCLE.md](CAPTURE_LIFECYCLE.md)).
- It reads only `eRender` endpoints with the loopback flag; the microphone (`eCapture`) is never opened, and no deliberate microphone capture exists. The mix can still contain the user's voice if it is routed to the output.
- Raw audio stays in native memory: it passes through the processing pipeline (a bounded 3 s queue and a diagnostic consumer that drops it) and is reduced to counters and a peak level. It is never written to disk, logged, uploaded or sent through IPC; the frontend only receives counters. See [AUDIO_PIPELINE.md](AUDIO_PIPELINE.md).
- No STT, model download, AI provider or document access is involved.
- IPC commands: `list_output_devices`, `validate_device_selection`, `start_capture`, `pause_capture`, `resume_capture`, `stop_capture`, `capture_status`; the status carries counters, state, session numbers and the friendly name of the active output only, never samples or device IDs. The native layer also emits a payload-free `devices-changed` event. Every endpoint is checked natively to be an active render endpoint (`IMMEndpoint::GetDataFlow`) before any audio client is activated, so an input device can never be opened, and automatic device recovery never substitutes another endpoint ([DEVICE_RECOVERY.md](DEVICE_RECOVERY.md)). The capability remains `core:default`.
- Device names come from drivers and are rendered as text only. Error `detail` strings are developer-facing and contain no audio or device IDs.
- The user must be told the whole output mix is captured; the UI shows a bilingual notice. Recording and consent rules vary by jurisdiction; no legal review has been done.

## Untrusted content

Transcripts, web content, documents and AI responses are untrusted input. Render them as text, never as HTML (the code base must avoid `dangerouslySetInnerHTML`), validate IPC arguments in Rust, and never let model output trigger commands, file access or network calls without explicit user action.

## Logging and diagnostics

Do not log secrets, tokens, raw audio, transcripts or CV content. Diagnostic data should contain only technical metadata (versions, error codes, timings). Developer-facing logs and errors are written in English.

## Overlay and screen sharing

The planned overlay cannot be guaranteed invisible to screen sharing or recording tools. Do not claim otherwise.

## CI and repository security

- Workflows request only `contents: read`, use no secrets, no `pull_request_target` and no deployment jobs.
- Actions are pinned to commit SHAs.
- Never commit secrets, `.env` files, local agent settings or build output (see `.gitignore` and `AGENTS.md`).
- GitHub Actions runs on GitHub Free. The account-level Actions budget is USD 0; do not raise it.

## Before any distribution

A security review is required first. At minimum: resolve the CSP issue, review Tauri capabilities and permissions, audit dependencies (npm and cargo), review code signing and update strategy, and review privacy and consent wording with qualified advice. None of this has been done.
