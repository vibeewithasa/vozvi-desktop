import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useState, type ReactNode } from "react";
import { useLocale } from "../i18n";
import { closeCurrentWindow, minimizeWindow, toggleMaximizeWindow } from "../privacy/privacy";
import { Icon, Wordmark } from "../ui";

/** Minimize, maximize or restore, close. The system keeps drag, edge resize and Snap on the frame. */
function WindowControls() {
  const { t } = useLocale();
  const [maximized, setMaximized] = useState(false);
  useEffect(() => {
    let alive = true;
    let stop: (() => void) | undefined;
    try {
      const current = getCurrentWindow();
      const sync = () => void current.isMaximized().then((value) => alive && setMaximized(value), () => {});
      sync();
      void current.onResized(sync).then((off) => (alive ? (stop = off) : off()), () => {});
    } catch { /* outside the application (tests): the buttons simply do nothing */ }
    return () => { alive = false; stop?.(); };
  }, []);
  return (
    <div className="window-controls">
      <button type="button" aria-label={t("minimize")} title={t("minimize")} onClick={minimizeWindow}><Icon name="minimize" /></button>
      <button type="button" aria-label={t(maximized ? "restoreWindow" : "maximize")} title={t(maximized ? "restoreWindow" : "maximize")}
        onClick={toggleMaximizeWindow}><Icon name={maximized ? "restore" : "maximize"} /></button>
      <button type="button" className="close" aria-label={t("closeWindow")} title={t("closeWindow")} onClick={closeCurrentWindow}><Icon name="close" /></button>
    </div>
  );
}

/**
 * The window's own title bar. Everything that is not a control is a drag region (`pointer-events` on
 * the children is off, so the region itself receives the press); double click maximizes.
 */
export function TitleBar({ children }: { children?: ReactNode }) {
  return (
    <header className="titlebar" data-tauri-drag-region>
      <span className="titlebar-brand" data-tauri-drag-region><Wordmark /></span>
      <span className="titlebar-fill" data-tauri-drag-region />
      {children}
      <WindowControls />
    </header>
  );
}
