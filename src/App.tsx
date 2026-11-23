import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { OutputDevicePicker } from "./audio/OutputDevicePicker";
import { LanguagePicker, useLocale } from "./i18n";
import { MESSAGES } from "./i18n/translations";

type AppInfo = { name: string; version: string };
type Status =
  | { state: "loading" }
  | { state: "ready"; info: AppInfo }
  | { state: "error" };

function StatusLine() {
  const { t } = useLocale();
  const [status, setStatus] = useState<Status>({ state: "loading" });

  useEffect(() => {
    invoke<AppInfo>("app_info")
      .then((info) => setStatus({ state: "ready", info }))
      .catch(() => setStatus({ state: "error" }));
  }, []);

  if (status.state === "loading") return <p role="status">{t("loading")}</p>;
  if (status.state === "error") return <p role="alert">{t("statusError")}</p>;
  return <p role="status">{t("statusReady", status.info)}</p>;
}

export default function App() {
  const { locale } = useLocale();

  // First launch: ask for a language before showing the starter screen.
  if (locale === null) {
    return (
      <main>
        <h1>Vozvi</h1>
        <h2>
          <span lang="en">{MESSAGES.en.chooseLanguage}</span> /{" "}
          <span lang="es">{MESSAGES.es.chooseLanguage}</span>
        </h2>
        <LanguagePicker />
      </main>
    );
  }

  return (
    <main>
      <header className="app-header">
        <h1>Vozvi</h1>
        <LanguagePicker />
      </header>
      <StatusLine />
      <OutputDevicePicker />
    </main>
  );
}