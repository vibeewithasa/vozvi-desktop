import { useEffect, useRef, useState } from "react";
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
} from "./capture";
import type { DeviceSelection } from "./outputDevices";

const POLL_MS = 500;

type Action = "start" | "pause" | "resume" | "stop";

const ERROR_TEXT: Record<CaptureErrorCode, MessageKey> = {
  alreadyRunning: "captureErrorAlready",
  noDefaultDevice: "captureErrorNoDefault",
  endpointUnavailable: "captureErrorEndpoint",
  startFailed: "captureErrorStart",
  captureFailed: "captureErrorFailed",
  unsupportedFormat: "captureErrorFormat",
  shutdownIncomplete: "captureErrorShutdown",
  invalidState: "captureErrorInvalid",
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
  error: "captureStateError",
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
export function CapturePanel({ selection, onActiveChange }: Props) {
  const { t } = useLocale();
  const [status, setStatus] = useState<CaptureStatus | null>(null);
  const [error, setError] = useState<CaptureErrorCode | null>(null);
  const [pending, setPending] = useState<Action | null>(null);
  /** Bumped by every user action: results of superseded requests and polls are ignored. */
  const seq = useRef(0);

  const native: CaptureState = status?.state ?? "idle";
  const active = native !== "idle";

  useEffect(() => {
    onActiveChange(active || pending !== null);
  }, [active, pending, onActiveChange]);

  // Pick up a session that already exists natively (for example after the page reloaded).
  useEffect(() => {
    let alive = true;
    captureStatus()
      .then((next) => {
        if (alive && seq.current === 0 && next.state !== "idle") setStatus(next);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, []);

  // Reconcile with the native controller for as long as a session exists, so a worker that
  // ended on its own or a cleanup that finished late is noticed.
  useEffect(() => {
    if (!active) return;
    const timer = setInterval(() => {
      const issuedAt = seq.current;
      captureStatus()
        .then((next) => {
          if (issuedAt === seq.current) setStatus(next);
        })
        .catch(() => {
          if (issuedAt === seq.current) setError("captureFailed");
        });
    }, POLL_MS);
    return () => clearInterval(timer);
  }, [active]);

  const run = async (action: Action) => {
    const mine = ++seq.current;
    setPending(action);
    setError(null);
    try {
      const next =
        action === "start"
          ? await startCapture(selection)
          : action === "pause"
            ? await pauseCapture()
            : action === "resume"
              ? await resumeCapture()
              : await stopCapture();
      if (mine === seq.current) setStatus(next);
    } catch (e) {
      if (mine !== seq.current) return; // a newer request (for example stop) owns the outcome
      setError(errorCodeOf(e));
      // The request failed or was interrupted: ask the native controller what is true now.
      try {
        const next = await captureStatus();
        if (mine === seq.current) setStatus(next);
      } catch {
        // keep the last known state; the error above is shown
      }
    } finally {
      if (mine === seq.current) setPending(null);
    }
  };

  const transitional = TRANSITIONAL.includes(native);
  const busy = pending !== null || transitional;
  const recoverable =
    native === "error" && status?.cleanup === "clean" && status.error?.code !== "shutdownIncomplete";
  const canStart = !busy && native === "idle";
  const canPause = !busy && native === "capturing";
  const canResume = !busy && (native === "paused" || recoverable);
  // Stop is always available once anything is happening, even while another request is
  // pending: the native controller lets it supersede that request.
  const canStop = pending !== "stop" && native !== "stopping" && (active || pending !== null);

  const stateText = transitional
    ? STATE_TEXT[native]
    : pending
      ? PENDING_TEXT[pending]
      : STATE_TEXT[native];
  const alertCode = error ?? status?.error?.code ?? null;

  const session = status?.session ?? null;
  const stats = status?.stats;
  const format = status?.format;
  const pipeline = status?.pipeline;

  return (
    <section aria-labelledby="capture-heading" className="capture">
      <h2 id="capture-heading">{t("captureHeading")}</h2>
      <p>{t("captureNotice")}</p>

      <p role="status">{t(stateText)}</p>
      {status && status.cleanup !== "clean" && <p>{t("captureCleanupPending")}</p>}
      {alertCode && <p role="alert">{t(ERROR_TEXT[alertCode])}</p>}
      {native === "paused" && status?.error && <p>{t("captureResumeFailed")}</p>}

      <div className="capture-actions">
        <button type="button" onClick={() => void run("start")} disabled={!canStart}>
          {t("captureStart")}
        </button>
        <button type="button" onClick={() => void run("pause")} disabled={!canPause}>
          {t("capturePause")}
        </button>
        <button type="button" onClick={() => void run("resume")} disabled={!canResume}>
          {t("captureResume")}
        </button>
        <button type="button" onClick={() => void run("stop")} disabled={!canStop}>
          {t("captureStop")}
        </button>
      </div>

      {session && (
        <ul className="capture-stats">
          <li>{t("sessionInfo", { session: session.id, segment: session.segment })}</li>
          <li>{t("sessionCounts", { pauses: session.pauses, resumes: session.resumes })}</li>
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
      )}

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
                {t(pipeline.consumerActive ? "pipelineConsumerActive" : "pipelineConsumerWaiting")}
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
    </section>
  );
}
