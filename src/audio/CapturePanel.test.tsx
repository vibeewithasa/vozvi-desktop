import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { invoke } from "@tauri-apps/api/core";
import { LocaleProvider } from "../i18n";
import { LOCALE_STORAGE_KEY } from "../i18n/storage";
import { CapturePanel } from "./CapturePanel";
import type { CaptureStatus } from "./capture";
import type { DeviceSelection } from "./outputDevices";

const idle: CaptureStatus = {
  state: "idle",
  format: null,
  stats: { framesCaptured: 0, buffers: 0, silentBuffers: 0, discontinuities: 0, level: null },
  pipeline: null,
  error: null,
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

const capturing = (frames: number, level: number | null = 0.4): CaptureStatus => ({
  state: "capturing",
  format: { sampleRate: 48000, channels: 2, sampleFormat: "float32" },
  stats: { framesCaptured: frames, buffers: 3, silentBuffers: 1, discontinuities: 2, level },
  pipeline: { ...pipelineStatus },
  error: null,
});

type Handlers = Partial<Record<"start_capture" | "stop_capture" | "capture_status", (arg?: unknown) => unknown>>;

function backend(h: Handlers) {
  vi.mocked(invoke).mockImplementation(((command: string, args?: unknown) => {
    const fn = h[command as keyof Handlers];
    if (!fn) return Promise.reject(new Error(`unexpected command ${command}`));
    try {
      return Promise.resolve(fn(args));
    } catch (e) {
      return Promise.reject(e);
    }
  }) as never);
}

const calls = (command: string) =>
  vi.mocked(invoke).mock.calls.filter(([c]) => c === command);

function mount(
  { locale = "en", selection = { kind: "systemDefault" } as DeviceSelection } = {},
  onActiveChange: (a: boolean) => void = () => {},
) {
  window.localStorage.setItem(LOCALE_STORAGE_KEY, locale);
  return render(
    <LocaleProvider>
      <CapturePanel selection={selection} onActiveChange={onActiveChange} />
    </LocaleProvider>,
  );
}

beforeEach(() => {
  vi.mocked(invoke).mockReset();
  window.localStorage.clear();
});
afterEach(cleanup);

describe("CapturePanel", () => {
  it("states clearly that nothing runs until the user starts, and shows the mixed-audio notice", () => {
    backend({});
    mount();
    expect(screen.getByText("Not capturing")).toBeTruthy();
    expect(screen.getByText(/entire output mix of the selected device/)).toBeTruthy();
    expect(screen.getByText(/your own voice if it is routed to that output/)).toBeTruthy();
    expect(screen.getByText(/The microphone is not captured/)).toBeTruthy();
    expect((screen.getByRole("button", { name: "Stop capture" }) as HTMLButtonElement).disabled).toBe(true);
    expect(calls("start_capture")).toHaveLength(0);
  });

  it("starts only on an explicit click, sending the current selection", async () => {
    backend({ start_capture: () => capturing(0, null), capture_status: () => capturing(10) });
    const onActive = vi.fn();
    mount({ selection: { kind: "communicationsDefault" } }, onActive);
    await userEvent.click(screen.getByRole("button", { name: "Start capture" }));
    expect(await screen.findByText("Capturing the audio output")).toBeTruthy();
    expect(calls("start_capture")[0][1]).toEqual({ selection: { kind: "communicationsDefault" } });
    expect(onActive).toHaveBeenLastCalledWith(true);
    expect((screen.getByRole("button", { name: "Start capture" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("shows live counters and the level from polled status", async () => {
    backend({ start_capture: () => capturing(0, null), capture_status: () => capturing(96000, 0.5) });
    mount();
    await userEvent.click(screen.getByRole("button", { name: "Start capture" }));
    expect(await screen.findByText("Frames captured: 96000", {}, { timeout: 3000 })).toBeTruthy();
    expect(screen.getByText("Silent buffers: 1")).toBeTruthy();
    expect(screen.getByText("Discontinuities: 2")).toBeTruthy();
    expect(screen.getByText("Format: 48000 Hz, 2 channels, float32")).toBeTruthy();
    expect((screen.getByLabelText("Signal level") as HTMLMeterElement).value).toBe(0.5);
  });

  it("shows non-sensitive pipeline diagnostics", async () => {
    backend({ start_capture: () => capturing(0, null), capture_status: () => capturing(5) });
    mount();
    await userEvent.click(screen.getByRole("button", { name: "Start capture" }));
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
    mount();
    await userEvent.click(screen.getByRole("button", { name: "Start capture" }));
    expect(await screen.findByText("Diagnostic consumer: waiting for audio", {}, { timeout: 3000 })).toBeTruthy();
    expect(screen.getByText("Processing problems: 5")).toBeTruthy();
  });

  it("explains when no audio has arrived since the last update", async () => {
    backend({ start_capture: () => capturing(0, null), capture_status: () => capturing(5, null) });
    mount();
    await userEvent.click(screen.getByRole("button", { name: "Start capture" }));
    expect(await screen.findByText(/No audio has arrived since the last update/, {}, { timeout: 3000 })).toBeTruthy();
  });

  it("stops and returns to idle, calling stop exactly once", async () => {
    backend({
      start_capture: () => capturing(0, null),
      capture_status: () => capturing(1),
      stop_capture: () => idle,
    });
    const onActive = vi.fn();
    mount({}, onActive);
    await userEvent.click(screen.getByRole("button", { name: "Start capture" }));
    await userEvent.click(await screen.findByRole("button", { name: "Stop capture" }).then((b) => b));
    await waitFor(() => expect(screen.getByText("Not capturing")).toBeTruthy());
    expect(calls("stop_capture")).toHaveLength(1);
    expect(onActive).toHaveBeenLastCalledWith(false);
    expect((screen.getByRole("button", { name: "Start capture" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it.each([
    ["noDefaultDevice", "Windows has no output device for that default."],
    ["endpointUnavailable", "The selected output device is not available."],
    ["alreadyRunning", "A capture is already running."],
    ["startFailed", "Capture could not start. Try another output device."],
    ["shutdownIncomplete", "The previous capture has not released the audio device yet. Wait a moment and try again."],
    ["unsupportedFormat", "This output device uses an audio format Vozvi cannot process yet."],
    ["unsupportedPlatform", "Audio capture is only supported on Windows."],
  ])("shows a localized recoverable error for %s without activating", async (code, message) => {
    backend({ start_capture: () => { throw { code, detail: "x" }; } });
    const onActive = vi.fn();
    mount({}, onActive);
    await userEvent.click(screen.getByRole("button", { name: "Start capture" }));
    expect((await screen.findByRole("alert")).textContent).toBe(message);
    expect(onActive).not.toHaveBeenCalledWith(true);
    expect((screen.getByRole("button", { name: "Start capture" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("recovers after an error: a later start succeeds and clears the message", async () => {
    let fail = true;
    backend({
      start_capture: () => {
        if (fail) throw { code: "endpointUnavailable", detail: "x" };
        return capturing(0, null);
      },
      capture_status: () => capturing(1),
    });
    mount();
    await userEvent.click(screen.getByRole("button", { name: "Start capture" }));
    await screen.findByRole("alert");
    fail = false;
    await userEvent.click(screen.getByRole("button", { name: "Start capture" }));
    expect(await screen.findByText("Capturing the audio output")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("falls back to idle with an error when the native capture ends on its own", async () => {
    backend({
      start_capture: () => capturing(0, null),
      capture_status: () => ({ ...idle, state: "error", error: { code: "captureFailed", detail: "x" } }),
    });
    const onActive = vi.fn();
    mount({}, onActive);
    await userEvent.click(screen.getByRole("button", { name: "Start capture" }));
    expect((await screen.findByRole("alert", {}, { timeout: 3000 })).textContent).toBe(
      "Capture stopped unexpectedly. Start it again.",
    );
    expect(onActive).toHaveBeenLastCalledWith(false);
  });

  it("is keyboard operable and renders in Spanish", async () => {
    backend({ start_capture: () => capturing(0, null), capture_status: () => capturing(2) });
    mount({ locale: "es" });
    expect(screen.getByRole("heading", { name: "Captura de audio (diagnóstico)" })).toBeTruthy();
    expect(screen.getByText(/El micrófono no se captura/)).toBeTruthy();
    expect(screen.getByText("Sin capturar")).toBeTruthy();
    const start = screen.getByRole("button", { name: "Iniciar captura" });
    start.focus();
    await userEvent.keyboard("{Enter}");
    expect(await screen.findByText("Capturando la salida de audio")).toBeTruthy();
    expect(await screen.findByText(/Fotogramas capturados/, {}, { timeout: 3000 })).toBeTruthy();
    expect(screen.getByText("Procesamiento: 48000 Hz a 16000 Hz mono")).toBeTruthy();
    expect(screen.getByText("Cola: 2 de 150 fragmentos (máximo 9)")).toBeTruthy();
    expect(screen.getByText("Consumidor de diagnóstico: recibiendo audio")).toBeTruthy();
  });
});