import { useState } from "react";
import { useLocale } from "../i18n";
import type { MessageKey } from "../i18n/translations";
import { usePrivacy } from "../privacy/privacy";
import { ConfirmButton, Icon } from "../ui";
import { discardConversation, localError, type Conversation } from "./assistant";
import { ConversationView } from "./Conversation";
import { TEXT_SIZES, useTextSize, type TextSize } from "./textSize";

const SIZE_LABELS: Record<TextSize, MessageKey> = { regular: "localRegularText", large: "localLargeText", larger: "localLargerText" };

/** The conversation of the session in the main window, with its reading and clearing controls. */
export function ConversationPanel({ conversation, live, onFix }: { conversation: Conversation; live: boolean; onFix?: () => void }) {
  const { t } = useLocale();
  const privacy = usePrivacy();
  const { size, choose } = useTextSize();
  const [hide, setHide] = useState(false);
  const [error, setError] = useState<MessageKey | null>(null);
  const concealed = hide || privacy.hidden;
  return (
    <section className={`card conversation-card text-${size}`} aria-label={t("chatConversation")}>
      <header className="card-head">
        <h2>{t("chatConversation")}</h2>
        <label className="inline">{t("localTextSize")}
          <select value={size} onChange={(event) => choose(event.target.value as TextSize)}>
            {TEXT_SIZES.map((value) => <option key={value} value={value}>{t(SIZE_LABELS[value])}</option>)}
          </select>
        </label>
        <button type="button" aria-pressed={hide} disabled={privacy.hidden} onClick={() => setHide(!hide)}>
          <Icon name={concealed ? "eyeOff" : "eye"} />{t(hide ? "localShowAnswer" : "localHideAnswer")}
        </button>
        <ConfirmButton label={t("chatClear")} disabled={conversation.exchanges.length === 0}
          onConfirm={() => {
            setError(null);
            void discardConversation(conversation.epoch).catch((reason) => setError(localError(reason)));
          }} />
      </header>
      {conversation.ended && <p className="field-note" role="status">{t("chatEnded")}</p>}
      {!conversation.ended && conversation.exchanges.length > 0 && <p className="field-note">{t("chatTemporary")}</p>}
      <ConversationView conversation={conversation} live={live} concealed={concealed} onFix={onFix} />
      {error && <p role="alert">{t(error)}</p>}
    </section>
  );
}
