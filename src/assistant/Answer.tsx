import { useState, type ReactNode } from "react";
import { useLocale } from "../i18n";
import type { MessageKey } from "../i18n/translations";
import { usePrivacy } from "../privacy/privacy";
import { Icon } from "../ui";
import { ManageUsage } from "./ChatGptConnection";
import { Markdown } from "./Markdown";
import {
  localError, readPromptPreview, selectedChatGpt, type Answer, type ChatGptView,
  type CategoryReport, type PromptPreviewData, type Question, type Settings,
} from "./assistant";

const SIZES = ["regular", "large", "larger"] as const;
const SIZE_LABELS: Record<(typeof SIZES)[number], MessageKey> = {
  regular: "localRegularText", large: "localLargeText", larger: "localLargerText",
};
const SIZE_KEY = "vozvi.textSize";

/** The answer, its state and its reading controls. */
export function AnswerPanel({ answer, waiting = false, actions }: {
  answer: Answer | null; waiting?: boolean; actions?: ReactNode;
}) {
  const { t } = useLocale();
  const privacy = usePrivacy();
  const [hide, setHide] = useState(false);
  const [size, setSize] = useState(() => window.localStorage.getItem(SIZE_KEY) ?? "regular");
  const concealed = hide || privacy.hidden;
  const running = waiting || Boolean(answer?.running);
  return (
    <section className={`card answer-card text-${size}`} aria-label={t("localAnswer")}>
      <header className="card-head">
        <h2>{t("localAnswer")}</h2>
        <label className="inline">{t("localTextSize")}
          <select value={size} onChange={(event) => {
            setSize(event.target.value);
            window.localStorage.setItem(SIZE_KEY, event.target.value);
          }}>
            {SIZES.map((value) => <option key={value} value={value}>{t(SIZE_LABELS[value])}</option>)}
          </select>
        </label>
        <button type="button" aria-pressed={hide} disabled={privacy.hidden} onClick={() => setHide(!hide)}>
          <Icon name={concealed ? "eyeOff" : "eye"} />{t(hide ? "localShowAnswer" : "localHideAnswer")}
        </button>
      </header>
      <p role="status" className={running ? "state running" : "state"}>
        {t(running ? "localGenerating" : answer?.text && !answer.error ? "localAnswerReady" : answer?.error === "cancelled" ? "localResponseStopped" : answer?.error ? "localResponseEnded" : "localNoAnswer")}
      </p>
      {answer?.error && <p role="alert">{t(localError(answer.error))}</p>}
      {concealed ? <p className="empty">{t("privacyHidden")}</p> : (
        <>
          {answer && <p className="answer-question">{answer.question}</p>}
          {answer?.text && <Markdown text={answer.text} />}
        </>
      )}
      {actions}
    </section>
  );
}

/** What a question carries to the AI service. The address and size limits are for diagnostics only (`detailed`). */
export function Disclosure({ settings, documents, memory = false, includeContext = true, detailed = false }: {
  settings: Settings | null; documents: { category: string; enabled: boolean }[]; memory?: boolean; includeContext?: boolean; detailed?: boolean;
}) {
  const { t } = useLocale();
  if (!settings || (settings.provider !== "chatgpt" && !settings.endpoint)) return <p className="field-note">{t("localNoProvider")}</p>;
  const has = (category: string, typed: Record<string, string>) =>
    Object.values(typed).some((text) => text.trim()) || documents.some((entry) => entry.category === category && entry.enabled);
  const labels: MessageKey[] = ["localQuestion"];
  if (includeContext && settings.shareProfile && has("profile", settings.profile)) labels.push("localMyInformation");
  if (includeContext && settings.shareJob && has("job", settings.job)) labels.push("localJobContext");
  if (includeContext && settings.custom.enabled && settings.custom.text.trim()) labels.push("localInstructions");
  if (memory) labels.push("localRecentConversation");
  return (
    <p className="field-note break-text">
      {detailed
        ? t("localPayloadDisclosure", {
          endpoint: settings.provider === "chatgpt" ? "ChatGPT (api.openai.com)" : settings.endpoint,
          categories: labels.map((label) => t(label)).join(", "),
        })
        : t("localPayloadSummary", {
          service: settings.provider === "chatgpt" ? "ChatGPT" : t("chatApiConnection"),
          categories: labels.map((label) => t(label)).join(", "),
        })}
    </p>
  );
}

const SHOWN_SECTIONS = 6;

function ContextCategory({ title, report }: { title: string; report: CategoryReport }) {
  const { t } = useLocale();
  return (
    <section>
      <h4>{title}</h4>
      {!report.shared ? <p className="field-note">{t("ctxNotShared")}</p> : (
        <ul className="context-list">
          <li>{t("ctxAvailable", { enabled: report.documents.filter((entry) => entry.enabled).length, count: report.documents.length })}</li>
          <li>{t("ctxTyped", { used: report.typedBytes, limit: report.typedLimit })}</li>
          {report.typedShortened.length > 0 && <li>{t("ctxShortened", { fields: report.typedShortened.join(", ") })}</li>}
          <li>{t("ctxDocuments", { used: report.documentBytes, limit: report.documentLimit })}</li>
          {report.documents.map((entry, index) => (
            <li key={index}>
              {entry.enabled
                ? t("ctxFragments", { name: entry.name, used: entry.usedFragments, total: entry.totalFragments })
                : t("ctxDisabled", { name: entry.name })}
              {entry.sections.length > 0 && <span className="field-note"> {t("ctxSections", {
                sections: `${entry.sections.slice(0, SHOWN_SECTIONS).join("; ")}${entry.sections.length > SHOWN_SECTIONS ? "; …" : ""}`,
              })}</span>}
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

export function PromptPreview({ question, enabled, settings }: { question: Question; enabled: boolean; settings: Settings | null }) {
  const { t } = useLocale();
  const privacy = usePrivacy();
  const [preview, setPreview] = useState<{ data: PromptPreviewData; settings: Settings | null } | null>(null);
  const data = settings && preview?.settings === settings && !privacy.hidden ? preview.data : null;
  const [error, setError] = useState<MessageKey | null>(null);
  const [busy, setBusy] = useState(false);
  const toggle = async () => {
    setError(null);
    if (data) { setPreview(null); return; }
    setBusy(true);
    try { setPreview({ data: await readPromptPreview(question), settings }); }
    catch (reason) { setError(localError(reason)); }
    finally { setBusy(false); }
  };
  return (
    <div className="prompt-preview">
      <button type="button" aria-expanded={data !== null} disabled={(!enabled && !data) || busy || privacy.hidden}
        onClick={() => void toggle()}>{t(data ? "localHidePrompt" : "localPreviewPrompt")}</button>
      {error && <p role="alert">{t(error)}</p>}
      {data && (
        <div>
          <p className="field-note">{t("localPreviewNote")}</p>
          <h3>{t("ctxTitle")}</h3>
          <div className="context-report">
            <ContextCategory title={t("localMyInformation")} report={data.context.profile} />
            <ContextCategory title={t("localJobContext")} report={data.context.job} />
          </div>
          <p className="field-note">{t("ctxNotProof")}</p>
          {data.messages.map((message) => (
            <section key={message.role} aria-label={t(message.role === "system" ? "localSystemMessage" : "localUserMessage")}>
              <h3>{t(message.role === "system" ? "localSystemMessage" : "localUserMessage")}</h3>
              <pre tabIndex={0}>{message.role === "user" ? JSON.stringify(JSON.parse(message.content), null, 2) : message.content}</pre>
            </section>
          ))}
        </div>
      )}
    </div>
  );
}

export function PlanUsage({ chat, quota }: { chat: ChatGptView | null; quota: boolean }) {
  const { t } = useLocale();
  const privacy = usePrivacy();
  const account = selectedChatGpt(chat);
  if (account?.status !== "authorized") return null;
  const model = chat?.models.find((item) => item.slug === chat.model);
  return (
    <div className="row plan-usage">
      <span>{t("chatUsingPlan")}</span>
      {model && <span>{model.displayName}{!privacy.hidden && account.email && ` · ${account.email}`}</span>}
      <ManageUsage primary={quota} />
    </div>
  );
}
