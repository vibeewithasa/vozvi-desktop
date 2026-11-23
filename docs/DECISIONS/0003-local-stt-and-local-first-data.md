# 0003. Local STT and local-first sensitive data

Status: Accepted as direction. **STT engine not selected. Not implemented.**

## Context

Interview audio and personal context (CVs, profiles, transcripts) are sensitive. Sending raw audio to a server raises privacy, cost and latency concerns.

## Decision

- Run speech-to-text locally for Spanish and English.
- Keep CVs, professional profiles, audio and transcripts on the user's machine by default, in local SQLite storage (`rusqlite`).
- Store user-provided AI credentials in OS-native secure storage.
- Connect to an external AI provider only after the user enables it. Then selected transcript text and authorized context may be sent to that provider; raw audio is not.
- Moonshine is a **candidate** only. The final engine is chosen after comparative benchmarks on defined hardware profiles (activity F0-07 defines the protocol).

## Consequences

- Local models cost CPU, memory and disk, and may be slower or less accurate than hosted STT. No measurements exist yet.
- Model downloads, licensing and updates need their own decisions.
- The backend does not hold personal context, so cross-device sync is out of scope for now.
- External providers have their own retention and terms; the UI must make the data flow visible.

## Alternatives

Hosted STT was not selected because of privacy and audio-upload concerns. Other local engines remain candidates in the benchmark.
