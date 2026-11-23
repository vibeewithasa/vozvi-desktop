# vozvi-desktop

Vozvi desktop application: interview assistance through output-audio capture, local transcription (ES/EN) and a connection to the AI chosen by the user.

## Approved stack

- Tauri 2, Rust, React 19, TypeScript and Vite
- Native Windows 11 x64; future capture with WASAPI Loopback
- Local ES/EN speech-to-text (Moonshine is a candidate pending benchmark)
- Future local persistence: SQLite (rusqlite)
- UX: Quiet Utility

## Status

Phase F0-03: compilable scaffold with an English/Spanish localization baseline. A single "Vozvi" window shows a minimal screen that queries the Rust backend (`app_info` command). There is no audio capture, STT, SQLite, AI connectors or authentication.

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
corepack pnpm typecheck                  # TypeScript
corepack pnpm test                       # Vitest (localization tests)
corepack pnpm build                      # frontend production build
corepack pnpm tauri build --no-bundle    # release binary, no installer
cargo fmt --check --manifest-path src-tauri/Cargo.toml
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml
```

No frontend linter is configured yet (planned for F0-04).

## Contributing

See [AGENTS.md](AGENTS.md). Engineering content is written in English.