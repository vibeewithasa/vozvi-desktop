# P-LOCAL-03 · ChatGPT plan connection

## Eligibility and consent

OpenAI lists personal projects that run locally among the projects eligible for the preview. Account and workspace eligibility is separate. An eligible ChatGPT Plus or Pro account can grant plan use alongside identity. Requests may consume the plan allowance or existing credits according to the account's settings. Vozvi connects the account the user chooses in the browser, displays the returned authorization state, and opens ChatGPT's usage settings on request. [Overview](https://developers.openai.com/siwc) · [Personal-local eligibility and walkthrough](https://developers.openai.com/cookbook/articles/sign-in-with-chatgpt) · [ChatGPT plan usage](https://developers.openai.com/siwc/token-sharing-open-source)

The native implementation follows the published flow. It uses Rust libraries for JWT verification and HTTP and includes no OpenAI development kit dependency or borrowed client registration. The development kit has its own noncommercial license. Vozvi is prepared for personal use on Windows under the integration terms. [Sign in with ChatGPT Terms](https://openai.com/policies/sign-in-with-chatgpt-terms/) · [Development kit license](https://github.com/openai/sign-in-with-chatgpt-devkit/blob/main/LICENSE)

Before commercial distribution, confirm the applicable registration and approval path with OpenAI. Review approved branding, notice and consent for automatic requests, revocation retry behavior, and the requirement to offer the Sign in with ChatGPT plan-use path without charging for access. Verify current model and account eligibility under the approved integration. The API Connection sends to the user-configured endpoint, whose terms and data handling depend on its operator. [Sign in with ChatGPT Terms](https://openai.com/policies/sign-in-with-chatgpt-terms/) · [OpenAI integration quickstart](https://developers.openai.com/siwc/quickstart) · [Accounts and sessions](https://developers.openai.com/siwc/token-sharing-open-source/profiles-and-sessions)

## Connect and test on Windows

1. Run `C:\Projects\Vozvi\dist-local\vozvi-desktop.exe`. Keep `ggml-base.bin` in `dist-local\models` for transcription.
2. Open **Settings → AI Connection**, set **Provider** to **ChatGPT**, then **Save settings**. Reopen **AI Connection** if the settings section is collapsed.
3. Click **Continue with ChatGPT**. In the default browser, check that authorization is on `auth.openai.com`. Choose your own ChatGPT Plus account and the intended workspace. Review the permissions and enable ChatGPT plan usage if you want Vozvi to use it.
4. Return to Vozvi. Look for **ChatGPT plan use is authorized**. If the status shows identity-only, **Enable plan use** repeats authorization for that registration. Use **Refresh models** if needed and select a model from the account's list.
5. Open **Test AI** with capture idle. Leave **Include context enabled in Setup for this test** unchecked. Enter a synthetic question such as “Explain the difference between a list and a set in one sentence.” When you explicitly choose to spend the account's usage, click **Send test question**.
6. Confirm that text appears while streaming and the final state is **Answer ready**. The test displays time to first text and time to completion. In the ChatGPT adapter the success state requires a nonempty answer and `response.completed`.
7. Close and reopen Vozvi. Verify the account remains selected and the model is revalidated against the current catalog. Use **Reconnect** to verify returning sign-in if desired. You can use **Manage usage** to inspect any plan or app limit.

Use **Add ChatGPT account** to register another account or workspace. Select the account before starting assistance. Switching or signing out cancels its prior idle Test AI generation. An unusable registration can be reauthorized with the same client ID or reviewed by the user in ChatGPT settings. An unfinished registration can be cleared from its own control.

## Native flow and data

| Responsibility | Implementation |
| --- | --- |
| Authorization | A stable Windows installation UUID is stored before first authorization. Each attempt uses fresh state, nonce and S256 PKCE. The listener is bound to an ephemeral IPv4 loopback port for up to three minutes. It verifies the exact callback path, Host, state and issued client ID, and closes after receipt or cancellation. |
| Token exchange and identity | The issued client ID is saved before code exchange. OpenAI discovery identifies the JWKS and revocation URL. Keys are constrained to the official HTTPS origin and ID tokens are verified for RS256 signature, issuer, audience, expiry, subject and nonce. Returning authorizations also match the saved issuer and subject for the registration. |
| Storage and recovery | The app stores registrations and renewable credentials in a separate current-user DPAPI file, `chatgpt-accounts.bin`, next to `personal-settings.bin`. One writer holds the vault for a given settings directory. Refreshes are serialized, performed on demand before expiry, and persisted as an atomic replacement. A returning registration retains its validated ID hint until logout. Sign-out clears local credentials, asks OpenAI to revoke the refresh token, and surfaces an unconfirmed revocation. |
| Model discovery | The authorized account's Bearer token fetches `GET /v1/models`. Only entries with `visibility: "list"` are selectable. The label comes from `display_name` and inference uses `slug`. Vozvi requires a new selection if the saved slug is no longer offered. |
| Responses and memory | Rust sends `model`, shared Prompt Builder rules in `instructions`, a user `input` array, `store: false`, and `stream: true` to `POST /v1/responses`. Text comes from SSE deltas. Explicit failure, interruption, omission of the completion event, cancellation, and superseded requests cannot enter local conversation memory. |
| Provider selection | Existing settings migrate to **API Connection**, which retains the configured URL, model and credential. **ChatGPT** binds generation to the selected account and catalog model. Each request uses one native transport. |
| Privacy and status | Main-window IPC exposes only account display information, an opaque local selector, authorization state, and model choices. Safe error metadata includes recognized HTTP error codes and request IDs. OAuth credentials stay in native code. Test AI excludes all optional context by default for ChatGPT and runs without capture. |
| Usage | The UI distinguishes authorization from identity, expiry, verified revocation and ineligibility. Quota pauses ChatGPT generation for the account. After reviewing usage, use **Refresh models** to try again. |

[Registration and sign-in](https://developers.openai.com/siwc/token-sharing-open-source/sign-in) · [Accounts and sessions](https://developers.openai.com/siwc/token-sharing-open-source/profiles-and-sessions) · [Tokens](https://developers.openai.com/siwc/token-sharing-open-source/token-reference) · [Models and inference](https://developers.openai.com/siwc/token-sharing-open-source/models-and-inference) · [Preview limitations](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations) · [Recovery](https://developers.openai.com/siwc/token-sharing-open-source/errors-and-recovery) · [UI/UX guidelines](https://developers.openai.com/siwc/ui-ux-guidelines)

## Verification

The Rust suite exercises synthetic OAuth callbacks, JWT and JWKS data, DPAPI restoration and vault locking, refresh rotation, identity and registration isolation, revocation, model filtering, request serialization, and streamed completion and failure. The Windows release harness runs with separate settings and WebView data and sends synthetic questions to a local Chat Completions fixture. It tests WASAPI, Whisper ES/EN, selective personalization, request cancellation, local memory, the floating window, and the disconnected ChatGPT UI. Run `node --experimental-strip-types scripts/audio-validation/personalization.mjs` with the fixtures described in the [personalized local assistance guide](PERSONALIZED_LOCAL_AI.md).

The integration still needs one live authorization and an explicitly approved synthetic inference. Account eligibility, the returned catalog, live error behavior, usage, persistence under a real account, and live response timing depend on that check. Use `Connection details` for the response status and a request ID if available, without sharing OAuth callback URLs or browser data.

### Completed checks

- Frontend lint, type check, test and production build passed. The frontend suite passed 83 tests.
- Rust formatting, locked check, Clippy with warnings denied, and the locked test suite passed. Rust reported 209 passing tests and four pre-existing ignored hardware tests.
- The packaged Windows executable passed the release harness with 24 synthetic Chat Completions requests, two clean process exits, and captured audio transcribed in both languages. Its first mock answer took 6 ms to first text and 333 ms through completion. The Rust Responses fixture measured 1 ms to first text and 59 ms through completion. These are loopback fixture timings.
- The first release run produced an unexpected Spanish transcript before the test found its target. The harness now waits for the expected phrase and can replay the same synthetic clip once. The completed run recognized the exact phrase after 1,434 ms on the `CABLE Input` endpoint.
- The completed run wrote screenshots and the synthetic request report under `src-tauri/target/personalization-validation/run-Cqkv4Y`. The release executable SHA-256 is `851fb61273f52c2312e86c141de4f286795f70b13847bcd710fa888b2e47d7de`. The Whisper file remains beside it with SHA-256 `60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe`.

## Security review

A separate review pass by the implementation agent traced the browser callback, token exchange, JWT verification, DPAPI state transitions, provider selection, frontend IPC, and the terminal SSE event. It checked the vault writer lock, serialized rotation that survives cancellation of an answer, and account-generation checks around configuration changes. The review tightened the account IPC origin check, retained credentials after opaque admission failures, made the catalog tolerant of incomplete hidden entries, and added a local write retry after remote revocation. The UI receives allowlisted failure metadata without raw response bodies.

## Implementation files

- `src-tauri/src/chatgpt/{mod.rs,oauth.rs,responses.rs}` contains the native account, OAuth, storage, model and Responses logic. `tests.rs` and `synthetic-test-key.json` supply the loopback tests and their public signing fixture.
- `src-tauri/src/{lib.rs,local.rs,local_provider.rs,local_settings.rs}` wires the new transport into the existing coordinator, shares SSE framing and DPAPI storage primitives, and migrates existing settings. `src-tauri/Cargo.toml` and `Cargo.lock` declare and pin dependencies.
- `src/assistant/{ChatGptConnection.tsx,LocalSetup.tsx,Assistance.tsx,assistant.ts}`, `src/audio/AudioSection.tsx`, `src/i18n/translations.ts`, and `src/styles.css` implement provider and account management and the bilingual Test AI experience.
- `src/App.test.tsx` and `scripts/audio-validation/personalization.mjs` exercise per-test consent, the packaged Windows UI and the original connector. `README.md` and `docs/PERSONALIZED_LOCAL_AI.md` link to this guide.

## Troubleshooting a failed request (P-LOCAL-05)

**AI Connections → ChatGPT → Run connection check** sends the documented minimal body to the selected model: `Say exactly: Hello, world!`, `store: false`, `stream: true`, with no instructions, context or history. It spends plan usage and runs only when clicked.

**Connection details**, shown there and under a failed Test AI answer, reports the outcome, HTTP status, request ID, model slug, content type, error code, type and parameter, SSE event names, count of text deltas and duration. It is kept in memory only. It holds no tokens, prompts or answers; provider messages are shortened and long or e-mail-like words removed.

| Outcome | Meaning |
| --- | --- |
| `completed` | `response.completed` arrived with text |
| `noText` | The response completed without any text delta |
| `streamEnded`, `doneBeforeCompleted` | The stream closed before `response.completed` |
| `failed`, `errorEvent`, `incomplete` | The provider ended the stream with that event |
| `http`, `jsonBody` | The request was refused before a stream opened |
| `invalidJson`, `invalidDelta`, `frameTooLarge`, `answerTooLong` | The stream could not be read |
| `network`, `timeout`, `beforeRequest`, `models` | Transport, token refresh or catalog failure |

A missing or unusual content type no longer fails a stream by itself; success still requires `response.completed` and text.
