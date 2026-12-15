# Desktop testing

Run commands from the repository root in Windows PowerShell. Use `corepack pnpm` (the pnpm version is pinned in `package.json`).

## Commands

| Purpose | Command |
|---|---|
| Install (matches CI) | `corepack pnpm install --frozen-lockfile` |
| Frontend lint (ESLint) | `corepack pnpm lint` |
| TypeScript typecheck (app and Vite config) | `corepack pnpm typecheck` |
| Frontend tests (Vitest) | `corepack pnpm test` |
| Frontend production build | `corepack pnpm build` |
| Rust formatting | `cargo fmt --check --manifest-path src-tauri/Cargo.toml` |
| Rust compile check | `cargo check --locked --manifest-path src-tauri/Cargo.toml` |
| Rust lints, warnings as errors | `cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings` |
| Rust tests | `cargo test --locked --manifest-path src-tauri/Cargo.toml` |
| Native Windows build, no installer | `corepack pnpm tauri build --no-bundle -- --locked` |

## What runs where

GitHub Actions runs the table above on Windows Server 2025 with Node 22.23.5 and Rust 1.100.0 (MSVC). pnpm is pinned in the package manifest. CMake and x64 LLVM with `libclang.dll` build the native speech dependency. Pull requests test the branch head revision recorded in the job summary. A separate push run validates the resulting main revision after the merge.

Vitest covers localization and onboarding, output-device selection, capture controls, assist mode, conversations and document handling. The Rust suite covers native capture state, resampling and queueing, session recovery, local settings and provider request handling. Tests requiring audio endpoints or local model weights are ignored in the default suite.

## Release validation scripts (P-LOCAL-10B)

Details and results in [P-LOCAL-10B.md](P-LOCAL-10B.md). Run them on the executables in `dist-local`, not on a dev build. They are audible and take minutes each.

- `node --experimental-strip-types scripts/audio-validation/personalization.mjs <exe>`: the native end-to-end run (windows, settings, documents, auto-send, streaming, revocation, isolation), with screenshots.
- `node --experimental-strip-types scripts/audio-validation/session-load.mjs <exe> [cycles]`: start/stop cycles, then 300 synthetic exchanges against a mock provider, with memory, GPU, request and render measurements. A conversational test; it does not prove hours of capture.
- `scripts/audio-validation/outro-clips.ps1` and the ignored `stt_outro_eval` test: the speech-recognition corpus used to remove the outro filter.
- `node scripts/ui-audit/contrast.mjs`: WCAG contrast of every token pair.
- `node --experimental-strip-types scripts/ui-audit/layout-audit.mjs <exe> <outDir> [--quick] [--shots]`: drives a compiled executable over WebView2 (isolated settings and a loopback provider) and checks every screen, popover, menu and dialog, plus the floating window at its sizes, for horizontal scroll, clipped or overflowing controls, overlaps and menus outside the window ([P-LOCAL-10F](P-LOCAL-10F.md)). `verify-start.mjs` and `verify-autosend.mjs` check Start feedback, Cancel start and the sending mode natively; `repro-*.mjs` measure the floating options menu and the Start timeline. Set `VOZVI_MODELS_DIR` to reuse the existing models.
- `scripts/dev/clean.selftest.ps1`: `clean.ps1` against a sandbox; refuses to run its deletion checks while a build is running.

## Manual Windows smoke test

Use a disposable Windows user profile or an isolated WebView data directory and an absolute `VOZVI_SETTINGS_DIR`. Leave existing profiles alone. Open the compiled executable, select English or Spanish, and confirm that interrupted onboarding resumes after restart. Exercise keyboard focus, theme changes and the independent spoken-language setting.

Use synthetic playback to verify device selection, start, pause, resume, stop and recovery. For a mock provider test and repeatable screenshots, run the UI audit driver with a local model and a new output folder.

```powershell
$env:VOZVI_MODELS_DIR = 'C:\path\to\models'
node --experimental-strip-types scripts/ui-audit/capture.mjs <exe> <output-directory>
```

## Baseline tool versions observed

Observed during F0-03 and F0-04. These are observations, not requirements (see the README for minimums).

Windows 11 (build 26200) x64; Node 22.16.0; pnpm 10.34.9; Rust 1.100.0 (MSVC target); Tauri CLI 2.12.6; Vite 8.3.8; TypeScript 6.0.3; Vitest 5.1.1; ESLint 10.15.0; Visual Studio Build Tools 2026 with MSVC 14.52 and Windows SDK 10.0.26100; WebView2 Runtime 157.0.4341.60.

Hardware and call-audio validation (F1-06) has its own protocol, scripts and evidence in [AUDIO_VALIDATION.md](AUDIO_VALIDATION.md).
