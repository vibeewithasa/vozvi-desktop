import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { FloatingAssistant } from "./assistant/FloatingAssistant";
import { LanguagePicker, useLocale } from "./i18n";
import { MESSAGES } from "./i18n/translations";
import { PrivacyProvider } from "./privacy/privacy";
import { Shell } from "./shell/Shell";
import { TitleBar } from "./shell/TitleBar";
import { Mark } from "./ui";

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
  // Whoever has not chosen a language yet is new: they get the first-run setup after choosing it.
  const [firstRun] = useState(locale === null);

  if (new URLSearchParams(window.location.search).has("assistant")) {
    return <PrivacyProvider><FloatingAssistant /></PrivacyProvider>;
  }

  // First launch: ask for a language before showing the main window.
  if (locale === null) {
    return (
      <div className="app">
        <TitleBar />
        <main className="welcome">
          <Mark size={44} />
          <h1>Vozvi</h1>
          <h2>
            <span lang="en">{MESSAGES.en.chooseLanguage}</span> /{" "}
            <span lang="es">{MESSAGES.es.chooseLanguage}</span>
          </h2>
          <LanguagePicker />
        </main>
      </div>
    );
  }

  return (
    <PrivacyProvider>
      <Shell about={<StatusLine />} firstRun={firstRun} />
    </PrivacyProvider>
  );
}