# 0002. Full-output WASAPI Loopback capture contract

Status: Accepted as a product contract. Implemented incrementally (F1-02 acquisition, F1-03 pipeline, F1-04 start/pause/resume/stop); device-change handling (F1-05) is not implemented.

## Context

Vozvi needs the interviewer's voice from video-call software. Per-application audio isolation adds complexity and is not required for the product.

## Decision

Capture with WASAPI Loopback on the playback device the user selects, taking the full output mix of that device. Do not deliberately capture the local microphone. Raw audio is not stored or uploaded by default. Capture requires explicit user start, pause, resume and stop, and the UI must state that the whole output mix is captured.

## Consequences

- The mix can include interviewer audio, music, notifications, videos and other software.
- The user's voice can still appear if it is routed into the selected output (monitoring, sidetone, software). Documentation and UI must not claim otherwise.
- Consent and recording rules differ by jurisdiction. Notices do not remove legal obligations, and no legal review has been done.
- Device removal or capture failure must stop capture cleanly and let the user recover.

## Open questions

- Behavior when the selected device changes or is disconnected mid-session.
- Handling of exclusive-mode streams and protected content.
- Hardware test matrix (planned, not defined).
