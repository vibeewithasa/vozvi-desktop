# P-LOCAL-10D — Product discovery, UX simplification and floating materials

Vozvi was audited as a product for non-technical people, not as an AI administration panel. The Obsidian identity from
P-LOCAL-10C is unchanged (palette, type, tokens, motion). No engine, provider, storage, database or audio behaviour changed; the
Rust crate is untouched. The work is navigation, information architecture, onboarding, Home, Settings and one new floating
window material.

Honesty note: the persona walkthroughs and the critic reviews below were produced by independent AI agents reading screenshots.
They are expert-review simulations, **not user research**, and do not replace sessions with real users. Click counts are measured
by following the flows in the compiled app / test harness; "estimates" are marked as such.

## 1. What was audited

The compiled app (CPU variant) was walked with `scripts/ui-audit/capture.mjs` (real WebView2 screenshots, isolated settings,
loopback mock provider, no real quota): welcome, first setup, Home, session empty / streaming / history / narrow / minimum size /
HiDPI, floating window (frosted, solid, options, three sizes), My information, Vacancy, document library, AI instructions,
AI connections, Test AI, Settings, Privacy, diagnostics, ES and EN, light and dark. 47 "before" and 61 "after" shots live in
`evidence/ui-10d/before` and `evidence/ui-10d/after` (0 layout issues, 0 console errors in both runs).

### Inventory of the 10C interface (before)

| Area | Visible items |
|---|---|
| Rail (7 entries + language picker) | Home, My information, Vacancy context, AI instructions, AI connections, Test AI, Settings; language selector duplicated in the rail and in Settings |
| Home | Readiness card (AI yes/no, model, send mode, context shared / not shared, audio source), Start, status wave, output device list, spoken-language note |
| Settings (one long page) | Interface language, theme, floating material + opacity, shortcuts, Presenting card, spoken language, glossary, speech model + path, endpointing, voice model, sensitivity, accelerator, engine status, intent mode, software terms, privacy |
| AI instructions | Style, length, language, detail, custom prompt, auto-send default |
| AI connections | Provider radios, ChatGPT sign-in, API URL / model / credential, remove credential, "try a test question" |
| Test AI | Sample questions, context selection, payloads, latency, errors |

## 2. The 20 product questions (answered per area)

Abbreviated answers; the decision follows in §3. "Evidence" = observed in the compiled app; "Hypothesis" = reasoning, untested
with users.

| # | Question | Finding |
|---|---|---|
| 1 | Who needs it? | Anyone about to start an assisted conversation. Home is used daily; the rest weekly or once. (Hypothesis) |
| 2 | When? | Before a session (prepare), during (floating window), after (history). Settings only on change. |
| 3 | What problem does it solve? | Know quickly "am I ready, what will be shared, start". |
| 4 | Is it in the right place? | Observed: AI connections, Test AI and AI instructions were first-level entries used rarely. Not right. |
| 5 | Is it too visible/hidden? | Too visible: Test AI, connections, instructions, model details. Too hidden: answer style (was 2 clicks away from Home) and "why can't I get answers". |
| 6 | Can it be automated? | Yes: provider preset on first run, default device, auto language, auto-save of consent switches. |
| 7 | Jargon? | "Provider model ID", "Chat Completions URL", "Endpointing", "Whisper/Vulkan/VAD" are developer words; moved to Advanced or the API form only. |
| 8 | Duplicate? | Language selector (rail + Settings), theme (Settings + floating options), connection test (Connections + Test AI). Merged / kept in sync. |
| 9 | Needed before the first session? | Only an AI service. Profile and vacancy are optional; audio default works. |
| 10 | Needed daily? | Start, consent for profile/vacancy, style. |
| 11 | Needed in an emergency? | Provider stopped → Connect/Change row on Home; audio wrong → "Listening to … Change" on Home. |
| 12 | Cost of a wrong click? | Auto-send and context sharing spend quota / share data: both stay explicit, per session. |
| 13 | Reversible? | Everything saves through the save bar; consent switches on Home save immediately and are visible. |
| 14 | Does it need explaining? | Floating "Transparent" needs one hint line (shown). |
| 15 | Does it hold up small / large text? | Checked at 460 px (`page-min-*`, `session-min`), HiDPI, 320×280 floating. |
| 16 | Accessible? | Nav landmark + `aria-current`, labelled controls, 24 px targets, contrast checked by `contrast.mjs`. |
| 17 | Does it expose sensitive data? | Diagnostics unchanged; test sample never sends profile/vacancy. |
| 18 | Does it create dependencies? | None; Home rows only link to existing screens. |
| 19 | What breaks if removed? | Nothing was removed; entries moved. |
| 20 | Measure of success? | Fewer first-level entries (7 → 4), fewer controls on Home, fewer clicks to first session (below). |

## 3. Decision matrix

| Feature | Decision | Where it lives now |
|---|---|---|
| Home readiness card | Simplify + Merge | Single list of rows on Home (AI service, Answer style, Use my profile, Use the vacancy, Spoken language, Listening to) |
| Output device list on Home | Show contextually | Collapsed "Listening to … Change" |
| My information | Relocate (renamed) | **My profile** (main nav) |
| Documents library | Merge | Inside My profile; typed résumé under "More details" when a profile document exists |
| Vacancy context | Keep (renamed) | **Vacancy** (main nav, singular because one vacancy is stored) |
| AI instructions | Relocate | Settings › Responses (style, length, language, auto-send default); Custom instructions = advanced `<details>` |
| AI connections | Relocate | Settings › Artificial intelligence; Home "Connect/Change" row; onboarding step 1 |
| Test AI (main nav) | Remove from nav + redistribute | Connection test → Settings › AI ("Test the connection"); full tool → Settings › Advanced › Diagnostics |
| Language selector in rail | Remove (duplicate) | Settings › General |
| Theme | Relocate | Settings › General (also in floating options) |
| Floating material + opacity | Relocate + extend | Settings › Floating window (+ options popover) |
| Whisper model/path, endpointing, VAD, sensitivity, accelerator, engine, intent mode | Relocate | Settings › Advanced |
| Spoken language, glossary, software terms, context vocabulary | Relocate | Settings › Audio (spoken language also on Home) |
| Shortcuts | Keep | Settings › General (+ new Legible shortcut) |
| Privacy & data | Keep | Settings › Privacy & data |
| About | Merge | Settings › General |
| Onboarding | New | 2 steps, skippable, only on first run (`locale === null`); existing users never see it |

Not done, on purpose: multi-vacancy management (one vacancy is stored; no new persistence), detail-level control (style +
length cover it), audio level check in onboarding (system default is automated; risk listed in §9).

## 4. Final information architecture

Main rail: **Home · My profile · Vacancy**. Secondary (bottom): **Settings**. During a session a "Back to session" button precedes
Settings.

Settings sections (7): **General** (language, theme, shortcuts, about) · **Floating window** (material, opacity, presenting
guidance) · **Audio** (spoken language, glossary, terms) · **Responses** (style, length, language, auto-send default,
custom instructions) · **Artificial intelligence** (provider, account, model, credential, connection test) · **Privacy & data** ·
**Advanced** (speech engine, accelerator, diagnostics).
Deviation from the owner's candidate of nine groups: Appearance folded into General and About into General after the independent
critic judged nine sections too many for the volume of content in each.

Home: headline ("Ready when you are." / "Connect your AI to get answers."), **Start assistance**, authorised-use notice, rows.
The consent switches write `shareProfile` / `shareJob`; auto-send stays per session (`autoConfirmed` + saved `autoSend`).
Nothing starts listening or generating because a preference was saved.

Onboarding: brief intro → connect AI (ChatGPT preselected on a fresh install, API form one click away) → optional résumé with a
share switch → Home. "Skip for now" at every step; no generative request is made.

## 5. Journeys (clicks counted by following the flows; "est." = estimate)

| Journey | Before | After | Notes |
|---|---|---|---|
| A first open → ready | 8 clicks, 4 screens | 6, 3 screens | provider preset, onboarding keeps the user in one column |
| B ChatGPT already connected → start | 1 | 1 | Home shows AI service row as ready |
| C new vacancy | 5 | 5 | switch on Home saves 3 clicks when toggling context off |
| D use CV | 6 | 5 via onboarding / 6 | no forced retyping |
| E no CV, no vacancy → start | 1 | 1 | rows say "Nothing added yet", no warnings |
| F change answer style | 3 | 3 (2 from Home) | row on Home |
| G audio problem | 1 | 0 default / 2 to change | collapsed picker on Home |
| H provider failed | 1 nav click | 1 from Home row, 2 in-session (Settings + tab) | |
| I adjust floating window | 2 | 2 + 1-click legibility button | |
| J end session, keep conversation | 1 | 1 | unchanged |

Jargon points removed from first-level screens: Provider model ID, Chat Completions URL, Endpointing, Vulkan/VAD, "payloads".

## 6. Floating window: Transparent material

`src/assistant/floatingAppearance.ts`: materials `solid | translucent (Frosted glass) | clear (Transparent)`.

- **Solid** — opaque. **Frosted glass** — Windows acrylic through the DWM system backdrop (`material.rs`, unchanged), alpha
  65–100 %, default 86 %. **Transparent** — new: the page paints only its tint (`--float-alpha`) over the desktop; text, controls and
  edge stay opaque; **no blur**; range **10–100 %** (default 40 %, stored separately under
  `vozvi.floating.clearOpacity`, so switching material keeps each one's value).
- It is a genuine native transparency: the Tauri window is already `transparent(true)`; no whole-window opacity is used and no
  OS help is required, so it also works when Windows' own transparency effects are off.
- Legibility help: edge outline and text halo grow as the tint fades; **Ctrl+Shift+L** (and a header button) temporarily draws the
  window solid and back; the override is never stored. Frosted glass falls back to solid when Windows refuses the backdrop.
- Purely aesthetic. It changes nothing about how screen capture treats the window, and no mechanism to avoid supervision was
  added; the "Presenting and sharing" card still says Vozvi does not hide its windows.

Evidence and measurements: see §7 (filled from the real-window capture and the performance run).

## 7. Transparency evidence

Real screen pixels of the floating window (480x560, DWM composition included) were captured by `scripts/ui-audit/capture.mjs`
with `VOZVI_BACKDROP=1` over four backdrops (light, dark, gradient "photo", dense text), focused and unfocused, in
`evidence/ui-10d/final/os-*.png`: Solid 100, Frosted 86 and 65, Transparent 60 / 40 / 25 / 10 (dark) and 40 / 10 (light).
A first run was discarded because the app's own main window covered the backdrop; `backdrop.ps1` now makes its form topmost.
Windows' own "Transparency effects" setting was only read (value untouched).

Observed:
- **Transparent works as real transparency**: the desktop shows through, there is no blur, text and controls stay opaque, the
  window can be moved and resized, and its position persists as for the other materials.
- **Readability depends on the background.** Over dark or gradient desktops it reads well from 25 % up. Over dense text it is
  usable at 40 % and marginal at 25 %; at 10 % over busy text the answer is hard to read (the owner's 10 % lower bound is kept, but
  this is the honest limit). Secondary text (Copy, Heard, status) was too faint at first; the Transparent material now draws all
  text in the full ink with a three-layer halo, which fixed it at 40 %.
- Recovery: the header contrast button and **Ctrl+Shift+L** switch to solid and back without changing the stored preference;
  the segmented control and slider in the options popover (and Settings › Floating window) are one click away.
- Hit-testing: the surface is never fully transparent (minimum 10 % tint plus edge outline), so the window stays grabbable.
- Frosted glass is unchanged (native acrylic when Windows allows it; solid otherwise).

Performance while moving and resizing the window for 10 s (`evidence/ui-10d/perf-results.txt`, process tree CPU seconds; one
run, noisy): Solid 0.95, Frosted 1.14, Transparent 40 % 1.39, Transparent 10 % 0.89; RAM 451-471 MB; GPU counter 0 %.
No material is measurably more expensive; Transparent needs no extra native work.

Limitations: this is a visual preference only. It does not change how screen capture or sharing tools treat the window, and
nothing was added to avoid supervision. Light-over-dark combinations and a physical multi-monitor setup were not exhaustively
tested (light theme: 40 % and 10 % over the four backdrops).

## 8. Validation

Frontend: `eslint`, `tsc` (app + node), **162 Vitest tests** pass (new: floating material storage/fallbacks, Home consent switches,
Connect → Settings › AI, first-run onboarding and skip). Rust was not touched this round: `scripts/dev/vozvi.ps1 validate -Vulkan`
passes (fmt, check, clippy `-D warnings`, 296 tests passed / 9 ignored, Vulkan check, clippy and tests).

Real-app screenshots: 61 shots, 0 layout issues, 0 console errors (`evidence/ui-10d/final`, previous round in `before`).

Native harness `personalization.mjs` (real WASAPI + Whisper, synthetic data, mock provider):
- **Vulkan: 17/17 phases pass** (large-v3 on Vulkan; run isolated on the VB-Audio virtual cable output).
- **CPU: 14/17.** It stops at the Spanish transcription phase because Whisper Base mis-hears the Spanish clip (three runs: no
  segment, garbled text, other audio). The 10C executable with the 10C harness fails the same family of phase in this
  environment (14 phases pass, then a different Spanish assertion), so it is not a regression. The last three phases were
  not exercised on CPU; they passed on Vulkan.
- Environment note: Discord, Steam and Riot were running, so runs on the default output also captured foreign audio (visible in
  screenshots). Runs were repeated on the virtual cable; no application was touched. The harness now prints diagnostics on a
  capture timeout, and the fixture helper path required staging a copy of the fixtures (removed).

Executables published to `dist-local` (previous versions kept in `dist-local/previous`):

| File | SHA-256 |
|---|---|
| `vozvi-desktop-cpu.exe` | `d1757328842946fed58ec1acf250bae68e038afea9838198b722f9b529113aeb` |
| `vozvi-desktop.exe` (Vulkan) | `30cae5e1ff088ae043bc884cb254bc092b107cf9008b2eb78cf10cf2970c090f` |

### Independent reviews (AI agents reading screenshots; not user research)

An independent critic reviewed the "before" design (before building) and the final screenshots; two simulated persona
walkthroughs (non-technical, Spanish-speaking beginner, large text / keyboard) were run on the final screenshots.
Findings acted on: first-run now preselects ChatGPT (a fresh install's default endpoint was non-empty, which had blocked the preset);
neutral glossary placeholder instead of developer terms; secondary text legibility in Transparent material. Findings
**not** acted on (listed as follow-ups): Start vs Connect equal weight on a fresh Home (transcript-only use is valid, so Start stays
enabled); two-layer consent (master switch + per-document "Use in answers") on Profile / Vacancy; session side panel still shows
localhost URL and KiB limits; failed-AI state in session/floating needs a retry/reconnect hint; "End session" does not say the
conversation is kept in History; 320x280 floating header truncation; some Spanish mixed text in the screenshot is fixture
output, not UI. Parts the reviewers could not see: light variants, hover/keyboard behaviour.


## 9. Decisions, limitations and risks

- Start stays enabled without an AI service (transcript only) and Home says so; a stricter gate was considered and rejected.
- The audio device list is collapsed on Home; the default device is used silently. If the default is wrong the user sees no
  levels before starting — risk accepted, one click ("Change") fixes it.
- First-run onboarding presets provider = ChatGPT only on a fresh install (no model chosen); existing configurations are never
  touched.
- Session side panel (clear conversation vs clear memory wording, URLs/KiB in details) was **not** reworked this round.
- "Vacancy" is singular because one vacancy is stored; plural/multi-vacancy needs a persistence change out of scope.
- Everything is uncommitted on branch `feat/personal-local-mvp` (HEAD 6c66c31a); no commit, push, PR, merge or deploy.
