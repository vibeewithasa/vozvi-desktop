# P-LOCAL-10F — Responsive design, interaction feedback and UX quality audit

No Obsidian redesign, no new engines, no new features outside this scope, no provider/model/API changes, no new UI library.
Everything below was reproduced on the compiled executable (WebView2 driven over CDP, plus real-mouse checks) before it was changed.

## 1. Defects, causes and fixes

| # | Defect (reported) | Root cause (measured) | Fix |
|---|---|---|---|
| 1 | Floating options menu cut at the right edge, horizontal scroll, segments unreachable | `.segmented` used `nowrap` labels in equal columns ("Cristal esmerilado", "Transparente") inside grid items with `min-width:auto` → content 337 px in a 304 px panel; Minimize and the opacity slider reached x=486 in a 477 px window | `Segmented` measures its widest label and stacks vertically (`data-stacked`) when the labels do not fit; panel grids use `minmax(0,1fr)`; buttons in the panel may wrap. No `overflow-x:hidden`. |
| 2 | Floating header collapses | The long auto-send pill squeezed the state ("Escuchar…") and disappeared ≤416 px | Header keeps state + controls only; the send mode moved to a status row at the bottom with the full text. |
| 3 | Main nav at 460 px | Rail → row; five destinations | Row wraps (`flex-wrap`), nothing scrolls sideways; title-bar pill swaps to a short label. |
| 4 | Saved auto-send not reflected | A saved preference only revealed a *separate* per-session switch that always started off; unsaved Settings edits hid it | The saved preference is now the mode Home starts in (Manual/Automatic radio on Home). Pressing **Start assistance authorizes the mode shown**. Manual can be picked before starting without touching the saved preference. |
| 5 | "Respuestas" section missing | It had been folded into Settings | Sidebar section **Response style / Estilo de respuesta** (answer style, language, auto-send default). The Settings tab was removed (one implementation, one state). |
| 6 | Start looks frozen | The status text existed but a CSS rule hid it while idle, and the button only became disabled | Immediate visible feedback: button "Starting capture…" (`aria-busy`), status with the activity dots, a detail note after 1.2 s, and **Cancel start**. "Listening/Capturing" only appears when the native controller reports capture. |
| 7 | Other silent actions | See the matrix | Saving…, storage recovery working, ChatGPT refresh/check/sign-out/select working lines. |

Also closed: the 11A P2 item (delete confirmation focused Delete; now "Keep" is the safe default).

## 2. Sending mode model

* **Preference** (saved, `autoSend`): the mode a new session *starts selected in*. Edited on Response style.
* **Selected mode** (Home, `nextSend`): preference unless the user picked the other one (override is dropped when the preference changes or a session starts). Forced to manual while no provider is ready.
* **Authorization** (`sessionAuto`): set at the moment Start is pressed from the mode shown; it is per session.
* **Effective** (`LiveAssistant.auto`): authorization, or the in-session choice. Nothing starts on app open.
* **Suspension**: quota error or a dropped connection switch it off for that session (`autoChoice.lost/quota`) and it does not come back by itself; the user turns it on again explicitly. Pause/resume keeps the mode.

## 3. Async-action matrix

| Action | Visible feedback | Double click | Cancel | Failure | Input kept |
|---|---|---|---|---|---|
| Start assistance | button busy + status + dots; slow note after 1.2 s | button disabled | **Cancel start** (no late session; verified) | alert, previous conversation kept | n/a |
| Pause / Resume / Stop | native state revision | ignored while pending | n/a | alert | n/a |
| Save settings | "Saving…" + dots in the save bar | disabled | n/a | error in bar, draft kept | draft kept |
| Storage recover/reset | "Working…" | disabled | confirm dialog | alert | n/a |
| ChatGPT connect/refresh/check/sign-out/select | status line with action text | disabled via `chatBusy` | sign-in can be cancelled | message | form kept |
| Provider test / Test AI | "Testing…", panel waiting state | disabled | n/a (short request) | error panel | text kept |
| Document import | per-file progress | queued | cancel | per-file error | other documents kept |
| Document preview / prompt preview | local read (ms) | disabled while pending | n/a | alert | n/a |
| Regenerate / shorter / longer | answer running state | disabled | cancel | error on the answer | question kept |

## 4. Verification (compiled executable)

* Automated layout audit (`scripts/ui-audit/layout-audit.mjs`): 593 checks (incl. a provider-quota failure state, main and floating) over welcome, onboarding, every section, Settings tabs, Diagnostics, popovers, the replace dialog, floating window (closed / options open × 3 text sizes), active/paused/ended session, long answers; EN/ES × dark/light; 0 findings, 0 console errors on the final CPU build (Vulkan: quick pass of 157 checks, 0 findings). Kinds checked: document and element horizontal scroll, clipped/truncated/overflowing text, outside-viewport, clipped controls, segment overflow, overlaps, menus outside the window, unscrollable menus.
* Floating options at 320×280, 360×400, 400×500, 477×280/330/560, 480×560, 640×800 × 3 text sizes: no horizontal scroll, panel inside the window, segments fit.
* Start timeline (`repro-start.mjs`): feedback within 2–3 ms. CPU: cold 247 ms to capture, no frame gap > 100 ms. Vulkan: cold 2.0 s, warm 1.8 s (before: 3.05 s / 1.8 s with no visible feedback), the interface stays alive (one frame gap of 156–178 ms while the model loads).
* `verify-start.mjs`: Cancel start → idle, no session, 0 provider calls after 8 s.
* `verify-autosend.mjs`: fresh install Manual; saved Automatic shown on Home and after restart; 0 requests and idle on open and on Start; session note matches; Manual picked before Start does not alter the saved preference.
* Real mouse (Computer Use) on an isolated copy at the 460×480 minimum, 100 % DPI: onboarding, Home, 5-item navigation, Response style.
* Scaling: simulated only (device scale factor 1–2 through CDP); the machine DPI was not changed (96 dpi during the real checks).

## 5. Independent review (read-only subagent) and what it changed

Fixed: a failed Start no longer discards the mode picked on Home (the override is dropped when the saved preference or provider changes, or when a session is live — not on the press); a stale override can no longer come back after the preference went A→B→A; keyboard focus moves to the action that replaces Pause/Start instead of dropping to the page; floating options focus the selected option and clicking panel padding no longer closes the menu; a rejected send keeps the typed question; the narrow title-bar pill keeps its text for screen readers; the audit gained the provider-quota state.
Not changed: the floating alert for a failed Pause/Finish reuses the generic "no longer applies" message and clears on the next action; Pause/Finish scroll with the page below 62 rem in a session (reachable, not pinned).

## 6. Known limits

* End-to-end audio validation is still pending (no isolated authorized audio output used).
* The floating window has no manual **Send** button; manual sending stays in the main composer.
* Real 125–200 % Windows scaling was not exercised natively.
