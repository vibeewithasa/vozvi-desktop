# Desktop security model

Vozvi Desktop is a Windows development preview. See the [root security policy](../SECURITY.md) to report a concern privately.

## Capture and local data

- After explicit start, WASAPI loopback reads the full mix from the selected playback endpoint. The app opens render endpoints. Microphone audio routed into that mix may still be present. Use Vozvi with permission and follow the rules of the conversation or assessment.
- Raw samples are processed locally and consumed by local speech recognition. The capture pipeline keeps a bounded queue in native memory. It does not write or upload raw audio in normal operation.
- Live exchanges are kept in memory. The [session history guide](CONVERSATION_HISTORY.md) describes when they are discarded. The WebView stores UI preferences and onboarding progress.
- Native settings, optional saved context, extracted document text, and provider credentials use current-user Windows DPAPI. Treat other software running as the same Windows user as part of the local trust boundary. Source documents remain where the user stored them.

## External requests

- Optional AI traffic originates in Rust after the user configures a connection and authorizes use. Requests can contain the question, response instructions, recent context and permitted document excerpts. In automatic sending mode, the session start control discloses what the user is authorizing. See [personalized assistance](PERSONALIZED_LOCAL_AI.md) and [document handling](DOCUMENT_LIBRARY.md).
- Provider terms, charges and retention depend on the connection. The experimental [Sign in with ChatGPT](SIGN_IN_WITH_CHATGPT.md) integration uses the browser and keeps its tokens in the native vault. An eligible account is required for plan use.
- Pause, cancellation, revocation and clearing local history address different parts of the lifecycle. Deleting a local item does not retract content already shared with a provider.

## Desktop boundaries

The release WebView CSP allows local assets and Tauri IPC. The development policy permits the local HMR connection. The main and assistant windows have explicit Tauri capabilities. Account and settings commands check their native call context. Document content, transcripts and provider output are untrusted text, and the answer renderer handles a limited Markdown subset.

The floating answer window can be visible during screen sharing. Use only when permitted. See [publication readiness](PUBLICATION_READINESS.md) for outstanding distribution and validation work.
