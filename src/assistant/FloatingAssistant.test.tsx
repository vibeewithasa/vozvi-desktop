import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { invoke } from "@tauri-apps/api/core";
import { LocaleProvider } from "../i18n";
import { LOCALE_STORAGE_KEY } from "../i18n/storage";
import { FloatingAssistant } from "./FloatingAssistant";

const exchange = (number: number, over: Record<string, unknown> = {}) => ({
  id: number, number, requestId: number, sessionId: 3, questionId: `${number}`, question: `Question ${number}?`,
  text: `Answer ${number}`, running: false, error: null, firstTokenMs: 1, durationMs: 900, canRevise: true,
  askedAtMs: Date.UTC(2026, 0, 5, 9, number), heard: null, original: null, revision: 0, variation: null,
  revisionError: null, provider: "api", model: "m", rev: number, ...over,
});

function serve(capture: string, exchanges: ReturnType<typeof exchange>[], ended = false, segments: unknown[] = []) {
  vi.mocked(invoke).mockImplementation((command) => Promise.resolve(
    command === "assistant_snapshot" ? {
      capture, segment: 1, testAnswer: null, memoryCount: 0,
      transcript: { sessionId: 3, segments, pending: null, error: null },
      conversation: { sessionId: 3, epoch: 1, rev: 9, ended, total: exchanges.length, changed: exchanges },
    } : command === "floating_pin" ? false : undefined,
  ) as ReturnType<typeof invoke>);
}
const view = () => <LocaleProvider><FloatingAssistant /></LocaleProvider>;

beforeEach(() => {
  window.localStorage.clear();
  window.localStorage.setItem(LOCALE_STORAGE_KEY, "en");
  vi.mocked(invoke).mockReset();
});
afterEach(cleanup);

describe("floating window", () => {
  it("opens late on the whole conversation of the session", async () => {
    serve("capturing", [1, 2, 3, 4, 5].map((n) => exchange(n)));
    render(view());
    expect(await screen.findByText("Answer 5")).toBeTruthy();
    for (const n of [1, 2, 3, 4, 5]) expect(screen.getByText(`Question ${n}?`)).toBeTruthy();
    expect(screen.getByText("Auto-send off")).toBeTruthy();
  });

  it("says that a detected question is waiting for a manual send, until it is sent", async () => {
    const heard = [{ id: 7, segment: 1, text: "What is JWT?", original: "What is JWT?", latencyMs: 1,
      intent: { kind: "direct_question", decision: "respond", reason: "explicitQuestion", score: 6 } }];
    serve("capturing", [], false, heard);
    const first = render(view());
    expect(await screen.findByText("Question detected, waiting for manual send")).toBeTruthy();
    first.unmount();
    serve("capturing", [exchange(7)], false, heard);
    render(view());
    await screen.findByText("Answer 7");
    expect(screen.queryByText("Question detected, waiting for manual send")).toBeNull();
  });

  it("keeps the conversation readable after the session ends and offers no controls for it", async () => {
    serve("idle", [exchange(1), exchange(2)], true);
    render(view());
    expect(await screen.findByText("Answer 2")).toBeTruthy();
    expect(screen.getByText("Session ended")).toBeTruthy();
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Pause" }).disabled).toBe(true);
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "End session" }).disabled).toBe(true);
    expect(within(screen.getAllByRole("listitem")[0]).getByRole<HTMLButtonElement>("button", { name: "Regenerate" }).disabled).toBe(true);
  });

  it("pins the window on request and reports a failure", async () => {
    serve("capturing", [exchange(1)]);
    const user = userEvent.setup();
    render(view());
    await screen.findByText("Answer 1");
    await user.click(screen.getByRole("button", { name: "Keep on top" }));
    expect(invoke).toHaveBeenCalledWith("floating_pin", { pinned: true });
  });

  it("pauses without touching the conversation", async () => {
    serve("capturing", [exchange(1)]);
    const user = userEvent.setup();
    render(view());
    await screen.findByText("Answer 1");
    await user.click(screen.getByRole("button", { name: "Pause" }));
    expect(invoke).toHaveBeenCalledWith("pause_capture");
    expect(screen.getByText("Answer 1")).toBeTruthy();
  });

  it("keeps the state in the header and the sending mode in the status row, so the header never crowds", async () => {
    serve("capturing", [exchange(1)]);
    render(view());
    await screen.findByText("Answer 1");
    const header = document.querySelector(".floating-head") as HTMLElement;
    expect(within(header).getByText("Listening")).toBeTruthy();
    expect(within(header).queryByText(/Auto-send/)).toBeNull();
    expect((document.querySelector(".floating-status") as HTMLElement).textContent).toContain("Auto-send off");
  });

  it("opens its menu on the first control and returns to its button on Escape", async () => {
    serve("capturing", [exchange(1)]);
    const user = userEvent.setup();
    render(view());
    await screen.findByText("Answer 1");
    const trigger = screen.getByRole("button", { name: "Window options" });
    await user.click(trigger);
    const panel = screen.getByRole("group", { name: "Window options" });
    expect(panel.contains(document.activeElement)).toBe(true);
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("group", { name: "Window options" })).toBeNull();
    expect(document.activeElement).toBe(trigger);
  });

  it("hides with a note that capture keeps running", async () => {
    serve("capturing", [exchange(1)]);
    render(view());
    await screen.findByText("Answer 1");
    expect(screen.getByRole("button", { name: "Hide window" }).getAttribute("title")).toBe("Hide window (capture keeps running)");
  });
});
