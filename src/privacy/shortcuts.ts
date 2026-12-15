// In-app shortcuts: they act only while a Vozvi window has focus, so they cannot collide with
// other applications' global keys.
import { useEffect, useRef } from "react";

export const ACTIONS = ["privacy", "answer", "pause", "floating", "minimize", "legible"] as const;
export type ShortcutAction = (typeof ACTIONS)[number];
export type Shortcuts = Record<ShortcutAction, string>;

export const DEFAULT_SHORTCUTS: Shortcuts = {
  privacy: "Ctrl+Shift+H",
  answer: "Ctrl+Shift+A",
  pause: "Ctrl+Shift+P",
  floating: "Ctrl+Shift+F",
  minimize: "Ctrl+Shift+M",
  legible: "Ctrl+Shift+L",
};
const STORAGE_KEY = "vozvi.shortcuts";
const RESERVED = new Set([
  "Ctrl+A", "Ctrl+C", "Ctrl+F", "Ctrl+R", "Ctrl+V", "Ctrl+W", "Ctrl+X", "Ctrl+Y", "Ctrl+Z",
  "Ctrl+Shift+C", "Ctrl+Shift+I", "Ctrl+Shift+J", "Ctrl+Shift+R", "Ctrl+Shift+V", "Ctrl+Shift+Z",
  "Alt+F4",
]);

type Keys = Pick<KeyboardEvent, "ctrlKey" | "altKey" | "shiftKey" | "metaKey" | "code">;

/** `Ctrl+Shift+H` form. Ctrl or Alt is required, never both: that is AltGr on many keyboards. */
export function comboOf(event: Keys): string | null {
  const key = event.code.match(/^(?:Key([A-Z])|Digit(\d)|(F(?:[1-9]|1[0-2])))$/);
  if (!key || event.metaKey || event.ctrlKey === event.altKey) return null;
  return `${event.ctrlKey ? "Ctrl" : "Alt"}+${event.shiftKey ? "Shift+" : ""}${key[1] ?? key[2] ?? key[3]}`;
}

export function shortcutProblem(combo: string | null, action: ShortcutAction, current: Shortcuts) {
  if (!combo) return "shortcutInvalid" as const;
  if (RESERVED.has(combo)) return "shortcutReserved" as const;
  return ACTIONS.some((other) => other !== action && current[other] === combo) ? "shortcutDuplicate" as const : null;
}

export function loadShortcuts(): Shortcuts {
  try {
    const saved = JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? "{}") as Partial<Shortcuts>;
    return Object.fromEntries(ACTIONS.map((action) => [
      action, typeof saved[action] === "string" ? saved[action] : DEFAULT_SHORTCUTS[action],
    ])) as Shortcuts;
  } catch {
    return DEFAULT_SHORTCUTS;
  }
}

export const saveShortcuts = (shortcuts: Shortcuts) => window.localStorage.setItem(STORAGE_KEY, JSON.stringify(shortcuts));

export function useShortcuts(handlers: Partial<Record<ShortcutAction, () => void>>) {
  const latest = useRef(handlers);
  useEffect(() => { latest.current = handlers; });
  useEffect(() => {
    const listen = (event: KeyboardEvent) => {
      const combo = comboOf(event);
      if (!combo || event.repeat) return;
      const shortcuts = loadShortcuts();
      const action = ACTIONS.find((name) => shortcuts[name] === combo);
      const handler = action && latest.current[action];
      if (handler) {
        event.preventDefault();
        handler();
      }
    };
    window.addEventListener("keydown", listen);
    return () => window.removeEventListener("keydown", listen);
  }, []);
}
