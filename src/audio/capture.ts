import { invoke } from "@tauri-apps/api/core";
import type { DeviceSelection } from "./outputDevices";

/**
 * Lifecycle state of the capture session. The native controller is the only authority;
 * the UI displays what it reports and never infers that audio is being captured.
 */
export type CaptureState =
  | "idle"
  | "starting"
  | "capturing"
  | "pausing"
  | "paused"
  | "resuming"
  | "stopping"
  | "recovering"
  | "error";

export type CaptureErrorCode =
  | "speechModel"
  | "alreadyRunning"
  | "noDefaultDevice"
  | "endpointUnavailable"
  | "startFailed"
  | "captureFailed"
  | "unsupportedFormat"
  | "shutdownIncomplete"
  | "invalidState"
  | "invalidEndpoint"
  | "deviceLost"
  | "unsupportedPlatform";

export type StreamFormat = {
  sampleRate: number;
  channels: number;
  /** For example "float32", "pcm16" or "pcm24/32" (valid bits over container bits). */
  sampleFormat: string;
};

/** Pipeline diagnostics of the current segment: counters only, never audio. */
export type PipelineStatus = {
  inputSampleRate: number;
  outputSampleRate: number;
  chunksProduced: number;
  chunksConsumed: number;
  chunksDropped: number;
  queueDepth: number;
  queueHighWater: number;
  queueCapacity: number;
  lossMarkers: number;
  discontinuityMarkers: number;
  orderViolations: number;
  resets: number;
  sanitizedSamples: number;
  resamplerLatencyMs: number;
  consumerActive: boolean;
};

/** Counters and a coarse level of the current segment. Raw audio never reaches the frontend. */
export type CaptureStats = {
  framesCaptured: number;
  buffers: number;
  silentBuffers: number;
  discontinuities: number;
  /** Peak 0..1 since the previous status read, or null when unavailable. */
  level: number | null;
  /** Diagnostic peaks before the downmix and of the 16 kHz output (same rule as `level`). */
  rawLevel?: number | null;
  outLevel?: number | null;
};

export type CaptureError = { code: CaptureErrorCode; detail: string };

/** Counters summed over every segment of the session. */
export type SessionTotals = {
  sourceFrames: number;
  chunksProduced: number;
  chunksConsumed: number;
  chunksDropped: number;
  /** Still queued when a segment ended; discarded, never processed afterwards. */
  chunksDiscarded: number;
  discontinuities: number;
  lossMarkers: number;
};

/** Non-sensitive metadata of the logical session. */
export type SessionInfo = {
  id: number;
  /** Segment that is capturing, or that captured last. */
  segment: number;
  pauses: number;
  resumes: number;
  /** Successful automatic recoveries. */
  recoveries: number;
  activeMs: number;
  pausedMs: number;
  totals: SessionTotals;
};

export type RecoveryReason = "deviceLost" | "defaultChanged";

/** Progress of the running automatic recovery. */
export type RecoveryStatus = {
  /** The attempt that is running or ran last (0 while the first is pending). */
  attempt: number;
  maxAttempts: number;
  reason: RecoveryReason;
};

/** Whether native resources are verified released. */
export type CleanupState = "clean" | "workerPending" | "consumerPending";

export type CaptureStatus = {
  /**
   * Strictly increases with every status the native controller builds. A status is applied
   * only if its revision is newer than the last applied one, so replies that arrive out of
   * order (polls, command results) cannot roll the displayed state back.
   */
  revision: number;
  state: CaptureState;
  session: SessionInfo | null;
  format: StreamFormat | null;
  stats: CaptureStats;
  pipeline: PipelineStatus | null;
  /** Friendly name of the output the running segment opened (never its ID). */
  outputName: string | null;
  /** Last recoverable error, kept until the next successful operation. */
  error: CaptureError | null;
  /** Present while the state is "recovering". */
  recovery: RecoveryStatus | null;
  cleanup: CleanupState;
  /** Increases whenever Windows reports an output-device change. */
  devicesRevision: number;
  /** Whether the native endpoint-notification callback is registered. */
  deviceMonitor: boolean;
};

export const startCapture = (selection: DeviceSelection, assist = false) =>
  invoke<CaptureStatus>("start_capture", assist ? { selection, assist } : { selection });

export const pauseCapture = () => invoke<CaptureStatus>("pause_capture");

export const resumeCapture = () => invoke<CaptureStatus>("resume_capture");

export const stopCapture = () => invoke<CaptureStatus>("stop_capture");

export const captureStatus = () => invoke<CaptureStatus>("capture_status");

const KNOWN_CODES: CaptureErrorCode[] = [
  "speechModel",
  "alreadyRunning",
  "noDefaultDevice",
  "endpointUnavailable",
  "startFailed",
  "captureFailed",
  "unsupportedFormat",
  "shutdownIncomplete",
  "invalidState",
  "invalidEndpoint",
  "deviceLost",
  "unsupportedPlatform",
];

/** Maps a rejected IPC call to a known error code. */
export function errorCodeOf(error: unknown): CaptureErrorCode {
  const code = (error as { code?: unknown } | null)?.code;
  return KNOWN_CODES.includes(code as CaptureErrorCode)
    ? (code as CaptureErrorCode)
    : "startFailed";
}
