import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { invoke } from "@tauri-apps/api/core";
import App from "./App";
import { emptyJob, emptyProfile, type ChatGptView } from "./assistant/assistant";
import { LocaleProvider } from "./i18n";
import { LOCALE_STORAGE_KEY } from "./i18n/storage";
import { MESSAGES, SUPPORTED_LOCALES, type Locale, type MessageKey } from "./i18n/translations";
import { ONBOARDING_STORAGE_KEY } from "./shell/onboardingProgress";

function returningUser(locale: Locale) {
  window.localStorage.setItem(LOCALE_STORAGE_KEY, locale);
  window.localStorage.setItem(ONBOARDING_STORAGE_KEY, "complete");
}

function mount() {
  return render(
    <LocaleProvider>
      <App />
    </LocaleProvider>,
  );
}

const replies: Record<string, unknown> = {
  app_info: { name: "Vozvi", version: "0.1.0" },
  list_output_devices: { devices: [], defaultId: null, communicationsId: null },
  capture_status: { revision: 1, state: "idle", cleanup: "clean", session: null },
  documents_list: [],
  assistant_snapshot: {
    capture: "idle", segment: null, transcript: { sessionId: null, segments: [], pending: null, error: null },
    conversation: { sessionId: null, epoch: 1, rev: 0, ended: false, total: 0, changed: [] },
    testAnswer: null, memoryCount: 0,
  },
  save_local_settings: undefined,
  local_settings: {
    credentialConfigured: false,
    settings: {
      speechLanguage: "en", modelPath: "", glossary: "", contextVocabulary: true, endpointing: "balanced",
  voiceModel: true, accelerator: "auto", sensitivity: "normal", intentMode: "balanced",
      autoSend: false, endpoint: "", model: "", answerLanguage: "auto",
      answerStyle: "natural", answerLength: "medium", shareProfile: false, shareJob: false,
      profile: emptyProfile, job: emptyJob, custom: { enabled: false, text: "" },
    },
  },
};

/** The main navigation, and the settings sections once Settings is open. */
const nav = () => within(screen.getByRole("navigation", { name: /^Sections$|^Secciones$/ }));
const settingsNav = () => within(screen.getByRole("navigation", { name: /^Settings sections$|^Secciones de ajustes$/ }));

beforeEach(() => {
  replies.save_local_settings = replies.local_settings;
  vi.mocked(invoke).mockImplementation((command) => Promise.resolve(replies[command]) as ReturnType<typeof invoke>);
  window.localStorage.clear();
  document.documentElement.lang = "";
});
afterEach(cleanup);

describe("first launch", () => {
  it("asks for a language and waits for a confirmed choice", () => {
    mount();
    expect(screen.getByRole("radio", { name: "English" })).toBeTruthy();
    expect(screen.getByRole("radio", { name: "Español" })).toBeTruthy();
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Continue / Continuar" }).disabled).toBe(true);
    expect(screen.queryByRole("status")).toBeNull();
    expect(window.localStorage.getItem(LOCALE_STORAGE_KEY)).toBeNull();
  });

  it("previews a language without advancing or saving and confirms with the keyboard", async () => {
    const user = userEvent.setup();
    mount();
    await user.click(screen.getByRole("radio", { name: "Español" }));
    expect(screen.getByRole("heading", { name: "Elige tu idioma" })).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "Conecta tu IA" })).toBeNull();
    expect(window.localStorage.getItem(LOCALE_STORAGE_KEY)).toBeNull();

    screen.getByRole("radio", { name: "Español" }).focus();
    await user.keyboard("{ArrowLeft}");
    expect(screen.getByRole<HTMLInputElement>("radio", { name: "English" }).checked).toBe(true);
    await user.tab();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Continue" }));
    await user.keyboard("{Enter}");
    expect(await screen.findByRole("heading", { name: "Connect your AI" })).toBeTruthy();
    expect(document.activeElement).toBe(screen.getByRole("heading", { name: "Connect your AI" }));
    expect(document.documentElement.lang).toBe("en");
    expect(window.localStorage.getItem(LOCALE_STORAGE_KEY)).toBe("en");
  });

  it("returns from the profile step to correct the language without losing the current step", async () => {
    const user = userEvent.setup();
    mount();
    await user.click(screen.getByRole("radio", { name: "English" }));
    await user.click(screen.getByRole("button", { name: "Continue" }));
    await user.click(await screen.findByRole("button", { name: "Skip for now" }));
    expect(await screen.findByRole("heading", { name: "Add your résumé" })).toBeTruthy();
    await user.click(screen.getByRole("switch", { name: MESSAGES.en.localShareMyInfo }));

    await user.click(screen.getByRole("button", { name: "Change language" }));
    expect(screen.getByRole<HTMLInputElement>("radio", { name: "English" }).checked).toBe(true);
    await user.click(screen.getByRole("radio", { name: "Español" }));
    await user.click(screen.getByRole("button", { name: "Atrás" }));
    expect(screen.getByRole("heading", { name: "Add your résumé" })).toBeTruthy();
    expect(window.localStorage.getItem(LOCALE_STORAGE_KEY)).toBe("en");

    await user.click(screen.getByRole("button", { name: "Change language" }));
    await user.click(screen.getByRole("radio", { name: "Español" }));
    await user.click(screen.getByRole("button", { name: "Continuar" }));
    expect(document.activeElement?.textContent).toBe(MESSAGES.es.onbProfileTitle);
    expect(screen.getByText("Paso 3 de 3")).toBeTruthy();
    expect(screen.getByRole<HTMLInputElement>("switch", { name: MESSAGES.es.localShareMyInfo }).checked).toBe(true);
    expect(document.documentElement.lang).toBe("es");
    expect(window.localStorage.getItem(LOCALE_STORAGE_KEY)).toBe("es");
  });

  it("lets a new user skip both steps and reach Home without sending anything", async () => {
    const user = userEvent.setup();
    mount();
    await user.click(screen.getByRole("radio", { name: "English" }));
    await user.click(screen.getByRole("button", { name: "Continue" }));
    await user.click(await screen.findByRole("button", { name: "Skip for now" }));
    expect(await screen.findByRole("heading", { name: "Add your résumé" })).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Go to Home" }));
    // The first-run preset is not something the person did: it never announces a save.
    expect(screen.queryByText("Settings saved.")).toBeNull();
    // Nothing is connected, so connecting is the main action and starting is the explicit transcript-only choice.
    expect(await screen.findByRole("button", { name: "Connect AI" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Transcribe only" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Start assistance" })).toBeNull();
    expect(vi.mocked(invoke).mock.calls.some(([command]) => ["generate_answer", "chatgpt_check"].includes(command))).toBe(false);
    expect(nav().getAllByRole("button").map((item) => item.textContent)).toEqual(["Home", "My profile", "Vacancy", "Response style", "Settings"]);
  });
});

describe("persistence", () => {
  it("resumes after selecting a language, keeps the current step across restarts, and only skips setup after completion", async () => {
    const user = userEvent.setup();
    const welcome = mount();
    await user.click(screen.getByRole("radio", { name: "Español" }));
    await user.click(screen.getByRole("button", { name: "Continuar" }));
    await screen.findByRole("heading", { name: "Conecta tu IA" });
    expect(window.localStorage.getItem(ONBOARDING_STORAGE_KEY)).not.toBe("complete");
    welcome.unmount();

    const connection = mount();
    const skip = await screen.findByRole("button", { name: "Omitir por ahora" });
    expect(screen.queryByRole("radio", { name: "Español" })).toBeNull();
    await user.click(skip);
    expect(window.localStorage.getItem(ONBOARDING_STORAGE_KEY)).toBe("3");
    connection.unmount();

    const profile = mount();
    await user.click(await screen.findByRole("button", { name: MESSAGES.es.onbFinish }));
    expect(window.localStorage.getItem(ONBOARDING_STORAGE_KEY)).toBe("complete");
    profile.unmount();

    mount();
    expect(await screen.findByRole("navigation", { name: "Secciones" })).toBeTruthy();
    expect(screen.queryByRole("heading", { name: MESSAGES.es.onbProfileTitle })).toBeNull();
  });

  it("offers setup for an older profile with a saved language without changing its provider", async () => {
    window.localStorage.setItem(LOCALE_STORAGE_KEY, "en");
    mount();
    expect(await screen.findByRole("button", { name: "Skip for now" })).toBeTruthy();
    expect(vi.mocked(invoke).mock.calls.some(([command]) => command === "save_local_settings")).toBe(false);
  });

  it("skips the selection screen and the first-run setup after a remount", async () => {
    returningUser("es");
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Ajustes" }));
    expect((await screen.findByText(/Application ready|Aplicación lista/)).textContent).toContain("Aplicación lista");
    expect(document.documentElement.lang).toBe("es");
  });

  it("falls back to the selection screen when the stored locale is invalid", () => {
    window.localStorage.setItem(LOCALE_STORAGE_KEY, "fr");
    mount();
    expect(screen.queryByRole("status")).toBeNull();
    expect(document.documentElement.lang).toBe("en");
  });
});

describe("switching and accessibility", () => {
  it("switches language at runtime with the keyboard", async () => {
    returningUser("en");
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Settings" }));
    await screen.findByText("Application ready: Vozvi v0.1.0");

    const group = screen.getByRole("group", { name: "Interface language" });
    const english = within(group).getByRole("button", { name: "English" });
    const spanish = within(group).getByRole("button", { name: "Español" });
    expect(english.getAttribute("aria-pressed")).toBe("true");
    expect(spanish.getAttribute("aria-pressed")).toBe("false");

    // The two language buttons are neighbours in the tab order.
    english.focus();
    expect(document.activeElement).toBe(english);
    await user.tab();
    expect(document.activeElement).toBe(spanish);
    await user.keyboard("{Enter}");

    expect(await screen.findByText("Aplicación lista: Vozvi v0.1.0")).toBeTruthy();
    expect(screen.getByRole("group", { name: "Idioma de la interfaz" })).toBeTruthy();
    expect(spanish.getAttribute("aria-pressed")).toBe("true");
    expect(document.documentElement.lang).toBe("es");
    expect(window.localStorage.getItem(LOCALE_STORAGE_KEY)).toBe("es");
  });

  it("shows a localized error when the backend call fails", async () => {
    returningUser("es");
    vi.mocked(invoke).mockImplementation((command) =>
      (command === "app_info" ? Promise.reject(new Error("boom")) : Promise.resolve(replies[command])) as ReturnType<typeof invoke>,
    );
    mount();
    await userEvent.click(await screen.findByRole("button", { name: "Ajustes" }));
    expect((await screen.findByRole("alert")).textContent).toBe(
      MESSAGES.es.statusError,
    );
  });
});

describe("translations", () => {
  it("defines every key, non-empty, with matching placeholders", () => {
    const keys = Object.keys(MESSAGES.en) as MessageKey[];
    const placeholders = (s: string) => (s.match(/\{\w+\}/g) ?? []).sort().join();
    for (const locale of SUPPORTED_LOCALES) {
      expect(Object.keys(MESSAGES[locale]).sort()).toEqual([...keys].sort());
      for (const key of keys) {
        expect(MESSAGES[locale][key].trim()).not.toBe("");
        expect(placeholders(MESSAGES[locale][key])).toBe(placeholders(MESSAGES.en[key]));
      }
    }
  });
});

describe("ChatGPT plan setup", () => {
  it("shows the authorized account and uses explicit per-test context consent", async () => {
    returningUser("en");
    const user = userEvent.setup();
    const localSettings = replies.local_settings as { settings: Record<string, unknown> };
    const chat: ChatGptView = {
      accounts: [{ key: "synthetic", email: "local@example.test", status: "authorized" }],
      active: "synthetic", pendingRegistration: false, signingIn: false, models: [
        { slug: "model-slug", displayName: "Synthetic model" },
      ],
      model: "model-slug", notice: null, welcome: false, quotaBlocked: false, diagnostic: null, checkReply: null,
    };
    vi.mocked(invoke).mockImplementation((command) => Promise.resolve(
      command === "chatgpt_account" ? chat
        : command === "local_settings" ? { ...localSettings, settings: { ...localSettings.settings, provider: "chatgpt" } }
        : command === "generate_answer" ? 1
        : replies[command],
    ) as ReturnType<typeof invoke>);
    mount();
    await user.click(await screen.findByRole("button", { name: "Settings" }));
    await user.click(settingsNav().getByRole("button", { name: "Advanced" }));
    const test = within(document.querySelector<HTMLElement>(".test-ai")!);
    expect(await test.findByText("Synthetic model · local@example.test")).toBeTruthy();
    expect(test.getByRole("link", { name: "Manage usage" }).getAttribute("href")).toBe("https://chatgpt.com/settings/usage");
    const context = test.getByRole<HTMLInputElement>("switch", { name: "Include my saved context in this test" });
    expect(context.checked).toBe(false);
    await user.type(test.getByRole("textbox", { name: "Test question" }), "What is ownership?");
    await user.click(test.getByRole("button", { name: "Send test question" }));
    expect(invoke).toHaveBeenCalledWith("generate_answer", { question: {
      id: "test", text: "What is ownership?", includeContext: false,
    } });
    await user.click(context);
    await user.click(test.getByRole("button", { name: "Send test question" }));
    expect(invoke).toHaveBeenCalledWith("generate_answer", { question: {
      id: "test", text: "What is ownership?", includeContext: true,
    } });
  });

  it("runs the connection check only on request and shows why a request failed", async () => {
    returningUser("en");
    const user = userEvent.setup();
    const localSettings = replies.local_settings as { settings: Record<string, unknown> };
    const snapshot = replies.assistant_snapshot as Record<string, unknown>;
    const chat: ChatGptView = {
      accounts: [{ key: "synthetic", email: "local@example.test", status: "authorized" }],
      active: "synthetic", pendingRegistration: false, signingIn: false, models: [
        { slug: "model-slug", displayName: "Synthetic model" },
      ],
      model: "model-slug", notice: null, welcome: false, quotaBlocked: false, checkReply: null,
      diagnostic: {
        outcome: "noText", status: 200, requestId: "req_synthetic", model: "model-slug", contentType: null,
        shape: null, code: null, kind: null, param: null,
        events: ["response.completed"], textDeltas: 0, durationMs: 12,
      },
    };
    vi.mocked(invoke).mockImplementation((command) => Promise.resolve(
      command === "chatgpt_account" ? chat
        : command === "chatgpt_check" ? { ...chat, checkReply: "Hello, world!" }
        : command === "local_settings" ? { ...localSettings, settings: { ...localSettings.settings, provider: "chatgpt" } }
        : command === "assistant_snapshot" ? { ...snapshot, testAnswer: {
          requestId: 1, sessionId: null, questionId: "test", question: "Synthetic?", text: "", running: false,
          error: "chatgptEmpty", firstTokenMs: null, durationMs: 12, canRevise: false,
        } }
        : replies[command],
    ) as ReturnType<typeof invoke>);
    mount();
    await user.click(await screen.findByRole("button", { name: "Settings" }));
    await user.click(settingsNav().getByRole("button", { name: "Advanced" }));
    const test = within(document.querySelector<HTMLElement>(".test-ai")!);
    expect(await test.findByText("The generation failed.")).toBeTruthy();
    expect(test.getByRole("alert").textContent).toBe("ChatGPT finished the request without sending any text.");
    expect(await test.findByText(/outcome: noText/)).toBeTruthy();
    expect(invoke).not.toHaveBeenCalledWith("chatgpt_check");
    await user.click(settingsNav().getByRole("button", { name: "Artificial intelligence" }));
    await user.click(await screen.findByRole("button", { name: "Run connection check" }));
    expect(await screen.findByText("Connection check passed. The model replied: Hello, world!")).toBeTruthy();
  });
});

describe("saved context", () => {
  const profileSettings = () => {
    const localSettings = replies.local_settings as { settings: Record<string, unknown> };
    return {
      ...localSettings,
      settings: { ...localSettings.settings, shareProfile: true, profile: { ...emptyProfile, about: "Synthetic summary" } },
    };
  };
  const resume = {
    id: "doc-1", name: "resume.pdf", format: "pdf", size: 2048, category: "profile",
    status: "complete", enabled: true, characters: 120,
  };

  beforeEach(() => {
    returningUser("en");
    vi.mocked(invoke).mockImplementation((command) => Promise.resolve(
      command === "local_settings" ? profileSettings()
        : command === "documents_list" ? [resume]
        : command === "document_update" ? [{ ...resume, enabled: false }]
        : command === "document_delete" ? []
        : replies[command],
    ) as ReturnType<typeof invoke>);
  });

  const openProfile = async () => {
    const user = userEvent.setup();
    mount();
    await user.click(nav().getByRole("button", { name: "My profile" }));
    await screen.findByText("resume.pdf");
    return user;
  };

  it("hides document names and typed text until content is shown again", async () => {
    const user = await openProfile();
    expect(screen.getByDisplayValue("Synthetic summary")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Hide content" }));
    expect(screen.queryByText("resume.pdf")).toBeNull();
    expect(screen.queryByDisplayValue("Synthetic summary")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Hide content" }));
    expect(screen.getByText("resume.pdf")).toBeTruthy();
    expect(screen.getByDisplayValue("Synthetic summary")).toBeTruthy();
  });

  it("says in plain words what each question will carry", async () => {
    await openProfile();
    expect(screen.getByText("Sent with each question: selected documents: 1, the details you typed.")).toBeTruthy();
  });

  it("turns a document off without deleting it, and deletes only after confirmation", async () => {
    const user = await openProfile();
    await user.click(screen.getByRole("switch", { name: "Include this document" }));
    expect(invoke).toHaveBeenCalledWith("document_update", { id: "doc-1", change: { enabled: false } });
    expect(screen.getByText("resume.pdf")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Delete resume.pdf" }));
    expect(vi.mocked(invoke).mock.calls.some(([command]) => command === "document_delete")).toBe(false);
    // Asking starts on the safe choice, so a stray Enter cannot delete.
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Keep" }));
    await user.click(screen.getByRole("button", { name: "Yes, delete" }));
    expect(invoke).toHaveBeenCalledWith("document_delete", { id: "doc-1" });
  });
});

describe("home", () => {
  beforeEach(() => returningUser("en"));

  it("leads a user without an AI service to connect one, without starting anything", async () => {
    const user = userEvent.setup();
    mount();
    expect(await screen.findByRole("heading", { name: "Connect your AI to get answers." })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Start assistance" })).toBeNull();
    await user.click(await screen.findByRole("button", { name: "Connect AI" }));
    expect(settingsNav().getByRole("button", { name: "Artificial intelligence" }).getAttribute("aria-current")).toBe("page");
    expect(vi.mocked(invoke).mock.calls.some(([command]) => ["start_capture", "generate_answer"].includes(command))).toBe(false);
  });

  it("lets the user decide per session whether the profile is used, using the same saved setting", async () => {
    const localSettings = replies.local_settings as { settings: Record<string, unknown> };
    vi.mocked(invoke).mockImplementation((command) => Promise.resolve(
      command === "local_settings" ? { ...localSettings, settings: { ...localSettings.settings, profile: { ...emptyProfile, about: "Synthetic summary" } } }
        : replies[command],
    ) as ReturnType<typeof invoke>);
    const user = userEvent.setup();
    mount();
    const use = await screen.findByRole<HTMLInputElement>("switch", { name: "Use my profile" });
    expect(use.checked).toBe(false);
    await user.click(use);
    const saved = vi.mocked(invoke).mock.calls.find(([command]) => command === "save_local_settings");
    expect((saved?.[1] as { settings: { shareProfile: boolean } }).settings.shareProfile).toBe(true);
    // No profile or vacancy content yet: the vacancy offers to add one instead of a switch.
    expect(screen.queryByRole("switch", { name: "Use the vacancy" })).toBeNull();
    expect(screen.getByRole("button", { name: "Add (optional)" })).toBeTruthy();
  });
});

describe("question sending mode", () => {
  beforeEach(() => returningUser("en"));

  /** A configured API provider, the saved preference, and a capture that starts when asked. */
  function configured(autoSend: boolean) {
    const localSettings = replies.local_settings as { settings: Record<string, unknown> };
    const state = { started: false };
    const capturing = { revision: 2, state: "capturing", cleanup: "clean", session: null };
    vi.mocked(invoke).mockImplementation((command) => {
      if (command === "local_settings") {
        return Promise.resolve({ ...localSettings, settings: { ...localSettings.settings, autoSend, endpoint: "http://127.0.0.1:1/v1/chat/completions", model: "m" } }) as ReturnType<typeof invoke>;
      }
      if (command === "start_capture") { state.started = true; return Promise.resolve(capturing) as ReturnType<typeof invoke>; }
      if (command === "capture_status") return Promise.resolve(state.started ? capturing : replies.capture_status) as ReturnType<typeof invoke>;
      if (command === "assistant_snapshot" && state.started) {
        return Promise.resolve({
          capture: "capturing", segment: 1, transcript: { sessionId: 5, segments: [], pending: null, error: null },
          conversation: { sessionId: 5, epoch: 1, rev: 0, ended: false, total: 0, changed: [] }, testAnswer: null, memoryCount: 0,
        }) as ReturnType<typeof invoke>;
      }
      return Promise.resolve(replies[command]) as ReturnType<typeof invoke>;
    });
  }
  const mode = (name: "Manual" | "Automatic") => screen.findByRole<HTMLInputElement>("radio", { name });
  const sent = () => vi.mocked(invoke).mock.calls.filter(([command]) => command === "generate_answer");

  it("starts in the mode that was saved, with no second switch to repeat the choice", async () => {
    configured(true);
    mount();
    expect((await mode("Automatic")).checked).toBe(true);
    expect((await mode("Manual")).checked).toBe(false);
    expect(screen.queryByRole("switch", { name: /Send automatically in this session/ })).toBeNull();
    // Pressing Start is the authorization, and it is said next to the button.
    expect(screen.getByText(/Starting authorizes automatic sending for this session/)).toBeTruthy();
    expect(vi.mocked(invoke).mock.calls.some(([command]) => ["start_capture", "generate_answer"].includes(command))).toBe(false);
  });

  it("starts manual when manual was saved", async () => {
    configured(false);
    mount();
    expect((await mode("Manual")).checked).toBe(true);
    expect(screen.queryByText(/Starting authorizes automatic sending/)).toBeNull();
  });

  it("authorizes automatic sending by pressing Start, and sends nothing before that", async () => {
    configured(true);
    const user = userEvent.setup();
    mount();
    await mode("Automatic");
    await user.click(await screen.findByRole("button", { name: "Start assistance" }));
    const auto = await screen.findByRole<HTMLInputElement>("switch", { name: "Automatically send newly detected questions this session" });
    expect(auto.checked).toBe(true);
    expect(sent()).toHaveLength(0);
  });

  it("keeps the mode the user picked when the start fails, so the next press does not authorize the other one", async () => {
    configured(true);
    const base = vi.mocked(invoke).getMockImplementation()!;
    vi.mocked(invoke).mockImplementation((command, ...rest) => (command === "start_capture" ? Promise.reject("startFailed") : base(command, ...rest)));
    const user = userEvent.setup();
    mount();
    await user.click(await mode("Manual"));
    await user.click(await screen.findByRole("button", { name: "Start assistance" }));
    await waitFor(() => expect(vi.mocked(invoke).mock.calls.some(([command]) => command === "start_capture")).toBe(true));
    expect((await mode("Manual")).checked).toBe(true);
    expect(screen.queryByText(/Starting authorizes automatic sending/)).toBeNull();
  });

  it("lets the user choose manual before starting without changing the saved preference", async () => {
    configured(true);
    const user = userEvent.setup();
    mount();
    await user.click(await mode("Manual"));
    expect(screen.queryByText(/Starting authorizes automatic sending/)).toBeNull();
    await user.click(await screen.findByRole("button", { name: "Start assistance" }));
    const auto = await screen.findByRole<HTMLInputElement>("switch", { name: "Automatically send newly detected questions this session" });
    expect(auto.checked).toBe(false);
    expect(vi.mocked(invoke).mock.calls.some(([command]) => command === "save_local_settings")).toBe(false);
  });

  it("keeps the saved preference where it is edited: Response style, with Home's link going there", async () => {
    configured(true);
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Change Question sending" }));
    expect(nav().getByRole("button", { name: "Response style" }).getAttribute("aria-current")).toBe("page");
    expect(screen.getByRole<HTMLInputElement>("switch", { name: "Send questions automatically by default" }).checked).toBe(true);
    // Settings no longer carries a second copy of it.
    await user.click(nav().getByRole("button", { name: "Settings" }));
    expect(settingsNav().queryByRole("button", { name: "Responses" })).toBeNull();
  });
});

describe("live session", () => {
  it("keeps the conversation on screen while the audio device is recovering", async () => {
    returningUser("en");
    const snapshot = replies.assistant_snapshot as Record<string, unknown>;
    const exchange = {
      id: 1, number: 1, requestId: 1, sessionId: 5, questionId: "1", question: "What is a lifetime?", text: "How long a borrow lives.",
      running: false, error: null, askedAtMs: 0, heard: null, original: null, revision: 0, variation: null,
      revisionError: null, provider: "api", model: "m", firstTokenMs: 1, durationMs: 2, canRevise: true, rev: 1,
    };
    vi.mocked(invoke).mockImplementation((command) => Promise.resolve(
      command === "capture_status" ? {
        revision: 2, state: "recovering", cleanup: "clean", session: null,
        recovery: { attempt: 1, maxAttempts: 3, reason: "deviceLost" },
      }
        : command === "assistant_snapshot" ? {
          ...snapshot, capture: "recovering",
          conversation: { sessionId: 5, epoch: 1, rev: 1, ended: false, total: 1, changed: [exchange] },
        }
        : replies[command],
    ) as ReturnType<typeof invoke>);
    mount();
    expect(await screen.findByRole("region", { name: "Conversation" })).toBeTruthy();
    expect(await screen.findByText("How long a borrow lives.")).toBeTruthy();
    expect(screen.getByText("What is a lifetime?")).toBeTruthy();
  });
});

describe("damaged storage", () => {
  beforeEach(() => returningUser("en"));

  it("explains an unreadable file and repairs only what the user chooses", async () => {
    let damaged = true;
    const calls: unknown[][] = [];
    vi.mocked(invoke).mockImplementation((command, args) => {
      calls.push([command, args]);
      if (command === "storage_health") return Promise.resolve({ settings: { damaged, backup: true }, documents: { damaged: false, backup: false } }) as ReturnType<typeof invoke>;
      if (command === "storage_recover") { damaged = false; return Promise.resolve({ settings: { damaged, backup: true }, documents: { damaged: false, backup: false } }) as ReturnType<typeof invoke>; }
      if (command === "local_settings" && damaged) return Promise.reject("settings") as ReturnType<typeof invoke>;
      return Promise.resolve(replies[command]) as ReturnType<typeof invoke>;
    });
    const user = userEvent.setup();
    mount();
    const alert = await screen.findByRole("alert", { name: "A saved file can't be read" });
    expect(within(alert).getByText("Your settings")).toBeTruthy();
    // Starting fresh asks first and says what it does; nothing is called yet.
    await user.click(within(alert).getByRole("button", { name: "Start this one fresh" }));
    const confirmation = within(alert).getByRole("alertdialog");
    expect(calls.some(([command]) => command === "storage_recover")).toBe(false);
    expect(document.activeElement).toBe(within(confirmation).getByRole("button", { name: "Cancel" }));
    await user.keyboard("{Enter}");
    expect(calls.some(([command]) => command === "storage_recover")).toBe(false);
    await user.click(within(alert).getByRole("button", { name: "Restore the last good copy" }));
    expect(calls.find(([command]) => command === "storage_recover")?.[1]).toEqual({ store: "settings", action: "restore" });
    await waitFor(() => expect(screen.queryByRole("alert", { name: "A saved file can't be read" })).toBeNull());
  });
});
