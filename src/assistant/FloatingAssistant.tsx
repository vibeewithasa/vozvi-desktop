import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { LevelWave, useCaptureLevels } from "../audio/levelWave";
import { captureStatus, pauseCapture, resumeCapture, stopCapture } from "../audio/capture";
import { useLocale } from "../i18n";
import type { MessageKey } from "../i18n/translations";
import { hideCurrentWindow, minimizeWindow, usePrivacy } from "../privacy/privacy";
import { useShortcuts } from "../privacy/shortcuts";
import { Icon, Segmented, Switch, Wordmark } from "../ui";
import { AppearanceControls } from "../ui/Appearance";
import { latestExchange, noConversation, useSnapshot } from "./assistant";
import { askAutoState, onAutoState, type AutoState } from "./autoSync";
import { ConversationView } from "./Conversation";
import { useFloatingAppearance } from "./floatingAppearance";
import { TEXT_SIZES, useTextSize } from "./textSize";

/** What the capture indicator says. A recovering or failed session is not an inactive one. */
export const captureLabel = (state = "idle"): MessageKey =>
  state === "capturing" ? "captureActive"
    : state === "paused" ? "captureStatePaused"
    : state === "recovering" ? "captureStateRecovering"
    : state === "error" ? "captureStateError"
    : "localInactive";

/** The one or two words the narrow floating header and the narrow title bar have room for; the full sentence stays as the tooltip. */
export const shortCaptureLabel = (state = "idle"): MessageKey =>
  state === "capturing" ? "stageListening"
    : state === "paused" ? "floatingPaused"
    : state === "recovering" ? "floatingReconnecting"
    : state === "error" ? "floatingAttention"
    : "floatingIdle";

export async function togglePause() {
  const { state } = await captureStatus();
  if (state === "capturing" || state === "recovering") await pauseCapture();
  else if (state === "paused") await resumeCapture();
}

const SIZE_LABEL = { regular: "localRegularText", large: "localLargeText", larger: "localLargerText" } as const;

export function FloatingAssistant() {
  const { t } = useLocale();
  const privacy = usePrivacy();
  const { snapshot, disconnected } = useSnapshot(true);
  const { size, choose } = useTextSize();
  const appearance = useFloatingAppearance(true);
  const [failed, setFailed] = useState(false);
  const [pinned, setPinned] = useState(false);
  const [options, setOptions] = useState(false);
  const optionsTrigger = useRef<HTMLButtonElement>(null);
  const optionsPanel = useRef<HTMLDivElement>(null);
  const [auto, setAuto] = useState<AutoState | null>(null);
  const conversation = snapshot?.conversation ?? noConversation;
  const live = snapshot?.capture === "capturing" && !disconnected;
  const paused = snapshot?.capture === "paused";
  const levels = useCaptureLevels(live);
  const heard = snapshot?.transcript.segments;
  const hearing = live ? snapshot?.transcript.pending?.text : undefined;
  const sessionId = snapshot?.transcript.sessionId ?? null;
  const autoOn = auto !== null && auto.session === sessionId && auto.on;
  const latest = latestExchange(conversation);
  // A detected question that nobody has sent yet, while automatic sending is off.
  const lastHeard = heard?.[heard.length - 1];
  const waitingManual = live && sessionId !== null && !autoOn && lastHeard?.intent.decision === "respond"
    && lastHeard.intent.supersededBy === undefined && latest?.questionId !== `${lastHeard.id}`;
  const act = (action: () => Promise<unknown>) => {
    setFailed(false);
    void action().catch(() => setFailed(true));
  };

  // A menu takes focus when it opens, and gives it back to its button when it closes.
  useEffect(() => {
    if (options) optionsPanel.current?.querySelector<HTMLElement>("input:checked, input[type=range], button")?.focus();
  }, [options]);
  useEffect(() => {
    const stop = onAutoState(setAuto);
    askAutoState();
    return stop;
  }, []);
  useEffect(() => {
    void Promise.resolve(invoke<boolean>("floating_pin")).then(setPinned).catch(() => {});
  }, []);
  const togglePin = () => {
    void Promise.resolve(invoke<boolean>("floating_pin", { pinned: !pinned })).then(setPinned).catch(() => setFailed(true));
  };

  useShortcuts({
    privacy: privacy.toggle,
    pause: () => act(togglePause),
    floating: hideCurrentWindow,
    minimize: minimizeWindow,
    legible: appearance.toggleLegible,
  });
  const line = hearing || (heard && heard.length > 0 ? heard[heard.length - 1].text : "");
  const generating = conversation.exchanges.some((exchange) => exchange.running);
  const stage: MessageKey | null = live ? (hearing ? "stageHearing" : generating ? "stageGenerating" : "stageListening")
    : paused ? "stagePaused" : null;
  return (
    <main className={`floating text-${size}`}>
      <header className="floating-head" data-tauri-drag-region>
        <h1 className="visually-hidden">{t("localAssistance")}</h1>
        <span className="floating-brand" data-tauri-drag-region><Wordmark /></span>
        <p role="status" className={live ? "pill live" : paused ? "pill paused" : "pill"} data-tauri-drag-region
          title={t(conversation.ended ? "floatingSessionEnded" : captureLabel(snapshot?.capture))}>
          <span>{t(conversation.ended ? "floatingSessionEnded" : shortCaptureLabel(snapshot?.capture))}</span>
        </p>
        <div className="head-tools">
          {appearance.material !== "solid" && (
            <button type="button" className="icon-only" aria-pressed={appearance.legible} aria-label={t("floatingLegible")}
              title={t("floatingLegible")} onClick={appearance.toggleLegible}>
              <Icon name="contrast" />
            </button>
          )}
          <button type="button" className="icon-only" aria-pressed={pinned} aria-label={t("floatingKeepOnTop")}
            title={t("floatingKeepOnTop")} onClick={togglePin}>
            <Icon name="pin" />
          </button>
          <div className="options" onBlur={(event) => { if (!event.currentTarget.contains(event.relatedTarget)) setOptions(false); }}
            onKeyDown={(event) => { if (event.key === "Escape") { setOptions(false); optionsTrigger.current?.focus(); } }}>
            <button type="button" className="icon-only" ref={optionsTrigger} aria-expanded={options} aria-controls="floating-options"
              aria-label={t("floatingOptions")} title={t("floatingOptions")} onClick={() => setOptions(!options)}>
              <Icon name="more" />
            </button>
            {options && (
              <div className="options-panel" id="floating-options" role="group" aria-label={t("floatingOptions")} ref={optionsPanel} tabIndex={-1}>
                <div className="field">
                  <span className="field-label">{t("localTextSize")}</span>
                  <Segmented label={t("localTextSize")} value={size} onChange={choose}
                    options={TEXT_SIZES.map((value) => [value, t(SIZE_LABEL[value])] as const)} />
                </div>
                <AppearanceControls appearance={appearance} />
                <Switch label={t("privacyMode")} checked={privacy.hidden} onChange={privacy.toggle} />
                <button type="button" onClick={minimizeWindow}>{t("minimize")}</button>
              </div>
            )}
          </div>
          <button type="button" className="icon-only" aria-label={t("hideWindow")} title={t("floatingHideNote")} onClick={hideCurrentWindow}>
            <Icon name="close" />
          </button>
        </div>
      </header>
      <LevelWave levels={levels} live={live} />
      {disconnected && <p role="alert">{t("localConnectionError")}</p>}
      {failed && <p role="alert">{t("localStaleAnswer")}</p>}
      <ConversationView conversation={conversation} live={live} concealed={privacy.hidden} compact className="fill" />
      {!privacy.hidden && line && (
        <p className={hearing ? "heard hearing" : "heard"}><span>{t("floatingHeard")}</span> {line}</p>
      )}
      {waitingManual
        ? <p role="status" className="stage-line pending">{t("floatingPendingManual")}</p>
        : (stage || sessionId !== null) && (
          <div className="floating-status">
            {stage && <p className="stage-line" data-stage={stage}>{t(stage)}</p>}
            {sessionId !== null && <p className={autoOn ? "send-mode on" : "send-mode"}>{t(autoOn ? "floatingAutoOn" : "floatingAutoOff")}</p>}
          </div>
        )}
      <footer className="floating-foot">
        {paused
          ? <button type="button" className="primary" onClick={() => act(resumeCapture)}>{t("localResumeCapture")}</button>
          : <button type="button" disabled={!live && snapshot?.capture !== "recovering"} onClick={() => act(pauseCapture)}>{t("localPause")}</button>}
        <button type="button" className="danger" disabled={!snapshot || snapshot.capture === "idle"} onClick={() => act(stopCapture)}>{t("localFinish")}</button>
        {latest?.error === "quota" && <span className="field-note">{t("localQuotaError")}</span>}
      </footer>
    </main>
  );
}
