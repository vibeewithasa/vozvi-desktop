import { useEffect, useRef, useState } from "react";
import { useLocale } from "../i18n";
import { Activity } from "../ui";
import type { MessageKey } from "../i18n/translations";
import { chatGptAccount, chatGptStatus, localError, selectedChatGpt, type ChatGptAction, type ChatGptView, type Diagnostic } from "./assistant";

/** What a slow account action says while it runs; the sign-in has its own browser-waiting line. */
const WORKING: Partial<Record<ChatGptAction["action"], MessageKey>> = {
  refreshModels: "chatWorkingRefreshModels", check: "chatWorkingCheck", signOut: "chatWorkingSignOut",
  select: "chatWorkingSelect", selectModel: "chatWorkingSelect",
};

export function ManageUsage({ primary = false }: { primary?: boolean }) {
  const { t } = useLocale();
  const [error, setError] = useState<MessageKey | null>(null);
  return (
    <>
      <a href="https://chatgpt.com/settings/usage" className={primary ? "usage-primary" : undefined}
        onClick={(event) => {
          event.preventDefault();
          setError(null);
          void chatGptAccount({ action: "manageUsage" }).catch((reason) => setError(localError(reason)));
        }}>{t("chatManageUsage")}</a>
      {error && <span role="alert">{t(error)}</span>}
    </>
  );
}

export function ConnectionDetails({ diagnostic }: { diagnostic: Diagnostic }) {
  const { t } = useLocale();
  // Technical field names stay untranslated so they can be quoted in a report.
  const lines = Object.entries(diagnostic)
    .filter(([, value]) => value !== null && value !== "" && !(Array.isArray(value) && value.length === 0))
    .map(([key, value]) => `${key}: ${Array.isArray(value) ? value.join(", ") : value}`);
  return (
    <details className="setup-extra">
      <summary>{t("chatConnectionDetails")}</summary>
      <pre tabIndex={0}>{lines.join("\n")}</pre>
    </details>
  );
}

function PlanWelcome({ close }: { close: () => void }) {
  const { t } = useLocale();
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => { dialog.current?.showModal(); }, []);
  return (
    <dialog ref={dialog} className="chat-welcome" aria-labelledby="plan-welcome-title"
      onCancel={(event) => { event.preventDefault(); close(); }}>
      <h3 id="plan-welcome-title">{t("chatWelcomeTitle")}</h3>
      <p>{t("chatWelcomeText")}</p>
      <div className="assistant-actions">
        <button type="button" className="primary-action" onClick={close}>{t("chatGotIt")}</button>
        <ManageUsage />
      </div>
    </dialog>
  );
}

export function ChatGptConnection({ disabled, view, onView, onBusy }: {
  disabled: boolean;
  view: ChatGptView | null;
  onView: (view: ChatGptView | null) => void;
  onBusy: (busy: boolean) => void;
}) {
  const { t } = useLocale();
  const [pending, setPending] = useState<ChatGptAction["action"] | null>(null);
  const [error, setError] = useState<MessageKey | null>(null);
  const [dismissed, setDismissed] = useState(false);
  // Kept here because the view is fetched again as soon as the action ends.
  const [checkReply, setCheckReply] = useState<string | null>(null);
  useEffect(() => {
    let current = true;
    if (disabled) return;
    void (async () => {
      try {
        const saved = await chatGptAccount({ action: "view" });
        if (!current) return;
        onView(saved);
        if (selectedChatGpt(saved)?.status === "authorized" && saved.models.length === 0 && !saved.quotaBlocked) {
          const fresh = await chatGptAccount({ action: "refreshModels" });
          if (current) onView(fresh);
        }
      } catch (reason) {
        if (current) setError(localError(reason));
      }
    })();
    return () => { current = false; };
  }, [disabled, onView]);

  const act = async (action: ChatGptAction) => {
    const cancel = action.action === "cancel";
    if (!cancel) {
      setError(null);
      setPending(action.action);
      setCheckReply(null);
      onBusy(true);
    }
    try {
      const next = await chatGptAccount(action);
      if (action.action === "check") setCheckReply(next.checkReply);
      onView(next);
    } catch (reason) {
      if (reason !== "cancelled") setError(localError(reason));
      try { onView(await chatGptAccount({ action: "view" })); } catch { /* Keep the current error. */ }
    } finally {
      if (!cancel) {
        setPending(null);
        onBusy(false);
      }
    }
  };

  const account = selectedChatGpt(view);
  const authorized = account?.status === "authorized";
  const signingIn = pending === "connect" || pending === "reconnect" || pending === "enablePlan";
  const canEdit = !disabled && pending === null;
  const selectedModel = view?.models.find((item) => item.slug === view.model);
  return (
    <div className="chat-connection">
      <p className="field-note">{t("chatPlanDescription")}</p>
      <details className="setup-extra">
        <summary>{t("chatPrivacyTitle")}</summary>
        <p className="field-note">{t("chatPrivacyNotice")}</p>
      </details>
      {view && view.accounts.length > 0 && (
        <label>{t("chatAccount")}
          <select aria-label={t("chatAccount")} value={view.active ?? ""} disabled={!canEdit}
            onChange={(event) => void act({ action: "select", key: event.target.value })}>
            {view.accounts.map((entry, index) => (
              <option key={entry.key} value={entry.key}>
                {t("chatAccountOption", { number: index + 1, email: entry.email ?? t("chatVerifiedAccount") })}
              </option>
            ))}
          </select>
        </label>
      )}
      <p role="status" className="field-note">
        {pending !== null && <Activity />}
        {t(signingIn ? "chatBrowserWaiting" : (pending && WORKING[pending]) || chatGptStatus[account?.status ?? "disconnected"])}
      </p>
      {authorized && (
        <>
          <label>{t("localProviderModel")}
            <select value={selectedModel?.slug ?? ""} disabled={!canEdit || !view?.models.length}
              onChange={(event) => void act({ action: "selectModel", model: event.target.value })}>
              <option value="" disabled>{t(view?.model ? "chatModelUnavailable" : "chatChooseModel")}</option>
              {view?.models.map((model) => <option key={model.slug} value={model.slug}>{model.displayName}</option>)}
            </select>
          </label>
          <div className="assistant-actions">
            <span>{t("chatUsingPlan")}</span>
            <ManageUsage primary={view?.quotaBlocked} />
            <button type="button" disabled={!canEdit} onClick={() => void act({ action: "refreshModels" })}>{t("chatRefreshModels")}</button>
          </div>
          <div className="assistant-actions">
            <button type="button" disabled={!canEdit || !selectedModel || view?.quotaBlocked}
              onClick={() => void act({ action: "check" })}>{t("chatCheck")}</button>
          </div>
          <p className="field-note">{t("chatCheckHint")}</p>
          {checkReply !== null && <p role="status">{t("chatCheckPassed", { reply: checkReply })}</p>}
        </>
      )}
      <div className="assistant-actions">
        <button type="button" className={account ? undefined : "primary"} data-oai-siwc-button=""
          disabled={!view || !canEdit} onClick={() => void act({ action: "connect" })}>
          {t(view?.pendingRegistration ? "chatResumeRegistration" : account ? "chatAddAccount" : "chatContinue")}
        </button>
        {view?.pendingRegistration && <button type="button" disabled={!canEdit}
          onClick={() => void act({ action: "discardPending" })}>{t("chatDiscardPending")}</button>}
        {account && account.status !== "notEligible" && <button type="button" disabled={!canEdit}
          onClick={() => void act({ action: account.status === "identityOnly" ? "enablePlan" : "reconnect" })}>
          {t(account.status === "identityOnly" ? "chatEnablePlan" : "chatReconnect")}
        </button>}
        {account && ["authorized", "identityOnly", "notEligible"].includes(account.status) && (
          <button type="button" disabled={!canEdit} onClick={() => void act({ action: "signOut" })}>{t("chatSignOut")}</button>
        )}
        {signingIn && <button type="button" onClick={() => void act({ action: "cancel" })}>{t("chatCancelLogin")}</button>}
        {!view && error && <button type="button" disabled={!canEdit} onClick={() => void act({ action: "view" })}>{t("localRetry")}</button>}
      </div>
      {(error || view?.notice || view?.quotaBlocked) && (
        <p role="alert">{t(error ?? (view?.quotaBlocked ? "chatQuotaPaused" : localError(view?.notice)))}</p>
      )}
      {view?.diagnostic && <ConnectionDetails diagnostic={view.diagnostic} />}
      {authorized && view?.welcome && !dismissed && <PlanWelcome close={() => {
        setDismissed(true);
        void act({ action: "acknowledgePlan" });
      }} />}
    </div>
  );
}
