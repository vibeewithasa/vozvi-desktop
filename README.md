# Vozvi Desktop

**Local-first, bilingual AI assistance for interview practice and authorized conversations on Windows.**

Vozvi explores a practical alternative to cloud-first speech assistants: process playback audio on the user's device, keep personal context under user control, and connect to an AI provider only when the user enables it. The project combines native Windows audio engineering, speech recognition, accessible desktop interfaces and privacy-aware AI workflows.

> **Development preview (0.1.0).** The default branch contains the audio engineering foundation. The more advanced personal prototype is maintained separately and has not been merged or released. There is no public installer, production service or completed security audit. The repository is currently private; no open-source license has been adopted.

## What makes Vozvi different?

- **Windows-native audio:** WASAPI loopback processes the selected playback endpoint without deliberately opening the microphone.
- **Local-first design:** native audio processing, with local speech recognition in the experimental prototype.
- **Bilingual experience:** English and Spanish UI; independent spoken and response language settings in the prototype.
- **User-selected AI:** configurable provider connections and explicit control over which professional or job context is shared in the prototype.
- **Transparent assistance:** designed for interview practice, accessibility and conversations where assistance is allowed. It does not promise invisibility to screen sharing or monitoring tools.

## Development status

| Capability | Default branch (`main`) | Personal prototype |
| --- | --- | --- |
| Tauri desktop shell and EN/ES UI | Implemented | Implemented |
| Playback device enumeration and selection | Implemented | Implemented |
| WASAPI loopback and 16 kHz mono pipeline | Implemented (diagnostic) | Implemented |
| Start, pause, resume, stop and device recovery | Implemented | Implemented |
| Local speech-to-text | Not implemented | Experimental Whisper integration |
| Voice activity detection and detected questions | Not implemented | Experimental |
| AI provider connection and streamed responses | Not implemented | Experimental |
| Professional/job context, document library and session memory | Not implemented | Experimental |
| Resizable floating response window | Not implemented | Experimental |
| Production distribution, full end-to-end validation | Not ready | Not ready |

The personal prototype is developed on [`feat/personal-local-mvp`](https://github.com/vibeewithasa/vozvi-desktop/tree/feat/personal-local-mvp). Its code includes Whisper-based local transcription, voice activity detection, provider integration, configurable response preferences and document handling. See its [README](https://github.com/vibeewithasa/vozvi-desktop/blob/feat/personal-local-mvp/README.md), [personalized assistance guide](https://github.com/vibeewithasa/vozvi-desktop/blob/feat/personal-local-mvp/docs/PERSONALIZED_LOCAL_AI.md) and [document privacy guide](https://github.com/vibeewithasa/vozvi-desktop/blob/feat/personal-local-mvp/docs/DOCUMENT_LIBRARY.md) for branch-specific instructions and limitations. These are development features, not claims of production readiness or provider endorsement.

## Architecture

```text
React / TypeScript UI
        | Tauri IPC
Native Rust services
        |-- Windows Core Audio / WASAPI loopback
        |-- Mono conversion / resampling / bounded queue
        |-- Capture lifecycle / endpoint recovery
        |
        +-- Experimental personal prototype
             |-- Local speech recognition / voice activity detection
             |-- Local context / document handling
             +-- User-enabled AI provider (external trust boundary)
```

| Layer | Technologies |
| --- | --- |
| Desktop | Tauri 2, Rust |
| Interface | React 19, TypeScript, Vite |
| Audio | Windows Core Audio, WASAPI Loopback, rubato |
| Experimental speech | Whisper, local voice activity detection |
| Tooling | pnpm, Vitest, ESLint, Cargo, GitHub Actions |
| Target platform | Windows 11 x64 |

The separate [Vozvi API](https://github.com/vibeewithasa/vozvi-api) is an ASP.NET Core / .NET 10 foundation for future account and configuration services. PostgreSQL and identity integration are planned, not deployed. The personal prototype does not require a deployed Vozvi backend.

## Getting started (default branch)

### Prerequisites

- Windows 11 x64 and WebView2 Runtime.
- Node.js >= 22.12 and Corepack; pnpm 10.34.9 is pinned in `package.json`.
- Rust stable with the `x86_64-pc-windows-msvc` target.
- Visual Studio Build Tools with Desktop C++ and the Windows SDK.

With repository access, clone and run:

```powershell
git clone https://github.com/vibeewithasa/vozvi-desktop.git
cd vozvi-desktop
corepack pnpm install
corepack pnpm tauri dev
```

Choose English or Spanish on first launch, select an audio playback device, and explicitly start or stop diagnostic capture. The default branch reports counters and audio levels, not transcripts or AI responses.

### Quality checks

```powershell
corepack pnpm lint
corepack pnpm typecheck
corepack pnpm test
corepack pnpm build
cargo fmt --check --manifest-path src-tauri/Cargo.toml
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml
corepack pnpm tauri build --no-bundle
```

The repository includes a Windows CI workflow. Commands above describe the default-branch workflow; the prototype has additional model and build requirements documented on its own branch. Building a binary does not establish distribution readiness.

## Privacy and responsible use

- Loopback reads the full selected playback mix; notifications, music and routed microphone audio may be included.
- On the default branch, raw samples stay within native memory and are not written to disk or uploaded by the capture pipeline.
- In the prototype, local speech processing is separate from remote AI inference. Enabled context and question text may be transmitted to the configured provider; its terms and retention rules apply.
- Obtain appropriate permission to capture conversations and use assistance. Follow interview, assessment, workplace and applicable recording rules. Do not use Vozvi to conceal unauthorized assistance.
- The default branch's WebView content security policy is not hardened. See [security notes](docs/SECURITY.md) for the release blocker. Security statements about the prototype are branch-specific; no independent security audit is claimed.

## Roadmap

1. **Audio foundation:** device selection, capture, bounded processing, lifecycle and endpoint recovery (implemented in the default branch).
2. **Audio validation:** authorized real-call coverage and recovery checks (not complete).
3. **Personal prototype:** local STT, AI responses, contextual documents and session UX (experimental, separate branch).
4. **Hardening:** reproducible builds, broader hardware and accessibility checks, provider compatibility, privacy review and security remediation.
5. **Distribution and collaboration:** license decision, publication review and documented release process; no dates or commitments implied.

## Documentation

| Topic | Guide |
| --- | --- |
| Architecture and implementation boundaries | [Architecture](docs/ARCHITECTURE.md) |
| Playback devices and capture | [Audio devices](docs/AUDIO_DEVICES.md) |
| Resampling and bounded processing | [Audio pipeline](docs/AUDIO_PIPELINE.md) |
| Session state and cancellation | [Capture lifecycle](docs/CAPTURE_LIFECYCLE.md) |
| Endpoint changes and recovery | [Device recovery](docs/DEVICE_RECOVERY.md) |
| Known risks and data boundaries | [Security](docs/SECURITY.md) |
| STT evaluation methodology | [Benchmark protocol](docs/STT_BENCHMARK.md) (historical plan, not benchmark results) |
| Test strategy | [Testing](docs/TESTING.md) |
| Architecture decisions | [ADRs](docs/DECISIONS/) |
| Engineering workflow | [Git workflow](docs/GIT_WORKFLOW.md) |
| Collaboration and publication readiness | [Contributing](CONTRIBUTING.md) · [Readiness checklist](docs/PUBLICATION_READINESS.md) |

## Maintainer and contributing

Maintained by [Asahel Valdez (@vibeewithasa)](https://github.com/vibeewithasa). Development is organized around focused changes, documented decisions, tests and review. See [CONTRIBUTING.md](CONTRIBUTING.md) and [AGENTS.md](AGENTS.md).

## License

No open-source license has been selected. Repository access does not grant general permission to redistribute or relicense the code. A license and dependency review are required before describing Vozvi as open source.

Vozvi is an independent project; references to third-party products identify technologies or integrations, not affiliation or endorsement.
