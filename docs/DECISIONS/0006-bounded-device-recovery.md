# 0006. Bounded, user-intent-first device recovery

Status: Accepted and implemented in F1-05.

## Context

An output device can be unplugged, disabled or replaced as the Windows default while a capture session runs. Silently ignoring it loses audio; reacting aggressively risks restart loops, a second worker, a capture the user stopped, or recording from a device the user did not choose.

## Decision

- Core Audio endpoint notifications are wake-up hints only. A callback sets an atomic flag; nothing is decided or executed inside it. What a change means is decided by re-resolving the user's selection.
- Default-role selections follow their role while a session is actively capturing; explicit endpoints are only ever recovered as themselves. Nothing ever substitutes another device.
- Recovery is a bounded episode (three attempts: now, +3 s, +10 s after the loss, changed from +1 s and +4 s after F1-06 hardware testing showed a USB endpoint needs more than 4 s to register again; a 20 s deadline for starting attempts; a storm guard of four recoveries per minute). Each attempt releases and verifies the old segment before starting a new one. Only device-related errors, classified by HRESULT, are retried.
- Stop and Pause cancel recovery and always win; recovery never starts from idle or paused, after application exit began, or while cleanup is incomplete. After exhaustion (attempts, deadline or storm guard) the session stays in `error` with its logical session and selection; later device events only update availability and never re-arm it, so only an explicit Retry leads to another capture attempt. A device that returns during an authorized episode is still recovered by that episode.
- Application exit disables recovery immediately (`begin_shutdown`), cancels the supervisor, asks the monitor to stop and then waits only a bounded time. Native threads are never terminated; an incomplete cleanup is reported as *requested*, not *confirmed*, and an endpoint callback that could not be unregistered is deliberately kept alive.
- The resolved endpoint ID stays native and is the whole identity; the friendly name is optional display metadata (a neutral localized label replaces a missing one, never the ID). The UI shows only that name and counters.

## Consequences

- Capture follows a default switch (headset plug-in) without user action, with a visible discontinuity and a new segment; no audio from before the switch is replayed.
- A device that keeps flapping, or a driver that blocks, ends in an explicit `error` the user can retry or stop, never in an endless loop or a silent hang.
- The strict overall deadline cannot be guaranteed if a driver call blocks; that case is reported as incomplete cleanup.

## Open questions

- Whether following a default-role change should require confirmation for privacy-sensitive users (today it follows, and the UI shows the active output name).
- Real-hardware coverage of unplug, replug and default changes (manual test matrix, part of F1-06 preparation).
