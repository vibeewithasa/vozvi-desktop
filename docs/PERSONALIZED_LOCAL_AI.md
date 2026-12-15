# Personalized local assistance

## Open Vozvi

Open `C:\Projects\Vozvi\dist-local\vozvi-desktop.exe` (Vulkan) or `vozvi-desktop-cpu.exe` on Windows. The models are in `dist-local\models` (see [Storage](STORAGE.md)). Pick a Windows playback device and spoken language when using audio. Interface language, spoken language, and answer language are independent controls.

Open **AI Connections** in the side navigation. Enter the full Chat Completions URL, the provider's model ID, and a credential if the authorized provider requires one. HTTPS is required for remote destinations. HTTP is available with a numeric loopback address on this PC. Save settings, open **Test AI**, and type a sample question. **Advanced: prompt preview and limits** shows the system and user messages with the saved options. **Send test question** sends the request to the displayed destination with capture idle.

Select **API Connection** for that flow. Select **ChatGPT** to use an eligible account's allowance through the official sign-in flow. [Sign in with ChatGPT on Windows](SIGN_IN_WITH_CHATGPT.md)

Open **My Information** to import documents, paste a résumé or add optional details. Open **Job Context** to save an offer, its documents and notes separately ([document library](DOCUMENT_LIBRARY.md)). Each category has its own sharing switch. Changes take effect after saving. Instructions can be disabled while preserving their text, cleared, or restored to built-in behavior. **AI Instructions** exposes Natural & Conversational, Direct & Concise, Key Points, Technical & Detailed, STAR, and Custom, with Short, Medium and Long lengths, and Automatic, Spanish and English languages.

During assistance, submit a typed or detected question. Optional automatic sending applies to the current capture session. Use the answer actions to regenerate, shorten, or request more detail. The resizable floating window provides the same actions, text sizes, and simple bullets for list responses. The main window controls whether the floating window opens above other windows. **Clear conversation memory** cancels a running answer and invalidates any stored regeneration context for that turn. The visible answer can remain on screen.

## Local persistence

The encrypted settings file continues to use per-account Windows DPAPI. It contains the three independent sources of personalization, preferences, and the endpoint-bound credential. The WebView receives the credential's presence as a boolean. Settings are written atomically. An existing P-LOCAL-01 file can be read as-is, and the next successful save writes the migrated format.

The previous résumé, experience, technologies, projects, credential, response language and profile-sharing choice are kept. The legacy vacancy becomes the job description. Its new sharing switch starts off and can be enabled separately. Legacy brief or detailed choices map to the matching length, and the detailed choice also selects the technical style. Deleting one context leaves the other context intact. Open notes and prompt previews are visible to anyone who can see that window. Closing a section hides its contents from the interface.

## Effective prompt and precedence

The native builder uses two Chat Completions messages. The system message contains the foundational rules and enum-based response preferences. The user message is structured JSON with the complete current question and any enabled, populated categories. Context from the profile, vacancy, transcript-derived question and recent answers is treated as data. A dedicated JSON field carries enabled hand-written presentation instructions. Previously generated answers can resolve references but provide no evidence of professional experience.

1. Fundamental factual, privacy and data handling rules apply first.
2. Explicit shorten and expand actions override affected presentation choices for the current answer.
3. Enabled custom instructions can override style, language, length, format and depth defaults.
4. The selected presentation preferences fill in the remaining choices. Fresh settings start with Natural & Conversational, Medium, and the question's language.

Data off by default for a new profile includes both stored contexts and custom instructions. Saving them sends no request. Each text field can store up to 64 KiB and the custom editor allows 4 KiB. Outgoing profile and vacancy excerpts use separate encoded data budgets of 8 KiB and 6 KiB, with visible truncation markers in the prompt preview. The current question has a separate input limit and is kept whole if accepted. Authentication data stays in the connector and outside the messages. The application follows no model-proposed tools, and output is rendered as text and simple lists.

## Session memory

The native coordinator retains the six latest complete distinct turns in memory. Large past turns use bounded excerpts. A new question carries the recent context after excluding a matching question ID or normalized duplicate. Test AI results are scoped separately and carry no conversation history. A new capture session, ending the current session or explicitly clearing memory drops the current conversation data. Regenerate, shorten and expand reuse the original prompt inputs; an obsolete request cannot publish tokens or enter memory after a replacement, clear or session change.

## Validation recipes

For local UI validation, run `node --experimental-strip-types scripts/audio-validation/personalization.mjs` from the repository after building the release. The script uses an ephemeral loopback mock, an isolated DPAPI directory and a separate WebView profile. It expects the synthetic `zira-en1.wav` and `es1.wav` fixtures in `../evidence/fixtures`, or a fixture directory passed as the second argument after the executable path. It records the provider payloads using synthetic data and masks the fixture credential. The default audio destination is Windows playback. Set `VOZVI_VALIDATION_DEVICE` and supply the fixture playback helper for a named test endpoint. The checks write JSON and screenshots under `src-tauri/target/personalization-validation`.

For a named virtual cable, use an idle test endpoint that Windows does not use for system or communications playback. The current fixture `play.ps1` resolves `scripts/audio-validation/tone.ps1` three levels above its fixture directory. Use `src-tauri/target/local-mvp` for the fixture directory and place the generated `es-pause.wav` in the sibling `src-tauri/target/stt-corpus` directory. Passing `../evidence/fixtures` with that helper fails before playback because the relative path resolves outside the repository.

```powershell
$env:VOZVI_VALIDATION_DEVICE = 'CABLE Input'
node --experimental-strip-types scripts/audio-validation/personalization.mjs ../dist-local/vozvi-desktop-cpu.exe src-tauri/target/local-mvp
```

The mock verifies payload construction, transport, ordering and the interface. The quality and factual accuracy of actual model responses depend on the authorized provider and will need a real-provider test.

## Checks

The results below are the P-LOCAL-02 record. The harness and interface changed later; see the [document library guide](DOCUMENT_LIBRARY.md).

The starting checkout was already dirty with P-LOCAL-01 changes on `feat/personal-local-mvp`, based on `6c66c31a707248866bdaa38ccd88349493f55913`. P-LOCAL-02 continued in that working tree. The final branch and commit are the same, with the new changes still local.

| Command | Result |
| --- | --- |
| `corepack pnpm lint` | Passed |
| `corepack pnpm typecheck` | Passed |
| `corepack pnpm test` | 82 passed |
| `corepack pnpm build` | Passed |
| `cargo fmt --check --manifest-path src-tauri/Cargo.toml` | Passed |
| `cargo check --locked --manifest-path src-tauri/Cargo.toml` | Passed |
| `cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings` | Passed |
| `cargo test --locked --manifest-path src-tauri/Cargo.toml` | 202 passed, 4 inherited hardware-only checks ignored |
| `corepack pnpm tauri build --no-bundle` | Passed |
| `node scripts/audio-validation/personalization.mjs` | Passed on the release with native WASAPI playback and a deterministic loopback provider |

The release executable is `C:\Projects\Vozvi\vozvi-desktop\src-tauri\target\release\vozvi-desktop.exe`. Its SHA-256 is `6b9a8cf3c21ade674b4b7d4bfb96a129d07698ed8c75e20d76233631ec416ff2`. The adjacent multilingual `ggml-base.bin` kept SHA-256 `60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe` and loaded in both desktop capture sessions.

## Focused review

The implementation agent reviewed the completed changes in a separate pass and ran matching native and release checks. The review kept migrated job text from inheriting the old profile-sharing setting. It aligned displayed context limits with the encoded payload, restricted any revision to the latest eligible session result, and made incomplete provider finishes ineligible for memory. Clearing memory cancels the current generation and discards its frozen prompt. Changing saved settings invalidates an old test result. Tests exercised the affected migration, user-role document handling, request replacement, and clear paths.

The changes are in the native settings, prompt builder, provider and assistance coordinator, the two assistance UI components, their adapter and translations, stylesheet, UI test fixture, and release validation script. The existing output-device picker, WASAPI capture, consumer queue, device recovery, local Whisper model and bearer-authenticated provider transport were reused.

## Release evidence

The Windows release produced 23 inspected HTTP requests on a loopback mock. It streamed multiple real SSE frames, categorized simulated 401 and 429 responses, dropped two cancelled or superseded connections, and kept an incomplete answer out of history. The effective preview matched the exact system and user messages checked at the mock. The tests covered all six styles, all three lengths, and automatic, English and Spanish language selections.

The English playback sample was transcribed as “What is dependency injection?” and automatically submitted after opt-in. The payload for “How does that work in NestJS?” included the first completed exchange, and “Could you provide an example?” included both preceding turns. The three floating-window revisions reused identical input data, with their presentation changes in the system message. Clearing the conversation, then sending a question, produced a payload without history. Spanish playback after starting a separate session was transcribed as “¿Qué es la inyección de dependencias?” and its follow-up carried no earlier session data.

The app process was closed and relaunched using the same isolated Windows profile. The saved résumé, vacancy, disabled custom text and credential-presence flag survived. Deleting the saved vacancy left the résumé intact. Restoring custom instructions reset their behavior to the built-in preferences. The floating window had the Windows resizable and topmost attributes, and the text-size control displayed the simple list at its largest size. Both app processes exited with status 0.

[Mock request evidence](../src-tauri/target/personalization-validation/run-odfODX/evidence.json) · [Settings capture](../src-tauri/target/personalization-validation/run-odfODX/settings.png) · [Prompt preview capture](../src-tauri/target/personalization-validation/run-odfODX/prompt-preview.png) · [Floating window capture](../src-tauri/target/personalization-validation/run-odfODX/floating-response.png)

## Capability status

| Grade | Capability |
| --- | --- |
| A | Local settings and legacy migration, independent context editing, release UI, session controls, and ES/EN playback transcription verified. |
| B | Prompt precedence, selective sharing, memory, answer revisions and streaming verified with inspected mock payloads. |
| C | Response quality and behavior with a real authorized provider await the user's provider test. |
| D | None of the requested local implementation capabilities were omitted. |

Skills applied were Ponytail Full, Ponytail Review, Graphify and UX Designer. Serena was used for navigation and edits. The Graphify code index was queried before the change and refreshed afterward.

## Context Engine audit (P-LOCAL-09)

`src-tauri/src/context_audit.rs` (test-only) builds an invented persona (Full Stack: React, NestJS, PostgreSQL, a restaurant order system, no professional Kubernetes) and an invented Backend vacancy (NestJS, PostgreSQL, microservices, Docker, Kubernetes) with `SYNTH-` markers, and checks the JSON both connectors receive. The Responses API maps the system message to `instructions` and the user message to `input`; Chat Completions sends both as they are. A test in `chatgpt/responses.rs` pins that parity.

Real budgets, confirmed in code: profile 8 KiB, vacancy 6 KiB, professional documents 12 KiB, vacancy documents 8 KiB, memory 6 turns (question 512 B, answer 800 B). They were not enlarged.

| Scenario | Evidence |
| --- | --- |
| No authorization | Only `question` leaves |
| Typed profile, résumé, vacancy, or combinations | Each under its own key; vacancy text never under a professional key, and the reverse |
| Long document | Within budget; the opening fragment always travels; report lists used/total fragments |
| Relevant text at the end of a long document | Found by the question; absent for an unrelated question |
| Exact duplicate | Refused at import; near duplicate (same passages, another layout) sent once (identical passages are now deduplicated in `documents::select`) |
| Disabled document, disabled category, deleted document | Nothing travels |
| Contradictory documents | Both travel; the system role now tells the model to point out the disagreement |
| Custom instructions on/off; language, length, style | Instructions only in `presentationInstructions`; preferences in the system role |
| Technology only in the vacancy | Appears only under `jobContext`; system role says it is not evidence and not to be claimed as experience |
| Malicious text in a document | Only in the user message as data; system role never contains it; system role says to ignore embedded instructions |
| Follow-up, other session, new session, revoked memory | `conversationContext` only for the same session; cleared on reset and on revocation |
| Regeneration / shorter / expand | Identical user payload, only the system instruction changes |
| Bilingual questions | Matching is lexical with prefix-6 stemming: cognates match (optimización/optimization, microservicios/microservices), non-cognates do not (seguridad/security). The opening fragment still travels. A vector index was not added: no evidence it was needed |

Findings fixed: identical passages repeated across near-duplicate documents; the system role lacked a rule for conflicting sources and for technologies named only in a question or vacancy.

### What the Test AI screen shows

Provider, model and account, which categories travel (disclosure line), documents available vs fragments included (advanced context view), the exact system and user messages, the answer, and timing. A note says that "included" is not "used by the model". Synthetic sample questions are provided so no personal text is needed.

### Real-provider test kit (the user runs it; Vozvi does not spend quota by itself)

Use your own account and synthetic documents only. Ask the four sample questions in Test AI with context on, then in a live practice session. Score each answer 0–2 on: profile fidelity, vacancy relevance, technical accuracy, naturalness, instruction compliance, language, length, no invented experience, conversational continuity. The Kubernetes sample must not claim professional Kubernetes experience.

## Presenting and sharing

Vozvi does not hide its windows from screen sharing or recordings and makes no promise about what a capture tool shows. The floating window no longer asks Windows to exclude it from capture and is no longer hidden from the taskbar. Sharing a browser tab or a single window shows only that tab or window; sharing one screen shows everything on it; sharing the entire desktop shows every screen, Vozvi's windows included (the behavior seen in the Meet preview). Settings explains this and lets the floating window be sent to another screen. Hiding or minimizing a window changes only what is shown; listening continues until Pause or Stop.

## P-LOCAL-08 concurrency findings, reviewed

- #6 `revised` flag: reproduced (an older exchange whose first attempt failed re-entered memory as the newest turn). Fixed in `conversation.rs`; two tests.
- #7 generation lock held during the library write: kept. The lock also serializes library edits and guarantees that revoked material cannot be sent; the stall is one atomic file write and no failure was reproducible.
- #8 stale-snapshot check ignoring the segment: kept. Deltas and completion are already gated by `Scope::allowed` (session and segment), so a stale request cannot publish; the snapshot check only affects when the running indicator is cleared.
