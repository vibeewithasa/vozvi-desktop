import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { invoke } from "@tauri-apps/api/core";
import { LocaleProvider } from "../i18n";
import { LOCALE_STORAGE_KEY } from "../i18n/storage";
import { CapturePanel } from "./CapturePanel";
import type { CaptureStatus, SessionInfo } from "./capture";
import type { DeviceSelection } from "./outputDevices";

const noStats = { framesCaptured: 0, buffers: 0, silentBuffers: 0, discontinuities: 0, level: null };

/** Revision 0 means: the mock assigns the next revision itself, like the native controller. */
const idle: CaptureStatus = {
  revision: 0,
  state: "idle",
  session: null,
  format: null,
  stats: noStats,
  pipeline: null,
  outputName: null,
  error: null,
  recovery: null,
  cleanup: "clean",
  devicesRevision: 0,
  deviceMonitor: true,
};

const pipelineStatus = {
  inputSampleRate: 48000,
  outputSampleRate: 16000,
  chunksProduced: 120,
  chunksConsumed: 118,
  chunksDropped: 4,
  queueDepth: 2,
  queueHighWater: 9,
  queueCapacity: 150,
  lossMarkers: 1,
  discontinuityMarkers: 0,
  orderViolations: 0,
  resets: 3,
  sanitizedSamples: 0,
  resamplerLatencyMs: 15,
  consumerActive: true,
};

const info = (over: Partial<SessionInfo> = {}): SessionInfo => ({
  id: 1,
  segment: 1,
  pauses: 0,
  resumes: 0,
  recoveries: 0,
  activeMs: 4200,
  pausedMs: 0,
  totals: {
    sourceFrames: 48000,
    chunksProduced: 100,
    chunksConsumed: 98,
    chunksDropped: 1,
    chunksDiscarded: 1,
    discontinuities: 0,
    lossMarkers: 0,
  },
  ...over,
});

const capturing = (
  frames: number,
  level: number | null = 0.4,
  session: Partial<SessionInfo> = {},
): CaptureStatus => ({
  revision: 0,
  state: "capturing",
  session: info(session),
  format: { sampleRate: 48000, channels: 2, sampleFormat: "float32" },
  stats: { framesCaptured: frames, buffers: 3, silentBuffers: 1, discontinuities: 2, level },
  pipeline: { ...pipelineStatus },
  outputName: "Speakers",
  error: null,
  recovery: null,
  cleanup: "clean",
  devicesRevision: 0,
  deviceMonitor: true,
});

const paused = (over: Partial<CaptureStatus> = {}): CaptureStatus => ({
  revision: 0,
  state: "paused",
  session: info({ pauses: 1, pausedMs: 2000 }),
  format: null,
  stats: noStats,
  pipeline: null,
  outputName: null,
  error: null,
  recovery: null,
  cleanup: "clean",
  devicesRevision: 0,
  deviceMonitor: true,
  ...over,
});


const recovering = (
  attempt: number,
  reason: "deviceLost" | "defaultChanged" = "deviceLost",
  over: Partial<CaptureStatus> = {},
): CaptureStatus => ({
  ...paused(),
  state: "recovering",
  session: info({ pausedMs: 0 }),
  error: { code: "endpointUnavailable", detail: "x" },
  recovery: { attempt, maxAttempts: 3, reason },
  ...over,
});
type Command =
  | "start_capture"
  | "pause_capture"
  | "resume_capture"
  | "stop_capture"
  | "capture_status";
type Handlers = Partial<Record<Command, (arg?: unknown) => unknown>>;

/**
 * `capture_status` answers "idle" until `start_capture` has been invoked, like the real
 * controller, unless the test says a native session already exists.
 */
function backend(h: Handlers, opts: { existing?: boolean } = {}) {
  let started = false;
  let revision = 0;
  // Statuses with revision 0 get the next revision when the reply is produced.
  const stamp = (v: unknown) =>
    v && typeof v === "object" && (v as CaptureStatus).revision === 0
      ? { ...(v as CaptureStatus), revision: ++revision }
      : v;
  vi.mocked(invoke).mockImplementation(((command: string, args?: unknown) => {
    if (command === "start_capture") started = true;
    if (command === "capture_status" && !started && !opts.existing) {
      return Promise.resolve(stamp(idle));
    }
    const fn = h[command as Command];
    if (!fn) return Promise.reject(new Error(`unexpected command ${command}`));
    try {
      return Promise.resolve(fn(args)).then(stamp);
    } catch (e) {
      return Promise.reject(e);
    }
  }) as never);
}

function deferred<T>() {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const calls = (command: string) => vi.mocked(invoke).mock.calls.filter(([c]) => c === command);

/**
 * Renders the panel and, unless told otherwise, waits for the first native status: Start stays
 * disabled until the controller has confirmed it is idle.
 */
async function mount(
  {
    locale = "en",
    selection = { kind: "systemDefault" } as DeviceSelection,
    settled = true,
  } = {},
  onActiveChange: (a: boolean) => void = () => {},
) {
  window.localStorage.setItem(LOCALE_STORAGE_KEY, locale);
  const view = render(
    <LocaleProvider>
      <CapturePanel selection={selection} onActiveChange={onActiveChange} />
    </LocaleProvider>,
  );
  if (settled) {
    const start = locale === "es" ? "Iniciar captura" : "Start capture";
    await waitFor(() => expect(enabled(start)).toBe(true));
  }
  return view;
}

const button = (name: string) => screen.getByRole("button", { name }) as HTMLButtonElement;
const enabled = (name: string) => !button(name).disabled;

beforeEach(() => {
  vi.mocked(invoke).mockReset();
  window.localStorage.clear();
});
afterEach(cleanup);

describe("CapturePanel", () => {
  it("states clearly that nothing runs until the user starts, and shows the mixed-audio notice", async () => {
    backend({});
    await mount();
    expect(screen.getByText("Not capturing")).toBeTruthy();
    expect(screen.getByText(/entire output mix of the selected device/)).toBeTruthy();
    expect(screen.getByText(/your own voice if it is routed to that output/)).toBeTruthy();
    expect(screen.getByText(/The microphone is not captured/)).toBeTruthy();
    expect(screen.getByText(/Other sounds can affect later transcription and suggestions/)).toBeTruthy();
    expect(screen.getByText(/pause or close unrelated playback/)).toBeTruthy();
    expect(enabled("Start capture")).toBe(true);
    for (const name of ["Pause capture", "Resume capture", "Stop capture"]) {
      expect(enabled(name)).toBe(false);
    }
    expect(calls("start_capture")).toHaveLength(0);
  });

  it("starts only on an explicit click, sending the current selection", async () => {
    backend({ start_capture: () => capturing(0, null), capture_status: () => capturing(10) });
    const onActive = vi.fn();
    await mount({ selection: { kind: "communicationsDefault" } }, onActive);
    await userEvent.click(button("Start capture"));
    expect(await screen.findByText("Capturing the audio output")).toBeTruthy();
    expect(calls("start_capture")[0][1]).toEqual({ selection: { kind: "communicationsDefault" } });
    expect(onActive).toHaveBeenLastCalledWith(true);
    expect(enabled("Start capture")).toBe(false);
    expect(enabled("Pause capture")).toBe(true);
    expect(enabled("Resume capture")).toBe(false);
    expect(enabled("Stop capture")).toBe(true);
  });

  it("names the output in use, or shows a neutral label when Windows gave no name (never an ID)", async () => {
    backend({ start_capture: () => capturing(0, null), capture_status: () => capturing(10) });
    await mount();
    await userEvent.click(button("Start capture"));
    expect(await screen.findByText("Capturing from: Speakers")).toBeTruthy();
    cleanup();
    vi.mocked(invoke).mockReset();
    backend({
      start_capture: () => ({ ...capturing(0, null), outputName: null }),
      capture_status: () => ({ ...capturing(10), outputName: null }),
    });
    await mount({ locale: "es" });
    await userEvent.click(button("Iniciar captura"));
    expect(await screen.findByText(/su nombre no está disponible/)).toBeTruthy();
  });

  it("shows live counters and the level from polled status", async () => {
    backend({ start_capture: () => capturing(0, null), capture_status: () => capturing(96000, 0.5) });
    await mount();
    await userEvent.click(button("Start capture"));
    expect(await screen.findByText("Frames captured: 96000", {}, { timeout: 3000 })).toBeTruthy();
    expect(screen.getByText("Silent buffers: 1")).toBeTruthy();
    expect(screen.getByText("Discontinuities: 2")).toBeTruthy();
    expect(screen.getByText("Format: 48000 Hz, 2 channels, float32")).toBeTruthy();
    expect((screen.getByLabelText("Signal level") as HTMLMeterElement).value).toBe(0.5);
  });

  it("shows non-sensitive pipeline diagnostics", async () => {
    backend({ start_capture: () => capturing(0, null), capture_status: () => capturing(5) });
    await mount();
    await userEvent.click(button("Start capture"));
    expect(await screen.findByText("Processing: 48000 Hz to 16000 Hz mono", {}, { timeout: 3000 })).toBeTruthy();
    expect(screen.getByText("Queue: 2 of 150 chunks (peak 9)")).toBeTruthy();
    expect(screen.getByText("Dropped chunks: 4")).toBeTruthy();
    expect(screen.getByText("Diagnostic consumer: receiving audio")).toBeTruthy();
    expect(screen.getByText("Resets after gaps: 3")).toBeTruthy();
    expect(screen.getByText("Processing problems: 0")).toBeTruthy();
  });

  it("shows when the consumer is still waiting and counts processing problems", async () => {
    const status = capturing(5);
    status.pipeline = { ...pipelineStatus, consumerActive: false, orderViolations: 2, sanitizedSamples: 3 };
    backend({ start_capture: () => capturing(0, null), capture_status: () => status });
    await mount();
    await userEvent.click(button("Start capture"));
    expect(await screen.findByText("Diagnostic consumer: waiting for audio", {}, { timeout: 3000 })).toBeTruthy();
    expect(screen.getByText("Processing problems: 5")).toBeTruthy();
  });

  it("explains when no audio has arrived since the last update", async () => {
    backend({ start_capture: () => capturing(0, null), capture_status: () => capturing(5, null) });
    await mount();
    await userEvent.click(button("Start capture"));
    expect(await screen.findByText(/No audio has arrived since the last update/, {}, { timeout: 3000 })).toBeTruthy();
  });

  it("shows session metadata: identity, segment, pauses, durations and session totals", async () => {
    backend({
      start_capture: () => capturing(0, null, { id: 7, segment: 3, pauses: 2, resumes: 2, activeMs: 12400, pausedMs: 5600 }),
      capture_status: () => capturing(1, null, { id: 7, segment: 3, pauses: 2, resumes: 2, activeMs: 12400, pausedMs: 5600 }),
    });
    await mount();
    await userEvent.click(button("Start capture"));
    expect(await screen.findByText("Session 7, segment 3")).toBeTruthy();
    expect(screen.getByText("Pauses: 2, resumes: 2")).toBeTruthy();
    expect(screen.getByText("Active: 12 s, paused: 6 s")).toBeTruthy();
    expect(screen.getByText("Frames captured in the session: 48000")).toBeTruthy();
    expect(
      screen.getByText(
        "Session chunks: 100 produced, 98 consumed, 1 dropped (overload), 1 discarded at pause or stop",
      ),
    ).toBeTruthy();
  });

  describe("pause and resume", () => {
    it("does not claim the capture is paused until the native controller confirms it", async () => {
      const gate = deferred<CaptureStatus>();
      backend({
        start_capture: () => capturing(0, null),
        capture_status: () => capturing(5),
        pause_capture: () => gate.promise,
      });
      await mount();
      await userEvent.click(button("Start capture"));
      await screen.findByText("Capturing the audio output");
      await userEvent.click(button("Pause capture"));

      // The request is in flight: the UI says it is pausing, never that it is paused.
      expect(screen.getByText("Pausing: releasing the audio device…")).toBeTruthy();
      expect(screen.queryByText(/Capture paused/)).toBeNull();
      expect(screen.queryByText("Capturing the audio output")).toBeNull();
      for (const name of ["Start capture", "Pause capture", "Resume capture"]) {
        expect(enabled(name)).toBe(false);
      }
      expect(enabled("Stop capture")).toBe(true);

      gate.resolve(paused());
      expect(await screen.findByText("Capture paused. Vozvi is not collecting audio.")).toBeTruthy();
      expect(enabled("Resume capture")).toBe(true);
      expect(enabled("Pause capture")).toBe(false);
      expect(enabled("Start capture")).toBe(false);
      expect(enabled("Stop capture")).toBe(true);
      expect(calls("pause_capture")).toHaveLength(1);
    });

    it("hides the live segment diagnostics while paused but keeps the session totals", async () => {
      backend({
        start_capture: () => capturing(0, null),
        capture_status: () => capturing(5),
        pause_capture: () => paused(),
      });
      await mount();
      await userEvent.click(button("Start capture"));
      await screen.findByText("Capturing the audio output");
      await userEvent.click(button("Pause capture"));
      await screen.findByText(/Capture paused/);
      expect(screen.queryByText(/^Format:/)).toBeNull();
      expect(screen.queryByText(/^Queue:/)).toBeNull();
      expect(screen.queryByLabelText("Signal level")).toBeNull();
      expect(screen.getByText("Frames captured in the session: 48000")).toBeTruthy();
      expect(screen.getByText("Pauses: 1, resumes: 0")).toBeTruthy();
    });

    it("resumes into a new segment of the same session", async () => {
      let state: "capturing" | "paused" = "capturing";
      backend({
        start_capture: () => capturing(0, null),
        capture_status: () => (state === "capturing" ? capturing(5) : paused()),
        pause_capture: () => {
          state = "paused";
          return paused();
        },
        resume_capture: () => {
          state = "capturing";
          return capturing(0, null, { segment: 2, pauses: 1, resumes: 1 });
        },
      });
      const onActive = vi.fn();
      await mount({}, onActive);
      await userEvent.click(button("Start capture"));
      await userEvent.click(await screen.findByRole("button", { name: "Pause capture" }));
      await screen.findByText(/Capture paused/);
      await userEvent.click(button("Resume capture"));
      expect(await screen.findByText("Capturing the audio output")).toBeTruthy();
      expect(screen.getByText("Session 1, segment 2")).toBeTruthy();
      expect(screen.getByText("Pauses: 1, resumes: 1")).toBeTruthy();
      expect(calls("resume_capture")).toHaveLength(1);
      expect(calls("start_capture")).toHaveLength(1); // resume never creates a new session
      expect(onActive).not.toHaveBeenLastCalledWith(false);
    });

    it("keeps the output locked while paused and unlocks it only after stop", async () => {
      let stopped = false;
      backend({
        start_capture: () => capturing(0, null),
        capture_status: () => (stopped ? idle : paused()),
        pause_capture: () => paused(),
        stop_capture: () => {
          stopped = true;
          return idle;
        },
      });
      const onActive = vi.fn();
      await mount({}, onActive);
      await userEvent.click(button("Start capture"));
      await userEvent.click(await screen.findByRole("button", { name: "Pause capture" }));
      await screen.findByText(/Capture paused/);
      expect(onActive).toHaveBeenLastCalledWith(true);
      await userEvent.click(button("Stop capture"));
      await waitFor(() => expect(screen.getByText("Not capturing")).toBeTruthy());
      expect(onActive).toHaveBeenLastCalledWith(false);
      expect(enabled("Start capture")).toBe(true);
      expect(screen.queryByText(/Session 1/)).toBeNull();
    });

    it("keeps the session paused and offers a retry when resume fails", async () => {
      let attempts = 0;
      backend({
        start_capture: () => capturing(0, null),
        capture_status: () =>
          attempts === 0
            ? paused()
            : paused({ error: { code: "endpointUnavailable", detail: "x" } }),
        pause_capture: () => paused(),
        resume_capture: () => {
          attempts += 1;
          if (attempts === 1) throw { code: "endpointUnavailable", detail: "x" };
          return capturing(0, null, { segment: 3, resumes: 1, pauses: 1 });
        },
      });
      await mount();
      await userEvent.click(button("Start capture"));
      await userEvent.click(await screen.findByRole("button", { name: "Pause capture" }));
      await screen.findByText(/Capture paused/);
      await userEvent.click(button("Resume capture"));
      expect((await screen.findByRole("alert")).textContent).toBe(
        "The selected output device is not available.",
      );
      // Still paused, not capturing, and the user can retry or stop.
      expect(screen.getByText("Capture paused. Vozvi is not collecting audio.")).toBeTruthy();
      expect(screen.getByText(/Resume failed and the session is still paused/)).toBeTruthy();
      expect(screen.queryByText("Capturing the audio output")).toBeNull();
      expect(enabled("Resume capture")).toBe(true);
      expect(enabled("Stop capture")).toBe(true);
      await userEvent.click(button("Resume capture"));
      expect(await screen.findByText("Capturing the audio output")).toBeTruthy();
      expect(screen.queryByRole("alert")).toBeNull();
    });

    it("never shows paused when pausing could not be confirmed, and blocks resume while cleanup is pending", async () => {
      const unconfirmed: CaptureStatus = {
        ...paused(),
        state: "error",
        cleanup: "consumerPending",
        error: { code: "shutdownIncomplete", detail: "x" },
      };
      let paused_: boolean | null = null;
      backend({
        start_capture: () => capturing(0, null),
        capture_status: () => (paused_ === null ? capturing(5) : unconfirmed),
        pause_capture: () => {
          paused_ = true;
          throw { code: "shutdownIncomplete", detail: "x" };
        },
      });
      await mount();
      await userEvent.click(button("Start capture"));
      await userEvent.click(await screen.findByRole("button", { name: "Pause capture" }));
      expect((await screen.findByRole("alert")).textContent).toMatch(/has not released the audio device/);
      expect(await screen.findByText("Waiting for the audio device to be released…")).toBeTruthy();
      expect(screen.queryByText(/Capture paused/)).toBeNull();
      expect(screen.getByText(/Capture needs attention/)).toBeTruthy();
      expect(enabled("Retry capture")).toBe(false);
      expect(enabled("Start capture")).toBe(false);
      expect(enabled("Stop capture")).toBe(true);
    });
  });

  describe("pending requests", () => {
    it("prevents duplicate requests while one is pending", async () => {
      const gate = deferred<CaptureStatus>();
      backend({
        start_capture: () => capturing(0, null),
        capture_status: () => capturing(1),
        pause_capture: () => gate.promise,
      });
      await mount();
      await userEvent.click(button("Start capture"));
      await screen.findByText("Capturing the audio output");
      const pause = button("Pause capture");
      await userEvent.click(pause);
      await userEvent.click(pause);
      await userEvent.click(pause);
      expect(calls("pause_capture")).toHaveLength(1);
      gate.resolve(paused());
      await screen.findByText(/Capture paused/);
    });

    it("disables Start and enables Stop while a start is still in flight", async () => {
      const gate = deferred<CaptureStatus>();
      backend({ start_capture: () => gate.promise, capture_status: () => idle });
      const onActive = vi.fn();
      await mount({}, onActive);
      await userEvent.click(button("Start capture"));
      // The press is answered at once: the status line and the button both say it is preparing.
      expect(screen.getAllByText("Starting capture…")).toHaveLength(2);
      expect(button("Starting capture…").disabled).toBe(true);
      expect(enabled("Stop capture")).toBe(true);
      expect(onActive).toHaveBeenLastCalledWith(true);
      gate.resolve(capturing(0, null));
      expect(await screen.findByText("Capturing the audio output")).toBeTruthy();
    });

    it("assist mode: authorizes on the press, shows preparing, offers Cancel start, and explains a slow start", async () => {
      const gate = deferred<CaptureStatus>();
      backend({ start_capture: () => gate.promise, capture_status: () => idle });
      const onStart = vi.fn();
      window.localStorage.setItem(LOCALE_STORAGE_KEY, "en");
      render(
        <LocaleProvider>
          <CapturePanel selection={{ kind: "systemDefault" }} onActiveChange={() => {}} assist onStart={onStart} startNote="startAutoNote" />
        </LocaleProvider>,
      );
      await waitFor(() => expect(enabled("Start assistance")).toBe(true));
      // What starting authorizes is said before the press, next to the button.
      expect(screen.getByText(/Starting authorizes automatic sending/)).toBeTruthy();
      expect(onStart).not.toHaveBeenCalled();
      await userEvent.click(button("Start assistance"));
      expect(onStart).toHaveBeenCalledTimes(1);
      expect(button("Starting capture…").getAttribute("aria-busy")).toBe("true");
      expect(enabled("Cancel start")).toBe(true);
      expect(screen.queryByText(/Starting authorizes automatic sending/)).toBeNull();
      expect(screen.queryByText(/Preparing speech recognition/)).toBeNull();
      // Only a start that is taking time gets the explanation; no progress is invented.
      expect(await screen.findByText(/Preparing speech recognition/, {}, { timeout: 2500 })).toBeTruthy();
      gate.resolve(capturing(0, null));
      expect(await screen.findByText("Capturing the audio output")).toBeTruthy();
      expect(screen.queryByText(/Preparing speech recognition/)).toBeNull();
    });

    it("lets Stop supersede a pending start without showing a stale error", async () => {
      const start = deferred<CaptureStatus>();
      backend({
        start_capture: () => start.promise,
        capture_status: () => idle,
        stop_capture: () => idle,
      });
      const onActive = vi.fn();
      await mount({}, onActive);
      await userEvent.click(button("Start capture"));
      await userEvent.click(button("Stop capture"));
      await waitFor(() => expect(screen.getByText("Not capturing")).toBeTruthy());
      // The cancelled start is rejected natively afterwards; that must not surface.
      start.reject({ code: "invalidState", detail: "cancelled" });
      await new Promise((r) => setTimeout(r, 50));
      expect(screen.queryByRole("alert")).toBeNull();
      expect(screen.getByText("Not capturing")).toBeTruthy();
      expect(enabled("Start capture")).toBe(true);
      expect(onActive).toHaveBeenLastCalledWith(false);
      expect(calls("stop_capture")).toHaveLength(1);
    });
  });

  describe("reconciliation with the native controller", () => {
    it("adopts a native state change that no button caused", async () => {
      let native: CaptureStatus = capturing(5);
      backend({ start_capture: () => capturing(0, null), capture_status: () => native });
      await mount();
      await userEvent.click(button("Start capture"));
      await screen.findByText("Capturing the audio output");
      native = paused();
      expect(await screen.findByText(/Capture paused/, {}, { timeout: 3000 })).toBeTruthy();
      expect(enabled("Resume capture")).toBe(true);
      expect(enabled("Pause capture")).toBe(false);
    });

    it("picks up a session that already exists natively when the panel mounts", async () => {
      backend({ capture_status: () => paused() }, { existing: true });
      const onActive = vi.fn();
      await mount({ settled: false }, onActive);
      expect(await screen.findByText(/Capture paused/)).toBeTruthy();
      expect(enabled("Resume capture")).toBe(true);
      expect(enabled("Start capture")).toBe(false);
      expect(onActive).toHaveBeenLastCalledWith(true);
      expect(calls("start_capture")).toHaveLength(0);
    });

    it("shows a worker failure as an error state that can be resumed or stopped", async () => {
      const failed: CaptureStatus = {
        ...paused(),
        state: "error",
        error: { code: "captureFailed", detail: "x" },
      };
      backend({ start_capture: () => capturing(0, null), capture_status: () => failed });
      await mount();
      await userEvent.click(button("Start capture"));
      expect((await screen.findByRole("alert", {}, { timeout: 3000 })).textContent).toBe(
        "Capture stopped unexpectedly. Retry, or stop the session.",
      );
      expect(screen.getByText(/Capture needs attention/)).toBeTruthy();
      expect(screen.queryByText("Capturing the audio output")).toBeNull();
      expect(enabled("Retry capture")).toBe(true);
      expect(screen.queryByRole("button", { name: "Resume capture" })).toBeNull();
      expect(enabled("Stop capture")).toBe(true);
      expect(enabled("Pause capture")).toBe(false);
    });

    it("shows the state as unknown when a status read fails and keeps Stop available", async () => {
      let broken = false;
      backend({
        start_capture: () => capturing(0, null),
        capture_status: () => {
          if (broken) throw new Error("ipc down");
          return capturing(1);
        },
      });
      await mount();
      await userEvent.click(button("Start capture"));
      await screen.findByText("Capturing the audio output");
      broken = true;
      expect(await screen.findByText(/Capture status unknown/, {}, { timeout: 3000 })).toBeTruthy();
      expect(enabled("Stop capture")).toBe(true);
      for (const name of ["Start capture", "Pause capture", "Resume capture"]) {
        expect(enabled(name)).toBe(false);
      }
      expect(screen.queryByText("Capturing the audio output")).toBeNull();
      broken = false;
      expect(await screen.findByText("Capturing the audio output", {}, { timeout: 3000 })).toBeTruthy();
      expect(enabled("Pause capture")).toBe(true);
    });

    it("does not assume idle when the very first status read fails", async () => {
      let failures = 2;
      backend(
        {
          capture_status: () => {
            if (failures-- > 0) throw new Error("ipc down");
            return paused();
          },
        },
        { existing: true },
      );
      await mount({ settled: false });
      expect(await screen.findByText(/Capture status unknown/)).toBeTruthy();
      expect(enabled("Start capture")).toBe(false); // a failed read is not a confirmed idle
      expect(enabled("Stop capture")).toBe(true); // a capture may still be running
      expect(await screen.findByText(/Capture paused/, {}, { timeout: 3000 })).toBeTruthy();
      expect(enabled("Resume capture")).toBe(true);
    });

    it("ignores a stale poll reply that arrives after a newer command reply", async () => {
      const held = deferred<CaptureStatus>();
      let phase: "live" | "hold" | "after" = "live";
      let heldIssued = false;
      let rev = 100;
      backend({
        start_capture: () => ({ ...capturing(0, null), revision: 5 }),
        capture_status: () => {
          if (phase === "hold" && !heldIssued) {
            heldIssued = true;
            return held.promise;
          }
          return phase === "after" ? { ...paused(), revision: ++rev } : { ...capturing(1), revision: 6 };
        },
        pause_capture: () => ({ ...paused(), revision: 10 }),
      });
      await mount();
      await userEvent.click(button("Start capture"));
      await screen.findByText("Capturing the audio output");
      phase = "hold";
      await waitFor(() => expect(heldIssued).toBe(true), { timeout: 3000 });
      await userEvent.click(button("Pause capture"));
      expect(await screen.findByText(/Capture paused/)).toBeTruthy();
      phase = "after";
      // The poll that started before the pause finally answers with its older snapshot.
      held.resolve({ ...capturing(7), revision: 9 });
      await new Promise((r) => setTimeout(r, 80));
      expect(screen.getByText(/Capture paused/)).toBeTruthy();
      expect(screen.queryByText("Capturing the audio output")).toBeNull();
      expect(enabled("Resume capture")).toBe(true);
    });

    it("a stale paused snapshot cannot hide an active capture", async () => {
      const held = deferred<CaptureStatus>();
      let phase: "paused" | "hold" | "after" = "paused";
      let heldIssued = false;
      let rev = 100;
      backend(
        {
          start_capture: () => ({ ...capturing(0, null), revision: 5 }),
          capture_status: () => {
            if (phase === "hold" && !heldIssued) {
              heldIssued = true;
              return held.promise;
            }
            return phase === "after" ? { ...capturing(3), revision: ++rev } : { ...paused(), revision: 6 };
          },
          pause_capture: () => ({ ...paused(), revision: 7 }),
          resume_capture: () => ({ ...capturing(0, null, { segment: 2 }), revision: 30 }),
        },
      );
      await mount();
      await userEvent.click(button("Start capture"));
      await userEvent.click(await screen.findByRole("button", { name: "Pause capture" }));
      await screen.findByText(/Capture paused/);
      phase = "hold";
      await waitFor(() => expect(heldIssued).toBe(true), { timeout: 3000 });
      await userEvent.click(button("Resume capture"));
      expect(await screen.findByText("Capturing the audio output")).toBeTruthy();
      phase = "after";
      held.resolve({ ...paused(), revision: 29 }); // older than the resume reply
      await new Promise((r) => setTimeout(r, 80));
      expect(screen.getByText("Capturing the audio output")).toBeTruthy();
      expect(screen.queryByText(/Capture paused/)).toBeNull();
      expect(enabled("Pause capture")).toBe(true);
    });

    it("a late command reply cannot overwrite a newer state", async () => {
      const start = deferred<CaptureStatus>();
      let rev = 100;
      backend({
        start_capture: () => start.promise,
        stop_capture: () => ({ ...idle, revision: 20 }),
        capture_status: () => ({ ...idle, revision: ++rev }),
      });
      await mount();
      await userEvent.click(button("Start capture"));
      await userEvent.click(button("Stop capture"));
      await waitFor(() => expect(screen.getByText("Not capturing")).toBeTruthy());
      start.resolve({ ...capturing(0, null), revision: 15 }); // built before the stop, arrives after
      await new Promise((r) => setTimeout(r, 80));
      expect(screen.getByText("Not capturing")).toBeTruthy();
      expect(screen.queryByText("Capturing the audio output")).toBeNull();
      expect(enabled("Start capture")).toBe(true);
    });

    it("never has two status requests in flight at once", async () => {
      let inFlight = 0;
      let maxInFlight = 0;
      backend({
        start_capture: () => capturing(0, null),
        capture_status: () => {
          inFlight++;
          maxInFlight = Math.max(maxInFlight, inFlight);
          return new Promise((resolve) =>
            setTimeout(() => {
              inFlight--;
              resolve(capturing(1));
            }, 700),
          );
        },
      }, { existing: true });
      await mount({ settled: false });
      await new Promise((r) => setTimeout(r, 1800));
      expect(maxInFlight).toBe(1);
    });
  });

  describe("device recovery", () => {
    it("shows an automatic recovery as recovering, never as capturing or paused, with Stop and Pause available", async () => {
      backend({
        start_capture: () => capturing(0, null),
        capture_status: () => recovering(2),
      });
      await mount();
      await userEvent.click(button("Start capture"));
      expect(await screen.findByText("Recovering the audio device…")).toBeTruthy();
      expect(screen.getByText("Recovery attempt 2 of 3")).toBeTruthy();
      expect(screen.getByText("Reason: the output device became unavailable.")).toBeTruthy();
      expect(screen.getByRole("alert").textContent).toBe("The selected output device is not available.");
      expect(screen.queryByText("Capturing the audio output")).toBeNull();
      expect(screen.queryByText(/Capture paused/)).toBeNull();
      expect(enabled("Start capture")).toBe(false);
      expect(enabled("Resume capture")).toBe(false);
      expect(enabled("Pause capture")).toBe(true);
      expect(enabled("Stop capture")).toBe(true);
    });

    it("explains why recovery started, including a followed default change", async () => {
      backend({
        start_capture: () => capturing(0, null),
        capture_status: () => recovering(0, "defaultChanged", { error: null }),
      });
      await mount();
      await userEvent.click(button("Start capture"));
      expect(await screen.findByText("Preparing the first recovery attempt…")).toBeTruthy();
      expect(screen.getByText("Reason: the Windows default output changed; following it.")).toBeTruthy();
    });

    it("announces a recovered capture and names the new output without exposing any ID", async () => {
      let phase: "recovering" | "recovered" = "recovering";
      backend({
        start_capture: () => capturing(0, null),
        capture_status: () =>
          phase === "recovering"
            ? recovering(1)
            : { ...capturing(5, 0.3, { segment: 2, recoveries: 1 }), outputName: "Headset" },
      });
      await mount();
      await userEvent.click(button("Start capture"));
      await screen.findByText("Recovering the audio device…");
      phase = "recovered";
      expect(await screen.findByText("Capture recovered. Audio before the interruption is not included.", {}, { timeout: 3000 })).toBeTruthy();
      expect(screen.getByText("Capturing the audio output")).toBeTruthy();
      expect(screen.getByText("Capturing from: Headset")).toBeTruthy();
      expect(screen.getByText("Automatic recoveries: 1")).toBeTruthy();
      expect(screen.getByText("Session 1, segment 2")).toBeTruthy();
      expect(enabled("Pause capture")).toBe(true);
    });

    it("offers a manual retry when automatic attempts are exhausted, and Stop stays available", async () => {
      let exhausted = true;
      backend({
        start_capture: () => capturing(0, null),
        capture_status: () =>
          exhausted
            ? {
                ...paused(),
                state: "error" as const,
                error: { code: "endpointUnavailable" as const, detail: "x" },
              }
            : capturing(1, null, { segment: 6, resumes: 1 }),
        resume_capture: () => {
          exhausted = false;
          return capturing(0, null, { segment: 6, resumes: 1 });
        },
      });
      await mount();
      await userEvent.click(button("Start capture"));
      expect(await screen.findByText(/Capture needs attention\. Retry/)).toBeTruthy();
      expect(screen.getByRole("alert").textContent).toBe("The selected output device is not available.");
      expect(enabled("Retry capture")).toBe(true);
      expect(enabled("Stop capture")).toBe(true);
      expect(enabled("Start capture")).toBe(false);
      await userEvent.click(button("Retry capture"));
      expect(await screen.findByText("Capturing the audio output")).toBeTruthy();
      expect(calls("resume_capture")).toHaveLength(1);
      expect(screen.queryByRole("alert")).toBeNull();
    });

    it("keeps Stop usable during recovery and returns to idle", async () => {
      let stopped = false;
      backend({
        start_capture: () => capturing(0, null),
        capture_status: () => (stopped ? idle : recovering(1)),
        stop_capture: () => {
          stopped = true;
          return idle;
        },
      });
      await mount();
      await userEvent.click(button("Start capture"));
      await screen.findByText("Recovering the audio device…");
      await userEvent.click(button("Stop capture"));
      await waitFor(() => expect(screen.getByText("Not capturing")).toBeTruthy());
      expect(screen.queryByText("Recovering the audio device…")).toBeNull();
      expect(enabled("Start capture")).toBe(true);
      expect(calls("stop_capture")).toHaveLength(1);
    });

    it("pausing during recovery shows paused only after the native controller confirms it", async () => {
      const gate = deferred<CaptureStatus>();
      backend({
        start_capture: () => capturing(0, null),
        capture_status: () => recovering(1),
        pause_capture: () => gate.promise,
      });
      await mount();
      await userEvent.click(button("Start capture"));
      await screen.findByText("Recovering the audio device…");
      await userEvent.click(button("Pause capture"));
      expect(screen.getByText("Pausing: releasing the audio device…")).toBeTruthy();
      expect(screen.queryByText(/Capture paused/)).toBeNull();
      gate.resolve({ ...paused(), revision: 500 });
      expect(await screen.findByText("Capture paused. Vozvi is not collecting audio.")).toBeTruthy();
      expect(screen.queryByText("Recovering the audio device…")).toBeNull();
      expect(enabled("Resume capture")).toBe(true);
    });

    it("recovery messages are shown in Spanish", async () => {
      backend({
        start_capture: () => capturing(0, null),
        capture_status: () => recovering(2, "defaultChanged"),
      });
      await mount({ locale: "es" });
      await userEvent.click(button("Iniciar captura"));
      expect(await screen.findByText("Recuperando el dispositivo de audio…")).toBeTruthy();
      expect(screen.getByText("Intento de recuperación 2 de 3")).toBeTruthy();
      expect(screen.getByText("Motivo: cambió la salida predeterminada de Windows; se sigue el cambio.")).toBeTruthy();
      expect(enabled("Detener captura")).toBe(true);
      expect(enabled("Pausar captura")).toBe(true);
      expect(enabled("Reanudar captura")).toBe(false);
    });

    it("retry is labelled in Spanish and the exhausted state is localized", async () => {
      backend({
        start_capture: () => capturing(0, null),
        capture_status: () => ({
          ...paused(),
          state: "error" as const,
          error: { code: "deviceLost" as const, detail: "x" },
        }),
      });
      await mount({ locale: "es" });
      await userEvent.click(button("Iniciar captura"));
      expect(await screen.findByText(/La captura necesita atención\. Reintenta/)).toBeTruthy();
      expect(screen.getByRole("alert").textContent).toMatch(/Se perdió el dispositivo de salida/);
      expect(enabled("Reintentar captura")).toBe(true);
    });

    it("an output device lost or invalid is a localized error", async () => {
      backend({
        start_capture: () => {
          throw { code: "invalidEndpoint", detail: "x" };
        },
        capture_status: () => idle,
      });
      await mount();
      await userEvent.click(button("Start capture"));
      expect((await screen.findByRole("alert")).textContent).toBe(
        "The selected endpoint is not a valid output device. Choose another output.",
      );
    });
  });

  it("stops and returns to idle, calling stop exactly once", async () => {
    let stopped = false;
    backend({
      start_capture: () => capturing(0, null),
      capture_status: () => (stopped ? idle : capturing(1)),
      stop_capture: () => {
        stopped = true;
        return idle;
      },
    });
    const onActive = vi.fn();
    await mount({}, onActive);
    await userEvent.click(button("Start capture"));
    await userEvent.click(await screen.findByRole("button", { name: "Stop capture" }));
    await waitFor(() => expect(screen.getByText("Not capturing")).toBeTruthy());
    expect(calls("stop_capture")).toHaveLength(1);
    expect(onActive).toHaveBeenLastCalledWith(false);
    expect(enabled("Start capture")).toBe(true);
  });

  it.each([
    ["noDefaultDevice", "Windows has no output device for that default."],
    ["endpointUnavailable", "The selected output device is not available."],
    ["alreadyRunning", "A capture is already running."],
    ["startFailed", "Capture could not start. Try another output device."],
    ["shutdownIncomplete", "The previous capture has not released the audio device yet. Wait a moment and try again."],
    ["unsupportedFormat", "This output device uses an audio format Vozvi cannot process yet."],
    ["invalidState", "That action is not available in the current capture state."],
    ["unsupportedPlatform", "Audio capture is only supported on Windows."],
  ])("shows a localized recoverable error for %s and unlocks the output again", async (code, message) => {
    backend({ start_capture: () => { throw { code, detail: "x" }; }, capture_status: () => idle });
    const onActive = vi.fn();
    await mount({}, onActive);
    await userEvent.click(button("Start capture"));
    expect((await screen.findByRole("alert")).textContent).toBe(message);
    expect(onActive).toHaveBeenLastCalledWith(false);
    expect(enabled("Start capture")).toBe(true);
  });

  it("recovers after an error: a later start succeeds and clears the message", async () => {
    let fail = true;
    backend({
      start_capture: () => {
        if (fail) throw { code: "endpointUnavailable", detail: "x" };
        return capturing(0, null);
      },
      capture_status: () => (fail ? idle : capturing(1)),
    });
    await mount();
    await userEvent.click(button("Start capture"));
    await screen.findByRole("alert");
    fail = false;
    await userEvent.click(button("Start capture"));
    expect(await screen.findByText("Capturing the audio output")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  describe("accessibility", () => {
    it("exposes four named buttons and a polite status for the current state", async () => {
      backend({ start_capture: () => capturing(0, null), capture_status: () => capturing(1) });
      await mount();
      for (const name of ["Start capture", "Pause capture", "Resume capture", "Stop capture"]) {
        expect(button(name).tagName).toBe("BUTTON");
      }
      expect(screen.getByRole("status").textContent).toBe("Not capturing");
      await userEvent.click(button("Start capture"));
      await waitFor(() => expect(screen.getByRole("status").textContent).toBe("Capturing the audio output"));
    });

    it("is operable by keyboard alone and tab skips the unavailable controls", async () => {
      backend({
        start_capture: () => capturing(0, null),
        capture_status: () => capturing(2),
        pause_capture: () => paused(),
      });
      await mount();
      const start = button("Start capture");
      start.focus();
      await userEvent.keyboard("{Enter}");
      await screen.findByText("Capturing the audio output");
      // While capturing: Pause and Stop are available, Start and Resume are skipped.
      const pause = button("Pause capture");
      pause.focus();
      await userEvent.tab();
      expect(document.activeElement).toBe(button("Stop capture"));
      pause.focus();
      await userEvent.keyboard(" ");
      await screen.findByText(/Capture paused/);
      expect(calls("pause_capture")).toHaveLength(1);
    });

    it("renders every control and state in Spanish, with no English left behind", async () => {
      backend({
        start_capture: () => capturing(0, null),
        capture_status: () => capturing(2),
        pause_capture: () => paused(),
        resume_capture: () => capturing(0, null, { segment: 2, resumes: 1, pauses: 1 }),
      });
      await mount({ locale: "es" });
      expect(screen.getByRole("heading", { name: "Captura de audio (diagnóstico)" })).toBeTruthy();
      expect(screen.getByText(/El micrófono no se captura/)).toBeTruthy();
      expect(screen.getByText(/toda la mezcla de salida del dispositivo seleccionado/)).toBeTruthy();
      expect(screen.getByText(/Otros sonidos pueden afectar la transcripción y las sugerencias/)).toBeTruthy();
      expect(screen.getByText(/pausar o cerrar la reproducción ajena/)).toBeTruthy();
      expect(screen.getByText(/tu propia voz si se enruta a esa salida/)).toBeTruthy();
      expect(screen.getByText("Sin capturar")).toBeTruthy();
      const start = button("Iniciar captura");
      start.focus();
      await userEvent.keyboard("{Enter}");
      expect(await screen.findByText("Capturando la salida de audio")).toBeTruthy();
      expect(await screen.findByText(/^Fotogramas capturados: /, {}, { timeout: 3000 })).toBeTruthy();
      expect(screen.getByText("Procesamiento: 48000 Hz a 16000 Hz mono")).toBeTruthy();
      expect(screen.getByText("Cola: 2 de 150 fragmentos (máximo 9)")).toBeTruthy();
      expect(screen.getByText("Consumidor de diagnóstico: recibiendo audio")).toBeTruthy();
      expect(screen.getByText("Sesión 1, segmento 1")).toBeTruthy();

      await userEvent.click(button("Pausar captura"));
      expect(await screen.findByText("Captura en pausa. Vozvi no está recopilando audio.")).toBeTruthy();
      expect(enabled("Reanudar captura")).toBe(true);
      expect(screen.getByText("Pausas: 1, reanudaciones: 0")).toBeTruthy();
      expect(screen.getByText("Activa: 4 s, en pausa: 2 s")).toBeTruthy();

      await userEvent.click(button("Reanudar captura"));
      expect(await screen.findByText("Sesión 1, segmento 2")).toBeTruthy();
      expect(button("Detener captura").disabled).toBe(false);
      expect(screen.queryByText(/Pause capture|Resume capture|paused/i)).toBeNull();
    });
  });
});
