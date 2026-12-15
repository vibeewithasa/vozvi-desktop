# vozvi-desktop

Vozvi desktop application: interview assistance through output-audio capture, local transcription (ES/EN) and a connection to the AI chosen by the user.

## Approved stack

- Tauri 2, Rust, React 19, TypeScript and Vite
- Native Windows 11 x64; future capture with WASAPI Loopback
- Local ES/EN speech-to-text (Moonshine is a candidate pending benchmark)
- Future local persistence: SQLite (rusqlite)
- UX: Quiet Utility

## Status

The personal Windows build captures playback with WASAPI and transcribes locally with Whisper in Spanish or English. Choose between a Chat Completions connection and using an eligible ChatGPT plan. It supports optional professional and job context, custom presentation instructions, session memory and a floating response window. [Personalized local assistance](docs/PERSONALIZED_LOCAL_AI.md) · [Sign in with ChatGPT](docs/SIGN_IN_WITH_CHATGPT.md)

## Localization

- Supported interface languages: English (`en`) and Spanish (`es`).
- On first launch the user chooses and confirms a language. WebView `localStorage` records it under `vozvi.ui.locale` and records setup progress separately under `vozvi.ui.onboarding`. Relaunching resumes unfinished setup. A saved language without a setup record opens setup. An invalid language returns to the language picker.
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

### Local builds, models and the application folder

Build, publish and check through `scripts\dev\vozvi.ps1` (see [Storage](docs/STORAGE.md)); it builds into `C:\Projects\Vozvi\gt`, not into this repository, and publishes to `C:\Projects\Vozvi\dist-local`. Run `dist-local\vozvi-desktop.exe` (Vulkan) or `dist-local\vozvi-desktop-cpu.exe`. The AI models live once in `dist-local\models` and are never downloaded automatically.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\dev\vozvi.ps1 storage
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\dev\vozvi.ps1 build -Variant vulkan -Publish
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\dev\clean.ps1          # dry run
```

## Security notes

- The release WebView uses a restrictive Content Security Policy that allows local app assets and Tauri IPC. Provider requests originate from the native connector. Settings and provider credentials are encrypted with Windows DPAPI.

## Documentation

- [Storage](docs/STORAGE.md): folder layout, model search order, scripts, build profile, budget and retention.
- [Responsive design, feedback and UX audit (P-LOCAL-10F)](docs/P-LOCAL-10F.md): window sizes, sending mode, Start feedback and the layout audit.
- [Document library](docs/DOCUMENT_LIBRARY.md): imported documents, what is sent with a question, privacy controls and their limits.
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
