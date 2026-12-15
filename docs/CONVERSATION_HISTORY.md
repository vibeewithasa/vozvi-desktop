# Session conversation history

During a capture session the assistant keeps one continuous conversation: every question that is
sent adds an exchange (question, answer, state) after the earlier ones. Nothing is replaced. The
main window and the floating window draw the same conversation.

## Where the state lives

The source of truth is Rust, in `src-tauri/src/conversation.rs` (pure model, unit tested) owned by
`Generation` in `src-tauri/src/local.rs`. The webview keeps a copy only to draw it; browser storage
holds nothing but the text-size preference.

- An `Exchange` has a stable `id`, a per-session `number`, the sent `question`, what was `heard` and
  the raw `original` transcript (when they differ), the `text` of the answer, `running`, `error`,
  `requestId`, `revision` and `variation`, provider and model, first-token and total latency, and
  `canRevise`.
- `assistant_snapshot(epoch, since)` returns a delta: `epoch` changes when a conversation starts or is
  discarded, `rev` grows on every change, and each exchange carries the `rev` of its last change. A
  reader that passes the `epoch` and `rev` it already has receives only what changed; any other
  reader receives everything. The server keeps nothing per reader, so both windows poll
  independently (150 ms) without affecting each other. `mergeConversation` (`src/assistant/assistant.ts`)
  rebuilds the list and asks for a full copy again if its totals do not add up.
- The connection test answer is a separate single slot (`testAnswer`); it never enters the history.

## One request at a time

| Situation | Behaviour |
| --- | --- |
| A question is sent while another answer is being written | The running request is stopped and keeps the text it had, marked as stopped. The new question is appended. Nothing is dropped. |
| The same question (same id and text) is sent twice | One request. The second call returns the running one. |
| Automatic sending with several questions waiting | They are sent one by one; the frontend waits until the sent exchange is visible and nothing runs. |
| Regenerate, shorten or expand while anything runs | Refused (`generationBusy`). The buttons are disabled with an explanation. |
| Provider error, quota error, empty answer | Stored in that exchange as an error. Never added to the model memory. No automatic retry. A quota error switches automatic sending off. |
| More than 300 exchanges in one session | The new question is refused with `historyFull`. Nothing is silently dropped. |

Every streaming event is addressed to `(exchange, requestId)`. An event of a request that no longer
owns its exchange (stopped, replaced, session ended or discarded, new session) is ignored.

## Revising one answer

Regenerate, Shorter and Longer act on the chosen exchange only. The earlier text is kept while the new
one is written; if the revision fails or is stopped the earlier answer comes back and the exchange
shows a note. Later questions are never removed or duplicated, and the exchange keeps its place.

Revisions need the prompt that was built for that question, so the prompts of the newest 12
exchanges are kept (`KEPT_PROMPTS`). Older exchanges stay readable and copyable but cannot be
revised (the button says why). Ending the session, revoking a document or clearing the memory also
forbids revisions, because the context they were built from is gone.

## History is not memory

The visible history can be long. What the provider receives is the existing short memory
(`prompt_builder::History`: the last 6 turns, bounded in size) plus the question and the allowed
documents. The Prompt Builder is unchanged. A revision updates its own turn in place in that memory
and never brings back a turn that was already evicted. Answers are capped at 32 KiB, so memory is
bounded: at most 300 exchanges, 12 kept prompts, 6 memory turns.

## Lifecycle and privacy

- The history exists only in memory. It is never written to disk, exported or sent anywhere as a
  whole. Closing the application deletes it.
- Pausing capture, hiding the floating window or closing it does not delete anything.
- Ending the session keeps the conversation readable (read-only) until the user clears it
  (confirmation required) or starts another session (also asks first). A new session starts with an
  empty history and an empty model memory; late events of the earlier session are ignored.
- Revoking a document cancels the running request, clears the memory and prepared prompts, and
  forbids revisions; the answers already on screen stay.

## Windows

- The floating window is always created by the main process and restores its last valid position and
  size (`floating-window.json` in the settings folder, validated against the connected monitors,
  minimum 320 x 280). Closing it with the title bar hides nothing else: capture and history continue.
- "Hide" only hides the window; it does not pause capture. The header shows the capture state so
  both are visible.
- Always on top is configurable in the main window and live in the floating window. Privacy mode
  (hide content) blanks questions and answers in both windows.
- Hiding the window from the user's own screen is a convenience. Vozvi does not claim that the window
  is invisible to a screen share: when sharing the whole desktop, everything on it can be captured;
  sharing one specific window shares only that window. There is no code to detect or evade
  monitoring tools or supervisors, and none should be added.

## Smart scroll

`useStickToBottom`: while the reader is at the end the view follows new text; scrolling up (wheel,
keys or drag) stops following, keeps the position exactly, and shows a "Latest" button that counts
new exchanges. Pressing it jumps to the end and resumes following. Each window keeps its own scroll
position. The scroll container opts out of browser scroll anchoring (`overflow-anchor: none`) because
the hook does the anchoring itself.

## Known limits

- Exchanges older than the newest 12 cannot be revised.
- Polling is 150 ms; text arrives in chunks as the provider streams, not per token.
- Markdown is a safe subset (paragraphs, lists, headings, code, bold, italic); links and HTML are shown
  as text.
