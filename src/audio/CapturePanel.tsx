import { useCallback, useEffect, useRef, useState } from "react";
import { useLocale } from "../i18n";
import type { MessageKey } from "../i18n/translations";
import {
  captureStatus,
  errorCodeOf,
  pauseCapture,
  resumeCapture,
  startCapture,
  stopCapture,
  type CaptureErrorCode,
  type CaptureState,
  type CaptureStatus,
  type RecoveryReason,
} from "./capture";
import { Activity } from "../ui";
import { LevelWave, appendLevel } from "./levelWave";
import type { DeviceSelection } from "./outputDevices";

const POLL_MS = 500;

type Action = "start" | "pause" | "resume" | "stop";

const ERROR_TEXT: Record<CaptureErrorCode, MessageKey> = {
  speechModel: "localCaptureModelError",
  alreadyRunning: "captureErrorAlready",
  noDefaultDevice: "captureErrorNoDefault",
  endpointUnavailable: "captureErrorEndpoint",
  startFailed: "captureErrorStart",
  captureFailed: "captureErrorFailed",
  unsupportedFormat: "captureErrorFormat",
  shutdownIncomplete: "captureErrorShutdown",
  invalidState: "captureErrorInvalid",
  invalidEndpoint: "captureErrorInvalidEndpoint",
  deviceLost: "captureErrorDeviceLost",
  unsupportedPlatform: "captureErrorUnsupported",
};

/** Text for each state the native controller can report. */
const STATE_TEXT: Record<CaptureState, MessageKey> = {
  idle: "captureIdle",
  starting: "captureStateStarting",
  capturing: "captureActive",
  pausing: "captureStatePausing",
  paused: "captureStatePaused",
  resuming: "captureStateResuming",
  stopping: "captureStateStopping",
  recovering: "captureStateRecovering",
  error: "captureStateError",
};

const RECOVERY_REASON_TEXT: Record<RecoveryReason, MessageKey> = {
  deviceLost: "captureRecoveryDeviceLost",
  defaultChanged: "captureRecoveryDefaultChanged",
};

/** Text while a request is in flight and the native state has not changed yet. */
const PENDING_TEXT: Record<Action, MessageKey> = {
  start: "captureStateStarting",
  pause: "captureStatePausing",
  resume: "captureStateResuming",
  stop: "captureStateStopping",
};

const TRANSITIONAL: CaptureState[] = ["starting", "pausing", "resuming", "stopping"];

const seconds = (ms: number) => Math.round(ms / 1000);

type Props = {
  selection: DeviceSelection;
  assist?: boolean;
  startDisabled?: boolean;
  /** Starting would discard a finished conversation that is still being read; ask first. */
  replacesConversation?: boolean;
  /** Headline while idle, in assist mode. */
  title?: MessageKey;
  /** Set while no AI service is ready: connecting becomes the main action and starting only transcribes. */
  connect?: () => void;
  /** Called when the person presses Start, before anything is requested: that press authorizes what Home showed. */
  onStart?: () => void;
  /** What starting authorizes, said next to the button that does it. */
  startNote?: MessageKey;
  /**
   * Called with `true` while a capture session exists (including paused) or a request is in
   * flight, so the output device cannot be changed under it.
   */
  onActiveChange: (active: boolean) => void;
};

/**
 * Explicit start, pause, resume and stop of the diagnostic loopback capture. The native
 * session controller is the only authority: this panel shows its state and never decides
 * on its own that audio is, or is no longer, being captured. Shows counters only.
 */
export function CapturePanel({ selection, onActiveChange, assist = false, startDisabled = false, replacesConversation = false, title = "homeHeadline", connect, onStart, startNote }: Props) {
  const { t } = useLocale();
  const [status, setStatus] = useState<CaptureStatus | null>(null);
  const [error, setError] = useState<CaptureErrorCode | null>(null);
  const [pending, setPending] = useState<Action | null>(null);
  const [confirming, setConfirming] = useState(false);
  /** Recent peaks reported by the native session, for the level line. Empty unless audio is captured. */
  const [levels, setLevels] = useState<number[]>([]);
  /**
   * The native state is unknown until the first status arrives, and again whenever a status
   * request fails. While unknown the panel never assumes the controller is idle.
   */
  const [unknown, setUnknown] = useState(true);
  /** Bumped by every user action: errors of superseded requests are ignored. */
  const seq = useRef(0);
  const actions = useRef<HTMLDivElement>(null);
  const actionHadFocus = useRef(false);
  /** Revision of the newest native status applied; older ones are discarded. */
  const lastRevision = useRef(0);
  /** At most one status poll is in flight at a time. */
  const pollInFlight = useRef(false);

  /**
   * Applies a native status unless it is older than one already applied. The revision is
   * assigned natively in build order, so this holds for poll replies and command replies
   * alike, however they are reordered on the way back.
   */
  const accept = useCallback((next: CaptureStatus) => {
    if (next.revision <= lastRevision.current) return;
    lastRevision.current = next.revision;
    setLevels((previous) => (next.state === "capturing" ? appendLevel(previous, next.stats?.level) : []));
    setStatus(next);
    setUnknown(false);
  }, []);

  const native: CaptureState = status?.state ?? "idle";
  const active = native !== "idle";

  // "Capture recovered": shown when the automatic recoveries counter goes up, until the next
  // user action. The counter itself comes from the native session.
  const recoveries = status?.session?.recoveries ?? 0;
  const seenRecoveries = useRef(0);
  const [recoveredNote, setRecoveredNote] = useState(false);
  useEffect(() => {
    if (recoveries > seenRecoveries.current) setRecoveredNote(true);
    seenRecoveries.current = recoveries;
  }, [recoveries]);
  const reconciling = active || unknown;

  useEffect(() => {
    onActiveChange(active || unknown || pending !== null);
  }, [active, unknown, pending, onActiveChange]);

  // Reconcile with the native controller: immediately, and then for as long as a session
  // exists or the state is unknown, so a worker that ended on its own, a recovery or a
  // cleanup that finished late is noticed and a failed request is retried.
  useEffect(() => {
    let alive = true;
    const tick = () => {
      if (pollInFlight.current) return;
      pollInFlight.current = true;
      captureStatus()
        .then((next) => {
          if (alive) accept(next);
        })
        .catch(() => {
          if (alive) setUnknown(true);
        })
        .finally(() => {
          pollInFlight.current = false;
        });
    };
    tick();
    const timer = reconciling ? setInterval(tick, POLL_MS) : undefined;
    return () => {
      alive = false;
      if (timer) clearInterval(timer);
    };
  }, [reconciling, accept]);

  // An action that is not shown in the new state (Pause after Start, Start after Stop) takes its focus with it:
  // hand the focus to the action that replaced it, so keyboard users do not land on the page body.
  useEffect(() => {
    const node = actions.current;
    if (!node || !actionHadFocus.current || node.contains(document.activeElement)) return;
    const next = [...node.querySelectorAll("button")].find((button) => !button.disabled && button.offsetParent !== null);
    next?.focus();
  }, [native]);

  const run = async (action: Action) => {
    const mine = ++seq.current;
    setPending(action);
    setError(null);
    setRecoveredNote(false);
    if (action === "start") onStart?.();
    try {
      const next =
        action === "start"
          ? await startCapture(selection, assist)
          : action === "pause"
            ? await pauseCapture()
            : action === "resume"
              ? await resumeCapture()
              : await stopCapture();
      accept(next);
    } catch (e) {
      if (mine !== seq.current) return; // a newer request (for example stop) owns the outcome
      setError(errorCodeOf(e));
      // The request failed or was interrupted: ask the native controller what is true now.
      try {
        accept(await captureStatus());
      } catch {
        setUnknown(true);
      }
    } finally {
      if (mine === seq.current) setPending(null);
    }
  };

  const transitional = TRANSITIONAL.includes(native);
  const busy = pending !== null || transitional;
  const recoverable =
    native === "error" && status?.cleanup === "clean" && status.error?.code !== "shutdownIncomplete";
  // Start needs a confirmed idle: a failed or missing status never counts as idle.
  const canStart = !busy && !unknown && !startDisabled && native === "idle";
  const canPause = !busy && !unknown && (native === "capturing" || native === "recovering");
  const canResume = !busy && !unknown && (native === "paused" || recoverable);
  // Stop is always available once anything is happening, even while another request is
  // pending: the native controller lets it supersede that request.
  // While the state is unknown a capture may still be running, so Stop stays available.
  const canStop =
    pending !== "stop" && native !== "stopping" && (active || unknown || pending !== null);

  // Preparing is shown from the press until the native controller says it is capturing: the model may be loading.
  const starting = pending === "start" || native === "starting";
  const [slow, setSlow] = useState(false);
  useEffect(() => {
    if (!starting) return;
    const timer = setTimeout(() => setSlow(true), 1200);
    return () => { clearTimeout(timer); setSlow(false); };
  }, [starting]);
  const stateText: MessageKey = transitional
    ? STATE_TEXT[native]
    : pending
      ? PENDING_TEXT[pending]
      : unknown
        ? "captureStatusUnknown"
        : STATE_TEXT[native];
  const alertCode = error ?? status?.error?.code ?? null;

  const session = status?.session ?? null;
  const stats = status?.stats;
  const format = status?.format;
  const pipeline = status?.pipeline;
  const Diagnostics = assist ? "details" : "div";

  return (
    <section aria-labelledby="capture-heading" className="capture">
      <h2 id="capture-heading" className={assist && !active ? "display" : undefined}>
        {t(assist ? (active ? "localAssistance" : title) : "captureHeading")}
      </h2>
      <LevelWave levels={levels} live={native === "capturing"} />
      <p className="lead">{t(assist ? "localCaptureNotice" : "captureNotice")}</p>

      <p role="status" data-state={starting ? "starting" : native}>{starting && <Activity />}{t(stateText)}</p>
      {starting && slow && <p className="field-note">{t("captureStartingDetail")}</p>}
      {status && status.cleanup !== "clean" && <p>{t("captureCleanupPending")}</p>}
      {alertCode && <p role="alert">{t(ERROR_TEXT[alertCode])}</p>}
      {native === "paused" && status?.error && <p>{t("captureResumeFailed")}</p>}
      {native === "recovering" && status?.recovery && (
        <>
          <p>
            {status.recovery.attempt > 0
              ? t("captureRecoveryAttempt", {
                  attempt: status.recovery.attempt,
                  max: status.recovery.maxAttempts,
                })
              : t("captureRecoveryPending")}
          </p>
          <p>{t(RECOVERY_REASON_TEXT[status.recovery.reason])}</p>
        </>
      )}
      {native === "capturing" && recoveredNote && <p role="status">{t("captureRecovered")}</p>}
      {native === "capturing" && (
        <p>
          {status?.outputName
            ? t("captureOutputName", { name: status.outputName })
            : t("captureOutputUnnamed")}
        </p>
      )}

      {confirming && canStart && (
        <div className="confirm-start" role="alertdialog" aria-label={t("chatStartReplaces")}
          onKeyDown={(event) => { if (event.key === "Escape") setConfirming(false); }}>
          <p>{t("chatStartReplaces")}</p>
          {/* Keeping the conversation is the safe default: Enter on a stray focus must not wipe it. */}
          <button type="button" autoFocus onClick={() => setConfirming(false)}>{t("chatStartKeep")}</button>
          <button type="button" className="danger" onClick={() => { setConfirming(false); void run("start"); }}>
            {t("chatStartConfirm")}
          </button>
        </div>
      )}
      <div className="capture-actions" ref={actions} onFocus={() => { actionHadFocus.current = true; }}
        onBlur={(event) => { if (event.relatedTarget) actionHadFocus.current = false; }}>
        {assist && connect && native === "idle" && (
          <button type="button" disabled={busy} onClick={connect}>{t("homeConnectAi")}</button>
        )}
        <button type="button" onClick={() => (replacesConversation ? setConfirming(true) : void run("start"))} disabled={!canStart} aria-busy={starting}>
          {starting ? t("captureStateStarting") : t(assist ? (connect ? "localStartTranscript" : "localStart") : "captureStart")}
        </button>
        <button type="button" onClick={() => void run("pause")} disabled={!canPause}>
          {t(assist ? "localPause" : "capturePause")}
        </button>
        <button type="button" onClick={() => void run("resume")} disabled={!canResume}>
          {t(native === "error" ? "captureRetry" : assist ? "localResumeCapture" : "captureResume")}
        </button>
        <button type="button" className={assist ? "danger" : undefined} onClick={() => void run("stop")} disabled={!canStop}>
          {t(assist ? (starting ? "captureCancelStart" : "localFinish") : "captureStop")}
        </button>
      </div>
      {assist && startNote && native === "idle" && !starting && <p className="field-note">{t(startNote)}</p>}

      {session && (
        <Diagnostics>
          {assist && <summary>{t("localAudioDetails")}</summary>}
        <ul className="capture-stats">
          <li>{t("sessionInfo", { session: session.id, segment: session.segment })}</li>
          <li>{t("sessionCounts", { pauses: session.pauses, resumes: session.resumes })}</li>
          {session.recoveries > 0 && (
            <li>{t("sessionRecoveries", { count: session.recoveries })}</li>
          )}
          <li>
            {t("sessionDuration", {
              active: seconds(session.activeMs),
              paused: seconds(session.pausedMs),
            })}
          </li>
          <li>{t("sessionFrames", { count: session.totals.sourceFrames })}</li>
          <li>
            {t("sessionChunks", {
              produced: session.totals.chunksProduced,
              consumed: session.totals.chunksConsumed,
              dropped: session.totals.chunksDropped,
              discarded: session.totals.chunksDiscarded,
            })}
          </li>
        </ul>

      {native === "capturing" && stats && format && (
        <ul className="capture-stats">
          <li>
            {t("captureFormat", {
              rate: format.sampleRate,
              channels: format.channels,
              format: format.sampleFormat,
            })}
          </li>
          <li>{t("captureFrames", { count: stats.framesCaptured })}</li>
          <li>{t("captureSilent", { count: stats.silentBuffers })}</li>
          <li>{t("captureDiscontinuities", { count: stats.discontinuities })}</li>
          {pipeline && (
            <>
              <li>
                {t("pipelineRates", {
                  input: pipeline.inputSampleRate,
                  output: pipeline.outputSampleRate,
                })}
              </li>
              <li>
                {t("pipelineQueue", {
                  depth: pipeline.queueDepth,
                  capacity: pipeline.queueCapacity,
                  peak: pipeline.queueHighWater,
                })}
              </li>
              <li>{t("pipelineDropped", { count: pipeline.chunksDropped })}</li>
              <li>
                {t(assist
                  ? pipeline.consumerActive ? "localSpeechEngineActive" : "localSpeechEngineWaiting"
                  : pipeline.consumerActive ? "pipelineConsumerActive" : "pipelineConsumerWaiting")}
              </li>
              <li>{t("pipelineResets", { count: pipeline.resets })}</li>
              <li>
                {t("pipelineProblems", {
                  count: pipeline.orderViolations + pipeline.sanitizedSamples,
                })}
              </li>
            </>
          )}
          <li>
            {stats.level === null ? (
              t("captureLevelUnavailable")
            ) : (
              <label>
                {t("captureLevel")}{" "}
                <meter min={0} max={1} value={stats.level} aria-label={t("captureLevel")} />
              </label>
            )}
          </li>
        </ul>
      )}
        </Diagnostics>
      )}
    </section>
  );
}
