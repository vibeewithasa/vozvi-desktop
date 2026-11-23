# 0001. Windows-first desktop with Tauri 2 and Rust

Status: Accepted (implemented as a scaffold)

## Context

Vozvi must capture system output audio, run speech-to-text locally and stay light enough to run next to video-call software. The first target is Windows 11 x64.

## Decision

Build the desktop app with Tauri 2, a Rust native layer, and a React, TypeScript and Vite frontend. Target native Windows 11 x64 first. Native services (audio, STT, storage, network) live in Rust; the frontend is presentation only and talks to Rust through Tauri IPC.

## Consequences

- Small footprint and direct access to Windows audio APIs from Rust.
- The Windows build needs Rust (MSVC target), Visual Studio Build Tools and WebView2.
- macOS and Linux are out of scope for now; nothing in this decision blocks them later, but capture would need a different design.
- The webview is an attack surface; the unresolved `csp: null` issue is tracked in [SECURITY.md](../SECURITY.md).

## Alternatives

Electron (larger footprint, native audio through addons) and a fully native .NET or C++ app were not selected. No comparison measurements were taken.
