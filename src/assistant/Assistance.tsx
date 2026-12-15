import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useLocale } from "../i18n";
import type { MessageKey } from "../i18n/translations";
import { ManageUsage } from "./ChatGptConnection";
import {
  cancelAnswer, chatGptAccount, latestExchange, localError, makeAnswer, providerReady, questionKey, questionsIn, readPrompt, reviseAnswer,
  selectedChatGpt, useSnapshot, type Answer, type ChatGptView, type Exchange, type PromptMessage, type Question, type Settings, type Snapshot, type Variation,
} from "./assistant";

type Draft = { id: string; text: string; sessionId: number };
type Candidate = Omit<Draft, "sessionId"> & { segment: number; transcript: number; order: number };

function AnswerBody({ text }: { text: string }) {
  const blocks: { bullets: boolean; lines: string[] }[] = [];
  for (const line of text.split("\n")) {
    const bullet = line.match(/^\s*[-*•]\s+(.+)$/u);
    const last = blocks[blocks.length - 1];
    const value = bullet?.[1] ?? line;
    if (last?.bullets === Boolean(bullet)) last.lines.push(value);
    else blocks.push({ bullets: Boolean(bullet), lines: [value] });
  }
  return (
    <div className="answer-content">
      {blocks.map(({ bullets, lines }, index) => bullets
        ? <ul key={index}>{lines.map((line, lineIndex) => <li key={lineIndex}>{line}</li>)}</ul>
        : <p className="answer-text" key={index}>{lines.join("\n")}</p>)}
    </div>
  );
}

function AnswerText({ answer, waiting = false }: { answer: Answer | null; waiting?: boolean }) {
  const { t } = useLocale();
  return (
    <section className="utility-card answer-card" aria-label={t("localAnswer")}>
      <h2>{t("localAnswer")}</h2>
      {answer && <p className="answer-question">{answer.question}</p>}
      <p role="status">{t(waiting || answer?.running ? "localGenerating" : answer?.text && !answer.error ? "localAnswerReady" : answer?.error ? "localResponseEnded" : "localNoAnswer")}</p>
      {answer?.error && <p role="alert">{t(localError(answer.error))}</p>}
      {answer?.text && <AnswerBody text={answer.text} />}
    </section>
  );
}

function ResponseActions({ answer, live }: { answer: Exchange; live: boolean }) {
  const { t } = useLocale();
  const [error, setError] = useState<MessageKey | null>(null);
  const [busy, setBusy] = useState(false);
  const act = async (variation?: Variation) => {
    setError(null);
    setBusy(true);
    try {
      if (variation) await reviseAnswer(answer.id, answer.requestId, variation);
      else await cancelAnswer(answer.requestId);
    } catch (reason) {
      setError(localError(reason));
      setBusy(false);
    }
  };
  const canRevise = live && answer.canRevise && !answer.running && !busy;
  return (
    <section className="utility-card response-controls" aria-label={t("localResponseActions")}>
      <div className="assistant-actions">
        <button type="button" disabled={!canRevise} onClick={() => void act("regenerate")}>{t("localRegenerate")}</button>
        <button type="button" disabled={!canRevise} onClick={() => void act("shorter")}>{t("localShorten")}</button>
        <button type="button" disabled={!canRevise} onClick={() => void act("expand")}>{t("localExpand")}</button>
        {answer.running && <button type="button" disabled={busy} onClick={() => void act()}>{t("localStopAnswer")}</button>}
      </div>
      {error && <p role="alert">{t(error)}</p>}
    </section>
  );
}

function Disclosure({ settings, memory = false, includeContext = true }: {
  settings: Settings | null; memory?: boolean; includeContext?: boolean;
}) {
  const { t } = useLocale();
  if (!settings || (settings.provider !== "chatgpt" && !settings.endpoint)) return <p className="field-note">{t("localNoProvider")}</p>;
  const labels: MessageKey[] = ["localQuestion"];
  if (includeContext && settings.shareProfile && Object.values(settings.profile).some((text) => text.trim())) labels.push("localMyInformation");
  if (includeContext && settings.shareJob && Object.values(settings.job).some((text) => text.trim())) labels.push("localJobContext");
  if (includeContext && settings.custom.enabled && settings.custom.text.trim()) labels.push("localInstructions");
  if (memory) labels.push("localRecentConversation");
  return (
    <p className="field-note break-text">
      {t("localPayloadDisclosure", {
        endpoint: settings.provider === "chatgpt" ? "ChatGPT (api.openai.com)" : settings.endpoint,
        categories: labels.map((label) => t(label)).join(", "),
      })}
    </p>
  );
}

function PromptPreview({ question, enabled, settings }: { question: Question; enabled: boolean; settings: Settings | null }) {
  const { t } = useLocale();
  const [preview, setPreview] = useState<{ messages: PromptMessage[]; settings: Settings | null } | null>(null);
  const messages = settings && preview?.settings === settings ? preview.messages : null;
  const [error, setError] = useState<MessageKey | null>(null);
  const [busy, setBusy] = useState(false);
  const toggle = async () => {
    setError(null);
    if (messages) { setPreview(null); return; }
    setBusy(true);
    try { setPreview({ messages: await readPrompt(question), settings }); }
    catch (reason) { setError(localError(reason)); }
    finally { setBusy(false); }
  };
  return (
    <div className="prompt-preview">
      <button type="button" aria-expanded={messages !== null} disabled={(!enabled && !messages) || busy}
        onClick={() => void toggle()}>{t(messages ? "localHidePrompt" : "localPreviewPrompt")}</button>
      {error && <p role="alert">{t(error)}</p>}
      {messages && (
        <div>
          <p className="field-note">{t("localPreviewNote")}</p>
          {messages.map((message) => (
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

function PlanUsage({ chat, quota }: { chat: ChatGptView | null; quota: boolean }) {
  const { t } = useLocale();
  const account = selectedChatGpt(chat);
  if (account?.status !== "authorized") return null;
  const model = chat?.models.find((item) => item.slug === chat.model);
  return (
    <div className="assistant-actions plan-usage">
      <span>{t("chatUsingPlan")}</span>
      {model && <span>{model.displayName}{account.email && ` · ${account.email}`}</span>}
      <ManageUsage primary={quota} />
    </div>
  );
}

function TestAi({ onOpen, snapshot, settings, chat, disabled }: {
  onOpen: (open: boolean) => void;
  snapshot: Snapshot | null;
  settings: Settings | null;
  chat: ChatGptView | null;
  disabled: boolean;
}) {
  const { t } = useLocale();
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
    <details className="utility-card test-ai" onToggle={(event) => onOpen(event.currentTarget.open)}>
      <summary>{t("localTestAI")}</summary>
      <p className="field-note">{t(idle ? "localTestHint" : "localTestIdle")}</p>
      {error && <p role="alert">{t(error)}</p>}
      <form onSubmit={(event) => { event.preventDefault(); void submit(); }}>
        <label className="question-editor">{t("localTestQuestion")}
          <textarea rows={3} maxLength={2000} value={text} disabled={!idle}
            onChange={(event) => setText(event.target.value)} />
        </label>
        {isChatGpt && <label className="checkbox">
          <input type="checkbox" checked={includeContext} disabled={!idle}
            onChange={(event) => setIncludeContext(event.target.checked)} />
          {t("chatTestContext")}
        </label>}
        <Disclosure settings={settings} includeContext={!isChatGpt || includeContext} />
        {isChatGpt && <PlanUsage chat={chat} quota={answer?.error === "quota"} />}
        <div className="assistant-actions">
          <button type="submit" className="primary-action" disabled={!idle || !providerReady(settings, chat) || !text.trim() || pending}>
            {t("localSendTest")}
          </button>
          {answer?.running && <button type="button" onClick={() => void stop(answer.requestId)}>{t("localStopAnswer")}</button>}
        </div>
      </form>
      <PromptPreview key={JSON.stringify(question)} question={question} settings={settings} enabled={idle && settings !== null} />
      {idle && (answer || pending || awaiting) && <AnswerText answer={pending || awaiting ? null : answer} waiting={pending || awaiting} />}
      {idle && isChatGpt && !pending && !awaiting && answer && !answer.running && !answer.error
        && answer.firstTokenMs !== null && answer.durationMs !== null && (
          <p className="field-note">{t("chatTestTiming", { first: answer.firstTokenMs, total: answer.durationMs })}</p>
        )}
    </details>
  );
}

export function Assistance({ active, settings, chat, onChat, chatBusy }: {
  active: boolean; settings: Settings | null; chat: ChatGptView | null;
  onChat: (view: ChatGptView | null) => void; chatBusy: boolean;
}) {
  const { t } = useLocale();
  const [testOpen, setTestOpen] = useState(false);
  const { snapshot, disconnected } = useSnapshot(active || testOpen);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [autoFor, setAutoFor] = useState<number | null>(null);
  const [pin, setPin] = useState(false);
  const [requested, setRequested] = useState<{ request: number; session: number } | null>(null);
  const [pending, setPending] = useState(false);
  const [hideTranscript, setHideTranscript] = useState(false);
  const [error, setError] = useState<MessageKey | null>(null);
  const action = useRef(0);
  const lastAuto = useRef({ transcript: 0, order: -1 });
  const sessionId = snapshot?.transcript.sessionId ?? null;
  const segment = snapshot?.segment ?? null;
  const sessionLive = snapshot?.capture === "capturing" && !disconnected;
  const liveSegments = snapshot?.transcript.segments;
  const memoryCount = snapshot?.memoryCount ?? 0;

  const candidates = useMemo(() => {
    const result: Candidate[] = [];
    let previous = "";
    for (const entry of liveSegments ?? []) {
      questionsIn(entry.text).forEach((text, index) => {
        const key = questionKey(text);
        if (key !== previous) {
          result.push({ id: `${entry.id}.${index}`, text, segment: entry.segment, transcript: entry.id, order: index });
        }
        previous = key;
      });
    }
    return result;
  }, [liveSegments]);

  const newest = candidates[candidates.length - 1];
  const current = draft && sessionId === draft.sessionId ? draft : newest;
  const available = sessionLive && providerReady(settings, chat) && sessionId !== null && segment !== null;
  const currentAnswer = snapshot ? latestExchange(snapshot.conversation) : null;
  const awaiting = requested !== null && requested.session === sessionId && (currentAnswer?.requestId ?? 0) < requested.request;
  const visibleAnswer = !pending && !awaiting ? currentAnswer : null;
  const chatFailure = currentAnswer?.error ?? snapshot?.testAnswer?.error;
  useEffect(() => {
    if (settings?.provider !== "chatgpt" || !chatFailure || chatFailure === "cancelled") return;
    let current = true;
    void chatGptAccount({ action: "view" }).then((view) => {
      if (current) onChat(view);
    }).catch(() => {});
    return () => { current = false; };
  }, [chatFailure, onChat, settings?.provider]);

  const send = useCallback(async (id: string, text: string) => {
    if (!available || sessionId === null || segment === null || !text.trim()) return;
    const token = ++action.current;
    setPending(true);
    setError(null);
    try {
      const request = await makeAnswer({ sessionId, segment, id, text });
      if (action.current === token) setRequested({ request, session: sessionId });
    } catch (reason) {
      if (action.current === token) setError(localError(reason));
    } finally {
      if (action.current === token) setPending(false);
    }
  }, [available, segment, sessionId]);

  useEffect(() => {
    if (!available || autoFor !== sessionId || pending || awaiting || currentAnswer?.running) return;
    const cursor = lastAuto.current;
    const next = candidates.find((item) => item.segment === segment &&
      (item.transcript > cursor.transcript || (item.transcript === cursor.transcript && item.order > cursor.order)));
    if (next) {
      lastAuto.current = next;
      void send(next.id, next.text);
    }
  }, [available, autoFor, sessionId, pending, awaiting, currentAnswer?.running, candidates, segment, send]);

  const submit = () => {
    if (sessionId === null || !current?.text.trim()) return;
    const id = current.id || `manual-${Date.now()}-${action.current}`;
    setDraft({ id, text: current.text, sessionId });
    void send(id, current.text);
  };

  const command = async (name: string, args?: Record<string, unknown>) => {
    setError(null);
    try { await invoke(name, args); }
    catch (reason) { setError(localError(reason)); }
  };

  return (
    <div className="assistance">
      <TestAi onOpen={setTestOpen} snapshot={snapshot} settings={settings} chat={chat}
        disabled={active || disconnected || chatBusy} />
      <section className="utility-card transcript-card" aria-labelledby="transcript-heading">
        <div className="utility-heading">
          <h2 id="transcript-heading">{t("localTranscript")}</h2>
          <button type="button" aria-pressed={hideTranscript} onClick={() => setHideTranscript(!hideTranscript)}>
            {t(hideTranscript ? "localShowTranscript" : "localHideTranscript")}
          </button>
        </div>
        {snapshot?.transcript.error && <p role="alert">{t("localSpeechError")}</p>}
        {!hideTranscript && (liveSegments?.length
          ? <ol className="transcript" tabIndex={0} aria-label={t("localTranscript")}>
              {[...liveSegments].reverse().map((entry) => <li key={entry.id}>{entry.text}</li>)}
            </ol>
          : <p>{t("localWaitingSpeech")}</p>)}
      </section>
      <section className="utility-card question-card" aria-labelledby="question-heading">
        <h2 id="question-heading">{t("localQuestion")}</h2>
        {candidates.length > 0 && (
          <label>{t("localDetected")}
            <select value={current?.id ?? ""} onChange={(event) => {
              const match = candidates.find((item) => item.id === event.target.value);
              if (match && sessionId !== null) setDraft({ ...match, sessionId });
              else if (sessionId !== null) setDraft({ id: "", text: "", sessionId });
            }}>
              <option value="">{t("localManual")}</option>
              {draft?.id.startsWith("manual-") && <option value={draft.id}>{t("localEdited")}</option>}
              {[...candidates].reverse().map((item) => <option key={item.id} value={item.id}>{item.text}</option>)}
            </select>
          </label>
        )}
        <form onSubmit={(event) => { event.preventDefault(); submit(); }}>
          <label className="question-editor">{t("localEditQuestion")}
            <textarea rows={3} maxLength={2000} value={current?.text ?? ""} disabled={sessionId === null}
              onChange={(event) => {
                if (sessionId !== null) setDraft({ id: current?.id ?? "", text: event.target.value, sessionId });
              }} />
          </label>
          <Disclosure settings={settings} memory={memoryCount > 0} />
          {settings?.provider === "chatgpt" && <PlanUsage chat={chat} quota={visibleAnswer?.error === "quota"} />}
          <div className="assistant-actions">
            <button className="primary-action" type="submit" disabled={!available || pending || !current?.text.trim()}>
              {t("localSend")}
            </button>
            <button type="button" disabled={sessionId === null || (memoryCount === 0 && !currentAnswer?.running && !currentAnswer?.canRevise)}
              onClick={() => void command("clear_conversation", { sessionId })}>{t("localClearMemory")}</button>
          </div>
          {sessionId !== null && <p role="status" className="field-note">{t("localMemoryCount", { count: memoryCount })}</p>}
          <label className="checkbox">
            <input type="checkbox" checked={sessionId !== null && autoFor === sessionId} disabled={!available}
              onChange={(event) => {
                lastAuto.current = newest ?? { transcript: 0, order: -1 };
                setAutoFor(event.target.checked ? sessionId : null);
              }} />
            {t("localAuto")}
          </label>
        </form>
        {sessionId !== null && segment !== null && (
          <PromptPreview key={JSON.stringify([sessionId, segment, current?.id, current?.text, currentAnswer?.requestId, memoryCount])}
            question={{ id: current?.id || "preview", text: current?.text ?? "", sessionId, segment }} settings={settings} enabled={sessionLive && settings !== null} />
        )}
      </section>
      <AnswerText answer={visibleAnswer} waiting={pending || awaiting} />
      {visibleAnswer && <ResponseActions key={`${visibleAnswer.requestId}:${visibleAnswer.running}`} answer={visibleAnswer} live={sessionLive} />}
      <div className="assistant-actions utility-card floating-controls">
        <button type="button" onClick={() => void command("open_assistant", { alwaysOnTop: pin })}>{t("localOpenWindow")}</button>
        <label className="checkbox">
          <input type="checkbox" checked={pin} onChange={(event) => setPin(event.target.checked)} />
          {t("localPin")}
        </label>
      </div>
      {disconnected && <p role="alert">{t("localConnectionError")}</p>}
      {error && <p role="alert">{t(error)}</p>}
    </div>
  );
}

export function FloatingAssistant() {
  const { t } = useLocale();
  const { snapshot, disconnected } = useSnapshot(true);
  const [hide, setHide] = useState(false);
  const [size, setSize] = useState("regular");
  const answer = snapshot ? latestExchange(snapshot.conversation) : null;
  const live = snapshot?.capture === "capturing" && !disconnected;
  return (
    <main className={`floating floating-${size}`}>
      <header className="utility-heading">
        <h1>{t("localAssistance")}</h1>
        <button type="button" aria-pressed={hide} onClick={() => setHide(!hide)}>
          {t(hide ? "localShowAnswer" : "localHideAnswer")}
        </button>
      </header>
      <div className="floating-tools">
        <p role="status">{t(live ? "captureActive" : "localInactive")}</p>
        <label>{t("localTextSize")}{" "}
          <select value={size} onChange={(event) => setSize(event.target.value)}>
            <option value="regular">{t("localRegularText")}</option>
            <option value="large">{t("localLargeText")}</option>
            <option value="larger">{t("localLargerText")}</option>
          </select>
        </label>
      </div>
      {disconnected && <p role="alert">{t("localConnectionError")}</p>}
      {!hide && <AnswerText answer={answer} />}
      {!hide && answer && <ResponseActions key={`${answer.requestId}:${answer.running}`} answer={answer} live={live} />}
    </main>
  );
}
