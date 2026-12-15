// The colour theme: follow Windows, or force light or dark. Shared by both windows through the
// browser storage they have in common; the resolved value is written to <html data-theme>.
import { useSyncExternalStore } from "react";

export const THEMES = ["system", "light", "dark"] as const;
export type ThemePref = (typeof THEMES)[number];
const KEY = "vozvi.theme";

const read = (): ThemePref => THEMES.find((theme) => theme === window.localStorage.getItem(KEY)) ?? "system";
const systemIsDark = () => window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? true;

let pref: ThemePref = read();
const listeners = new Set<() => void>();

function apply(animate: boolean) {
  const root = document.documentElement;
  const next = pref === "system" ? (systemIsDark() ? "dark" : "light") : pref;
  if (root.dataset.theme === next) return;
  if (animate) {
    // A short cross-fade of the surfaces (see base.css); never on the first paint.
    root.classList.add("theme-fading");
    window.setTimeout(() => root.classList.remove("theme-fading"), 320);
  }
  root.dataset.theme = next;
  listeners.forEach((listener) => listener());
}

/** Applies the saved theme before React renders and keeps it in step with Windows and the other window. */
export function startTheme() {
  pref = read();
  apply(false);
  window.addEventListener("storage", (event) => {
    if (event.key !== KEY) return;
    pref = read();
    apply(true);
    listeners.forEach((listener) => listener());
  });
  window.matchMedia?.("(prefers-color-scheme: dark)").addEventListener?.("change", () => pref === "system" && apply(true));
}

export function chooseTheme(next: ThemePref) {
  window.localStorage.setItem(KEY, next);
  pref = next;
  apply(true);
  listeners.forEach((listener) => listener());
}

const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
};
const resolved = () => (document.documentElement.dataset.theme === "light" ? "light" : "dark");

export function useTheme() {
  return { pref: useSyncExternalStore(subscribe, () => pref), resolved: useSyncExternalStore(subscribe, resolved), choose: chooseTheme };
}
