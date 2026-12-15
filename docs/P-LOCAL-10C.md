# P-LOCAL-10C — Vozvi Obsidian

A complete visual redesign of the desktop app. It replaces the P-LOCAL-10B refinement, which the owner rejected as generic.
No engine, provider, storage or capture behaviour changed; the work is the interface, one native window command and the
build configuration that lets the interface own its window chrome.

## 1. Direction

Three lightweight prototypes with synthetic data were built and shot in dark and light (`docs/design/concepts/`):

| | Idea | Strength | Weakness |
|---|---|---|---|
| A Obsidian Editorial | Big type, borderless rows, one reading column | Strongest identity | Floating window was a shrunken Home |
| B Monochrome Glass | Translucent layers, thin level line | Best floating material idea | Generic chrome in the main window |
| C Precision Instrument | Dense, tabular, mono metadata | Most legible at a glance | Cold, closest to a developer tool |

An independent critic compared them. Decision: **A for the main window, B's material and level line for the floating window,
C's information hierarchy inside the floating window** (answer first, question as a small label).

Principles taken from the references (Raycast, Linear, Windows materials, Tauri window docs) without copying any of them:
chrome recedes so content leads; separators are felt, not seen; the theme is a few inputs, not a palette of dozens; glass only
on the small transient surface; one composer for quick and long use.

## 2. Design system

Tokens live in `src/styles/tokens.css` and are the only place hex values appear (`scripts/ui-audit/contrast.mjs` reads them).

- **Colour.** One monochrome scale. Dark: frame `#09090b`, canvas `#121214`, raised `#18181b`, raised-2 `#202023`, ink `#fafafa`,
  ink-2 `#b4b4bc`, ink-3 `#8f8f99`. Light: frame `#e9e9ed`, canvas `#fafafa`, raised `#fff`, raised-2 `#ededef`, ink `#09090b`,
  ink-2 `#52525b`, ink-3 `#62626b`. The accent is the ink itself (white pill on dark, black pill on light). The only hues are
  semantic: danger and warning. Green is no longer a brand colour.
- **Type.** Geist (UI and reading) and Geist Mono (metadata), local woff2 under `src/assets/fonts/`, SIL OFL licence kept in
  `docs/design/fonts/`. No runtime request to any font service (the CSP allows only `'self'`).
  Scale 12 / 13 / 14 / 17 / 20, title 28–36, display 40–68.
- **Space and shape.** 4 px scale (`--s1`..`--s8`), radii 6 / 10 / 14 / full.
- **Surfaces.** Differentiation comes from tonal steps, hierarchy and spacing, not from a border on every component. Cards are
  borderless headed groups separated by a hairline.
- **Motion.** transitions.dev tokens: 150 / 250 / 350 ms, `cubic-bezier(0.22, 1, 0.36, 1)`, 8 px travel, 2 px blur, a small
  overshoot on the switch thumb. CSS only, `prefers-reduced-motion` honoured, no artificial delays.
- **Themes.** System / Light / Dark, applied before first paint, cross-faded.
- **Density.** One density; reading size follows the Text size control (regular / large / extra large).

## 3. Identity

The old in-app mark was a CSS green two-bar glyph. The new mark is a five-bar waveform drawing with the wordmark "vozvi".
**The mark never animates.** Live activity is shown only by the level line, which is driven by the real peak level of the
capture (`CaptureStats.level`) and is flat when nothing is captured. Nothing pretends that audio is being heard.

The executable and installer icons (`src-tauri/icons`) are still the Tauri default placeholder. They were not part of this task and
were left untouched; regenerating them from the new mark is a separate, safe follow-up.

## 4. Screens

- **Shell.** Custom title bar (wordmark, one state indicator, privacy toggle, minimize / maximize / restore / close), text-only
  sidebar, content as an inset sheet. The title bar is a drag region; double click maximizes; Windows keeps edge resize and
  drag-to-edge Snap. The welcome screen has the title bar too, so the window can always be moved and closed.
- **Home, no session.** One headline, one primary action, the device list on the right, a quiet readiness list.
- **Active session.** A one-line capture bar, then the conversation as the main surface (question as the headline, answer in full ink
  at reading size, discreet actions), one composer, transcript and context subordinate on the right.
- **Floating window.** Its own object: header with mark, one state indicator, pin / options / hide; thin level line; answer-first
  conversation; flat Pause / End bar. Text size, theme, material and opacity, Hide content and Minimize live behind one options
  popover. At 320 px wide the header drops the wordmark and the auto-send indicator unless it is on.
- **Other pages** (profile, vacancy, instructions, connections, test AI, settings, privacy, diagnostics) use the same page title,
  headed groups, ringed radio rows, tonal buttons and the same field style. Settings gained an Appearance section.

The native harness hooks (`.sidebar nav` button labels, `.save-bar`, `.chat-scroll`, `.jump-latest`, `.question-card`, …) are
unchanged, so the existing validation scripts still drive the new interface.

## 5. Native window and transparency

- Both windows are undecorated. The floating window is also `transparent`.
- `src-tauri/src/material.rs` asks DWM for the system backdrop itself (`DWMWA_SYSTEMBACKDROP_TYPE = DWMSBT_TRANSIENTWINDOW`,
  the system acrylic) and extends the frame over the client area; it also sets the immersive dark mode attribute so the tint
  matches. Tauri's own `Effect::Acrylic` was not used: its documentation warns about drag and resize cost on Windows 11 build 22000+.
- Before asking, it reads the Windows "Transparency effects" setting. If it is off, or the call fails (Windows 10, early Windows 11),
  the command returns `false` and the page draws a **solid** surface at 100 %, and Settings says why. The check runs again when the
  window gets focus, so the user can change the Windows setting while the window is open.
- The page paints only its background with `--float-alpha` (default 86 %, range 65–100 %). Text, controls and the level line are
  always opaque. The window opacity itself is never reduced.
- CSS `backdrop-filter` cannot blur other applications, so it is not used to simulate it.
- Windows itself turns acrylic into a solid colour when the window is inactive, in Battery Saver and in High Contrast.
- Transparency is aesthetic only. Nothing here touches screen capture, display affinity or any sharing behaviour.

**What was verified on this machine:** DWM accepted the calls, the corners are rounded by the system, the page switches to solid and
shows the explanation when transparency effects are off (they are off on the test machine), and the translucent / solid choice,
opacity range and storage sync work. **What could not be verified:** the real blur over live backgrounds, because turning
"Transparency effects" on is a system setting that was deliberately left alone. `scripts/ui-audit/backdrop.ps1` captures real
screen pixels over light, dark, photo-like and text backdrops and is ready to prove it once the setting is on.

## 6. Accessibility

WCAG 2.2 AA contrast is checked for every text and control pair in both themes (`node scripts/ui-audit/contrast.mjs`). Focus rings
use `--focus` at 3:1. Targets are at least 24 px. Every icon button has an accessible name; the segmented control and radios are
native inputs; `forced-colors` maps the controls to system colours; reduced motion removes shimmer and travel.

## 7. Tools

- `scripts/ui-audit/capture.mjs` — real screenshots of the compiled executable (isolated settings, loopback mock provider,
  synthetic documents). `VOZVI_BACKDROP=1` adds the OS-level floating captures.
- `scripts/ui-audit/backdrop.ps1` — floating window over a known backdrop, screen pixels.
- `scripts/ui-audit/contrast.mjs` — token contrast audit.

## 8. Independent critique and what changed

A fresh reviewer saw only real screenshots of the compiled app (not the code). First pass: 6.5/10 for both windows; the
home headline and title bar had identity, the session screen and form pages did not yet. Fixed afterwards:

- Hierarchy: the question is now a small label and the answer the largest text in the main window as well as in the floating one.
- The composer is one padded field (label, text, one footer row), its disabled Send is an outline instead of a grey blob.
- Floating window: **End session** is a quiet text action next to a large Pause (it was an equal red-tinted button in a live call);
  Stop response aligns with the text; the "generating" shimmer line is hidden because the stage line already says it.
- Floating options hide the material and opacity controls when Windows is not drawing transparency (no dead controls).
- Selected segment has its own token (`--thumb`) so it reads in dark; narrow window nav no longer shows a scrollbar and the
  capture buttons sit on the content edge; the welcome screen has the title bar (it had no way to move or close the window).

Left as known weaknesses (not fixed in this task): the right column of the active session (Transcript, Context and details) is
still dense, form pages share one rhythm but little variety, the Settings sub-navigation has no active marker, the language
switch appears twice, and the streaming caret is not drawn.

## 9. Verification

- `pnpm lint`, `pnpm typecheck`, `pnpm test` (155 tests, 13 files), `pnpm build`: pass.
- Rust: `cargo fmt --check`, clippy, tests for CPU and Vulkan: 296 passed, 9 ignored on each.
- Native harness `scripts/audio-validation/personalization.mjs` on both final executables: 17 phases, 0 console errors,
  0 layout problems, clean exits. Its floating-window text-size step was adapted to the new options popover. The first Vulkan run
  hit the 14 s limit while the large model loaded on a cold shader cache; the second run passed.
- Not repeated on purpose: semantic benchmarks, mass transcription and the 300-exchange test (history logic did not change), real
  ChatGPT quota.
- Idle footprint (welcome screen, 7 processes, 10 s sample): old 338.9 MB / 0.08 s CPU, new 346.9 MB / 0.08 s CPU. Move and
  resize of the translucent window could not be measured because Windows transparency effects are off here.
