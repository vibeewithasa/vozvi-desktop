import { useEffect, useState } from "react";
import { useLocale } from "../i18n";
import type { MessageKey } from "../i18n/translations";
import {
  captureStatus,
  errorCodeOf,
  startCapture,
  stopCapture,
  type CaptureErrorCode,
  type CaptureStatus,
} from "./capture";
import type { DeviceSelection } from "./outputDevices";

const POLL_MS = 500;

const ERROR_TEXT: Record<CaptureErrorCode, MessageKey> = {
  alreadyRunning: "captureErrorAlready",
  noDefaultDevice: "captureErrorNoDefault",
  endpointUnavailable: "captureErrorEndpoint",
  startFailed: "captureErrorStart",
  captureFailed: "captureErrorFailed",
  unsupportedFormat: "captureErrorFormat",
  shutdownIncomplete: "captureErrorShutdown",
  unsupportedPlatform: "captureErrorUnsupported",
};

type Props = {
  selection: DeviceSelection;
  /** Called when a capture becomes active or inactive, so the device list can be locked. */
  onActiveChange: (active: boolean) => void;
};

/** Explicit start/stop of the diagnostic loopback capture. Shows counters only. */
export function CapturePanel({ selection, onActiveChange }: Props) {
  const { t } = useLocale();
  const [status, setStatus] = useState<CaptureStatus | null>(null);
  const [error, setError] = useState<CaptureErrorCode | null>(null);
  const [busy, setBusy] = useState(false);
  const capturing = status?.state === "capturing";

  useEffect(() => {
    if (!capturing) return;
    const timer = setInterval(() => {
      captureStatus()
        .then((next) => {
          if (next.state === "capturing") {
            setStatus(next);
          } else {
            // The native capture ended on its own (for example the device was removed).
            setStatus(null);
            setError(next.error?.code ?? "captureFailed");
            onActiveChange(false);
          }
        })
        .catch(() => {
          setStatus(null);
          setError("captureFailed");
          onActiveChange(false);
        });
    }, POLL_MS);
    return () => clearInterval(timer);
  }, [capturing, onActiveChange]);

  const start = async () => {
    setBusy(true);
    setError(null);
    try {
      setStatus(await startCapture(selection));
      onActiveChange(true);
    } catch (e) {
      setError(errorCodeOf(e));
    } finally {
      setBusy(false);
    }
  };

  const stop = async () => {
    setBusy(true);
    try {
      await stopCapture();
    } finally {
      setStatus(null);
      onActiveChange(false);
      setBusy(false);
    }
  };

  const stats = status?.stats;
  const format = status?.format;
  const pipeline = status?.pipeline;

  return (
    <section aria-labelledby="capture-heading" className="capture">
      <h2 id="capture-heading">{t("captureHeading")}</h2>
      <p>{t("captureNotice")}</p>

      <p role="status">{t(capturing ? "captureActive" : "captureIdle")}</p>
      {error && <p role="alert">{t(ERROR_TEXT[error])}</p>}

      <div className="capture-actions">
        <button type="button" onClick={() => void start()} disabled={busy || capturing}>
          {t("captureStart")}
        </button>
        <button type="button" onClick={() => void stop()} disabled={busy || !capturing}>
          {t("captureStop")}
        </button>
      </div>

      {capturing && stats && format && (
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
