import { useEffect, useRef } from "react";
import type { ChatGptView } from "../assistant/assistant";
import { providerReady } from "../assistant/assistant";
import { DocumentLibrary } from "../documents/DocumentLibrary";
import type { Library } from "../documents/useLibrary";
import { useLocale } from "../i18n";
import type { SettingsStore } from "../settings/useSettings";
import { Activity, Mark, Switch } from "../ui";
import { ConnectionsView } from "../views/ConnectionsView";
import { SaveBar } from "./SaveBar";
import { StorageRecovery } from "./StorageRecovery";
import { TitleBar } from "./TitleBar";
import type { OnboardingStep } from "./onboardingProgress";

/**
 * First run, after the language: connect an AI service, then optionally add a résumé. Both steps can be skipped and
 * neither makes a request. The data and settings are the same ones Settings and My profile edit afterwards.
 */
export function Onboarding({
  store, library, chat, onChat, onChatBusy, chatBusy, lastTest, choosingLanguage, onChooseLanguage, firstRun, step, onStepChange, onDone,
}: {
  store: SettingsStore; library: Library; chat: ChatGptView | null; onChat: (view: ChatGptView | null) => void;
  onChatBusy: (busy: boolean) => void; chatBusy: boolean; lastTest: Parameters<typeof ConnectionsView>[0]["lastTest"];
  choosingLanguage: boolean; onChooseLanguage: () => void; firstRun: boolean;
  step: OnboardingStep; onStepChange: (step: OnboardingStep) => void; onDone: () => void;
}) {
  const { t } = useLocale();
  const heading = useRef<HTMLHeadingElement>(null);
  const saved = store.saved;
  useEffect(() => {
    if (!choosingLanguage) heading.current?.focus();
  }, [step, choosingLanguage]);
  // A new installation starts on the ChatGPT sign-in, the usual way in; the API form is one click away.
  const preset = useRef(false);
  useEffect(() => {
    if (!firstRun || preset.current || !saved) return;
    preset.current = true;
    // The endpoint has a built-in default, so an API connection counts as configured only once a model is chosen.
    if (saved.provider !== "chatgpt" && !saved.model) void store.save({ ...saved, provider: "chatgpt" }, false, null);
  }, [firstRun, saved, store]);
  const ready = providerReady(saved, chat);
  return (
    <div className="app">
      <TitleBar />
      <main className="onboarding" aria-labelledby="setup-title">
        <div className="onboarding-scroll">
          <div className="onboarding-card">
            <div className="row onboarding-header">
              <Mark size={36} />
              <p className="field-note">{t("onbStep", { n: step, total: 3 })}</p>
              <button type="button" className="setup-text-action" onClick={onChooseLanguage}>{t("onbChangeLanguage")}</button>
            </div>
            <section className="onboarding-step" key={step}>
              <h1 id="setup-title" ref={heading} tabIndex={-1}>{t(step === 2 ? "onbConnectTitle" : "onbProfileTitle")}</h1>
              <StorageRecovery check={`${store.error}|${library.error}`} onRecovered={() => { store.load(); library.reload(); }} />
              {!saved ? (store.error ? (
                <div className="row">
                  <p role="alert">{t(store.error)}</p>
                  <button type="button" onClick={store.load}>{t("localRetry")}</button>
                </div>
              ) : <p role="status"><Activity />{t("loading")}</p>) : (
                <>
                  {step === 2 ? (
                    <>
                      <p className="lead">{t("onbIntro")}</p>
                      <p>{t("onbConnectBody")}</p>
                      <ConnectionsView store={store} chat={chat} onChat={onChat} onChatBusy={onChatBusy} chatBusy={chatBusy}
                        locked={false} lastTest={lastTest} />
                    </>
                  ) : (
                    <>
                      <p className="lead">{t("onbProfileBody")}</p>
                      {store.draft && (
                        <Switch label={t("localShareMyInfo")} checked={store.draft.shareProfile} disabled={store.busy}
                          onChange={(checked) => store.update("shareProfile", checked)} />
                      )}
                      <DocumentLibrary category="profile" library={library} shared={saved.shareProfile} />
                    </>
                  )}
                  <div className="row onboarding-actions">
                    {step === 2
                      ? <button type="button" className={ready ? "primary" : undefined} disabled={chatBusy || store.dirty} onClick={() => onStepChange(3)}>{t(ready ? "onbContinue" : "onbSkip")}</button>
                      : <button type="button" className="primary" disabled={store.dirty} onClick={onDone}>{t("onbFinish")}</button>}
                    {step === 3 && <button type="button" onClick={() => onStepChange(2)}>{t("onbBack")}</button>}
                  </div>
                </>
              )}
            </section>
          </div>
        </div>
        <SaveBar store={store} blocked={chatBusy} capturing={false} />
      </main>
    </div>
  );
}
