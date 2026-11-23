import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn((command: string) =>
    Promise.resolve(
      command === "list_output_devices"
        ? { devices: [], defaultId: null, communicationsId: null }
        : { name: "Vozvi", version: "0.1.0" },
    ),
  ),
}));

import { invoke } from "@tauri-apps/api/core";
import App from "./App";
import { LocaleProvider } from "./i18n";
import { LOCALE_STORAGE_KEY } from "./i18n/storage";
import { MESSAGES, SUPPORTED_LOCALES, type MessageKey } from "./i18n/translations";

function mount() {
  return render(
    <LocaleProvider>
      <App />
    </LocaleProvider>,
  );
}

beforeEach(() => {
  window.localStorage.clear();
  document.documentElement.lang = "";
});
afterEach(cleanup);

describe("first launch", () => {
  it("asks for a language and does not show the starter screen", () => {
    mount();
    expect(screen.getByRole("button", { name: "English" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Español" })).toBeTruthy();
    expect(screen.queryByRole("status")).toBeNull();
    expect(window.localStorage.getItem(LOCALE_STORAGE_KEY)).toBeNull();
  });

  it("selects English and persists it", async () => {
    mount();
    await userEvent.click(screen.getByRole("button", { name: "English" }));
    expect((await screen.findByText(/Application ready|Aplicación lista/)).textContent).toBe("Application ready: Vozvi v0.1.0");
    expect(document.documentElement.lang).toBe("en");
    expect(window.localStorage.getItem(LOCALE_STORAGE_KEY)).toBe("en");
  });

  it("selects Spanish and persists it", async () => {
    mount();
    await userEvent.click(screen.getByRole("button", { name: "Español" }));
    expect((await screen.findByText(/Application ready|Aplicación lista/)).textContent).toBe("Aplicación lista: Vozvi v0.1.0");
    expect(document.documentElement.lang).toBe("es");
    expect(window.localStorage.getItem(LOCALE_STORAGE_KEY)).toBe("es");
  });
});

describe("persistence", () => {
  it("skips the selection screen after a remount", async () => {
    window.localStorage.setItem(LOCALE_STORAGE_KEY, "es");
    mount();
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
    window.localStorage.setItem(LOCALE_STORAGE_KEY, "en");
    const user = userEvent.setup();
    mount();
    await screen.findByText("Application ready: Vozvi v0.1.0");

    const group = screen.getByRole("group", { name: "Interface language" });
    const english = within(group).getByRole("button", { name: "English" });
    const spanish = within(group).getByRole("button", { name: "Español" });
    expect(english.getAttribute("aria-pressed")).toBe("true");
    expect(spanish.getAttribute("aria-pressed")).toBe("false");

    // Tab order: the audio-output section comes first, then the language group.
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
    window.localStorage.setItem(LOCALE_STORAGE_KEY, "es");
    vi.mocked(invoke).mockRejectedValueOnce(new Error("boom"));
    mount();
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