import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { invoke } from "@tauri-apps/api/core";
import { LocaleProvider } from "../i18n";
import { LOCALE_STORAGE_KEY } from "../i18n/storage";
import type { Conversation as Talk, Exchange } from "./assistant";
import { ConversationView } from "./Conversation";
import { ConversationPanel } from "./ConversationPanel";
import { parseBlocks } from "./Markdown";

const exchange = (number: number, over: Partial<Exchange> = {}): Exchange => ({
  id: number, number, requestId: number, sessionId: 7, questionId: `${number}`, question: `Question ${number}?`,
  text: `Answer ${number}`, running: false, error: null, firstTokenMs: 10, durationMs: 1500, canRevise: true,
  askedAtMs: Date.UTC(2026, 0, 5, 12, number % 60), heard: null, original: null, revision: 0, variation: null,
  revisionError: null, provider: "api", model: "synthetic", ...over,
});
const talk = (exchanges: Exchange[], over: Partial<Talk> = {}): Talk => ({ sessionId: 7, epoch: 1, ended: false, exchanges, ...over });
const many = (count: number) => Array.from({ length: count }, (_, index) => exchange(index + 1));
const wrap = (node: ReactNode) => <LocaleProvider>{node}</LocaleProvider>;
const view = (conversation: Talk, live = true, concealed = false) => wrap(
  <ConversationView conversation={conversation} live={live} concealed={concealed} />);

beforeEach(() => {
  window.localStorage.clear();
  window.localStorage.setItem(LOCALE_STORAGE_KEY, "en");
  vi.mocked(invoke).mockReset().mockResolvedValue(1 as never);
});
afterEach(cleanup);

describe("the conversation", () => {
  it("keeps every question and answer of a long session, oldest first", () => {
    render(view(talk(many(34))));
    const items = screen.getAllByRole("listitem").filter((item) => item.classList.contains("exchange"));
    expect(items).toHaveLength(34);
    items.forEach((item, index) => {
      expect(within(item).getByText(`Question ${index + 1}?`)).toBeTruthy();
      expect(within(item).getByText(`Answer ${index + 1}`)).toBeTruthy();
      expect(item.dataset.number).toBe(`${index + 1}`);
    });
  });

  it("adds a new question after the earlier ones without touching them", () => {
    const rendered = render(view(talk(many(3))));
    const before = screen.getByText("Answer 2");
    rendered.rerender(view(talk([...many(3), exchange(4, { running: true, text: "" })])));
    expect(screen.getByText("Answer 2")).toBe(before);
    expect(screen.getByText("Question 4?")).toBeTruthy();
    expect(screen.getAllByText("Generating an answer…").length).toBeGreaterThan(0);
    rendered.rerender(view(talk([...many(3), exchange(4, { running: true, text: "Streaming so far" })])));
    expect(screen.getByText("Streaming so far")).toBeTruthy();
    expect(screen.getByText("Answer 1")).toBeTruthy();
  });

  it("shows how a question was heard only when it differs, and the time and number", () => {
    render(view(talk([exchange(1, { heard: "Perfecto. Question 1?" }), exchange(2)])));
    expect(screen.getAllByText("How it was heard")).toHaveLength(1);
    expect(screen.getByText("Question 1")).toBeTruthy();
    expect(document.querySelectorAll("time")).toHaveLength(2);
  });

  it("shows stopped and failed answers, keeps partial text, and explains a kept answer", () => {
    render(view(talk([
      exchange(1, { error: "cancelled", text: "Half an ans" }),
      exchange(2, { error: "network", text: "" }),
      exchange(3, { revisionError: "network", revision: 1, variation: "shorter" }),
    ])));
    expect(screen.getByText("Half an ans")).toBeTruthy();
    expect(screen.getByText("Generation stopped.")).toBeTruthy();
    expect(screen.getAllByRole("alert").length).toBeGreaterThanOrEqual(2);
    expect(screen.getByText("The new version could not be completed. The previous answer was kept.")).toBeTruthy();
    expect(screen.getByText("Shortened")).toBeTruthy();
  });

  it("hides the content in privacy mode but keeps the structure", () => {
    render(view(talk(many(2)), true, true));
    expect(screen.queryByText("Answer 1")).toBeNull();
    expect(screen.queryByText("Question 2?")).toBeNull();
    expect(screen.getAllByText("Content hidden.")).toHaveLength(4);
  });

  it("is available in Spanish", () => {
    window.localStorage.setItem(LOCALE_STORAGE_KEY, "es");
    render(view(talk(many(1))));
    expect(screen.getByText("Pregunta 1")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Copiar" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Regenerar" })).toBeTruthy();
  });

  it("starts empty with a hint", () => {
    render(view(talk([])));
    expect(screen.getByText(/appear here as the session goes on/)).toBeTruthy();
  });
});

describe("actions on one answer", () => {
  it("copies only that answer", async () => {
    const write = vi.fn().mockResolvedValue(undefined);
    const user = userEvent.setup();
    Object.defineProperty(navigator, "clipboard", { value: { writeText: write }, configurable: true });
    render(view(talk(many(3))));
    const second = screen.getAllByRole("listitem").filter((item) => item.classList.contains("exchange"))[1];
    await user.click(within(second).getByRole("button", { name: "Copy" }));
    expect(write).toHaveBeenCalledExactlyOnceWith("Answer 2");
    expect(await within(second).findByRole("button", { name: "Copied" })).toBeTruthy();
  });

  it("revises the chosen exchange by its own id and request, leaving the others alone", async () => {
    const user = userEvent.setup();
    render(view(talk(many(4))));
    const second = screen.getAllByRole("listitem").filter((item) => item.classList.contains("exchange"))[1];
    await user.click(within(second).getByRole("button", { name: "Shorter" }));
    await user.click(within(second).getByRole("button", { name: "Longer" }));
    await user.click(within(second).getByRole("button", { name: "Regenerate" }));
    expect(vi.mocked(invoke).mock.calls).toEqual([
      ["revise_answer", { exchangeId: 2, requestId: 2, variation: "shorter" }],
      ["revise_answer", { exchangeId: 2, requestId: 2, variation: "expand" }],
      ["revise_answer", { exchangeId: 2, requestId: 2, variation: "regenerate" }],
    ]);
  });

  it("cannot revise while any answer is being written, nor when the session is not capturing", () => {
    const rendered = render(view(talk([...many(2), exchange(3, { running: true, text: "so far" })])));
    const items = () => screen.getAllByRole("listitem").filter((item) => item.classList.contains("exchange"));
    expect(within(items()[0]).getByRole<HTMLButtonElement>("button", { name: "Regenerate" }).disabled).toBe(true);
    expect(within(items()[2]).getByRole("button", { name: "Stop response" })).toBeTruthy();
    rendered.rerender(view(talk(many(2)), false));
    expect(within(items()[0]).getByRole<HTMLButtonElement>("button", { name: "Regenerate" }).disabled).toBe(true);
    expect(within(items()[0]).getByRole("button", { name: "Copy" })).toBeTruthy();
  });

  it("stops the running answer by its request", async () => {
    const user = userEvent.setup();
    render(view(talk([exchange(1, { running: true, text: "so far", requestId: 9 })])));
    await user.click(screen.getByRole("button", { name: "Stop response" }));
    expect(invoke).toHaveBeenCalledWith("cancel_answer", { requestId: 9 });
  });

  it("explains a refused revision instead of failing silently", async () => {
    vi.mocked(invoke).mockRejectedValue("generationBusy");
    const user = userEvent.setup();
    render(view(talk(many(1))));
    await user.click(screen.getByRole("button", { name: "Shorter" }));
    expect((await screen.findByRole("alert")).textContent).toBe("Wait for the current answer to finish, or stop it first.");
  });
});

describe("a failed answer", () => {
  const failed = (error: string, over: Partial<Exchange> = {}) => exchange(1, { error, text: "Part of the answer", ...over });

  it("keeps the question and the partial answer and says what to do", () => {
    render(view(talk([failed("network")])));
    expect(screen.getByText("Question 1?")).toBeTruthy();
    expect(screen.getByText("Part of the answer")).toBeTruthy();
    expect(screen.getByRole("alert").textContent).toMatch(/could not reach the AI service.*Your question is kept/);
  });

  it("retries only when the person asks, as a revision of the same exchange (never a second answer)", async () => {
    const user = userEvent.setup();
    render(view(talk([failed("timeout")])));
    expect(invoke).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(invoke).toHaveBeenCalledExactlyOnceWith("revise_answer", { exchangeId: 1, requestId: 1, variation: "regenerate" });
  });

  it("offers the connection settings only for problems the connection can fix, and only where it can open them", async () => {
    const open = vi.fn();
    const user = userEvent.setup();
    const rendered = render(wrap(<ConversationView conversation={talk([failed("credential")])} live concealed={false} onFix={open} />));
    await user.click(screen.getByRole("button", { name: "Open AI settings" }));
    expect(open).toHaveBeenCalledOnce();
    rendered.rerender(wrap(<ConversationView conversation={talk([failed("quota")])} live concealed={false} onFix={open} />));
    expect(screen.queryByRole("button", { name: "Open AI settings" })).toBeNull();
    expect(screen.getByRole("alert").textContent).toMatch(/Automatic sending is off/);
  });

  it("does not offer a retry once the session is over", () => {
    render(view(talk([failed("incomplete")]), false));
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Try again" }).disabled).toBe(true);
  });
});

describe("clearing the conversation", () => {
  it("says the conversation lives in memory only while the session runs", () => {
    render(wrap(<ConversationPanel conversation={talk(many(1))} live />));
    expect(screen.getByText(/never saved to disk/)).toBeTruthy();
  });

  it("asks first and names the conversation it saw", async () => {
    const user = userEvent.setup();
    render(wrap(<ConversationPanel conversation={talk(many(2), { epoch: 5 })} live />));
    await user.click(screen.getByRole("button", { name: "Clear conversation" }));
    expect(invoke).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Keep" }));
    expect(invoke).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Clear conversation" }));
    await user.click(screen.getByRole("button", { name: "Yes, delete" }));
    expect(invoke).toHaveBeenCalledExactlyOnceWith("discard_conversation", { epoch: 5 });
  });

  it("says that a finished session can still be read", () => {
    render(wrap(<ConversationPanel conversation={talk(many(2), { ended: true })} live={false} />));
    expect(screen.getByText(/Listening has stopped.*close Vozvi/)).toBeTruthy();
    expect(screen.getByText("Answer 2")).toBeTruthy();
  });
});

describe("safe formatting", () => {
  it("renders lists and code, and never turns text into markup", () => {
    const text = "Intro **bold** and `code`\n- one\n- two\n1. first\n2. second\n```\nlet x = 1 < 2;\n```\n<script>alert(1)</script> [link](http://evil.test)";
    render(view(talk([exchange(1, { text })])));
    expect(document.querySelectorAll(".answer-content ul li")).toHaveLength(2);
    expect(document.querySelectorAll(".answer-content ol li")).toHaveLength(2);
    expect(document.querySelector("pre code")?.textContent).toBe("let x = 1 < 2;");
    expect(document.querySelector("strong")?.textContent).toBe("bold");
    expect(document.querySelector("script")).toBeNull();
    expect(document.querySelector("a")).toBeNull();
    expect(screen.getByText(/<script>alert\(1\)<\/script>/)).toBeTruthy();
  });

  it("shows an unfinished code block while the answer streams", () => {
    expect(parseBlocks("Here:\n```ts\nconst a = 1;")).toEqual([
      { kind: "text", lines: ["Here:"] }, { kind: "code", lines: ["const a = 1;"] },
    ]);
  });
});

/** The chat container, with the layout numbers jsdom does not have. */
function layout(height: number, client = 300) {
  const element = document.querySelector<HTMLElement>(".chat-scroll")!;
  const state = { top: Math.max(0, height - client), height };
  Object.defineProperty(element, "scrollTop", { get: () => state.top, set: (value: number) => { state.top = value; }, configurable: true });
  Object.defineProperty(element, "scrollHeight", { get: () => state.height, configurable: true });
  Object.defineProperty(element, "clientHeight", { value: client, configurable: true });
  element.scrollTo = vi.fn((options?: ScrollToOptions | number) => {
    state.top = typeof options === "object" ? options.top ?? 0 : 0;
  }) as unknown as typeof element.scrollTo;
  return { element, state };
}

describe("scrolling", () => {
  it("follows new text while the reader is at the end", () => {
    const rendered = render(view(talk(many(8))));
    const { state } = layout(1000);
    state.top = 700;
    rendered.rerender(view(talk([...many(7), exchange(8, { text: "Answer 8 and then more text" })])));
    state.height = 1100;
    rendered.rerender(view(talk([...many(7), exchange(8, { text: "Answer 8 and then a lot more text" })])));
    expect(state.top).toBe(1100);
    expect(screen.queryByRole("button", { name: /Latest/ })).toBeNull();
  });

  it("does not move a reader who went up, counts what arrives, and returns on request", async () => {
    const user = userEvent.setup();
    const rendered = render(view(talk(many(8))));
    const { element, state } = layout(1000);
    state.top = 100;
    fireEvent.scroll(element);
    expect(screen.getByRole("button", { name: "Latest" })).toBeTruthy();

    state.height = 1100;
    rendered.rerender(view(talk([...many(7), exchange(8, { text: "Answer 8, streaming along" })])));
    expect(state.top).toBe(100);
    state.height = 1400;
    rendered.rerender(view(talk([...many(8), exchange(9, { running: true, text: "" })])));
    expect(state.top).toBe(100);
    expect(screen.getByRole("button", { name: "1 new · Latest" })).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "1 new · Latest" }));
    expect(element.scrollTo).toHaveBeenCalledWith(expect.objectContaining({ top: 1400 }));
    expect(screen.queryByRole("button", { name: /Latest/ })).toBeNull();
    state.height = 1500;
    rendered.rerender(view(talk([...many(8), exchange(9, { running: true, text: "Now it follows again" })])));
    expect(state.top).toBe(1500);
  });

  it("stops following as soon as the reader scrolls up with the wheel", () => {
    const rendered = render(view(talk(many(8))));
    const { element, state } = layout(1000);
    state.top = 700;
    fireEvent.wheel(element, { deltaY: -40 });
    state.top = 650;
    state.height = 1200;
    rendered.rerender(view(talk([...many(7), exchange(8, { text: "more and more text" })])));
    expect(state.top).toBe(650);
  });

  it("starts a new conversation at its end", () => {
    const rendered = render(view(talk(many(8), { epoch: 1 })));
    const first = layout(1000);
    first.state.top = 100;
    fireEvent.scroll(first.element);
    expect(screen.getByRole("button", { name: "Latest" })).toBeTruthy();
    rendered.rerender(view(talk(many(2), { epoch: 2 })));
    expect(screen.queryByRole("button", { name: /Latest/ })).toBeNull();
  });
});

describe("a conversation arriving in pieces", () => {
  it("never loses an exchange when updates replace it", () => {
    const first = many(3);
    const rendered = render(view(talk(first)));
    act(() => rendered.rerender(view(talk([first[0], exchange(2, { text: "Answer 2, revised", revision: 1, variation: "shorter" }), first[2]]))));
    expect(screen.getAllByText(/^Answer \d/)).toHaveLength(3);
    expect(screen.getByText("Answer 2, revised")).toBeTruthy();
  });
});
