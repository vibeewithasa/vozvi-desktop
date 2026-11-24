# vozvi-desktop

Vozvi desktop application: interview assistance through output-audio capture, local transcription (ES/EN) and a connection to the AI chosen by the user.

## Approved stack

- Tauri 2, Rust, React 19, TypeScript and Vite
- Native Windows 11 x64; future capture with WASAPI Loopback
- Local ES/EN speech-to-text (Moonshine is a candidate pending benchmark)
- Future local persistence: SQLite (rusqlite)
- UX: Quiet Utility

## Status

Foundation (F0) is complete and F1-01 adds Windows audio **output device discovery and selection** F1-02 a **diagnostic WASAPI Loopback capture** with explicit start/stop (see [docs/AUDIO_DEVICES.md](docs/AUDIO_DEVICES.md)) and F1-03 a **bounded 16 kHz mono processing pipeline** (see [docs/AUDIO_PIPELINE.md](docs/AUDIO_PIPELINE.md)) next to the English/Spanish localization baseline. A single "Vozvi" window queries the Rust backend (`app_info`) and lists playback devices. The capture only reports counters: audio is never stored, uploaded or sent to the UI, and there is no STT, SQLite, AI connector or authentication. F1-04 to F1-06 are not implemented.

## Localization

- Supported interface languages: English (`en`) and Spanish (`es`).
- On first launch the user chooses a language; the choice is stored in WebView `localStorage` under `vozvi.ui.locale`. An invalid stored value triggers the selection screen again; missing translations fall back to English.
- A temporary language control stays on the main screen until the Settings screen (F4).
- Strings live in `src/i18n/translations.ts`. The interface language is independent of the interview transcription language.

## Requirements

- Node >= 22.12 (tested with 22.16)
- pnpm 10.34.9 through corepack (pinned in `packageManager`, no global install needed): use `corepack pnpm ...`
- Rust stable, target `x86_64-pc-windows-msvc`
- Visual Studio Build Tools (Desktop C++ and Windows SDK) and WebView2 Runtime

## Development

```powershell
corepack pnpm install
corepack pnpm tauri dev                  # run in development mode
corepack pnpm lint                       # ESLint
corepack pnpm typecheck                  # TypeScript
corepack pnpm test                       # Vitest (localization tests)
corepack pnpm build                      # frontend production build
corepack pnpm tauri build --no-bundle    # release binary, no installer
cargo fmt --check --manifest-path src-tauri/Cargo.toml
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml
```

CI (`.github/workflows/ci.yml`) runs the same checks on a Windows runner for pull requests to `main`.

## Security notes

- The Tauri CSP is currently `null` (not hardened). A restrictive CSP (`default-src 'self'`, `connect-src ipc: http://ipc.localhost`, plus a `devCsp` for Vite HMR) was tried in F0-04: the app rendered and IPC worked, but the language buttons stopped responding to clicks in the release build, and the cause was not diagnosed. Hardening must be resolved before any production release.

## Documentation

- [Architecture](docs/ARCHITECTURE.md): implemented versus planned, audio and privacy contract.
- [Security](docs/SECURITY.md): known issues (including the CSP), data boundaries, acceptance criteria.
- [Audio pipeline](docs/AUDIO_PIPELINE.md): normalization, resampling, bounded queue and consumer interface (F1-03).
- [Capture lifecycle](docs/CAPTURE_LIFECYCLE.md): session state machine, pause/resume/stop contracts, ownership and shutdown (F1-04).
- [Device recovery](docs/DEVICE_RECOVERY.md): device monitor, role following, bounded recovery and output-only validation (F1-05).
- [Audio devices](docs/AUDIO_DEVICES.md): output device discovery and selection (F1-01), contract and manual verification.: commands, coverage, manual checklist.
- [Git workflow](docs/GIT_WORKFLOW.md): branch and PR policy, local safeguard, secret-review checklist.
- [STT benchmark protocol](docs/STT_BENCHMARK.md): how local STT candidates will be compared (protocol only).
- [Decisions](docs/DECISIONS/): architecture decision records.
- Backend: [vozvi-api](https://github.com/vibeewithasa/vozvi-api).

## Contributing

See [AGENTS.md](AGENTS.md). Engineering content is written in English.