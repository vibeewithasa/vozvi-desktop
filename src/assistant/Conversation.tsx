import { memo, useEffect, useRef, useState } from "react";
import { useLocale } from "../i18n";
import type { MessageKey } from "../i18n/translations";
import { Icon } from "../ui";
import { cancelAnswer, failureKind, localError, reviseAnswer, type Conversation, type Exchange, type FailureKind, type Variation } from "./assistant";
import { Markdown } from "./Markdown";
import { useStickToBottom } from "./useStickToBottom";

const VERSION_LABELS: Record<Variation, MessageKey> = {
  regenerate: "chatVersionRegenerate", shorter: "chatVersionShorter", expand: "chatVersionExpand",
};

const FAILURE_MESSAGES: Record<FailureKind, MessageKey> = {
  connection: "failConnection", timeout: "failTimeout", quota: "failQuota", access: "failAccess",
  incomplete: "failIncomplete", other: "failOther",
};
const NEEDS_CONNECTION: FailureKind[] = ["connection", "access"];

const copyText = (text: string) => navigator.clipboard.writeText(text);

/** Actions on one answer. They never touch another exchange. */
function Actions({ exchange, live, busy, onFix }: { exchange: Exchange; live: boolean; busy: boolean; onFix?: () => void }) {
  const { t } = useLocale();
  const [error, setError] = useState<MessageKey | null>(null);
  const [copied, setCopied] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  const revise = async (variation: Variation) => {
    setError(null);
    try { await reviseAnswer(exchange.id, exchange.requestId, variation); }
    catch (reason) { setError(localError(reason)); }
  };
  const stop = async () => {
    setError(null);
    try { await cancelAnswer(exchange.requestId); }
    catch (reason) { setError(localError(reason)); }
  };
  const copy = async () => {
    try {
      await copyText(exchange.text);
      setCopied(true);
      clearTimeout(timer.current);
      timer.current = setTimeout(() => setCopied(false), 1600);
    } catch { setError("chatCopyFailed"); }
  };
  const failed = Boolean(exchange.error) && exchange.error !== "cancelled" && !exchange.running;
  const canRevise = live && exchange.canRevise && !busy;
  const why = !canRevise && !exchange.running ? t(!live ? "chatReviseOnlyLive" : busy ? "chatBusyGenerating" : "chatReviseUnavailable") : undefined;
  return (
    <div className="exchange-actions" role="group" aria-label={t("localResponseActions")}>
      {exchange.text && !exchange.running && (
        <button type="button" onClick={() => void copy()}>{t(copied ? "chatCopied" : "chatCopy")}</button>
      )}
      {exchange.running
        ? <button type="button" className="danger" onClick={() => void stop()}>{t("localStopAnswer")}</button>
        : failed ? (
          // The same question is asked again only when the person says so; the earlier partial answer stays until a new one completes.
          <>
            <button type="button" className="primary" disabled={!canRevise} title={why} onClick={() => void revise("regenerate")}>{t("failTryAgain")}</button>
            {onFix && NEEDS_CONNECTION.includes(failureKind(exchange.error!)) && (
              <button type="button" onClick={onFix}>{t("failOpenAi")}</button>
            )}
          </>
        ) : (["regenerate", "shorter", "expand"] as const).map((variation) => (
          <button key={variation} type="button" disabled={!canRevise} title={why} onClick={() => void revise(variation)}>
            {t(variation === "regenerate" ? "localRegenerate" : variation === "shorter" ? "chatShorter" : "chatLonger")}
          </button>
        ))}
      {error && <span role="alert" className="exchange-error">{t(error)}</span>}
    </div>
  );
}

const Item = memo(function Item({ exchange, live, busy, concealed, locale, compact, onFix }: {
  exchange: Exchange; live: boolean; busy: boolean; concealed: boolean; locale: string | undefined; compact: boolean; onFix?: () => void;
}) {
  const { t } = useLocale();
  const time = new Intl.DateTimeFormat(locale, { hour: "2-digit", minute: "2-digit" }).format(exchange.askedAtMs);
  const waiting = exchange.running && !exchange.text;
  const differs = exchange.heard && exchange.heard !== exchange.question;
  return (
    <li className="exchange" data-state={exchange.running ? "running" : exchange.error ? "error" : "done"} data-number={exchange.number}>
      <div className="bubble question">
        <p className="bubble-meta">
          <span>{t("chatQuestionNumber", { number: exchange.number })}</span>
          <time dateTime={new Date(exchange.askedAtMs).toISOString()}>{time}</time>
        </p>
        {concealed ? <p className="empty">{t("privacyHidden")}</p> : (
          <>
            <p className="question-text">{exchange.question}</p>
            {differs && !compact && (
              <details className="heard-as">
                <summary>{t("chatHeard")}</summary>
                <p>{exchange.heard}</p>
              </details>
            )}
          </>
        )}
      </div>
      <div className="bubble answer">
        <p className="bubble-meta">
          <span>{t("localAnswer")}</span>
          {exchange.revision > 0 && exchange.variation && <span className="tag">{t(VERSION_LABELS[exchange.variation])}</span>}
        </p>
        {waiting && !concealed && <p className="thinking" role="presentation"><span /><span /><span />{t("localGenerating")}</p>}
        {concealed ? <p className="empty">{t("privacyHidden")}</p> : exchange.text && <Markdown text={exchange.text} />}
        {exchange.running && exchange.text && !concealed && <p className="state running">{t("localGenerating")}</p>}
        {exchange.error && (
          <p className="exchange-error" role="alert">
            {t(exchange.error === "cancelled" ? "localResponseStopped" : FAILURE_MESSAGES[failureKind(exchange.error)])}
          </p>
        )}
        {exchange.revisionError && <p className="field-note">{t("chatRevisionKept")}</p>}
        <Actions exchange={exchange} live={live} busy={busy} onFix={onFix} />
      </div>
    </li>
  );
});

/**
 * The questions and answers of the session, oldest first, with chat scrolling. Used by the main
 * window and the floating window, which draw the same conversation.
 */
export function ConversationView(props: ConversationViewProps) {
  // Another conversation starts at its end, with nothing carried over from the previous one.
  return <Chat key={props.conversation.epoch} {...props} />;
}

type ConversationViewProps = {
  conversation: Conversation; live: boolean; concealed: boolean; compact?: boolean; className?: string;
  /** Opens where the AI connection is repaired; only the main window can. */
  onFix?: () => void;
};

function Chat({ conversation, live, concealed, compact = false, className = "", onFix }: ConversationViewProps) {
  const { t, locale } = useLocale();
  const { exchanges } = conversation;
  const last = exchanges[exchanges.length - 1];
  const busy = exchanges.some((exchange) => exchange.running);
  const content = `${exchanges.length}:${last?.id}:${last?.text.length}:${last?.running}:${last?.error}:${concealed}`;
  const { scroller, atEnd, unseen, onScroll, toEnd } = useStickToBottom(content, exchanges.length);
  // One polite announcement per change of state, not one per streamed word.
  const announcement = last ? (last.running ? t("localGenerating") : last.text ? t("localAnswerReady") : "") : "";
  return (
    <div className={`conversation ${className}`.trim()}>
      <div className="chat-scroll" ref={scroller} onScroll={onScroll} tabIndex={0} role="region" aria-label={t("chatLog")}>
        {exchanges.length === 0
          ? <p className="empty">{t("chatEmpty")}</p>
          : (
            <ol className="exchanges">
              {exchanges.map((exchange) => (
                <Item key={exchange.id} exchange={exchange} live={live} busy={busy} concealed={concealed}
                  locale={locale ?? undefined} compact={compact} onFix={onFix} />
              ))}
            </ol>
          )}
      </div>
      <p className="visually-hidden" role="status">{announcement}</p>
      {!atEnd && exchanges.length > 0 && (
        <button type="button" className="jump-latest" onClick={() => toEnd()}>
          <Icon name="down" />{t(unseen > 0 ? "chatJumpNew" : "chatJumpLatest", { count: unseen })}
        </button>
      )}
    </div>
  );
}
