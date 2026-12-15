import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { invoke } from "@tauri-apps/api/core";
import { LocaleProvider } from "../i18n";
import { LOCALE_STORAGE_KEY } from "../i18n/storage";
import { emptyJob, emptyProfile, type Exchange, type Intent, type Settings, type Snapshot, type Transcript } from "./assistant";
import { LiveAssistant } from "./LiveAssistant";
import { SessionDiagnostics } from "./SessionDiagnostics";

const settings: Settings = {
  speechLanguage: "es", modelPath: "", glossary: "", contextVocabulary: true, endpointing: "balanced",
  voiceModel: true, accelerator: "auto", sensitivity: "normal", intentMode: "balanced",
  autoSend: false, endpoint: "http://127.0.0.1:1/v1/chat/completions", model: "synthetic",
  answerLanguage: "auto", answerStyle: "natural", answerLength: "medium", shareProfile: false,
  profile: emptyProfile, shareJob: false, job: emptyJob, custom: { enabled: false, text: "" },
};

// The application decides what is a request; fixtures state that decision directly.
const heard = (id: number, text: string, segment = 1, decision: Intent["decision"] = /\?|^(explain|tell|describe|háblame)/i.test(text) ? "respond" : "ignore"): Transcript => ({
  id, text, original: text, segment, latencyMs: 1800,
  intent: { kind: decision === "respond" ? "direct_question" : "statement", decision, reason: decision === "respond" ? "explicitQuestion" : "statement", score: 0, ...(decision === "respond" ? { request: text } : {}) },
});
const answered = (requestId: number, questionId: string, error: string | null = null): Exchange => ({
  requestId, sessionId: 7, questionId, question: "", text: "ok", running: false, error,
  firstTokenMs: 1, durationMs: 2, canRevise: false,
  id: requestId, number: requestId, askedAtMs: 0, heard: null, original: null, revision: 0, variation: null,
  revisionError: null, provider: "api", model: "synthetic",
});
const talk = (...exchanges: Exchange[]) => ({ sessionId: 7, epoch: 1, ended: false, exchanges });
const snapshot = (segments: Transcript[], extra: Partial<Snapshot> = {}, pending: string | null = null): Snapshot => ({
  capture: "capturing", segment: 1, conversation: talk(), testAnswer: null, memoryCount: 0,
  transcript: {
    sessionId: 7, segments, error: null,
    pending: pending === null ? null : { text: pending, waiting: true },
  },
  ...extra,
});

const view = (current: Snapshot, saved: Settings = settings, confirmed = false) => (
  <LocaleProvider>
    <LiveAssistant snapshot={current} disconnected={false} settings={saved} chat={null} documents={[]}
      pin={false} onPin={() => {}} autoConfirmed={confirmed} />
  </LocaleProvider>
);

/** Questions submitted to the provider, in order. */
const requests = () => vi.mocked(invoke).mock.calls
  .filter(([command]) => command === "generate_answer")
  .map(([, args]) => (args as { question: { id: string; text: string } }).question);

const autoSwitch = () => screen.getByRole<HTMLInputElement>("switch", {
  name: "Automatically send newly detected questions this session",
});

beforeEach(() => {
  window.localStorage.setItem(LOCALE_STORAGE_KEY, "en");
  let request = 0;
  vi.mocked(invoke).mockReset().mockImplementation((command) =>
    Promise.resolve(command === "generate_answer" ? ++request : undefined) as ReturnType<typeof invoke>);
});
afterEach(cleanup);

describe("automatic sending", () => {
  it("sends nothing until it is turned on, and never what was heard before", async () => {
    const user = userEvent.setup();
    const first = [heard(1, "¿Qué es JWT?")];
    const rendered = render(view(snapshot(first)));
    expect(requests()).toEqual([]);
    await user.click(autoSwitch());
    rendered.rerender(view(snapshot(first)));
    expect(requests()).toEqual([]);
  });

  it("waits for the whole intervention and sends it once", async () => {
    const user = userEvent.setup();
    const rendered = render(view(snapshot([])));
    await user.click(autoSwitch());
    rendered.rerender(view(snapshot([], {}, "¿Cómo protegerías una API?")));
    expect(screen.getByText("Waiting to see if the question is finished")).toBeTruthy();
    expect(requests()).toEqual([]);

    const done = [heard(1, "¿Cómo protegerías una API? ¿Y cómo renovarías los tokens?")];
    rendered.rerender(view(snapshot(done)));
    rendered.rerender(view(snapshot([...done])));
    await screen.findByText("¿Cómo protegerías una API? ¿Y cómo renovarías los tokens?", { selector: "li" });
    expect(requests().map((question) => question.text))
      .toEqual(["¿Cómo protegerías una API? ¿Y cómo renovarías los tokens?"]);
  });

  it("sends the question without its lead-in and keeps the transcript untouched", async () => {
    const user = userEvent.setup();
    const rendered = render(view(snapshot([])));
    await user.click(autoSwitch());
    const full = "Vale, aquí va otra. ¿Cuál es la diferencia entre autenticación y autorización, y cómo las implementarías en una API REST?";
    // The application strips the lead-in (tested with the engine); the window sends what it is given.
    const request = full.replace("Vale, aquí va otra. ", "");
    const entry = heard(1, full);
    rendered.rerender(view(snapshot([{ ...entry, intent: { ...entry.intent, request } }])));
    await screen.findByText(full, { selector: "li" });
    expect(requests().map((question) => question.text)).toEqual([request]);
  });

  it("sends independent questions one after the other, and skips noise and repeats", async () => {
    const user = userEvent.setup();
    const rendered = render(view(snapshot([])));
    await user.click(autoSwitch());
    const turns = [
      heard(1, "¿Qué es JWT?"), heard(2, "Ah, ok."), heard(3, "web.com/sus-c."),
      heard(4, "¿Qué es JWT?"), heard(5, "Háblame de tu experiencia con Redis"),
    ];
    rendered.rerender(view(snapshot(turns)));
    await vi.waitFor(() => expect(requests()).toHaveLength(1));
    rendered.rerender(view(snapshot(turns, { conversation: talk(answered(1, "1")) })));
    await vi.waitFor(() => expect(requests()).toHaveLength(2));
    rendered.rerender(view(snapshot(turns, { conversation: talk(answered(1, "1"), answered(2, "5")) })));
    expect(requests().map((question) => question.id)).toEqual(["1", "5"]);
  });

  it("offers a question again when the request for it failed, but not when it was answered", async () => {
    const user = userEvent.setup();
    const rendered = render(view(snapshot([])));
    await user.click(autoSwitch());
    const first = [heard(1, "¿Qué es JWT?")];
    rendered.rerender(view(snapshot(first)));
    await vi.waitFor(() => expect(requests()).toHaveLength(1));
    // The answer arrived: the same words heard again are a repeat and are not sent again.
    const again = [...first, heard(2, "¿Qué es JWT?")];
    rendered.rerender(view(snapshot(again, { conversation: talk(answered(1, "1")) })));
    expect(requests()).toHaveLength(1);
    // The request failed (network): the speaker asking again is the user's retry.
    rendered.rerender(view(snapshot(again, { conversation: talk(answered(1, "1", "network")) })));
    await vi.waitFor(() => expect(requests().map((question) => question.id)).toEqual(["1", "2"]));
  });

  it("shows the next detected question after one was sent by hand, instead of resending the old one", async () => {
    const user = userEvent.setup();
    const rendered = render(view(snapshot([heard(1, "¿Qué es JWT?")])));
    await user.click(screen.getByRole("button", { name: "Send question" }));
    await vi.waitFor(() => expect(requests()).toHaveLength(1));
    rendered.rerender(view(snapshot([heard(1, "¿Qué es JWT?"), heard(2, "¿Y qué es OAuth?")], { conversation: talk(answered(1, "1")) })));
    const box = await screen.findByLabelText<HTMLTextAreaElement>("Edit or type a question");
    await vi.waitFor(() => expect(box.value).toBe("¿Y qué es OAuth?"));
    await user.click(screen.getByRole("button", { name: "Send question" }));
    await vi.waitFor(() => expect(requests().map((question) => question.text)).toEqual(["¿Qué es JWT?", "¿Y qué es OAuth?"]));
  });

  it("keeps what was typed when the request is rejected, so it can be sent again without retyping", async () => {
    vi.mocked(invoke).mockImplementation((command) => (command === "generate_answer" ? Promise.reject("staleAnswer") : Promise.resolve(undefined)) as ReturnType<typeof invoke>);
    const user = userEvent.setup();
    render(view(snapshot([heard(1, "¿Qué es JWT?")])));
    const box = await screen.findByLabelText<HTMLTextAreaElement>("Edit or type a question");
    await user.clear(box);
    await user.type(box, "My edited question");
    await user.click(screen.getByRole("button", { name: "Send question" }));
    await vi.waitFor(() => expect(requests()).toHaveLength(1));
    await screen.findByRole("alert");
    expect(box.value).toBe("My edited question");
  });

  it("keeps an edit typed while the previous question is being submitted", async () => {
    let accept!: (request: number) => void;
    const request = new Promise<number>((resolve) => { accept = resolve; });
    vi.mocked(invoke).mockImplementation((command) => (command === "generate_answer" ? request : Promise.resolve(undefined)) as ReturnType<typeof invoke>);
    const user = userEvent.setup();
    render(view(snapshot([heard(1, "What is JWT?")])));
    const box = screen.getByLabelText<HTMLTextAreaElement>("Edit or type a question");
    const submit = screen.getByRole<HTMLButtonElement>("button", { name: "Send question" });
    await user.click(submit);
    expect(submit.disabled).toBe(true);
    await user.clear(box);
    await user.type(box, "Follow-up draft");
    accept(1);
    await vi.waitFor(() => expect(submit.disabled).toBe(false));
    expect(box.value).toBe("Follow-up draft");
  });

  it("does not send the next question before the previous one is on screen", async () => {
    const user = userEvent.setup();
    const turns = [heard(1, "¿Qué es JWT?"), heard(2, "Háblame de tu experiencia con Redis")];
    const rendered = render(view(snapshot([])));
    await user.click(autoSwitch());
    rendered.rerender(view(snapshot(turns)));
    await vi.waitFor(() => expect(requests()).toHaveLength(1));
    // The request was accepted but the next poll has not brought its exchange yet.
    await new Promise((done) => setTimeout(done, 80));
    rendered.rerender(view(snapshot(turns)));
    expect(requests()).toHaveLength(1);
    rendered.rerender(view(snapshot(turns, { conversation: talk(answered(1, "1")) })));
    await vi.waitFor(() => expect(requests()).toHaveLength(2));
  });

  it("never sends interrupted speech or anything while paused", async () => {
    const user = userEvent.setup();
    const rendered = render(view(snapshot([])));
    await user.click(autoSwitch());
    const interrupted = [heard(1, "¿Cómo protegerías una API?", 0)];
    rendered.rerender(view(snapshot(interrupted)));
    rendered.rerender(view(snapshot([...interrupted, heard(2, "¿Qué es OAuth?")], { capture: "paused" })));
    rendered.rerender(view(snapshot([...interrupted, heard(2, "¿Qué es OAuth?")], { segment: 2 })));
    expect(requests()).toEqual([]);
  });

  it("stops after a quota rejection instead of sending more", async () => {
    const saved = { ...settings, autoSend: true };
    const rendered = render(view(snapshot([]), saved, true));
    expect(autoSwitch().checked).toBe(true);
    const turns = [heard(1, "¿Qué es JWT?"), heard(2, "¿Qué es OAuth?")];
    rendered.rerender(view(snapshot(turns), saved, true));
    await vi.waitFor(() => expect(requests()).toHaveLength(1));
    rendered.rerender(view(snapshot(turns, { conversation: talk(answered(1, "1", "quota")) }), saved, true));
    expect(autoSwitch().checked).toBe(false);
    rendered.rerender(view(snapshot(turns, { conversation: talk(answered(1, "1", "quota"), answered(9, "manual")) }), saved, true));
    expect(autoSwitch().checked).toBe(false);
    expect(requests()).toHaveLength(1);
  });

  it("pausing and resuming keeps the mode of the session", () => {
    const rendered = render(view(snapshot([]), settings, true));
    expect(autoSwitch().checked).toBe(true);
    rendered.rerender(view(snapshot([], { capture: "paused" }), settings, true));
    rendered.rerender(view(snapshot([]), settings, true));
    expect(autoSwitch().checked).toBe(true);
  });

  it("a dropped connection switches it off, and it does not come back by itself or send what was heard meanwhile", async () => {
    const user = userEvent.setup();
    const offline = (current: Snapshot, disconnected: boolean) => (
      <LocaleProvider>
        <LiveAssistant snapshot={current} disconnected={disconnected} settings={settings} chat={null} documents={[]}
          pin={false} onPin={() => {}} autoConfirmed />
      </LocaleProvider>
    );
    const rendered = render(offline(snapshot([]), false));
    expect(autoSwitch().checked).toBe(true);
    rendered.rerender(offline(snapshot([]), true));
    expect(autoSwitch().checked).toBe(false);
    expect(screen.getByText(/Automatic sending paused because the AI connection dropped/)).toBeTruthy();
    const meanwhile = [heard(1, "¿Qué es JWT?")];
    rendered.rerender(offline(snapshot(meanwhile), true));
    rendered.rerender(offline(snapshot(meanwhile), false));
    expect(autoSwitch().checked).toBe(false);
    expect(requests()).toEqual([]);
    // An explicit choice resumes it, for what is heard from then on.
    await user.click(autoSwitch());
    expect(autoSwitch().checked).toBe(true);
    expect(requests()).toEqual([]);
    rendered.rerender(offline(snapshot([...meanwhile, heard(2, "¿Qué es OAuth?")]), false));
    await vi.waitFor(() => expect(requests()).toEqual([expect.objectContaining({ text: "¿Qué es OAuth?" })]));
  });

  it("never sends by itself when the saved choice is automatic but this session was not confirmed", () => {
    const saved = { ...settings, autoSend: true };
    const rendered = render(view(snapshot([]), saved, false));
    expect(autoSwitch().checked).toBe(false);
    rendered.rerender(view(snapshot([heard(1, "¿Qué es JWT?")]), saved, false));
    expect(requests()).toEqual([]);
  });

  it("joins a continuation with the previous question only when asked", async () => {
    const user = userEvent.setup();
    render(view(snapshot([heard(1, "¿Cómo protegerías una API?"), heard(2, "¿Y los tokens?")])));
    await user.click(screen.getByRole("button", { name: "Join with previous question" }));
    await user.click(screen.getByRole("button", { name: "Send question" }));
    expect(requests()).toEqual([expect.objectContaining({
      id: "1", text: "¿Cómo protegerías una API? ¿Y los tokens?",
    })]);
  });
});

describe("what the application decided about each intervention", () => {
  const decided = (id: number, text: string, decision: Intent["decision"], extra: Partial<Intent> = {}): Transcript => {
    const entry = heard(id, text, 1, decision);
    return { ...entry, intent: { ...entry.intent, ...extra } };
  };

  it("never sends a held intervention by itself, says so, and still offers it for manual sending", async () => {
    const user = userEvent.setup();
    const rendered = render(view(snapshot([])));
    await user.click(autoSwitch());
    const held = decided(1, "Diferencia entre mitosis y meiosis", "wait", { kind: "ambiguous", reason: "needsContext" });
    rendered.rerender(view(snapshot([held])));
    expect(await screen.findByText("Heard something that may not be a request. Not sent.")).toBeTruthy();
    expect(requests()).toEqual([]);
    expect(screen.getByRole("option", { name: "Maybe a request: Diferencia entre mitosis y meiosis" })).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Send question" }));
    expect(requests().map((question) => question.text)).toEqual(["Diferencia entre mitosis y meiosis"]);
  });

  it("ignores what was skipped and what a later intervention absorbed", async () => {
    const user = userEvent.setup();
    const rendered = render(view(snapshot([])));
    await user.click(autoSwitch());
    rendered.rerender(view(snapshot([
      decided(1, "¿Qué era lo que quería decir?", "wait", { kind: "self_directed", reason: "selfDirected", supersededBy: 2 }),
      decided(2, "Ah, ya me acordé.", "ignore", { kind: "acknowledgment", reason: "resolved" }),
    ])));
    await screen.findByText("Ah, ya me acordé.", { selector: "li" });
    expect(requests()).toEqual([]);
    expect(screen.queryByRole("option", { name: /Qué era lo que/ })).toBeNull();
  });

  it("sends a request that repeats a held one, since only the request can be sent by itself", async () => {
    const user = userEvent.setup();
    const rendered = render(view(snapshot([])));
    await user.click(autoSwitch());
    rendered.rerender(view(snapshot([
      decided(1, "¿Y la segunda?", "wait", { kind: "ambiguous", reason: "needsContext" }),
      decided(2, "¿Y la segunda?", "respond"),
    ])));
    await vi.waitFor(() => expect(requests().map((question) => question.text)).toEqual(["¿Y la segunda?"]));
  });

  it("does not answer again a held intervention that the user already sent by hand", async () => {
    const user = userEvent.setup();
    const rendered = render(view(snapshot([])));
    await user.click(autoSwitch());
    rendered.rerender(view(snapshot([
      decided(1, "¿Qué diferencia hay entre", "wait", { kind: "ambiguous", reason: "incomplete", supersededBy: 2 }),
      decided(2, "¿Qué diferencia hay entre mitosis y meiosis?", "respond", { joined: true }),
    ], { conversation: talk(answered(1, "1")) })));
    await screen.findByText("¿Qué diferencia hay entre mitosis y meiosis?", { selector: "li" });
    expect(requests()).toEqual([]);
  });

  it("keeps sending automatically after the conversation memory is cleared", async () => {
    const user = userEvent.setup();
    const rendered = render(view(snapshot([heard(1, "¿Qué es JWT?")], { conversation: talk(answered(5, "1")) })));
    await user.click(autoSwitch());
    await vi.waitFor(() => expect(requests()).toEqual([]));
    rendered.rerender(view(snapshot([heard(1, "¿Qué es JWT?"), heard(2, "¿Qué es OAuth?")], { conversation: { ...talk(), epoch: 2 } })));
    await vi.waitFor(() => expect(requests().map((question) => question.text)).toEqual(["¿Qué es OAuth?"]));
  });

  it("keeps the classification log out of the session card", () => {
    render(view(snapshot([decided(1, "¿Qué es JWT?", "respond")])));
    expect(screen.queryByText("How each thing heard was classified")).toBeNull();
  });

  it("lists how each thing heard was classified under advanced details", async () => {
    // The log is a diagnostic: it lives in Settings › Advanced, not in the session card.
    render(<LocaleProvider><SessionDiagnostics live settings={settings} snapshot={snapshot([
      decided(1, "¿Qué es JWT?", "respond"),
      decided(2, "Ayer fui al supermercado.", "ignore"),
    ])} /></LocaleProvider>);
    const details = (await screen.findByText("How each thing heard was classified")).closest("details")!;
    expect(details.textContent).toContain("Answer · Direct question · It asks a question");
    expect(details.textContent).toContain("Skipped · Statement · A statement, not a request");
  });
});
