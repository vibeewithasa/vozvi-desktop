import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useLocale } from "../i18n";
import type { MessageKey } from "../i18n/translations";
import { hideFloating, usePrivacy } from "../privacy/privacy";
import { Switch } from "../ui";
import { Disclosure, PlanUsage } from "./Answer";
import {
  latestExchange, localError, makeAnswer, noConversation,
  providerReady, questionKey, type ChatGptView, type Settings, type Snapshot,
} from "./assistant";
import { onAutoQuery, publishAutoState } from "./autoSync";
import { ConversationPanel } from "./ConversationPanel";

type Draft = { id: string; text: string; sessionId: number };
type Candidate = Omit<Draft, "sessionId"> & {
  segment: number; transcript: number; heard: string; original: string; decision: "respond" | "wait"; absorbs: string[];
};
type Source = { heard?: string; original?: string };

export function LiveAssistant({ snapshot, disconnected, settings, chat, documents, pin, onPin, autoConfirmed, onFixConnection }: {
  snapshot: Snapshot | null;
  disconnected: boolean;
  settings: Settings | null;
  chat: ChatGptView | null;
  documents: { category: string; enabled: boolean }[];
  pin: boolean;
  onPin: (pin: boolean) => void;
  /** The mode shown on Home when the session was started: pressing Start authorized automatic sending for it. */
  autoConfirmed: boolean;
  /** Where the AI connection is repaired, offered next to a failed answer. */
  onFixConnection?: () => void;
}) {
  const { t } = useLocale();
  const privacy = usePrivacy();
  const [draft, setDraft] = useState<Draft | null>(null);
  const [autoChoice, setAutoChoice] = useState<{ session: number; on: boolean; quota?: number; lost?: boolean } | null>(null);
  const [pending, setPending] = useState(false);
  const [hideTranscript, setHideTranscript] = useState(false);
  const [error, setError] = useState<MessageKey | null>(null);
  const action = useRef(0);
  const lastAuto = useRef({ session: 0, transcript: 0 });
  // The newest request this window started: the next automatic question waits until it is on screen.
  const sent = useRef({ session: 0, request: 0, epoch: 0 });
  const sessionId = snapshot?.transcript.sessionId ?? null;
  const segment = snapshot?.segment ?? null;
  const sessionLive = snapshot?.capture === "capturing" && !disconnected;
  const liveSegments = snapshot?.transcript.segments;
  const memoryCount = snapshot?.memoryCount ?? 0;
  const conversation = snapshot?.conversation ?? noConversation;
  // What the session's own conversation says; a finished earlier one never counts.
  const own = conversation.sessionId === sessionId ? conversation : noConversation;
  const latest = latestExchange(own);
  const busy = own.exchanges.some((exchange) => exchange.running);
  const newestRequest = own.exchanges.reduce((most, exchange) => Math.max(most, exchange.requestId), 0);
  // Questions whose request failed: asking the same thing again is a retry, not a repeat.
  const failedKey = own.exchanges.filter((exchange) => exchange.error).map((exchange) => exchange.questionId).join("\n");

  const candidates = useMemo(() => {
    const result: Candidate[] = [];
    const failed = new Set(failedKey ? failedKey.split("\n") : []);
    let previous = "";
    // Entries that a later one absorbed: the absorbing request already contains them.
    const absorbed = new Map<number, string[]>();
    // One finished intervention is at most one request, however many sentences it has. The
    // application decides which ones are requests; held ones are offered but never sent by themselves.
    for (const entry of liveSegments ?? []) {
      const { decision, request, supersededBy } = entry.intent;
      if (supersededBy !== undefined) absorbed.set(supersededBy, [...(absorbed.get(supersededBy) ?? []), `${entry.id}`]);
      if (decision === "ignore" || supersededBy !== undefined) continue;
      const text = decision === "respond" ? request ?? entry.text : entry.text.trim();
      if (!text) continue;
      const key = questionKey(text);
      const last = result[result.length - 1];
      // A request repeats a held one: the request replaces it, so that it can be sent.
      const replaces = key === previous && decision === "respond" && last?.decision === "wait";
      const retries = key === previous && last !== undefined && failed.has(last.id);
      if (key !== previous || replaces || retries) {
        if (replaces) result.pop();
        result.push({ id: `${entry.id}`, text, segment: entry.segment, transcript: entry.id, heard: entry.text, original: entry.original, decision, absorbs: absorbed.get(entry.id) ?? [] });
      }
      previous = key;
    }
    return result;
  }, [liveSegments, failedKey]);

  const newest = candidates[candidates.length - 1];
  const earlier = candidates[candidates.length - 2];
  const current = draft && sessionId === draft.sessionId ? draft : newest;
  const available = sessionLive && providerReady(settings, chat) && sessionId !== null && segment !== null;
  const hearing = sessionLive ? snapshot?.transcript.pending ?? null : null;
  const auto = sessionId !== null && (autoChoice?.session === sessionId ? autoChoice.on : autoConfirmed);
  // A quota rejection or a dropped connection switches automatic sending off until the user turns it on
  // again, so that questions heard meanwhile are never submitted in a burst.
  const quotaFailed = latest?.error === "quota" ? latest.requestId : undefined;
  const connectionLost = disconnected || !providerReady(settings, chat);
  if (auto && quotaFailed !== undefined && autoChoice?.quota !== quotaFailed) {
    setAutoChoice({ session: sessionId, on: false, quota: quotaFailed });
  } else if (auto && connectionLost) {
    setAutoChoice({ session: sessionId, on: false, quota: quotaFailed, lost: true });
  }
  const lastHeard = liveSegments?.[liveSegments.length - 1];
  const held = lastHeard?.intent.decision === "wait" && lastHeard.intent.supersededBy === undefined && newest?.transcript === lastHeard.id;
  const stage: MessageKey = !sessionLive ? "stagePaused"
    : hearing ? (hearing.waiting ? "stageWaiting" : "stageHearing")
      : pending || busy ? "stageGenerating"
        : held ? "stageMaybe"
          : newest?.decision === "respond" && latest?.questionId !== newest.id && latest?.questionId !== earlier?.id ? "stageDetected"
            : latest && !latest.error ? "stageReady" : "stageListening";

  const send = useCallback(async (id: string, text: string, source: Source = {}) => {
    if (!available || sessionId === null || segment === null || !text.trim()) return false;
    const token = ++action.current;
    setPending(true);
    setError(null);
    try {
      const request = await makeAnswer({ sessionId, segment, id, text, heard: source.heard, original: source.original });
      sent.current = { session: sessionId, request, epoch: conversation.epoch };
      return true;
    } catch (reason) {
      if (action.current === token) setError(localError(reason));
      return false;
    } finally {
      if (action.current === token) setPending(false);
    }
  }, [available, segment, sessionId, conversation.epoch]);

  useEffect(() => {
    if (!available || !auto || sessionId === null || pending || busy) return;
    // A discarded conversation (cleared memory) has no request left to wait for.
    if (sent.current.epoch !== conversation.epoch) sent.current = { session: 0, request: 0, epoch: 0 };
    if (sent.current.session === sessionId && sent.current.request > newestRequest) return;
    const after = lastAuto.current.session === sessionId ? lastAuto.current.transcript : 0;
    const next = candidates.find((item) => item.decision === "respond" && item.segment === segment && item.transcript > after
      // A held intervention the user already sent by hand is not answered again by its continuation.
      && !item.absorbs.some((id) => own.exchanges.some((exchange) => exchange.questionId === id)));
    if (next) {
      lastAuto.current = { session: sessionId, transcript: next.transcript };
      void send(next.id, next.text, next);
    }
  }, [available, auto, sessionId, pending, busy, newestRequest, own, conversation.epoch, candidates, segment, send]);

  // The floating window shows this choice; it is made here.
  useEffect(() => {
    publishAutoState(sessionId === null ? null : { session: sessionId, on: auto });
    return onAutoQuery(() => publishAutoState(sessionId === null ? null : { session: sessionId, on: auto }));
  }, [sessionId, auto]);

  const submit = () => {
    if (sessionId === null || !current?.text.trim()) return;
    const id = current.id || `manual-${Date.now()}-${action.current}`;
    // Sent: the box follows the newest detected question again, so a later question is not
    // hidden behind the text that was just sent (and Send does not resend it by mistake).
    // A request that failed keeps the text, so it can be sent again without retyping.
    void send(id, current.text, candidates.find((item) => item.id === id)).then((sent) => {
      if (sent) setDraft((latestDraft) => latestDraft === draft ? null : latestDraft);
    });
  };

  const command = async (name: string, args?: Record<string, unknown>) => {
    setError(null);
    try { await invoke(name, args); }
    catch (reason) { setError(localError(reason)); }
  };

  const transcriptCard = (
    <section className="card transcript-card" aria-labelledby="transcript-heading">
      <header className="card-head">
        <h2 id="transcript-heading">{t("localTranscript")}</h2>
        <button type="button" aria-pressed={hideTranscript} disabled={privacy.hidden}
          onClick={() => setHideTranscript(!hideTranscript)}>
          {t(hideTranscript ? "localShowTranscript" : "localHideTranscript")}
        </button>
      </header>
      {snapshot?.transcript.error && <p role="alert">{t("localSpeechError")}</p>}
      {sessionId !== null && <p role="status" className="field-note stage" data-stage={stage}>{t(stage)}</p>}
      {privacy.hidden ? <p className="empty">{t("privacyHidden")}</p> : !hideTranscript && (
        <>
          {hearing?.text && <p className="pending-speech">{hearing.text}</p>}
          {liveSegments?.length
            ? <ol className="transcript" tabIndex={0} aria-label={t("localTranscript")}>
                {[...liveSegments].reverse().map((entry) => <li key={entry.id}>{entry.text}</li>)}
              </ol>
            : !hearing?.text && <p className="empty">{t("localWaitingSpeech")}</p>}
        </>
      )}
    </section>
  );

  const composer = (
    <section className="card question-card composer" aria-labelledby="question-heading">
      <h2 id="question-heading">{t("localQuestion")}</h2>
      {privacy.hidden ? <p className="empty">{t("privacyHidden")}</p> : (
        <>
          {candidates.length > 0 && (
            <label className="stacked">{t("localDetected")}
              <select value={current?.id ?? ""} onChange={(event) => {
                const match = candidates.find((item) => item.id === event.target.value);
                if (match && sessionId !== null) setDraft({ id: match.id, text: match.text, sessionId });
                else if (sessionId !== null) setDraft({ id: "", text: "", sessionId });
              }}>
                <option value="">{t("localManual")}</option>
                {draft?.id.startsWith("manual-") && <option value={draft.id}>{t("localEdited")}</option>}
                {[...candidates].reverse().map((item) => (
                  <option key={item.id} value={item.id}>{item.decision === "wait" ? `${t("localMaybe")}: ` : ""}{item.text}</option>
                ))}
              </select>
            </label>
          )}
          <form onSubmit={(event) => { event.preventDefault(); submit(); }}>
            <label className="stacked question-editor">{t("localEditQuestion")}
              <textarea rows={2} maxLength={2000} value={current?.text ?? ""} disabled={sessionId === null}
                onChange={(event) => {
                  if (sessionId !== null) setDraft({ id: current?.id ?? "", text: event.target.value, sessionId });
                }} />
            </label>
            <div className="row">
              <button className="primary" type="submit" disabled={!available || pending || !current?.text.trim()}>
                {t("localSend")}
              </button>
              <Switch label={t("localAuto")} checked={auto} disabled={!available}
                onChange={(checked) => {
                  if (sessionId === null) return;
                  // Only interventions finished from now on are sent.
                  lastAuto.current = { session: sessionId, transcript: liveSegments?.[liveSegments.length - 1]?.id ?? 0 };
                  setAutoChoice({ session: sessionId, on: checked, quota: quotaFailed });
                }} />
              {earlier && (
                <button type="button" onClick={() => {
                  // Reusing the earlier id replaces its turn in conversation memory.
                  if (sessionId !== null) setDraft({ id: earlier.id, text: `${earlier.text} ${newest.text}`, sessionId });
                }}>{t("localJoinPrevious")}</button>
              )}
            </div>
            <p role="status" className="field-note">
              {t(!auto ? (autoChoice?.lost && autoChoice.session === sessionId ? "sendNoteConnectionOff" : quotaFailed !== undefined ? "sendNoteQuotaOff" : "sendNoteManual") : "sendNoteAuto")}
            </p>
            <p className="field-note">{t("localAutoConsent")}</p>
          </form>
        </>
      )}
      {settings && !providerReady(settings, chat) && <p className="notice">{t("localNoProvider")}</p>}
      {disconnected && <p role="alert">{t("localConnectionError")}</p>}
      {error && <p role="alert">{t(error)}</p>}
    </section>
  );

  const details = (
    <section className="card session-details" aria-labelledby="details-heading">
      <h2 id="details-heading">{t("sessionDetails")}</h2>
      <Disclosure settings={settings} documents={documents} memory={memoryCount > 0} />
      {settings?.provider === "chatgpt" && <PlanUsage chat={chat} quota={latest?.error === "quota"} />}
      <div className="row">
        <button type="button" disabled={sessionId === null || (memoryCount === 0 && !busy && !latest?.canRevise)}
          onClick={() => void command("clear_conversation", { sessionId })}>{t("localClearMemory")}</button>
        {sessionId !== null && <p role="status" className="field-note">{t("localMemoryCount", { count: memoryCount })}</p>}
      </div>
      <div className="row floating-controls">
        <button type="button" onClick={() => void command("open_assistant", { alwaysOnTop: pin })}>{t("localOpenWindow")}</button>
        <button type="button" onClick={hideFloating}>{t("hideFloating")}</button>
        <Switch label={t("localPin")} checked={pin} onChange={onPin} />
      </div>
    </section>
  );

  // The answers come first and the question box stays under them; what was heard and the
  // supporting details sit in a side rail.
  return (
    <div className="session-grid">
      <div className="live-column main-col">
        <ConversationPanel conversation={conversation} live={sessionLive} onFix={onFixConnection} />
        {composer}
      </div>
      <div className="live-column rail">
        {transcriptCard}
        {details}
      </div>
    </div>
  );
}
