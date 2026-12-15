import { Fragment, useEffect, useRef, useState, type ReactNode } from "react";
import { captureLabel, shortCaptureLabel, togglePause } from "../assistant/FloatingAssistant";
import { LiveAssistant } from "../assistant/LiveAssistant";
import { TestAi } from "../assistant/TestAi";
import { chatGptAccount, latestExchange, noConversation, providerReady, useSnapshot, type ChatGptView } from "../assistant/assistant";
import { ConversationPanel } from "../assistant/ConversationPanel";
import { CapturePanel } from "../audio/CapturePanel";
import type { DeviceSelection } from "../audio/outputDevices";
import { useLibrary } from "../documents/useLibrary";
import { StorageRecovery } from "./StorageRecovery";
import { SessionDiagnostics } from "../assistant/SessionDiagnostics";
import { useLocale } from "../i18n";
import type { MessageKey } from "../i18n/translations";
import { minimizeWindow, setWindowTitle, toggleFloating, usePrivacy } from "../privacy/privacy";
import { Icon } from "../ui";
import { useShortcuts } from "../privacy/shortcuts";
import { useSettings } from "../settings/useSettings";
import { TitleBar } from "./TitleBar";
import { ConnectionsView } from "../views/ConnectionsView";
import { ContextView } from "../views/ContextView";
import { InstructionsView, instructionsTooLong } from "../views/InstructionsView";
import { SettingsView, type SettingsTab } from "../views/SettingsView";
import { HomeSetup, type Go, type SendMode } from "./HomeSetup";
import { Onboarding } from "./Onboarding";
import { loadOnboardingProgress, saveOnboardingProgress, type OnboardingProgress } from "./onboardingProgress";
import { SaveBar } from "./SaveBar";

// Settings is the one secondary destination: the AI connection, the engine and the window live there.
const SECTIONS = [
  ["home", "navHome"],
  ["profile", "localMyInformation"],
  ["job", "localJobContext"],
  ["responses", "navResponses"],
  ["settings", "navSettings"],
] as const satisfies readonly (readonly [string, MessageKey])[];
type Section = (typeof SECTIONS)[number][0];

export function Shell({ about, firstRun, choosingLanguage, onChooseLanguage }: {
  about: ReactNode; firstRun: boolean; choosingLanguage: boolean; onChooseLanguage: () => void;
}) {
  const { t } = useLocale();
  const privacy = usePrivacy();
  const store = useSettings();
  const library = useLibrary();
  const [section, setSection] = useState<Section>("home");
  const [settingsTab, setSettingsTab] = useState<SettingsTab>("general");
  const [onboardingProgress, setOnboardingProgress] = useState(loadOnboardingProgress);
  const onboarding = onboardingProgress !== "complete";
  const completingOnboarding = useRef(false);
  const homeHeading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    if (!onboarding && completingOnboarding.current) homeHeading.current?.focus();
  }, [onboarding]);
  const [selection, setSelection] = useState<DeviceSelection>({ kind: "systemDefault" });
  const [capturing, setCapturing] = useState(false);
  const [chat, setChat] = useState<ChatGptView | null>(null);
  const [chatBusy, setChatBusy] = useState(false);
  const [pin, setPin] = useState(false);
  // The saved preference is the mode a new session starts in; Home can change it for the next session only.
  // Pressing Start assistance is what authorizes the mode shown, for that session.
  const [sendOverride, setSendOverride] = useState<SendMode | null>(null);
  const [overrideKey, setOverrideKey] = useState("");
  const [sessionAuto, setSessionAuto] = useState(false);
  const { snapshot, disconnected } = useSnapshot(capturing || section === "settings" || onboarding);
  const capture = snapshot?.capture ?? "idle";
  const live = capture === "capturing";
  const paused = capture === "paused";
  // Recovering and failed sessions keep their answer, transcript and locked settings.
  const inSession = capturing && capture !== "idle";
  const settings = store.effective;
  // The headline follows what is saved, not an edit in progress.
  const savedReady = providerReady(store.saved, chat);
  // A finished session's conversation stays here to be read until it is cleared or replaced.
  const conversation = snapshot?.conversation ?? noConversation;
  const reviewing = !inSession && conversation.exchanges.length > 0;
  const savedAuto = Boolean(store.saved?.autoSend);
  // A change made on Home applies to the next session only. It is dropped when the saved preference or the provider changes,
  // and once a session is live; a failed start keeps it, so the next press authorizes what the user chose.
  const overrideScope = `${savedAuto}|${savedReady}|${live}`;
  if (overrideKey !== overrideScope) { setOverrideKey(overrideScope); setSendOverride(null); }
  const nextSend: SendMode = !savedReady ? "manual" : sendOverride ?? (savedAuto ? "auto" : "manual");

  // A failed ChatGPT request can change the account state (quota, expiry, revocation).
  // Keyed by request, so that two failures with the same code both refresh.
  const chatFailure = [latestExchange(snapshot?.conversation ?? noConversation), snapshot?.testAnswer]
    .map((answer) => (answer?.error ? answer.requestId : ""))
    .join();
  const provider = store.saved?.provider;
  useEffect(() => {
    if (provider !== "chatgpt") return;
    let current = true;
    void chatGptAccount({ action: "view" }).then((view) => {
      if (current && view) setChat(view);
    }).catch(() => {});
    return () => { current = false; };
  }, [chatFailure, provider]);

  // The taskbar shows that audio is being captured, even while Vozvi is minimized.
  const title = live ? `● ${t("captureActive")} — Vozvi` : "Vozvi";
  useEffect(() => { setWindowTitle(title); }, [title]);

  // A file dropped outside a drop area must not replace the application with the file.
  useEffect(() => {
    const block = (event: DragEvent) => event.preventDefault();
    window.addEventListener("dragover", block);
    window.addEventListener("drop", block);
    return () => {
      window.removeEventListener("dragover", block);
      window.removeEventListener("drop", block);
    };
  }, []);

  useShortcuts({
    privacy: privacy.toggle,
    pause: () => void togglePause().catch(() => {}),
    floating: () => toggleFloating(pin),
    minimize: minimizeWindow,
    answer: () => document.querySelector<HTMLButtonElement>(".view:not([hidden]) :is(.answer-card, .conversation-card) .card-head button")?.click(),
  });

  const documents = library.documents;
  const go: Go = (target, tab) => {
    if (tab) setSettingsTab(tab);
    setSection(target);
  };
  const saveBlocked = capturing || chatBusy || (store.draft !== null && instructionsTooLong(store.draft));
  const connection = (
    <ConnectionsView store={store} chat={chat} onChat={setChat} onChatBusy={setChatBusy} chatBusy={chatBusy}
      locked={inSession} lastTest={snapshot?.testAnswer ?? null} />
  );

  const advanceOnboarding = (progress: OnboardingProgress) => {
    saveOnboardingProgress(progress);
    completingOnboarding.current = progress === "complete";
    setOnboardingProgress(progress);
  };

  if (onboardingProgress !== "complete") {
    return (
      <Onboarding store={store} library={library} chat={chat} onChat={setChat} onChatBusy={setChatBusy} chatBusy={chatBusy}
        lastTest={snapshot?.testAnswer ?? null} choosingLanguage={choosingLanguage}
        onChooseLanguage={onChooseLanguage} firstRun={firstRun} step={onboardingProgress}
        onStepChange={advanceOnboarding} onDone={() => advanceOnboarding("complete")} />
    );
  }

  return (
    <div className="app">
      <TitleBar>
        <p role="status" className={live ? "pill live" : paused ? "pill paused" : "pill"} title={t(captureLabel(capture))}>
          <span className="long">{t(captureLabel(capture))}</span>
          <span className="short" aria-hidden="true">{t(shortCaptureLabel(capture))}</span>
        </p>
        <button type="button" className="icon-only" aria-pressed={privacy.hidden} aria-label={t("privacyMode")} title={t("privacyMode")} onClick={privacy.toggle}>
          <Icon name={privacy.hidden ? "eyeOff" : "eye"} />
        </button>
      </TitleBar>
      <div className="frame">
        <aside className="sidebar">
          <nav aria-label={t("navLabel")}>
            {SECTIONS.map(([id, label]) => (
              <Fragment key={id}>
                {id === "settings" && inSession && section !== "home" && (
                  <button type="button" className="return-session" onClick={() => setSection("home")}>{t("returnToSession")}</button>
                )}
                <button type="button" className={id === "settings" ? "secondary" : undefined}
                  aria-current={section === id ? "page" : undefined} onClick={() => setSection(id)}>
                  <span>{t(label)}</span>
                </button>
              </Fragment>
            ))}
          </nav>
        </aside>
        <main className="main">
        <div className="sheet">
        <div className="content">
          <h1 ref={homeHeading} tabIndex={-1} className={section === "home" ? "visually-hidden" : "page-title"}>{t(SECTIONS.find(([id]) => id === section)![1])}</h1>
          <StorageRecovery check={`${store.error}|${library.error}`} onRecovered={() => { store.load(); library.reload(); }} />
          {!store.draft && (store.error
            ? <button type="button" onClick={store.load}>{t("localRetry")}</button>
            : <p role="status">{t("loading")}</p>)}

          <div className={inSession ? "view home in-session" : "view home"} hidden={section !== "home"}>
            <CapturePanel selection={selection} onActiveChange={setCapturing} assist startDisabled={!settings || chatBusy}
              replacesConversation={reviewing} title={store.error ? "homeTitleProblem" : savedReady ? "homeHeadline" : "homeTitleSetup"}
              onStart={() => setSessionAuto(nextSend === "auto")} startNote={nextSend === "auto" ? "startAutoNote" : undefined}
              connect={store.saved && !savedReady && !store.error ? () => go("settings", "ai") : undefined} />
            {reviewing && <ConversationPanel conversation={conversation} live={false} />}
            <div className="home-setup" hidden={capturing}>
              <HomeSetup store={store} documents={documents} chat={chat} selection={selection} onSelection={setSelection}
                capturing={capturing} sendMode={nextSend} onSendMode={setSendOverride} go={go} />
            </div>
            <div className="live-wrap" hidden={!inSession}>
              <LiveAssistant snapshot={snapshot} disconnected={disconnected} settings={settings} chat={chat}
                documents={documents} pin={pin} onPin={setPin} autoConfirmed={sessionAuto}
                onFixConnection={() => go("settings", "ai")} />
            </div>
          </div>

          {(["profile", "job"] as const).map((category) => (
            <div className="view" hidden={section !== category} key={category}>
              <ContextView category={category} store={store} library={library} locked={inSession} />
            </div>
          ))}
          <div className="view" hidden={section !== "responses"}>
            <InstructionsView store={store} locked={inSession} />
          </div>
          <div className="view" hidden={section !== "settings"}>
            <SettingsView store={store} locked={inSession} about={about} tab={settingsTab} onTab={setSettingsTab} ai={connection}
              diagnostics={<>
                <SessionDiagnostics snapshot={snapshot} settings={settings} live={capturing && !disconnected} />
                <TestAi snapshot={snapshot} settings={settings} chat={chat} documents={documents}
                  disabled={capturing || disconnected || chatBusy} />
              </>} />
          </div>
        </div>

        <SaveBar store={store} blocked={saveBlocked} capturing={capturing} />
        </div>
        </main>
      </div>
    </div>
  );
}
