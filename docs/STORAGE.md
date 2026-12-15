# Storage architecture and build hygiene

A full development cycle once grew this project to 46.5 GiB (old Rust libraries, debug builds with full symbols, incremental caches, duplicated build folders, duplicated models and accumulated evidence). A controlled clean-up brought it to 2.8 GiB. This page is the contract that keeps it there.

## Layout

```text
C:\Projects\Vozvi
  vozvi-desktop\     source (this repository); its src-tauri\target holds only legacy evidence
  vozvi-api\         not part of the desktop work
  gt\                build output of every desktop variant (CARGO_TARGET_DIR), regenerable
  toolchain\         Vulkan SDK pieces, shaderc, Vulkan-Headers, glslc wrapper, libclang: not regenerable offline
  dist-local\        the application you run
    vozvi-desktop.exe        Vulkan build (default on this machine)
    vozvi-desktop-cpu.exe    CPU build
    models\                  the only copy of the AI models
    previous\                the executables replaced by the last publish
  backups\           local source snapshots taken before big changes
  evidence\          validation runs and the offline experiments
```

`gt` is deliberately short: whisper.cpp's Vulkan shaders go through a nested CMake step that exceeds the Windows path limit under a deeper folder. Both variants share it; cargo keeps feature-specific crates apart and reuses the rest.

| Area | Regenerable | May be deleted by `clean.ps1` |
| --- | --- | --- |
| `gt\debug`, `gt\*\incremental`, `gt\release\{deps,build,.fingerprint,examples}` | yes | yes, by category |
| `vozvi-desktop\dist` (frontend build) | yes | yes, category `frontend` |
| `toolchain`, `dist-local\models`, `dist-local\*.exe`, source, `.git`, personal data | no | never |
| `evidence`, `src-tauri\target\{stt-corpus,personalization-validation,local-mvp}` | no | never (reported only) |

## Where the application finds models

The same order is used by the speech model, the voice model (Silero), the Settings list, both builds and the tests (`src-tauri/src/models.rs`). The first folder that has the file wins:

1. The folder of the model chosen in Settings (an explicitly chosen file is used as given).
2. `VOZVI_MODELS_DIR`, when it is an absolute path.
3. `models` beside the program: the portable layout, and what `dist-local` uses.
4. `%LOCALAPPDATA%\com.vozvi.desktop\models`: a per-user folder for future installers.
5. The program's own folder (the layout before the shared folder existed).

With no model chosen, a graphics build tries `ggml-large-v3-q5_0.bin`, `ggml-large-v3-turbo-q5_0.bin`, then `ggml-base.bin`; a CPU build uses `ggml-base.bin`. A missing model produces a message that names the folder to use. **Models are never downloaded by the application or by the scripts.** `scripts\dev\models.json` lists the expected files and SHA-256 values.

## Scripts

All run with `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\dev\<name>.ps1`; paths come from the script's own location.

| Command | What it does |
| --- | --- |
| `vozvi.ps1 storage` | Sizes per area, free disk space, warnings at 8 GiB of build artifacts or 10 GiB for the project |
| `vozvi.ps1 models` | Verifies `dist-local\models` against `models.json` |
| `vozvi.ps1 build -Variant cpu\|vulkan [-Publish]` | Release build into `gt`, optionally published to `dist-local`. The script verifies the staged executable and replaces the live file with a rollback copy under `previous\` as `<name>-<first 8 hash digits>.exe`. It refuses to publish while the target is running. |
| `vozvi.ps1 rollback -Name <file> [-Remove]` | Runs an older executable from `previous\`: hard-links the models beside it (no second copy on disk), `-Remove` deletes exactly those links (each verified with `fsutil hardlink list`). The executable is never modified |
| `vozvi.ps1 cargo -CargoArgs "<args>"` | cargo with the same environment (target dir, `LIBCLANG_PATH`, CMake, Vulkan SDK) |
| `vozvi.ps1 validate [-Vulkan]` | lint, typecheck, tests, frontend build, `cargo fmt/check/clippy/test` |
| `clean.ps1 [-Include a,b] [-Delete]` | Dry run by default; `-Include` is one comma-separated string of categories (default `incremental,debug`, unknown names are an error). Allow-listed folders only, exact paths and sizes, refuses junctions and running builds, never `git clean` or `cargo clean` |

Because `gt\release\vozvi-desktop.exe` is overwritten by the next variant, publish right after each build (`-Publish`).

## Build on a fresh Windows x64 system

1. Install Visual Studio Build Tools with Desktop development with C++ and the Windows SDK, WebView2 Runtime, Rust stable for `x86_64-pc-windows-msvc` with rustfmt and clippy, and Node 22.12 or later. Install or enable Corepack and use the pnpm version pinned by `package.json`. [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/)
2. Use a short checkout path for Whisper's nested Vulkan build and keep `vozvi-desktop`, `gt`, `toolchain` and `dist-local` as siblings. Make CMake available on PATH or install the Visual Studio CMake component. The build script expects a 64-bit `libclang.dll` at `toolchain\libclang\clang\native\libclang.dll`. The local audit used libclang 18.1.1. Vulkan also requires the driver, headers, loader import library and `glslc.exe` under `toolchain\sdk` in SDK layout. [LunarG Windows SDK documentation](https://vulkan.lunarg.com/doc/sdk/latest/windows/getting_started.html)
3. Inside the checkout, run `corepack pnpm install --frozen-lockfile` and build with `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\dev\vozvi.ps1 build -Variant cpu`. Use `-Variant vulkan` for the separate Vulkan build. Keep `pnpm-lock.yaml` and `src-tauri/Cargo.lock` intact and use `--locked` for direct Cargo checks. The no-bundle build requires neither an installer nor model downloads.
4. Supply models separately in `dist-local\models` and verify them with `vozvi.ps1 models`. Verify the local build with synthetic input before running `vozvi.ps1 publish -Variant <variant>`. Verify the previous copy by SHA-256 before rollback. Launching that copy uses the same settings profile unless a separate absolute `VOZVI_SETTINGS_DIR` is provided. Close Vozvi before switching versions.

The custom Vulkan SDK used in local builds was assembled from Vulkan-Headers `27673755cc88467e5d201001df7152475275a97f`, shaderc `337b018a12cd319f25b85f0237d5028b6e287205`, and a loader import library generated from the system Vulkan DLL. The stock SDK build and an independent Windows install remain to be verified. For the known shader optimizer failure, preserve the original compiler as `glslc-real.exe` and compile [the local wrapper](../scripts/dev/glslc-wrapper.cpp) using `cl /EHsc /std:c++17 /Fe:glslc.exe glslc-wrapper.cpp` from the x64 Visual Studio developer shell. Place both executables in `toolchain\sdk\Bin`. The wrapper retries compilation without optimization after an optimized failure. [Graphics build notes](SPEECH_RECOGNITION.md#graphics-card)

Before redistributing, record each model's origin, conversion and license for the exact hashes in `models.json`, and compile third-party notices for Rust and frontend dependencies, fonts, and any redistributed native runtime. Keep the Geist OFL notice with distributed font files. [Geist license](design/fonts/LICENSE-Geist-OFL.txt)

## Compile profile

`[profile.dev]` uses `debug = "line-tables-only"` and dependencies carry no debug information; release keeps `strip = true`, LTO and one codegen unit. Debug info for the whole dependency tree is what made dev builds tens of GiB.

## Budget

| Item | Target |
| --- | --- |
| Distributable folder with the existing models | about 1.1–1.8 GiB |
| Project after `clean.ps1 -Delete` | at most 4 GiB |
| Build artifacts | warning above 8 GiB |
| Project with active builds | under 10 GiB |

## Retention

Keep the five newest validation runs, every run cited in `docs/`, and the unique evidence of a defect that has not been fixed. Evidence is never deleted automatically; `clean.ps1` only lists it.

## Notes from the P-LOCAL-10 migration

- `dist-local\previous\` keeps earlier executables (`vozvi-desktop-vulkan-p09.exe`, `vozvi-desktop-cpu-p09.exe`, ...). Builds from before this layout only look for models beside themselves: `vozvi.ps1 rollback -Name vozvi-desktop-vulkan-p09.exe` hard-links the models there (checked: same data, no extra disk, the executable's SHA-256 unchanged before and after, `-Remove` leaves `dist-local\models` intact). Launching a P-LOCAL-09 executable that way was not exercised.
- `clean.ps1 -Include incremental,debug` (one string) is the form that works with `-File`; `scripts\dev\clean.selftest.ps1` proves it in a sandbox under `%TEMP%` (dry run deletes nothing, unknown category fails, models/executables/toolchain/source/backups survive, a junction is refused, a running `vozvi-desktop*.exe` blocks deletion).
- Both variants share `gt\release\vozvi-desktop.exe`: switching variant recompiles whisper (about 3.5 minutes) and the published copies in `dist-local` are the stable ones.
- Test audio and run evidence moved to `..\evidence` (`fixtures`, `stt-corpus`, `semantic-eval`); the semantic model itself (130 MiB, MIT) is not kept: its revision and SHA-256 are in `INTENT_ENGINE.md`.
