// "Privacy mode" hides professional content inside Vozvi's own windows. It does not hide the
// windows from screen capture, and it never pauses audio.
import { createContext, useCallback, useContext, useEffect, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Window, getCurrentWindow } from "@tauri-apps/api/window";

const STORAGE_KEY = "vozvi.privacy";
const PrivacyContext = createContext({ hidden: false, toggle: () => {} });

export function PrivacyProvider({ children }: { children: ReactNode }) {
  const [hidden, setHidden] = useState(() => window.localStorage.getItem(STORAGE_KEY) === "1");
  useEffect(() => {
    // The floating window shares storage, so the choice applies to both.
    const sync = (event: StorageEvent) => {
      if (event.key === STORAGE_KEY) setHidden(event.newValue === "1");
    };
    window.addEventListener("storage", sync);
    return () => window.removeEventListener("storage", sync);
  }, []);
  const toggle = useCallback(() => setHidden((current) => {
    window.localStorage.setItem(STORAGE_KEY, current ? "0" : "1");
    return !current;
  }), []);
  return <PrivacyContext.Provider value={{ hidden, toggle }}>{children}</PrivacyContext.Provider>;
}

export const usePrivacy = () => useContext(PrivacyContext);

// Native window controls. Failures leave the window as it is.
const quietly = (action: () => Promise<unknown>) => void action().catch(() => {});

export const minimizeWindow = () => quietly(async () => getCurrentWindow().minimize());
export const toggleMaximizeWindow = () => quietly(async () => getCurrentWindow().toggleMaximize());
export const closeCurrentWindow = () => quietly(async () => getCurrentWindow().close());
export const hideCurrentWindow = () => quietly(async () => getCurrentWindow().hide());
export const setWindowTitle = (title: string) => quietly(async () => getCurrentWindow().setTitle(title));
export const hideFloating = () => quietly(async () => (await Window.getByLabel("assistant"))?.hide());
export const toggleFloating = (alwaysOnTop: boolean) => quietly(async () => {
  const floating = await Window.getByLabel("assistant");
  if (floating && await floating.isVisible()) await floating.hide();
  else await invoke("open_assistant", { alwaysOnTop });
});
