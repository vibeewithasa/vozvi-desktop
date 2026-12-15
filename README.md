# Vozvi Desktop

**Local speech recognition and optional AI assistance for interview practice and authorized conversations on Windows.**

Vozvi captures the selected Windows playback mix and transcribes speech locally with Whisper. Choose English or Spanish independently for the interface and speech recognition, and configure the language for AI responses. The Obsidian interface includes a main session view, a document library and a resizable floating answer window.

In the **0.1.0 development preview**, you can review a detected question before sending it or authorize automatic sending for the session. Use an optional Chat Completions connection or the experimental [Sign in with ChatGPT](docs/SIGN_IN_WITH_CHATGPT.md) integration for eligible accounts. The app runs on Windows 11 x64 and connects directly to the provider you select.

## Screenshots

![Vozvi Desktop showing the live session and a synthetic practice answer](docs/screenshots/session.png)

[Document library](docs/screenshots/documents.png) · [Floating answer](docs/screenshots/floating.png) · [Bilingual onboarding](docs/screenshots/onboarding.png)

Captured from the compiled Windows app with synthetic inputs and a local test provider.

## Build and run on Windows

Install Node.js 22.12+ with Corepack, Rust with the `x86_64-pc-windows-msvc` target, Visual Studio Build Tools with Desktop development with C++ and the Windows SDK, WebView2 Runtime, CMake and x64 LLVM. For the versions used in CI and the native prerequisites, see [Testing](docs/TESTING.md).

```powershell
git clone https://github.com/vibeewithasa/vozvi-desktop.git
Set-Location vozvi-desktop
$env:LIBCLANG_PATH = 'C:\Program Files\LLVM\bin' # Adjust to the libclang.dll directory.
corepack pnpm install --frozen-lockfile
corepack pnpm tauri build --no-bundle -- --locked
```

The default Cargo output is `src-tauri\target\release\vozvi-desktop.exe`. To try transcription, obtain the multilingual `ggml-base.bin` from the [whisper.cpp model repository](https://huggingface.co/ggerganov/whisper.cpp/blob/main/ggml-base.bin), verify its SHA-256 against [models.json](scripts/dev/models.json), and put it in a `models` folder next to the executable. [Storage and optional GPU builds](docs/STORAGE.md) describes model lookup and the Vulkan development setup.

Open Vozvi, choose a language, select a playback device in **Settings → Audio**, and start a session. Use synthetic audio for development. An external AI account is optional for capture and local transcription. Use `corepack pnpm tauri dev` for local iteration.

## Privacy

WASAPI loopback captures the whole selected playback mix. That can include notifications, music or a microphone routed into the output. Raw audio stays in native memory in normal use. Session history is held in memory. Saved settings and context use Windows DPAPI. When enabled, the external provider receives question text and the context you authorize. Its terms and retention apply.

Use Vozvi only with appropriate permission. Follow the rules of the conversation, assessment and workplace. The floating window may be visible while sharing your screen. [Desktop security model](docs/SECURITY.md) · [Document sharing](docs/DOCUMENT_LIBRARY.md)

## Documentation

- [Architecture and data flow](docs/ARCHITECTURE.md)
- [Capture lifecycle](docs/CAPTURE_LIFECYCLE.md) and [device recovery](docs/DEVICE_RECOVERY.md)
- [Speech recognition](docs/SPEECH_RECOGNITION.md) and [personalized assistance](docs/PERSONALIZED_LOCAL_AI.md)
- [Testing](docs/TESTING.md) and [publication readiness](docs/PUBLICATION_READINESS.md)
- [Roadmap](ROADMAP.md) and [contribution guide](CONTRIBUTING.md)

## Maintainer and license

Maintained by [@vibeewithasa](https://github.com/vibeewithasa). Contributions are welcome in English. See the [code of conduct](CODE_OF_CONDUCT.md) and the [private vulnerability reporting policy](SECURITY.md).

Vozvi Desktop is licensed under the [GNU General Public License v3.0 only](LICENSE). See the [third-party notices](THIRD_PARTY_NOTICES.md) for components that retain their own licenses.
