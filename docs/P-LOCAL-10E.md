# P-LOCAL-10E — Final product polish, reliability and UX acceptance

Closing pass over the defects left by 10B, 10C and 10D. No new screens, no engine rebuilds, no provider or model changes, no
persistent conversation storage. The Obsidian identity and the 4-entry navigation are unchanged.

## 1. Data-loss defects

### 1.1 `start_capture` deleted the previous conversation before the device opened (10B)

* **Reproduction.** `Local::start_session` called `Generation::begin(id)` inside the `prepare` closure that `SessionController::start_with`
  runs *before* the audio device is opened. A missing device, a refused stream or a superseded start therefore left the user with a
  wiped conversation and no new session.
* **Fix.** `Local::start_capture` (`src-tauri/src/local.rs`) arms the speech session in `prepare`, but replaces the conversation only
  after `start_with` returned `Ok`. If the start fails after the speech session was armed, only that session is ended.
  The Tauri command loads the speech model first, and returns before touching any state if loading fails.
* **Regression tests** (`local::start_tests`): missing device, refused stream, superseded start keep the previous conversation;
  a successful start replaces it with an empty one. Mutation check: moving `begin(id)` back into the closure fails two of them.
* **Not unit-tested:** model-load failure. It needs a live `AppHandle`; it is structural (the command returns before any mutation).
* The UI still asks for confirmation before replacing a conversation that is being reviewed; the wording now says it is not saved anywhere.

### 1.2 A damaged settings or documents store blocked saving forever (10B)

* Detection: `local_settings::damaged` (a store that exists but cannot be decrypted/parsed; a missing file is not damage).
* The bytes are never read, altered or deleted: `set_aside` renames the file to `.damaged`, `.damaged1`, … (never overwriting one).
* A restore point (`.bak`) is kept only when the file being replaced was itself valid, so a damaged file can never become the backup.
  Removing the credential (settings) or revoking documents drops the backup so removed secrets/text do not linger.
* Commands `storage_health` and `storage_recover` (`restore` / `reset`). They act only on a store that is actually damaged, only
  while no session runs, never on the other store, and keep DPAPI and the atomic temp-file-then-rename writes.
* UI (`src/shell/StorageRecovery.tsx`): an alert at the top of the main window; "Restore the last good copy" only when one exists;
  starting a store fresh asks for confirmation; Cancel keeps everything.
* Tests: 7 Rust tests on synthetic garbage in scratch folders (never the owner's data) and 3 component tests.

## 2. Product changes

| Area | Change |
|---|---|
| Home by state | No AI: **Connect AI** is the primary action, **Transcribe only** an explicit secondary one. With AI: **Start assistance**. The headline follows the *saved* state and says something needs attention when settings cannot be read. |
| Generation errors | Messages say what happened, that the question is kept, and what to do (connection, timeout, quota, access, incomplete, other). A failed answer offers **Try again** (a revision of the same exchange: never a second answer, never automatic) and, for connection/access problems, **Open AI settings**. Quota still switches auto-send off until the user turns it on. Partial text stays. |
| Session end | "Listening has stopped" explains that the conversation stays readable until a new session starts or Vozvi closes; while running, a note says it is kept in memory only. The two clearing actions have distinct names: "Make the AI forget earlier questions" (context only) and "Clear conversation" (confirmed delete). |
| Context | Each context page states plainly what each question will carry ("selected documents: N, the details you typed" / nothing / switch off). The per-document switch is "Include this document". The 64 KiB note is gone from the everyday editor. |
| Diagnostics | The classification log and prompt preview moved from the session card to Settings › Advanced › Diagnostics (`SessionDiagnostics`). The session shows a plain "goes to ChatGPT together with: …" sentence; the address and size limits remain in the diagnostics view. |
| Floating window | Header uses one-word status labels (Listening / Paused / Reconnecting / Needs attention / Not listening) with the full sentence as tooltip; the auto-send pill shortens to "Auto" when narrow. Fixes the 320×280 truncation. Materials, 10–100 % range and shortcuts untouched. |
| Icon | The default Tauri icon is replaced by the existing five-bar Vozvi mark on the Obsidian canvas (`src-tauri/icons-source.svg` → `tauri icon`; ICO holds 16/24/32/48/64/256). The favicon uses the same mark. |
| Onboarding | Evaluated and left at two skippable steps. A contextual audio check would need a capture session inside onboarding, duplicating the Home capture state machine; Home's "Listening to" row and level wave are the check. |

## 3. Validation

Evidence is in `evidence/ui-10e/`. `vozvi.ps1 validate -Vulkan`: lint, typecheck, 170 frontend tests, build, Rust fmt/check/clippy
and 306 Rust tests, CPU and Vulkan features, all green. Native harness (17 phases, virtual cable): Vulkan/Large v3 17/17 on the final
build; CPU/Whisper Base 17/17 on two earlier runs and failed on three later ones (see below).

CPU transcription (Whisper Base). The Spanish clip decodes correctly offline in every configuration (6/6 decodes, with and without
vocabulary), so neither the fixture nor the model is at fault, and the UI never changed what Whisper hears. What differs is time:
today a Base decode of a 2.7 s clip took about 5.8 s, against 0.75 s recorded in the earlier benchmark (about 8× slower) while the
user's own apps (Discord, OBS, Riot, others) were busy. Under that load the harness window (7 s after playback) is missed, or a single
word is misheard (`indección`). Verdict: a CPU-latency limitation of Base on a loaded machine, not a UI or pipeline defect.
The test was not weakened and no model was downloaded or swapped; Large v3 (Vulkan) stays the main model.

## 4. Not done / limits

* Failure and storage-recovery cards are covered by component tests, not captured from the native executable.
* Model-load failure in `start_capture` has no unit test (see 1.1).
* Vulkan harness: 17/17 on the final run, after one cold-model-load timeout and one cancel-probe timeout on earlier attempts.
