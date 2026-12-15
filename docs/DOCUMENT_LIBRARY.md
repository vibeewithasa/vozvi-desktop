# Document library, context selection and privacy controls

## Using documents

Open **My Information** or **Job Context**, then drag files onto the drop area or press **Add files**. Each file belongs to the section it was added to; the preview lets you move it. Vozvi reads PDF with selectable text, DOCX, TXT and Markdown. It does not run OCR, so scanned pages are not read.

| Limit | Value |
| --- | --- |
| File size | 10 MiB |
| PDF pages | 100 |
| Extracted text per document | 256 KiB |
| Documents in the library | 40, 4 MiB of text in total |

A longer file is not rejected for pages or text: it is cut at the limit and marked **Partial text**, as is a PDF with some unreadable pages.

**View text** shows what was extracted and lets you correct it. **Use in answers** keeps a document stored but stops sending it. Deleting asks for confirmation and removes only that document. Sharing is also controlled per section: nothing from a section is sent while its switch is off, and the switch takes effect after **Save settings**.

## Extraction and storage

Extraction runs inside the WebView on the bytes of the selected file (`pdfjs-dist`, `fflate`, `DOMParser`, `TextDecoder`). Vozvi never receives a file path and does not keep the original file. A parser failure stays in the page and cannot abort the native process, which is built with `panic = "abort"`. The extracted text is untrusted input: the native side validates its size and category again before storing it in `documents.bin`, encrypted with Windows DPAPI next to the settings file. Existing settings, credentials and the ChatGPT vault are not rewritten.

## What is sent with a question

The system message holds the fixed rules and the response preferences. The user message is JSON with these separate keys, each present only when it has content and is allowed: `professionalProfile`, `professionalDocuments`, `jobContext`, `jobDocuments`, `presentationInstructions`, `conversationContext` and `question`. File names are not sent. Document text is marked as untrusted data, and a job document is never evidence of the user's own experience.

Typed details keep their 8 KiB (profile) and 6 KiB (job) budgets. Documents have their own budgets of 12 KiB and 8 KiB. Text is split into fragments of about 800 bytes along headings and PDF page marks. Every enabled document keeps its first fragment, the rest are ranked by words shared with the question (recent questions count less), and the budget is filled in that order. A short library is therefore sent whole, and a long one is cut. There is no embedding model: a question phrased with none of the document's words falls back to document order. **Advanced: prompt preview and limits** shows the exact messages, the fragments used per document and what was shortened.

Turning off, editing or deleting a document cancels the running answer, clears conversation memory and discards the stored prompt, so Regenerate cannot send the old text again. Changing a section's sharing switch invalidates the previous answers in the same way.

## Privacy controls and their limits

- **Hide content** hides documents, notes, transcript, questions and answers in both Vozvi windows.
- The answer and the transcript can be hidden on their own.
- The main window can be minimized and the floating window hidden. Both come back through the usual controls.
- Shortcuts act only while a Vozvi window has focus: `Ctrl+Shift+H` content, `A` answer, `P` pause or resume, `F` floating window, `M` minimize. They can be changed in **Settings**.

Hiding is not pausing. Audio is captured until **Pause** or **End session**, and the header and taskbar title say so. Sharing one window usually leaves other windows out; sharing the whole screen includes everything visible. Vozvi does not hide from capture tools and does not detect or evade monitoring software. Use it only where assistance is allowed.

## Validation

Build the release, then run:

```powershell
node --experimental-strip-types scripts/audio-validation/personalization.mjs
```

The harness uses synthetic documents, a loopback provider, an isolated DPAPI directory and a separate WebView profile. It needs the `zira-en1.wav` and `es1.wav` fixtures described in [Personalized local assistance](PERSONALIZED_LOCAL_AI.md). Evidence and screenshots are written under `src-tauri/target/personalization-validation`. It does not sign in to ChatGPT or call a real provider.

## Results (P-LOCAL-04)

| Check | Result |
| --- | --- |
| `pnpm lint`, `pnpm typecheck`, `pnpm build` | Passed |
| `pnpm test` | 93 passed |
| `cargo fmt --check`, `cargo check`, `cargo clippy -D warnings` | Passed |
| `cargo test` | 216 passed, 4 hardware-only tests ignored |
| `pnpm tauri build --no-bundle` | Passed |
| Release harness with the `CABLE Input` endpoint | Passed, including the Spanish reference on its first playback |

Release executable SHA-256: `6b8e0e1abc901aac66c1dbb3b83db03d2bce5fd3aec6bc61d539d3e9ab28204e`. Sign-in and inference with a real ChatGPT account or provider were not run.

New dependencies: `pdfjs-dist` 6.5.438 (Apache-2.0) and `fflate` 0.8.4 (MIT).
