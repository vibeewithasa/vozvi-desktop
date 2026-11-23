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

## Audio device discovery (F1-01)

The device picker only lists playback endpoints and validates a selection. It does not capture microphone or output audio, store or upload audio, download models, call AI providers or read user documents. The only Tauri commands added are `list_output_devices` and `validate_device_selection`; the capability remains `core:default`. Device names come from drivers and are treated as untrusted text (rendered as text only).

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
