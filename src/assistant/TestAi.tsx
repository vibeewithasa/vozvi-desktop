import { useState } from "react";
import { useLocale } from "../i18n";
import type { MessageKey } from "../i18n/translations";
import { usePrivacy } from "../privacy/privacy";
import { Switch } from "../ui";
import { AnswerPanel, Disclosure, PlanUsage, PromptPreview } from "./Answer";
import { ConnectionDetails } from "./ChatGptConnection";
import {
  cancelAnswer, localError, makeAnswer, providerReady, selectedChatGpt, type ChatGptView, type Settings, type Snapshot,
} from "./assistant";

const samples: MessageKey[] = ["testSampleDefinition", "testSampleExperience", "testSampleUnlisted", "testSampleFollowUp"];

export function TestAi({ snapshot, settings, chat, documents, disabled }: {
  snapshot: Snapshot | null;
  settings: Settings | null;
  chat: ChatGptView | null;
  documents: { category: string; enabled: boolean }[];
  disabled: boolean;
}) {
  const { t } = useLocale();
  const privacy = usePrivacy();
  const [text, setText] = useState("");
  const [pending, setPending] = useState(false);
  const [requested, setRequested] = useState<number | null>(null);
  const [error, setError] = useState<MessageKey | null>(null);
  const [includeContext, setIncludeContext] = useState(false);
  const isChatGpt = settings?.provider === "chatgpt";
  const idle = !disabled && snapshot?.capture === "idle";
  const answer = snapshot?.testAnswer ?? null;
  const awaiting = idle && requested !== null && answer !== null && answer.requestId < requested;
  const question = { id: "test", text, includeContext: !isChatGpt || includeContext };
  const ready = providerReady(settings, chat);
  const model = isChatGpt
    ? chat?.models.find((item) => item.slug === chat.model)?.displayName
    : settings?.model;
  const submit = async () => {
    setPending(true);
    setError(null);
    try { setRequested(await makeAnswer(question)); }
    catch (reason) { setError(localError(reason)); }
    finally { setPending(false); }
  };
  const stop = async (requestId: number) => {
    try { await cancelAnswer(requestId); }
    catch (reason) { setError(localError(reason)); }
  };
  return (
    <div className="test-ai">
      <section className="card">
        {settings && (
          <dl className="facts">
            <div><dt>{t("chatProvider")}</dt><dd>{isChatGpt ? "ChatGPT" : t("chatApiConnection")}</dd></div>
            <div><dt>{t("localProviderModel")}</dt><dd>{model || t("testNoModel")}</dd></div>
            {isChatGpt && !privacy.hidden && selectedChatGpt(chat)?.email &&
              <div><dt>{t("chatAccount")}</dt><dd>{selectedChatGpt(chat)?.email}</dd></div>}
          </dl>
        )}
        <p className="field-note">{t(idle ? "localTestHint" : "localTestIdle")}</p>
        {settings && !ready && <p className="notice">{t("localNoProvider")}</p>}
        {error && <p role="alert">{t(error)}</p>}
        <form onSubmit={(event) => { event.preventDefault(); void submit(); }}>
          <label className="stacked">{t("testSamples")}
            <select value="" disabled={!idle} onChange={(event) => event.target.value && setText(t(event.target.value as MessageKey))}>
              <option value="">{t("testSampleNone")}</option>
              {samples.map((key) => <option key={key} value={key}>{t(key)}</option>)}
            </select>
          </label>
          <p className="field-note">{t("testSamplesNote")}</p>
          <label className="stacked">{t("localTestQuestion")}
            <textarea rows={3} maxLength={2000} value={text} disabled={!idle}
              onChange={(event) => setText(event.target.value)} />
          </label>
          {isChatGpt && <Switch label={t("chatTestContext")} checked={includeContext} disabled={!idle} onChange={setIncludeContext} />}
          <Disclosure settings={settings} documents={documents} includeContext={!isChatGpt || includeContext} detailed />
          {isChatGpt && <PlanUsage chat={chat} quota={answer?.error === "quota"} />}
          <div className="row">
            <button type="submit" className="primary" disabled={!idle || !ready || !text.trim() || pending}>
              {t("localSendTest")}
            </button>
            {answer?.running && <button type="button" className="danger" onClick={() => void stop(answer.requestId)}>{t("localStopAnswer")}</button>}
          </div>
        </form>
      </section>
      {idle && (answer || pending || awaiting) && <AnswerPanel answer={pending || awaiting ? null : answer} waiting={pending || awaiting} />}
      {idle && isChatGpt && !pending && !awaiting && answer?.error && chat?.diagnostic &&
        <ConnectionDetails diagnostic={chat.diagnostic} />}
      {idle && !pending && !awaiting && answer && !answer.running && !answer.error
        && answer.firstTokenMs !== null && answer.durationMs !== null && (
          <p className="field-note">{t("chatTestTiming", { first: answer.firstTokenMs, total: answer.durationMs })}</p>
        )}
      <details className="card advanced">
        <summary>{t("testAdvanced")}</summary>
        <PromptPreview key={JSON.stringify([question, documents])} question={question} settings={settings} enabled={idle && settings !== null} />
      </details>
    </div>
  );
}
