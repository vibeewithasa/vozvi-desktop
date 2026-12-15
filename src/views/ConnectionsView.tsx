import { useState } from "react";
import { ChatGptConnection } from "../assistant/ChatGptConnection";
import { cancelAnswer, localError, makeAnswer, providerReady, type Answer, type ChatGptView } from "../assistant/assistant";
import { useLocale } from "../i18n";
import type { SettingsStore } from "../settings/useSettings";
import type { MessageKey } from "../i18n/translations";
import { ConfirmButton } from "../ui";

/** One built-in sample question, no profile and no vacancy: proves the saved API connection answers. */
function ProviderTest({ disabled, answer }: { disabled: boolean; answer: Answer | null }) {
  const { t } = useLocale();
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<MessageKey | null>(null);
  const running = pending || Boolean(answer?.running);
  const run = async () => {
    setPending(true);
    setError(null);
    try { await makeAnswer({ id: "test", text: t("testSampleDefinition"), includeContext: false }); }
    catch (reason) { setError(localError(reason)); }
    finally { setPending(false); }
  };
  return (
    <>
      <div className="row">
        <button type="button" disabled={disabled || running} onClick={() => void run()}>{t(running ? "aiTesting" : "aiTest")}</button>
        {answer?.running && <button type="button" className="danger" onClick={() => void cancelAnswer(answer.requestId).catch(() => {})}>{t("localStopAnswer")}</button>}
      </div>
      <p className="field-note">{t("aiTestNote")}</p>
      {error && <p role="alert">{t(error)}</p>}
    </>
  );
}

export function ConnectionsView({ store, chat, onChat, onChatBusy, chatBusy, locked, lastTest }: {
  store: SettingsStore;
  chat: ChatGptView | null;
  onChat: (view: ChatGptView | null) => void;
  onChatBusy: (busy: boolean) => void;
  chatBusy: boolean;
  locked: boolean;
  lastTest: Answer | null;
}) {
  const { t } = useLocale();
  const settings = store.draft;
  if (!settings) return null;
  const provider = settings.provider ?? "api";
  const disabled = locked || store.busy || chatBusy;
  // Only a finished test of the saved connection says anything about it.
  const tested = !store.dirty && lastTest && !lastTest.running && lastTest.error !== "cancelled" ? lastTest : null;
  const state = !providerReady(settings, chat) ? t("connNotConfigured")
    : tested?.error ? t("connTestFailed", { reason: t(localError(tested.error)) })
    : tested?.durationMs != null ? t("connTestOk", { ms: tested.durationMs })
    : t("connUntested");

  return (
    <>
      <fieldset className="plain" disabled={disabled}>
        <legend>{t("chatProvider")}</legend>
        <div className="choices two">
          {(["chatgpt", "api"] as const).map((value) => (
            <label key={value} className="choice">
              <input type="radio" name="provider" value={value} checked={provider === value}
                aria-label={value === "chatgpt" ? "ChatGPT" : t("chatApiConnection")}
                onChange={() => store.update("provider", value)} />
              <span>{value === "chatgpt" ? "ChatGPT" : t("chatApiConnection")}</span>
              <small>{t(value === "chatgpt" ? "connChatHint" : "connApiHint")}</small>
            </label>
          ))}
        </div>
      </fieldset>
      {locked && <p className="notice">{t("localSettingsLocked")}</p>}
      <section className="card connection" aria-label={t("localConnection")}>
        <header className="card-head">
          <h2>{provider === "chatgpt" ? "ChatGPT" : t("chatApiConnection")}</h2>
          <p role="status" className="pill">{state}</p>
        </header>
        {provider === "chatgpt" ? (
          <ChatGptConnection disabled={locked || store.busy} view={chat} onView={onChat} onBusy={onChatBusy} />
        ) : (
          <fieldset className="plain" disabled={disabled}>
            <legend className="visually-hidden">{t("chatApiConnection")}</legend>
            <label className="stacked">{t("localEndpoint")}
              <input type="url" value={settings.endpoint} maxLength={1024}
                onChange={(event) => store.update("endpoint", event.target.value)} />
            </label>
            <div className="field-grid">
              <label className="stacked">{t("localProviderModel")}
                <input value={settings.model} maxLength={128} onChange={(event) => store.update("model", event.target.value)} />
              </label>
              <label className="stacked">{t("localCredential")}
                <input type="password" autoComplete="off" spellCheck={false} value={store.credential} maxLength={4096}
                  onChange={(event) => store.setCredential(event.target.value)} />
              </label>
            </div>
            <div className="row">
              <span className="field-note">{t(store.credentialConfigured ? "localKeySaved" : "localKeyEmpty")}</span>
              {store.credentialConfigured && (
                <ConfirmButton label={t("localForgetKey")} disabled={store.dirty}
                  onConfirm={() => void store.save(settings, true)} />
              )}
            </div>
          </fieldset>
        )}
        {provider === "api" && <ProviderTest disabled={store.dirty || locked || !providerReady(settings, chat)} answer={lastTest} />}
      </section>
    </>
  );
}
