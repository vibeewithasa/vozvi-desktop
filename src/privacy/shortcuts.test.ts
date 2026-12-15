import { describe, expect, it } from "vitest";
import { DEFAULT_SHORTCUTS, comboOf, shortcutProblem } from "./shortcuts";

const keys = (code: string, mods: Partial<Record<"ctrlKey" | "altKey" | "shiftKey" | "metaKey", boolean>> = {}) =>
  ({ code, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...mods });

describe("shortcuts", () => {
  it("requires exactly one of Ctrl and Alt and rejects reserved or duplicate keys", () => {
    expect(comboOf(keys("KeyH", { ctrlKey: true, shiftKey: true }))).toBe("Ctrl+Shift+H");
    expect(comboOf(keys("F8", { altKey: true }))).toBe("Alt+F8");
    expect(comboOf(keys("KeyE", { ctrlKey: true, altKey: true }))).toBeNull();
    expect(comboOf(keys("KeyH"))).toBeNull();
    expect(comboOf(keys("Space", { ctrlKey: true }))).toBeNull();
    expect(shortcutProblem(null, "answer", DEFAULT_SHORTCUTS)).toBe("shortcutInvalid");
    expect(shortcutProblem("Ctrl+C", "answer", DEFAULT_SHORTCUTS)).toBe("shortcutReserved");
    expect(shortcutProblem(DEFAULT_SHORTCUTS.pause, "answer", DEFAULT_SHORTCUTS)).toBe("shortcutDuplicate");
    expect(shortcutProblem(DEFAULT_SHORTCUTS.answer, "answer", DEFAULT_SHORTCUTS)).toBeNull();
  });
});
