# Output-device changes and capture recovery (F1-05)

Status: **implemented** in the F1-05 branch. The capture session ([CAPTURE_LIFECYCLE.md](CAPTURE_LIFECYCLE.md)) now notices Windows output-device changes, follows the selected default role while capturing, and recovers from a lost output with bounded automatic attempts. There is still **no STT**, no persistence and no audio outside native memory. F1-06 (authorized call-audio testing) is **not implemented**; neither F1 nor Gate H1 is complete.

| Activity | Status |
|---|---|
| F1-01 to F1-03 | Complete |
| F1-04 Session lifecycle | Complete after merge |
| F1-05 Device changes and automatic recovery | Implemented in this branch |
| F1-06 Authorized real call-audio testing | Not implemented |

## Device monitor

- **Mechanism:** native Core Audio endpoint notifications (`IMMNotificationClient`, registered with `RegisterEndpointNotificationCallback`, removed with `UnregisterEndpointNotificationCallback`), implemented with the `windows` crate's `#[implement]` macro (hence a direct dependency on `windows-core` 0.62.2, the version `windows` already uses; no new code enters the build). Notifications are used on their own; they are not combined with polling of the device list.
- **Callbacks do almost nothing.** Following the Microsoft guidance that these methods must be non-blocking, never wait on a synchronization object and never call back into Core Audio, a callback only sets one atomic flag and unparks the monitor thread. Endpoint ID arguments are never read. Nothing is shut down or started inside a callback.
- **Coalescing and bounds:** any number of notifications collapse into that single flag, so a burst costs one wake-up and constant memory. The monitor thread then calls one hook (`notify_device_change`) at most once per burst; that hook bumps a counter and wakes the session supervisor (also coalescing).
- **Render only for capture decisions.** `OnDefaultDeviceChanged` is ignored unless the data flow is render. The add, remove and state callbacks carry no direction, so a microphone event can wake the supervisor, but a wake-up only *re-resolves the user's render selection*, finds nothing to do and ends; a microphone notification can never cause a capture action.
- **Lifetime:** the monitor thread initializes COM (MTA), creates its own enumerator, registers the callback object, and on shutdown unregisters it from its own thread (never from inside a callback), then releases the callback object and COM. `RegisterEndpointNotificationCallback` does not manage the client's reference count, so the object is kept alive until the matching unregister has **succeeded**. The result of `UnregisterEndpointNotificationCallback` is inspected: if it fails the system may still call the callback, so the callback object, the enumerator and COM are **deliberately leaked** (never released) and the monitor reports `Retained`. The callback holds only an atomic flag and a thread handle, so a leaked callback can never reach session state.
- **No data is transported.** The event means "something changed". What it means is decided by re-resolving the selection, so a stale or out-of-order notification costs at most one harmless re-evaluation.
- **While idle or paused** the monitor still runs: it counts changes (`devicesRevision`) and the frontend refreshes its device list (a `devices-changed` event carries no payload). It never starts audio acquisition in those states.

## Endpoint identity and output-only validation

- The endpoint a segment really opened is recorded privately in the native layer (`ResolvedOutput { id, name: Option<String> }`, reported by the capture source after it resolved the device). The **ID alone is the identity**; the friendly name is optional display metadata. A failed or blank name read becomes `None` and never affects identity or default-role comparison; a failed ID read fails the start safely (`startFailed`, not retried) instead of opening an endpoint nobody can recognise later. It is distinct from the logical selection the user made and from the Windows default role, and the session keeps its own logical session ID and native segment ID. The raw ID is never serialized (`#[serde(skip)]`) and never shown. Only the friendly name (`outputName`, `null` when unknown) reaches the UI, which then shows a neutral localized label; the raw ID is never used as a display name, in the status or in the device list (an unnamed device is listed with an empty `name` and the picker shows "Unnamed output device"). The endpoint IDs of the device-selection IPC contract (`list_output_devices`) are unchanged. The running endpoint is **never inferred from the current Windows default** after the segment started; the session compares the new default with the endpoint the segment recorded.
- Every resolved device (default roles and explicit IDs) is checked natively before use: the ID must be well formed (non-blank, no control characters, at most 512 characters), `IMMEndpoint::GetDataFlow` must be `eRender` and the state must be active. Anything else is rejected (`invalidEndpoint` for a malformed ID or an input endpoint, `endpointUnavailable` for a missing or inactive one). No audio client is activated on a microphone, and there is no fallback to another endpoint.

## Role-following and explicit-endpoint policy

| Selection | While capturing | When the output is lost |
|---|---|---|
| System default (`eConsole`) | Follows the console default: when it points at another render endpoint than the segment opened, the segment is stopped and released, the latest console default is resolved and a new segment starts only after verified cleanup. | Retries per policy; never substitutes the communications device. |
| Communications default (`eCommunications`) | Follows only the communications default; unrelated console changes are ignored. | Retries per policy; never substitutes the console device. |
| Explicit endpoint | Ignores every default-role change. | Recovers **only the same endpoint**; if it is unavailable that is reported, never another device. |

For all selections the logical session ID is preserved, a new segment is created, the resampler and pipeline start fresh, the first chunk is flagged as a discontinuity, the queue of the old segment is discarded, and audio of the old and new segments is never combined into one continuous stream. At most one native worker exists at any time.

A default-role selection follows the corresponding Windows role **during an active session**; that is the stated behavior, not a widening of the user's choice (the output was already "whatever the default is").

## Error classification (by HRESULT, not by text)

| Condition | Code | Automatic retry |
|---|---|---|
| `AUDCLNT_E_DEVICE_INVALIDATED`, `AUDCLNT_E_RESOURCES_INVALIDATED`, `AUDCLNT_E_SERVICE_NOT_RUNNING` (from `GetNextPacketSize`, `GetBuffer`, `ReleaseBuffer`, and client setup) | `deviceLost` | yes |
| selected device missing, inactive or unplugged | `endpointUnavailable` | yes |
| no default endpoint for the role | `noDefaultDevice` | yes |
| `AUDCLNT_E_UNSUPPORTED_FORMAT`, inconsistent mix format | `unsupportedFormat` | no |
| malformed ID or input endpoint | `invalidEndpoint` | no |
| any other WASAPI or COM failure | `captureFailed` / `startFailed` | no (no justified policy) |
| a worker or consumer that has not ended | `shutdownIncomplete` | no: no replacement worker starts |

`ReleaseBuffer` failures are no longer swallowed: a normal packet release is checked and a failure is classified like any read error (the `Drop` fallback only runs on early return or panic).

## State machine and retry policy

New state `recovering`, entered from `capturing` when the capture fails with a device-related error or when a followed default role moved, and left by success (`capturing`), exhaustion (`error`), `pause` (`paused`) or `stop` (`idle`).

```text
capturing --device lost / default moved--> recovering --attempt ok--> capturing
recovering --attempts used or non-device error--> error --resume (Retry)--> resuming
recovering --pause--> pausing --verified--> paused        recovering --stop--> stopping --> idle
```

Policy (`RecoveryPolicy::default()`; tests use shorter delays):

- **Attempts:** at most **3** per episode: the first immediately, the second **3 s** after the first failed, the third **7 s** after the second (10 s after the loss). The first schedule (0, 1 s, 3 s) gave up after 4 s and missed a USB endpoint that was plugged back in after about 5 s (F1-06 hardware finding).
- **Deadline:** no new attempt starts later than **20 s** after the episode began. An attempt already running is bounded by the engine timeouts (start 10 s, stop 3 s), so an episode can overrun the deadline by that much. If a driver call blocks, shutdown is reported incomplete and **no replacement worker is started**; a strict overall deadline cannot be promised in that case.
- **Order inside an attempt:** stop and release the old segment, verify it, only then start the new one.
- **Storm guard:** at most **4** successful recoveries within **60 s**; beyond that the session goes to `error` with a "keeps changing" message and stops following the device.
- **Exhaustion is final until the user acts:** after the attempts are used (or the deadline passes, or the storm guard trips) the state is `error`; the logical session and the original selection are preserved. Nothing re-arms the episode: device events after that only bump `devicesRevision` (so the device list shows the device as available again), they start no probe and no capture attempt. A device that returns **during** an authorized recovery episode is still recovered automatically by the next bounded attempt; after exhaustion a returning device is only *shown*, and the user must press **Retry** (`resume`, available whenever cleanup is clean), which re-resolves the original selection. A pending cleanup that completes late also ends in `error`, never in an automatic restart.
- **A followed default that disappears** (no default for the role, or the role points at nothing usable) while the opened endpoint has not yet returned a WASAPI failure starts a recovery episode from the device-change probe instead of waiting for the driver to fail; the old segment is released first and nothing falls back to another endpoint.
- Errors that are not device-related are never retried; incomplete cleanup keeps the state `error` with `cleanup` pending until the thread ends.

## User intent and concurrency

- Recovery applies only to an already **active** session (started or resumed by the user). It never starts from idle, never restarts a paused session and never starts after application exit began (`begin_shutdown` sets the closing flag first; `start`, `resume` and every recovery attempt are refused from then on).
- **Stop and Pause have priority.** Both bump an epoch, so the result of an attempt in another thread is discarded, and both wait (bounded) until that attempt has returned and the engine is verified stopped before reporting `idle` or `paused`. A pause during recovery settles into `paused` only after verified cleanup.
- Each decision (probe, attempt) is taken under the lock and executed outside it; its result is applied only if the session id, epoch and episode id are unchanged, so late notifications and late completions cannot revive an ended session or overwrite a newer one. A single supervisor thread plus the in-flight flag prevent duplicate workers.
- Resume remains an explicit action and re-validates the original selection: a default role resolves to its *current* render endpoint, a missing explicit endpoint stays missing.
- A device change that arrives while a start, resume or pause is running is recorded and evaluated once that operation completes.

## Shutdown contract

- `ExitRequested` calls `begin_shutdown()`: a cheap, non-blocking step that sets the closing flag (recovery is disabled immediately, nothing may start), closes the supervisor's wake signal and asks the device monitor to stop. `Exit` calls `shutdown()`: it stops the session (existing bounded wait), then waits a **bounded** time (`RecoveryPolicy::shutdown_wait`, 2 s) for the supervisor thread and the monitor thread.
- Native COM objects stay on the thread that created them: the monitor thread owns the enumerator and the callback, each probe call owns its own COM scope on the supervisor thread, and the capture worker owns its audio client. Threads are **never terminated**. A thread that has not ended in time is detached and keeps owning (and later releases) its resources.
- `shutdown()` returns a `ShutdownReport` that separates *requested* from *confirmed*: `session.cleanup` (audio worker), `monitor` and `supervisor` are each `Confirmed`, `Requested` (stop asked, thread not ended) or, for the monitor, `Retained` (callback kept alive on purpose). An unconfirmed report is written to stderr; nothing is silently claimed as released.
- The monitor callback closure captures only a `Weak` reference to the controller, so the controller (which owns the monitor) and the monitor thread never form a strong ownership cycle. Dropping the controller or the monitor is bounded in the same way.

## Device picker

The picker refreshes in place on `devices-changed` (no loading flicker, selection untouched). The initial load, the manual button and notifications share **one ordered path**: at most one enumeration is in flight, requests that arrive meanwhile (event bursts, clicks) collapse into one trailing enumeration, results are applied in request order so an older answer never overwrites a newer one, failures of superseded requests are ignored and an automatic refresh failure keeps the last list (only initial and manual failures show an error). Only the name of the *currently selected* explicit device is remembered (one entry, replaced or cleared with the selection), so there is no historical name cache. An explicit device that disappears **stays selected** and is listed as "(unavailable)" with an explanatory message until the user chooses another output; it is never silently replaced by the system default. Starting with it returns `endpointUnavailable`.

## Privacy and security

Unchanged and not widened: full selected-output loopback only, an explicit user action before the first capture, no microphone endpoint (now also enforced by the native data-flow check), no raw audio persistence or upload, no PCM through IPC, no STT, no AI, no per-application isolation, no background recorder. Endpoint IDs stay native. The bilingual mixed-output warning stays next to the controls; Vozvi does not claim a locally monitored voice can never appear in the output mix.

## Tests and evidence

Automated (also in CI), with a controllable fake Windows device world (no physical hotplug):

- Default roles: console change, communications change, unrelated role changes ignored, several roles at once (one recovery), no available default and the default returning.
- Explicit endpoints: disconnect, same device reconnecting, a different device never adopted, no silent fallback, input endpoint rejected and never retried.
- Exhaustion: repeated device events after exhaustion (no probe, no attempt, availability still updates), manual Retry after exhaustion and after a storm-limit failure, no automatic restart after a late cleanup, a followed default that disappears before WASAPI fails.
- Identity: valid ID and name, failed or blank name read (identity intact, no ID as a name), failed ID read (fails safely, not retried), default-role change after a failed name read, no endpoint ID in any status field.
- Shutdown: a blocked probe is reported as requested and never awaited indefinitely, a delayed completion is confirmed, nothing starts after shutdown began, monitor threads with cooperative, ignored and delayed stops, a failed unregister keeps the callback alive, a panicking or self-joining thread.
- Recovery: first attempt, success after bounded retry, exhaustion after exactly three attempts then manual Retry, non-device errors never retried (four codes), a failing running capture not recovered, flapping device stops being followed, incomplete cleanup never starts a replacement worker, event bursts coalesced and bounded, reverted or out-of-order changes, late notifications cannot revive an ended session, old segment released before the new one opens, session id preserved, new segment, discontinuity marker, queue disposal and counter identity, endpoint IDs absent from status.
- Concurrency: stop during recovery, pause during recovery (no restart while paused), device change during start, resume, pause (20 and 30 iterations), while paused (resume re-resolves) and while idle, duplicate triggers from six threads, application shutdown during recovery, no overlapping workers.
- Native: HRESULT classification table, output-only endpoint decision table, malformed IDs, the wake coalescing and closing, and ignored real-Windows tests (input endpoint rejected without activating anything; monitor registers and unregisters cleanly).
- Frontend: recovering state with attempt and reason, controls (Pause and Stop available, Start and Resume disabled), recovered notice, retry after exhaustion, Stop and Pause during recovery, no misleading capturing or paused indicator, Spanish messages, device-event refresh, unavailable selection kept and named.
- Counts: Rust 189 passed, 4 real-hardware tests ignored by default; Vitest 79 passed (picker reordering, coalescing, stale failures, unnamed devices, unnamed output label).

Manual, real Windows hardware (release build, local DevTools protocol, generated tone, no device or default changed): see the PR description. **Not verified on hardware** because it would require changing system audio settings or unplugging devices: a real default-role change, a real unplug and replug, a real `AUDCLNT_E_DEVICE_INVALIDATED`, and Spanish recovery messages on the release build (covered by the unit tests). The manual tests still needed are listed in the PR.

## Known limitations

- Hardware recovery paths are exercised with fakes only, apart from monitor registration and the in-app refresh on an event.
- A driver call that never returns cannot be interrupted; recovery then reports incomplete cleanup and starts nothing.
- Per-endpoint format changes after recovery are handled like any new segment (validated at start); unsupported ones are not retried.
- The WebView2 runtime keeps its own outbound HTTPS connections and the Tauri `csp: null` setting does not restrict the page; both are outside this feature and the CSP issue in [SECURITY.md](SECURITY.md) remains **release-blocking**.
