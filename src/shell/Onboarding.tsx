import { useEffect, useRef, useState } from "react";
import type { ChatGptView } from "../assistant/assistant";
import { providerReady } from "../assistant/assistant";
import { DocumentLibrary } from "../documents/DocumentLibrary";
import type { Library } from "../documents/useLibrary";
import { useLocale } from "../i18n";
import type { SettingsStore } from "../settings/useSettings";
import { Mark, Switch } from "../ui";
import { ConnectionsView } from "../views/ConnectionsView";
import { SaveBar } from "./SaveBar";
import { TitleBar } from "./TitleBar";

/**
 * First run, after the language: connect an AI service, then optionally add a résumé. Both steps can be skipped and
 * neither makes a request. The data and settings are the same ones Settings and My profile edit afterwards.
 */
export function Onboarding({ store, library, chat, onChat, onChatBusy, chatBusy, lastTest, onDone }: {
  store: SettingsStore; library: Library; chat: ChatGptView | null; onChat: (view: ChatGptView | null) => void;
  onChatBusy: (busy: boolean) => void; chatBusy: boolean; lastTest: Parameters<typeof ConnectionsView>[0]["lastTest"]; onDone: () => void;
}) {
  const { t } = useLocale();
  const [step, setStep] = useState(1);
  const saved = store.saved;
  // A new installation starts on the ChatGPT sign-in, the usual way in; the API form is one click away.
  const preset = useRef(false);
  useEffect(() => {
    if (preset.current || !saved) return;
    preset.current = true;
    // The endpoint has a built-in default, so an API connection counts as configured only once a model is chosen.
    if (saved.provider !== "chatgpt" && !saved.model) void store.save({ ...saved, provider: "chatgpt" }, false, null);
  }, [saved, store]);
  const ready = providerReady(saved, chat);
  return (
    <div className="app">
      <TitleBar />
      <main className="onboarding">
        <div className="onboarding-scroll">
        <div className="onboarding-card">
          <Mark size={36} />
          <p className="field-note">{t("onbStep", { n: step, total: 2 })}</p>
          {step === 1 ? (
            <>
              <h1>{t("onbConnectTitle")}</h1>
              <p className="lead">{t("onbIntro")}</p>
              <p>{t("onbConnectBody")}</p>
              <ConnectionsView store={store} chat={chat} onChat={onChat} onChatBusy={onChatBusy} chatBusy={chatBusy}
                locked={false} lastTest={lastTest} />
            </>
          ) : (
            <>
              <h1>{t("onbProfileTitle")}</h1>
              <p className="lead">{t("onbProfileBody")}</p>
              {store.draft && (
                <Switch label={t("localShareMyInfo")} checked={store.draft.shareProfile} disabled={store.busy}
                  onChange={(checked) => store.update("shareProfile", checked)} />
              )}
              <DocumentLibrary category="profile" library={library} shared={Boolean(saved?.shareProfile)} />
            </>
          )}
          <div className="row onboarding-actions">
            {step === 1
              ? <button type="button" className={ready ? "primary" : undefined} disabled={chatBusy || store.dirty} onClick={() => setStep(2)}>{t(ready ? "onbContinue" : "onbSkip")}</button>
              : <button type="button" className="primary" disabled={store.dirty} onClick={onDone}>{t("onbFinish")}</button>}
            {step === 2 && <button type="button" onClick={() => setStep(1)}>{t("onbBack")}</button>}
          </div>
        </div>
        </div>
        <SaveBar store={store} blocked={chatBusy} capturing={false} />
      </main>
    </div>
  );
}
