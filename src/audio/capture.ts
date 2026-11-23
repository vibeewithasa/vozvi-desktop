import { invoke } from "@tauri-apps/api/core";
import type { DeviceSelection } from "./outputDevices";

export type CaptureState = "idle" | "capturing" | "error";

export type CaptureErrorCode =
  | "alreadyRunning"
  | "noDefaultDevice"
  | "endpointUnavailable"
  | "startFailed"
  | "captureFailed"
  | "shutdownIncomplete"
  | "unsupportedPlatform";

export type StreamFormat = {
  sampleRate: number;
  channels: number;
  sampleFormat: "float32" | "pcm16" | "pcm24" | "pcm32" | "unsupported";
};

/** Counters and a coarse level only. Raw audio never reaches the frontend. */
export type CaptureStats = {
  framesCaptured: number;
  buffers: number;
  silentBuffers: number;
  discontinuities: number;
  /** Peak 0..1 since the previous status read, or null when unavailable. */
  level: number | null;
};

export type CaptureError = { code: CaptureErrorCode; detail: string };

export type CaptureStatus = {
  state: CaptureState;
  format: StreamFormat | null;
  stats: CaptureStats;
  error: CaptureError | null;
};

export const startCapture = (selection: DeviceSelection) =>
  invoke<CaptureStatus>("start_capture", { selection });

export const stopCapture = () => invoke<CaptureStatus>("stop_capture");

export const captureStatus = () => invoke<CaptureStatus>("capture_status");

/** Maps a rejected IPC call to a known error code. */
export function errorCodeOf(error: unknown): CaptureErrorCode {
  const code = (error as { code?: unknown } | null)?.code;
  const known: CaptureErrorCode[] = [
    "alreadyRunning",
    "noDefaultDevice",
    "endpointUnavailable",
    "startFailed",
    "captureFailed",
    "shutdownIncomplete",
    "unsupportedPlatform",
  ];
  return known.includes(code as CaptureErrorCode)
    ? (code as CaptureErrorCode)
    : "startFailed";
}
