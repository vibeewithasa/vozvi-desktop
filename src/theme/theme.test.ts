import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { chooseTheme, startTheme } from "./theme";

beforeEach(() => {
  window.localStorage.clear();
  delete document.documentElement.dataset.theme;
  window.matchMedia = ((query: string) => ({ matches: query.includes("dark"), addEventListener: () => {}, removeEventListener: () => {} })) as unknown as typeof window.matchMedia;
});
afterEach(() => window.localStorage.clear());

describe("theme", () => {
  it("follows the system until a choice is made, then keeps the choice", () => {
    startTheme();
    expect(document.documentElement.dataset.theme).toBe("dark");
    chooseTheme("light");
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(window.localStorage.getItem("vozvi.theme")).toBe("light");
    chooseTheme("system");
    expect(document.documentElement.dataset.theme).toBe("dark");
  });

  it("ignores an unknown stored value", () => {
    window.localStorage.setItem("vozvi.theme", "sepia");
    startTheme();
    expect(document.documentElement.dataset.theme).toBe("dark");
  });
});
