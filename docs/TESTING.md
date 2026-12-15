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
| Native Windows build, no installer | `corepack pnpm tauri build --no-bundle` |

## What is covered where

**Automated in CI** (`.github/workflows/ci.yml`, Windows runner, pull requests to `main` and pushes to `main`): every command in the table above. The test suites are: Vitest, 79 tests (8 on localization: first launch, English, Spanish, persistence across remount, invalid stored value, runtime switching with the keyboard, localized error state, translation completeness), 23 on the output-device picker and 48 on the capture panel (including pause, resume, pending requests, reconciliation and accessibility); Rust, 189 unit tests (`app_info`, device selection logic, the audio pipeline: format decoding, downmix, resampling, bounded queue and consumer, the segment engine, and the session lifecycle with deterministic fake sources including race and unresponsive-worker cases, and device-change recovery against a controllable fake device world, native endpoint validation and the notification wake-up logic); four real-Windows tests (device enumeration, a one-second loopback start/stop, rejection of an input endpoint, and registration of the device monitor) are ignored by default and need no particular audio hardware to pass.

**Local smoke test (manual, not in CI):** build the release binary and open `../dist-local/vozvi-desktop.exe` (built with `scripts/dev/vozvi.ps1 build -Variant vulkan -Publish`; see [STORAGE.md](STORAGE.md)). During F0-03 and F0-04 this was also done with Windows UI Automation and real mouse clicks; that script is not committed, so there is no repeatable automated GUI test.

**Manual Windows UI verification:** use the checklist below, and the device-picker steps in [AUDIO_DEVICES.md](AUDIO_DEVICES.md#manual-windows-verification). The ignored real-Windows Rust test runs with `cargo test --manifest-path src-tauri/Cargo.toml -- --ignored`.

**Planned, not implemented:** audio hardware tests beyond the manual device-picker checks (device removal handling, mixed output, capture), STT accuracy and latency benchmarks (F0-07 defines the protocol), and release, installer and signing verification. No performance results exist.

## Release validation scripts (P-LOCAL-10B)

Details and results in [P-LOCAL-10B.md](P-LOCAL-10B.md). Run them on the executables in `dist-local`, not on a dev build. They are audible and take minutes each.

- `node --experimental-strip-types scripts/audio-validation/personalization.mjs <exe>`: the native end-to-end run (windows, settings, documents, auto-send, streaming, revocation, isolation), with screenshots.
- `node --experimental-strip-types scripts/audio-validation/session-load.mjs <exe> [cycles]`: start/stop cycles, then 300 synthetic exchanges against a mock provider, with memory, GPU, request and render measurements. A conversational test; it does not prove hours of capture.
- `scripts/audio-validation/outro-clips.ps1` and the ignored `stt_outro_eval` test: the speech-recognition corpus used to remove the outro filter.
- `node scripts/ui-audit/contrast.mjs`: WCAG contrast of every token pair.
- `node --experimental-strip-types scripts/ui-audit/layout-audit.mjs <exe> <outDir> [--quick] [--shots]`: drives a compiled executable over WebView2 (isolated settings and a loopback provider) and checks every screen, popover, menu and dialog, plus the floating window at its sizes, for horizontal scroll, clipped or overflowing controls, overlaps and menus outside the window ([P-LOCAL-10F](P-LOCAL-10F.md)). `verify-start.mjs` and `verify-autosend.mjs` check Start feedback, Cancel start and the sending mode natively; `repro-*.mjs` measure the floating options menu and the Start timeline. Set `VOZVI_MODELS_DIR` to reuse the existing models.
- `scripts/dev/clean.selftest.ps1`: `clean.ps1` against a sandbox; refuses to run its deletion checks while a build is running.

## Language selection checklist

The app stores the locale in WebView storage under `vozvi.ui.locale`. Reproducing a first launch means clearing that stored value.

> **Destructive, disposable data only.** The current bootstrap profile holds nothing but the locale preference, so with the app closed you may delete `%LOCALAPPDATA%\com.vozvi.desktop` (the whole WebView profile) on a development machine. Do not treat this as a generally safe operation: future versions may keep important local data there. Once the app stores anything else, clear only the locale entry or use a separate disposable profile instead.

1. First launch shows "Choose your language / Elige tu idioma" with `English` and `Español`, and no status line.
2. Click `English`: the status reads "Application ready: Vozvi v0.1.0" and the group is labeled "Interface language".
3. Click `Español`: the status reads "Aplicación lista: Vozvi v0.1.0" and the group is labeled "Idioma de la interfaz", without restarting.
4. Close and reopen the app: it opens directly in the last chosen language.
5. With the keyboard only: Tab reaches both buttons with a visible focus ring; Enter activates the focused one; the active language has `aria-pressed="true"`.
6. Interface language does not affect any transcription setting (none exists yet).

## Baseline tool versions observed

Observed during F0-03 and F0-04. These are observations, not requirements (see the README for minimums).

Windows 11 (build 26200) x64; Node 22.16.0; pnpm 10.34.9; Rust 1.100.0 (MSVC target); Tauri CLI 2.12.6; Vite 8.3.8; TypeScript 6.0.3; Vitest 5.1.1; ESLint 10.15.0; Visual Studio Build Tools 2026 with MSVC 14.52 and Windows SDK 10.0.26100; WebView2 Runtime 157.0.4341.60.

Hardware and call-audio validation (F1-06) has its own protocol, scripts and evidence in [AUDIO_VALIDATION.md](AUDIO_VALIDATION.md).
