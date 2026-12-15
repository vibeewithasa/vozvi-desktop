import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { invoke } from "@tauri-apps/api/core";
import { LocaleProvider } from "../i18n";
import { LOCALE_STORAGE_KEY } from "../i18n/storage";
import { PresentingCard } from "./PresentingCard";

const screens = [
  { index: 0, name: "A", width: 1920, height: 1080, current: true },
  { index: 1, name: "B", width: 1280, height: 1024, current: false },
];

beforeEach(() => {
  window.localStorage.setItem(LOCALE_STORAGE_KEY, "en");
  vi.mocked(invoke).mockReset().mockImplementation((command) =>
    Promise.resolve(command === "floating_monitors" ? screens : undefined) as ReturnType<typeof invoke>);
});
afterEach(cleanup);

const card = () => render(<LocaleProvider><PresentingCard /></LocaleProvider>);

describe("presenting and sharing", () => {
  it("explains the four ways of sharing and promises no invisibility", async () => {
    card();
    for (const name of ["A browser tab", "A window or application", "One screen", "The entire desktop"]) {
      expect(await screen.findByText(name)).toBeTruthy();
    }
    expect(screen.getByText(/does not hide its windows from screen sharing/)).toBeTruthy();
    expect(screen.getByText(/does not pause listening/)).toBeTruthy();
  });

  it("sends the floating window to another screen, offering the one it is not on", async () => {
    const user = userEvent.setup();
    card();
    expect((await screen.findByRole<HTMLSelectElement>("combobox", { name: "Floating window screen" })).value).toBe("1");
    await user.click(screen.getByRole("button", { name: "Move the floating window here" }));
    expect(vi.mocked(invoke)).toHaveBeenCalledWith("floating_move", { monitor: 1 });
  });

  it("offers no screen choice when there is only one screen", async () => {
    vi.mocked(invoke).mockImplementation((command) =>
      Promise.resolve(command === "floating_monitors" ? screens.slice(0, 1) : undefined) as ReturnType<typeof invoke>);
    card();
    await screen.findByText("One screen");
    expect(screen.queryByRole("combobox")).toBeNull();
  });
});
