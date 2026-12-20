# Personal local MVP for Windows

## Run Vozvi

1. Open `C:\Projects\Vozvi\dist-local\vozvi-desktop.exe` (or `vozvi-desktop-cpu.exe`). Keep the multilingual `ggml-base.bin` in its `models` folder ([search order](STORAGE.md#where-the-application-finds-models)). To use a different multilingual Whisper model, enter its absolute path in **Settings**.
2. Select the interface language, spoken language and Windows playback device. Select the output the source application actually uses.
3. For generated answers, set the provider's full Chat Completions URL, model ID and, if required, API credential. Save settings. An authorized local service can use HTTP with a numeric loopback address, such as `http://127.0.0.1:8080/v1/chat/completions`. Use HTTPS for remote providers.
4. Start assistance. Play authorized speech through the selected output. Select or edit a detected question or type your own. Send, expand or regenerate an answer. To send future detections automatically, enable that option for the current session.
5. Pause to release capture and stop any response in progress. Resume to open a new capture segment. End the session to release capture and discard the transcript and generated answer.

The provider receives the submitted question, model and response instructions. Professional context, job context and documents are included only while their sharing switch is on ([document library](DOCUMENT_LIBRARY.md)). DPAPI encrypts settings for the current Windows account. Notes can be seen when their section is open and may appear in screen sharing. The resizable floating window displays generated answers and has a hide switch. **Keep above other windows when opened** controls its pinning when you open it from the main window.

## Engine and build

Vozvi uses the existing WASAPI loopback capture and bounded 16 kHz mono queue. The Whisper worker closes an intervention after a configurable silence ([speech recognition](SPEECH_RECOGNITION.md)), drops pending audio at the end of a segment and aborts inference on cancellation. The worker uses CPU inference and the multilingual Whisper Base checkpoint, with the spoken language explicitly selected. Segmentation and detection are intentionally conservative and depend on the quality of the source audio and the model's punctuation.

Build on Windows with Node, the pinned pnpm version, the Rust MSVC target, Visual Studio Build Tools with the Windows SDK, CMake, and libclang for bindgen. In a developer PowerShell where these tools are available, point `LIBCLANG_PATH` to the directory with the x64 `libclang.dll`. On this machine the build used Ninja, `CMAKE_TRY_COMPILE_CONFIGURATION=Release`, `CMAKE_POLICY_DEFAULT_CMP0141=NEW` and `CMAKE_MSVC_DEBUG_INFORMATION_FORMAT=Embedded` for MSVC. `GGML_NATIVE=OFF` and `GGML_AVX512=OFF` avoided generating a CPU-specific binary during this build. These were process settings.

```powershell
corepack pnpm tauri build --no-bundle
```

Download the official [multilingual Whisper Base model](https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-base.bin) to the executable directory. Its expected SHA-256 is `60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe`.

## Engine comparison

- **Whisper Base** uses one multilingual model and runs through a Rust binding to whisper.cpp. It builds into the application with CMake and supports inference on the CPU, cancellation and direct use of the existing PCM queue. Both the engine and published weights use MIT terms. [whisper.cpp](https://github.com/ggml-org/whisper.cpp), [model repository](https://huggingface.co/ggerganov/whisper.cpp)
- **Moonshine Streaming** supports a streaming speech interface and publishes native APIs. Its current streaming weights are MIT-licensed. Some legacy non-English non-streaming weights have separate noncommercial terms. It would add a different runtime and lifecycle integration. [Moonshine documentation](https://moonshine-voice.readthedocs.io/en/stable/), [licensing](https://moonshine-voice.readthedocs.io/en/stable/license/)
- **Parakeet TDT 0.6B v3** includes English and Spanish and the model card lists CC BY 4.0. Its documented deployment paths use an additional inference runtime. [NVIDIA model card](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3)

Moonshine and Parakeet were assessed from their documentation. The Windows measurements in this report use Whisper.

## Implementation map

| Area | Files |
| --- | --- |
| Local transcription and capture lifecycle | `src-tauri/src/local_speech.rs`, `lib.rs`, `loopback.rs`, `session.rs`, `pipeline/consumer.rs`, `pipeline/queue.rs` under `src-tauri/src` |
| Settings, credential and provider | `src-tauri/src/local.rs`, `local_settings.rs`, `local_provider.rs`, `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock` |
| Main and floating interfaces | `src/App.tsx`, `src/assistant/Assistance.tsx`, `src/assistant/LocalSetup.tsx`, `src/assistant/assistant.ts`, `src/audio/AudioSection.tsx`, `src/audio/CapturePanel.tsx`, `src/audio/capture.ts`, `src/i18n/translations.ts`, `src/styles.css` |
| Webview policies and checks | `src-tauri/tauri.conf.json`, `src-tauri/capabilities/default.json`, `src/App.test.tsx`, `src/audio/OutputDevicePicker.test.tsx`, `src/audio/CapturePanel.test.tsx`, `src/assistant/assistant.test.ts` and native module tests |

## Verification

The starting checkout was clean on `test/f1-06-authorized-call-audio`, at `6c66c31a707248866bdaa38ccd88349493f55913`. GitHub reported PR #10 open as a draft at that commit, with `main` at `caaff4eadcaf7ce812f7012cd062c28d4b313f4c`. The working branch is `feat/personal-local-mvp` at the same commit, with the MVP changes left in the working tree.

The build and desktop checks ran on Windows 11 build 26300 with a Ryzen 7 7800X3D (16 logical processors), 31.16 GiB usable RAM, an RTX 4070 SUPER, Radeon integrated graphics, and 87.06 GiB free at preflight. Tools included Node 22.16.0, pnpm 10.34.9, Rust and Cargo 1.100.0, MSVC 14.52.37025, Windows SDK 10.0.26100.0, WebView2 158.0.4370.61, and a project-local libclang 18.1.1.

| Command | Result |
| --- | --- |
| `corepack pnpm lint` | Passed |
| `corepack pnpm typecheck` | Passed |
| `corepack pnpm test` | 82 passed in each of two consecutive runs |
| `corepack pnpm build` | Passed, including the Tauri build hook |
| `cargo fmt --check --manifest-path src-tauri/Cargo.toml` | Passed |
| `cargo check --locked --manifest-path src-tauri/Cargo.toml` | Passed |
| `cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings` | Passed |
| `cargo test --locked --manifest-path src-tauri/Cargo.toml` | 196 passed, 4 pre-existing hardware-only tests ignored |
| `corepack pnpm tauri build --no-bundle` | Passed. SHA-256 of the release executable is `89d0260cfd5e60b9e18fe9658117177ce28102dd4f7e1695636304639e3336d8`. |

The Rust provider integration check uses a TCP mock on numeric loopback. It passed with standard local network access after the command sandbox refused the connection. The test splits a UTF-8 token across HTTP reads and checks that separate SSE updates arrive incrementally. The release CSP independently prevented direct fetches from the WebView to that endpoint.

The focused review covered capture and answer cancellation, stale updates, credential handling, settings changes and shutdown. Answer updates now require the active session, capture segment and request ID. The assistant reads lifecycle data without consuming capture diagnostics. Settings are cached within the process to keep the disclosed endpoint and profile options aligned with the native request. The provider refuses redirects and remote plaintext HTTP. The release smoke test exercised stop, resume, profile disclosure, cancellation and window closure. The recovery announcement test now waits for the announcement produced by the React effect. Its prior assertion could run after the capture status changed and before the announcement was rendered.

The authorized live call from PR #10 and a real generative provider remain unverified. No external generative credentials were used. The focused review was a separate validation pass of this implementation, with automated and release checks.

## Windows playback results

The release executable captured playback from the explicitly selected CABLE Input Windows render endpoint. The test never changed the Windows default output. It used Microsoft Zira (en-US) and Microsoft Sabina (es-MX). In an earlier trial, WinRT used its default es-MX voice for the English strings. The final measurements use native voices for each language and the same four clips for both models.

Each model transcribed all four clips verbatim in this sample. The first three numbers shown below are milliseconds from the last voiced capture chunk to transcript, from submitting the question to receiving the first mock token, and from playback completion to observing that token. The flow includes the silence detector, render polling and automatic submission in English or manual submission in Spanish. The clips contain trailing silence, so the first interval can exceed the third. The mock deliberately waited 90 ms before emitting its first token.

| Transcription shown by both models | Base STT / mock first token / end to end | Small q5_1 STT / mock first token / end to end |
| --- | ---: | ---: |
| What is dependency injection? | 1343 / 106 / 773 | 3221 / 107 / 2715 |
| How do you handle concurrent requests? | 1328 / 104 / 756 | 3213 / 105 / 2623 |
| ¿Qué es la inyección de dependencias? | 1361 / 104 / 757 | 3435 / 101 / 2938 |
| ¿Cómo resolverías un problema de concurrencia? | 1343 / 105 / 864 | 3337 / 104 / 2833 |

| Model | Session | Native CPU average | WebView2 CPU average | Native working set | WebView2 working set |
| --- | --- | ---: | ---: | ---: | ---: |
| Base | EN | 4.4% | 0.2% | 394 MiB | 339 MiB |
| Base | ES | 4.3% | 0.3% | 395 MiB | 359 MiB |
| Small q5_1 | EN | 12.8% | 0.3% | 599 MiB | 337 MiB |
| Small q5_1 | ES | 13.2% | 0.2% | 599 MiB | 359 MiB |

CPU averages are normalized to 16 logical processors over the active validation interval. Memory is the working set sampled after the responses, with WebView2 child processes reported separately. Base stays the default because both models matched the four reference clips and Base used less CPU, memory and time. [Small q5_1 weights](https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-small-q5_1.bin)

The two English questions triggered responses automatically after session opt-in. In Spanish, the first question was edited to add “en Rust” and submitted manually. The mock verified that professional context was absent with sharing disabled and that it received the five test fields when sharing was enabled. It sent multiple visible chunks, returned HTTP 429 on request, and observed the client disconnect both when the user cancelled and when a new request superseded the old one. Playback while paused produced no transcript. Resume opened a new segment and produced a fresh transcript. Ending both sessions returned native cleanup status `clean`. The secondary window displayed the generated answer, supported resizing and reported the Windows topmost flag when enabled. Hiding the answer removed it from that view. Closing the main window exited the process with status 0.

These measurements cover synthetic playback and a loopback mock. Real calls, other speakers and real provider quality or latency remain unverified.

The recorded run produced `windows-base-en-us.json` and `windows-small-en-us.json` in the local `src-tauri/target/local-mvp/` directory. See [the speech-recognition benchmark](STT_BENCHMARK.md) for the current benchmarking workflow.

## Capability status

| Grade | Capability |
| --- | --- |
| A | Windows loopback, local ES/EN transcription, question detection and editing, encrypted context settings, and main and floating windows, verified on the tested Windows flow. |
| B | Chat Completions transport, streaming, cancellation, quota and request content, verified against the mock. |
| C | Verification with a real authorized provider awaits credentials and authorization. |
| D | No requested MVP capability was omitted from the implementation. |
