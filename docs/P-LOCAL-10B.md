# P-LOCAL-10B: premium experience, stability and hardening

What was checked in this stage, how, and what it showed. Numbers are from the runs named here; evidence is in `..\evidence\` (`ui-before`, `ui-after-*`, `long-session`) and `src-tauri\target\personalization-validation\run-*`.

## Interface

Direction: "quiet utility" on the existing identity. No new colours, gradients or decorative motion.

| Area | Before (audit of the real app, `evidence\ui-before`) | Now |
| --- | --- | --- |
| Home, idle | A summary of the setup, no audio source, no model, no per-session auto-send confirmation. | A status line (ready or what is missing), the audio source, the AI connection and model, My Information, Job Context, the answer style, and a per-session switch to allow automatic sending (off at every start, even when the saved preference is automatic). |
| Home, session | The conversation was a narrow column on the right with a second scrollbar; the question box was the largest element. | A workspace: the capture bar is one line (state, source, Pause, End session, diagnostics); the conversation takes the left column and the remaining height; the composer is a strip under it; the transcript and "Context and details" sit in a right rail. The page itself no longer scrolls on windows of 62 rem or more. |
| Floating window | Header wrapped into two rows at 320 px, the manual-send notice was a clipped pill, a disabled Resume button looked dead, no generation or listening state. | One status line below the conversation (hearing, waiting for you to finish, generating, listening, paused, or a question waiting for manual send), one Pause / Resume toggle, the notice in the same place at every size. |
| Settings | One long flat scroll. | A sticky index (interface language, audio and transcription, presenting, privacy, shortcuts, about) that moves focus to the section; groups unchanged, no option removed. |
| Narrow window (460 px, the minimum) | Two rows of wrapped navigation. | One scrolling row; the header actions are icon buttons with accessible names. |
| Motion | None. | The session workspace fades and rises 8 px once when a session opens (`--duration-fast`, `--ease-smooth-out`, reduced-motion guard). |

Not changed on purpose: capture, intent, context and generation logic; no option removed.

### Accessibility

Checked automatically: `scripts\ui-audit\contrast.mjs` (every text, muted-text, accent, danger and focus pair of the light and dark tokens meets WCAG AA); the frontend tests (labels, roles, live regions, the keyboard flows of the composer, the replace-conversation dialog and the settings index); the native harness reads the real windows and records any clipped or overflowing element (`report.layout`), none was recorded at 1280x720, 1920x1080, 125 % scale or the 460 px minimum.

Checked by looking at screenshots: dark and light, Spanish and English, 320x280 and 480x560 floating windows, 125 % scale, large text. Not done: a screen reader pass and Windows high-contrast mode.

Fixed after review: the "replace the conversation" dialog now focuses *Keep* (not the destructive button) and closes on Escape; the focus ring is no longer hidden when the settings index moves focus.

## Stability findings

| # | Finding | Result | Cause and fix | Regression test | Residual risk |
| --- | --- | --- | --- | --- | --- |
| 1 | Document library under the generation lock | **Reproduced**: the encrypted save of a 40-document, 4 MiB library took 292 of 293 ms (debug), all of it while holding the lock the windows poll. | `change_library` held the lock for clone, change and save. Now a separate `library_edit` mutex serializes changes and the generation lock covers only the swap and the cancellation, so revocation is still atomic (a request is built under that lock). | `the_largest_library_saves_in_under_a_second_and_only_the_save_is_slow` (pins the cost). The locking itself needs an `AppHandle`; covered by the native run (revocation cancels the running request, clears memory, blocks regeneration). | The save still takes about 0.3 s on the largest library; nothing waits for it any more. |
| 2 | Stale requests and segment check | Not a defect: `Scope::allowed` is pure and checks session and segment. | None. | `a_request_is_valid_only_for_its_own_live_segment`; native: a question from the previous session is refused with `staleAnswer`. | A request started and cancelled by the poll within one tick. |
| 3 | Retained interventions on interrupted capture | Not reproduced: `Consumer.interrupt()` finishes an open turn as segment 0, never auto-sent. | None. | Existing frontend test ("never sends interrupted speech or anything while paused"). | None known. |
| 4 | Intent context after pause/resume | **Defect found**: a held fragment could join the first words after a pause although the words between were never heard. | `Tracker::gap()` clears the held fragment when a new capture segment starts; the 120 s questioning context is kept on purpose. | `a_held_fragment_is_not_joined_across_an_interruption_of_the_audio` | The context window (120 s) can still carry a topic across a long pause. |
| 5 | Legitimately repeated questions | **Defect found**: the same question heard again after its request *failed* was dropped as a repeat, so a network error lost it. | The repeat is offered again when the request for it failed; a repeat of an answered question is still skipped. | `offers a question again when the request for it failed, but not when it was answered` | A question repeated while the first answer is still streaming is skipped by design. |
| 5b | (found in review) New question hidden after a manual send | **Defect found**: after sending by hand the box kept that text; a later question did not appear and Send posted the old one again. | The draft is cleared after a send. | `shows the next detected question after one was sent by hand…` (fails without the fix, checked). | None known. |
| 6 | Intermittent first WASAPI failure | **Not reproduced**: 20 start/stop cycles on the real exe, three runs: 0 failures, first start 21–61 ms, median 16–17 ms, every stop `idle` with `cleanup: clean`. | None. | `scripts\audio-validation\session-load.mjs` (cycles) | Only the default playback device was cycled, with no other application grabbing it. |
| 7 | Filter dropping quiet speech | **Defect confirmed**, then removed: see `SPEECH_RECOGNITION.md` (the filter dropped the spoken caption at RMS < 0.004 and never an invented one). | The phrase filter and its constants were removed. | `video_outro_captions_invented_over_silence_are_never_requests`; `stt_outro_eval` (ignored, needs Whisper) asserts every speech clip yields text. | An invented caption can appear in the transcript; it is never answered or auto-sent. |

Review findings not fixed (accepted, with reason):

- An unreadable `personal-settings.bin` or `documents.bin` (for example another Windows user's DPAPI) blocks every later save until the file is deleted by hand. Pre-existing; a safe reset flow is its own task.
- `start_capture` clears the previous conversation when the session is prepared, so a device that then fails to open loses answers the user had just agreed to replace. Narrow; fixing it means moving `begin` after the first segment starts.
- Several failed exchanges in a long history each use `role="alert"` when the floating window opens; the shortcut recorder replaces its visible text with its `aria-label`.
- `.serena/` is not in `.gitignore`.
- The `p95 < 5 s` wall-clock assertion in the intent tests can be slow under a loaded machine.

## Auto-send

Checked by tests and the native run: the saved preference persists across restarts and never authorises by itself (`never sends by itself when the saved choice is automatic but this session was not confirmed`); the confirmation is reset when a session ends; the state is shown in both windows (the floating window reads the choice the main window publishes); a quota rejection switches it off until turned on again; pause, resume and revocation leave nothing pending. No real quota was consumed: every request went to a loopback mock.

## Long session (conversational, not audio)

`scripts\audio-validation\session-load.mjs` on the final Vulkan executable: 20 start/stop cycles, then one session with Large v3 on Vulkan and a loopback mock provider, 300 synthetic exchanges sent through the interface's own native commands (no audio played), including one revision, one cancellation, one provider error, then revocation of the profile and a new session. This proves the conversation, history, polling and two-window machinery. **It does not prove hours of continuous capture.**

| Measure | Result |
| --- | --- |
| Exchanges | 300 accepted in 9.2–10.0 s; the 301st is refused with `historyFull`; nothing is dropped or replaced |
| Provider requests | 301 for 300 questions (+1 revision) = 301 sent, 1 cancelled by the user, 1 error; the only repeated text is the revised question |
| Retained generative memory | every one of the 300 payloads carried at most 6 earlier turns |
| Working set / private memory (all processes) | idle 355 MB / 226 MB; speech model loaded 529 MB / 3.3 GB; after 300 exchanges 621 MB / 3.25 GB (+92 MB, flat after exchange 200); both windows open 816 MB / 3.43 GB; after stopping 850 MB / 689 MB |
| GPU dedicated memory (Windows counters, this process tree) | 74 MB idle; 2.43 GB with Large v3 q5_0 loaded, 2.40 GB at the end; 106 MB after stopping |
| Disk | settings folder 0 MB growth, webview data 3.9 → 5.0 MB; no temp files were created beside the executable |
| History rendering | 300 exchanges = 6,259 DOM nodes in the main window, 5,436 in the floating window; no long task; the main window drew the history 1 ms after Home opened; scrolling top to bottom 3.5 ms per frame |
| Polling | `assistant_snapshot` without a cursor (worst case, the whole history each time): 1.3 ms with 1 exchange, 7.1 ms with 300; payload 126 KiB. Windows normally poll with a cursor, so each poll carries only what changed |
| Two windows | both showed exactly 300 exchanges |
| Revocation | settings cannot be saved while a session runs (`staleAnswer`); after stopping, switching the profile off removed it from the next payload; a question from the previous session was refused |

Private memory and working set do not return to the idle figure after a stop (working set 850 MB): the web view keeps its caches. Not measured: hours of capture, a leak in the audio path, thermal behaviour.

## Scripts and storage

`clean.ps1 -Include` takes one comma-separated string (default `incremental,debug`); `clean.selftest.ps1` (sandbox in `%TEMP%`) proves the dry run, an unknown category, one and two categories, the protected folders, junction refusal and the running-process guard: 11 of 11 pass. The guard also saw idle MSBuild nodes left behind by the whisper build and correctly refused; builds now set `MSBUILDDISABLENODEREUSE`. `vozvi.ps1 rollback` was exercised (links created and removed, executable hash unchanged). `publish` stages and verifies the copy before replacing the live executable and refuses a build of the other variant. See `STORAGE.md`.

## Final validation (executables built from the final sources)

| Check | Result |
| --- | --- |
| `pnpm lint`, `typecheck`, `build` | pass |
| `pnpm test` | 11 files, 150 tests passed |
| `cargo fmt --check`, `check --locked`, `clippy --locked --all-targets -D warnings` | pass (CPU and `--features vulkan`) |
| `cargo test --locked` CPU | 296 passed, 0 failed, 9 ignored |
| `cargo test --locked --features vulkan` | 296 passed, 0 failed, 9 ignored |
| `clean.selftest.ps1` | 11 of 11 pass |
| Native harness `personalization.mjs`, Vulkan final | pass (17 phases, 0 layout issues, 0 console errors, Large v3 q5_0 on Vulkan) |
| Native harness, CPU final | pass on the second run (Base on CPU, same 17 phases, 0 layout issues, 0 console errors). The first run failed on one assertion: Whisper Base wrote "Inyección de Dependencias" with capitals where the check expected lower case. The check now compares the words case-insensitively; nothing else was relaxed. The failed run is `run-PntsQU`. |
| `session-load.mjs`, Vulkan final | pass (numbers above) |

The 9 ignored tests are the ones that need local Whisper weights, an audio corpus or a long benchmark (`stt_signals`, `stt_outro_eval`, the corpus and benchmark tests); they run with `cargo test -- --ignored` on a machine that has `dist-local\models`. None was ignored in this stage to hide a failure. Test count: the removed filter test and the new `video_outro_captions_invented_over_silence_are_never_requests` cancel out.

Executables (`C:\Projects\Vozvi\dist-local`):

| File | Size | SHA-256 |
| --- | --- | --- |
| `vozvi-desktop.exe` (Vulkan) | 67,107,840 B (64.0 MiB) | `c53437a377bb6005e2aa3107ebdcb5af126709131104aad2f9f01186c0f184f2` |
| `vozvi-desktop-cpu.exe` | 10,906,624 B (10.4 MiB) | `c4eb4d42804d9b0db1104da74732c91538d0e6c8aa4c090d4261e7c2d04b5af3` |

Rollback: `dist-local\previous` keeps the three newest per variant, including the P-LOCAL-09 and P-LOCAL-10 builds, untouched; `vozvi.ps1 rollback -Name <file>` links the models beside one and `-Remove` takes the links away. Launching a P-LOCAL-09 exe through it was not exercised.

Storage (logical, hard-linked files counted per name; no hard link exists now, so physical is the same): start of the stage 6.2 GiB, maximum observed 10.74 GiB (over the 10 GiB working budget, mostly `gt` 7.6 GiB while three variants of whisper were built), final 9.90 GiB after `clean.ps1 -Delete -Include incremental` removed 0.84 GiB. The 4.2 GiB `gt\debug` cache and all evidence were kept for the next stage. No model was deleted or moved.

## Semantic model evaluated (not part of the runtime)

Evaluated only to measure intent detection against the rules engine; nothing in `src-tauri` or `package.json` depends on it.

- A multilingual sentence-embedding model (about 118 MB of weights) and a Python virtual environment: 460 MiB in total, in this session's scratchpad (`...\scratchpad\sem\model` and `...\sem\venv`), outside the repository and outside `C:\Projects\Vozvi`.
- Kept in the repository's evidence: `evidence\semantic-eval` (0.1 MiB: the bilingual question set, `evaluate.py`, `rules.json`, the measurement logs).
- The scratchpad folder is regenerable and can be deleted without effect on the app; it was left because deleting it needs the owner's decision. It was not downloaded again in this stage.

## Ponytail review

Read-only review of the whole diff by a subagent, then checked by hand. Fixed: the composer not following new questions after a manual send; `generate_answer` reading the settings cache under the core lock; the replace-conversation dialog focusing the destructive button; the window position never saved on a fresh install; `clean.ps1` hard-coding the checkout folder name; `publish` publishing the wrong variant or replacing the live exe before the copy was verified; the focus ring hidden after the settings index. Accepted and listed under "Review findings not fixed" above. No lock-order inversion, secret logging, or destructive path was found.

## Verdict per capability

| Capability | Verdict | Why |
| --- | --- | --- |
| Local transcription (Large v3 Vulkan, Base CPU, Silero VAD) | A | validated natively on both finals |
| Intent, context, conversation memory | A | tests plus native phases; the semantic model was not adopted |
| Auto-send (confirmation per session, both windows, quota, revocation) | A | tests and native phases; no real quota used |
| Home and floating window redesign | B | screenshots in dark/light, ES/EN, 125 %, 320x280; no screen-reader or high-contrast pass |
| Long session | B | 300 exchanges proven; hours of real capture are not |
| Stability findings | A | 3 defects fixed with tests, 1 found in review and fixed, 3 not reproduced with evidence |
| Scripts and storage | A | self-test 11/11; the P-LOCAL-09 exe was not launched through `rollback` |
| Pending by decision | C | unreadable settings store has no reset flow; `start_capture` clears the old conversation before the device opens |
