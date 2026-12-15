import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { FloatingAssistant } from "./assistant/FloatingAssistant";
import { useLocale } from "./i18n";
import { DEFAULT_LOCALE, LOCALE_NAMES, MESSAGES, SUPPORTED_LOCALES, type Locale } from "./i18n/translations";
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

function LanguageWelcome({ locale, onConfirm, onCancel }: {
  locale: Locale | null;
  onConfirm: (locale: Locale) => void;
  onCancel: () => void;
}) {
  const [selected, setSelected] = useState(locale);
  const preview = MESSAGES[selected ?? DEFAULT_LOCALE];
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => { heading.current?.focus(); }, []);

  return (
    <div className="app">
      <TitleBar />
      <main className="welcome" lang={selected ?? DEFAULT_LOCALE} aria-labelledby="welcome-title">
        <div className="welcome-card">
          <div className="welcome-mark"><Mark size={28} /></div>
          <div className="welcome-intro">
            <p className="field-note">{preview.onbStep.replace("{n}", "1").replace("{total}", "3")}</p>
            <h1 ref={heading} id="welcome-title" tabIndex={-1}>{preview.chooseLanguage}</h1>
            <p className="welcome-copy" lang={selected === null ? "es" : undefined}>
              {selected === null ? MESSAGES.es.chooseLanguage : preview.welcomeLanguageHint}
            </p>
          </div>
          <fieldset className="welcome-choices" aria-labelledby="welcome-title">
            {SUPPORTED_LOCALES.map((code) => (
              <label className="welcome-choice" key={code} lang={code}>
                <span>{LOCALE_NAMES[code]}</span>
                <input type="radio" name="welcome-language" value={code} checked={selected === code}
                  onChange={() => setSelected(code)} />
              </label>
            ))}
          </fieldset>
          <div className="row welcome-actions">
            {locale !== null && <button type="button" className="setup-text-action" onClick={onCancel}>{preview.onbBack}</button>}
            <button type="button" className="primary" disabled={selected === null}
              onClick={() => { if (selected !== null) onConfirm(selected); }}>
              {selected === null ? <>{MESSAGES.en.onbContinue} / <span lang="es">{MESSAGES.es.onbContinue}</span></> : preview.onbContinue}
            </button>
          </div>
        </div>
      </main>
    </div>
  );
}

export default function App() {
  const { locale, setLocale } = useLocale();
  const [firstRun] = useState(locale === null);
  const [choosingLanguage, setChoosingLanguage] = useState(firstRun);

  if (new URLSearchParams(window.location.search).has("assistant")) {
    return <PrivacyProvider><FloatingAssistant /></PrivacyProvider>;
  }

  return (
    <>
      {choosingLanguage && <LanguageWelcome locale={locale}
        onConfirm={(language) => { setLocale(language); setChoosingLanguage(false); }}
        onCancel={() => setChoosingLanguage(false)} />}
      {locale !== null && <div hidden={choosingLanguage}>
        <PrivacyProvider>
          <Shell about={<StatusLine />} firstRun={firstRun} choosingLanguage={choosingLanguage}
            onChooseLanguage={() => setChoosingLanguage(true)} />
        </PrivacyProvider>
      </div>}
    </>
  );
}
