import { useEffect, useState, type ReactNode } from "react";
import { LanguagePicker, useLocale } from "../i18n";
import { LOCALE_NAMES, type Locale, type MessageKey } from "../i18n/translations";
import { hideFloating, minimizeWindow, usePrivacy } from "../privacy/privacy";
import {
  ACTIONS, DEFAULT_SHORTCUTS, comboOf, loadShortcuts, saveShortcuts, shortcutProblem, type ShortcutAction,
} from "../privacy/shortcuts";
import { endpointingModes, intentModes, readSpeechEngine, sensitivityLevels, type Settings, type SpeechEngine } from "../assistant/assistant";
import type { SettingsStore } from "../settings/useSettings";
import { useFloatingAppearance } from "../assistant/floatingAppearance";
import { Switch } from "../ui";
import { MaterialControls, ThemeControl } from "../ui/Appearance";
import { PresentingCard } from "./PresentingCard";

const endpointingLabels: Record<Settings["endpointing"], MessageKey> = {
  fast: "endpointingFast", balanced: "endpointingBalanced", accurate: "endpointingAccurate",
};
const sensitivityLabels: Record<Settings["sensitivity"], MessageKey> = {
  low: "sensitivityLow", normal: "sensitivityNormal", high: "sensitivityHigh",
};
const intentLabels: Record<Settings["intentMode"], MessageKey> = {
  strict: "intentStrict", balanced: "intentBalanced", flexible: "intentFlexible",
};
const backendLabels: Record<"cpu" | "cuda" | "vulkan", MessageKey> = {
  cpu: "backendCpu", cuda: "backendCuda", vulkan: "backendVulkan",
};

/** What is installed and what the running session really uses; read-only. */
function EngineStatus({ engine, settings }: { engine: SpeechEngine | null; settings: Settings }) {
  const { t } = useLocale();
  if (!engine) return null;
  const { active } = engine;
  const voice = !settings.voiceModel ? "voiceVolume" : engine.voiceModel ? "voiceActive" : "voiceMissing";
  const build = engine.acceleratedBuild === "cuda" ? "buildCuda" : engine.acceleratedBuild === "vulkan" ? "buildVulkan" : "buildCpuOnly";
  return (
    <dl className="engine-status" aria-label={t("engineTitle")}>
      <dt>{t("engineBuild")}</dt><dd>{t(build)}</dd>
      <dt>{t("engineVoice")}</dt><dd>{t(active ? (active.voiceModel ? "voiceActive" : "voiceVolume") : voice)}</dd>
      <dt>{t("engineModel")}</dt><dd>{active ? active.model : t("engineIdle")}</dd>
      {active && <><dt>{t("engineBackend")}</dt><dd>{t(backendLabels[active.backend])}</dd></>}
    </dl>
  );
}

const softwareTerms = "NestJS, Node.js, TypeScript, PostgreSQL, JWT, JWKS, OAuth, OpenID Connect, React, WebSockets, Docker, Kubernetes, Redis, Scrum";

const shortcutLabels: Record<ShortcutAction, MessageKey> = {
  privacy: "shortcutPrivacy", answer: "shortcutAnswer", pause: "shortcutPause",
  floating: "shortcutFloating", minimize: "shortcutMinimize", legible: "shortcutLegible",
};

function ShortcutEditor() {
  const { t } = useLocale();
  const [shortcuts, setShortcuts] = useState(loadShortcuts);
  const [recording, setRecording] = useState<ShortcutAction | null>(null);
  const [problem, setProblem] = useState<MessageKey | null>(null);
  const apply = (next: typeof shortcuts) => {
    saveShortcuts(next);
    setShortcuts(next);
  };
  return (
    <>
      <p className="field-note">{t("shortcutsHint")}</p>
      <ul className="shortcut-list">
        {ACTIONS.map((action) => (
          <li key={action}>
            <span>{t(shortcutLabels[action])}</span>
            <kbd>{shortcuts[action]}</kbd>
            <button type="button" aria-pressed={recording === action}
              aria-label={t("shortcutChange", { name: t(shortcutLabels[action]) })}
              onClick={() => { setProblem(null); setRecording(action); }}
              onBlur={() => setRecording(null)}
              onKeyDown={(event) => {
                if (recording !== action || event.key === "Tab") return;
                // Escape cancels; modifier keys alone wait for the rest of the combination.
                if (["Control", "Shift", "Alt", "Meta"].includes(event.key)) return;
                event.preventDefault();
                event.stopPropagation();
                if (event.key === "Escape") { setRecording(null); return; }
                const combo = comboOf(event.nativeEvent);
                const issue = shortcutProblem(combo, action, shortcuts);
                setProblem(issue);
                if (!issue && combo) {
                  apply({ ...shortcuts, [action]: combo });
                  setRecording(null);
                }
              }}>
              {t(recording === action ? "shortcutRecord" : "shortcutEdit")}
            </button>
          </li>
        ))}
      </ul>
      {problem && <p role="alert">{t(problem)}</p>}
      <div className="row">
        <button type="button" onClick={() => { setProblem(null); apply(DEFAULT_SHORTCUTS); }}>{t("shortcutReset")}</button>
      </div>
    </>
  );
}

export const SETTINGS_TABS = [
  ["general", "setGeneral"], ["floating", "setFloating"], ["audio", "setAudio"],
  ["ai", "setAi"], ["privacy", "setPrivacy"], ["advanced", "setAdvanced"],
] as const satisfies readonly (readonly [string, MessageKey])[];
export type SettingsTab = (typeof SETTINGS_TABS)[number][0];

/**
 * One section at a time, with the active one marked. `ai` comes from the shell (it shares its connection state);
 * everything shares the one draft and the one save bar. Response style has its own page in the main navigation.
 */
export function SettingsView({ store, locked, about, ai, diagnostics, tab, onTab }: {
  store: SettingsStore; locked: boolean; about: ReactNode; ai: ReactNode; diagnostics: ReactNode;
  tab: SettingsTab; onTab: (tab: SettingsTab) => void;
}) {
  const { t } = useLocale();
  const privacy = usePrivacy();
  const settings = store.draft;
  const appearance = useFloatingAppearance();
  const [engine, setEngine] = useState<SpeechEngine | null>(null);
  useEffect(() => {
    let current = true;
    readSpeechEngine().then((value) => current && setEngine(value), () => {});
    return () => { current = false; };
  }, [locked]);
  return (
    <div className="settings-layout">
      <nav className="settings-nav" aria-label={t("settingsOnThisPage")}>
        <ul>
          {SETTINGS_TABS.map(([id, label]) => (
            <li key={id}><button type="button" aria-current={tab === id ? "page" : undefined} onClick={() => onTab(id)}>{t(label)}</button></li>
          ))}
        </ul>
      </nav>
      <div className="settings-body" key={tab}>
        {tab === "general" && (
          <>
            <section className="card">
              <h2>{t("settingsInterface")}</h2>
              <LanguagePicker />
              <ThemeControl />
              <p className="field-note">{t("appearanceHint")}</p>
            </section>
            <section className="card">
              <h2>{t("shortcutsTitle")}</h2>
              <ShortcutEditor />
            </section>
            <section className="card">
              <h2>{t("settingsAbout")}</h2>
              {about}
            </section>
          </>
        )}
        {tab === "floating" && (
          <>
            <section className="card">
              <h2>{t("setFloating")}</h2>
              <MaterialControls appearance={appearance} />
            </section>
            <PresentingCard />
          </>
        )}
        {tab === "audio" && settings && (
          <section className="card">
            <h2>{t("setAudio")}</h2>
            <fieldset className="plain" disabled={locked || store.busy}>
              <legend className="visually-hidden">{t("setAudio")}</legend>
              <label className="stacked">{t("localSpeechLanguage")}
                <select value={settings.speechLanguage}
                  onChange={(event) => store.update("speechLanguage", event.target.value as Locale)}>
                  {Object.entries(LOCALE_NAMES).map(([code, name]) => <option key={code} value={code}>{name}</option>)}
                </select>
              </label>
              <label className="stacked">{t("glossary")}
                <textarea rows={3} maxLength={2000} value={settings.glossary} placeholder={t("glossaryPlaceholder")}
                  onChange={(event) => store.update("glossary", event.target.value)} />
              </label>
              <p className="field-note">{t("glossaryHint")}</p>
              <div className="row">
                <button type="button" disabled={settings.glossary.includes(softwareTerms)}
                  onClick={() => store.update("glossary", [settings.glossary.trim(), softwareTerms].filter(Boolean).join(", "))}>
                  {t("glossaryAddSoftware")}
                </button>
              </div>
              <Switch label={t("contextVocabulary")} checked={settings.contextVocabulary}
                onChange={(checked) => store.update("contextVocabulary", checked)} />
            </fieldset>
          </section>
        )}
        {tab === "ai" && (
          <section className="card">
            <h2>{t("setAi")}</h2>
            {ai}
          </section>
        )}
        {tab === "privacy" && (
          <section className="card">
            <h2>{t("setPrivacy")}</h2>
            <Switch label={t("privacyMode")} checked={privacy.hidden} onChange={privacy.toggle} />
            <p className="field-note">{t("privacyModeHint")}</p>
            <div className="row">
              <button type="button" onClick={hideFloating}>{t("hideFloating")}</button>
              <button type="button" onClick={minimizeWindow}>{t("minimize")}</button>
            </div>
            <p className="field-note">{t("privacyPauseNote")}</p>
            <p className="field-note">{t("privacySharingNote")}</p>
          </section>
        )}
        {tab === "advanced" && (
          <>
            {settings && (
              <section className="card speech-settings">
                <h2>{t("advEngine")}</h2>
                <fieldset className="plain" disabled={locked || store.busy}>
                  <legend className="visually-hidden">{t("advEngine")}</legend>
                  <div className="field-grid">
                    <label className="stacked">{t("speechModelInstalled")}
                      <select value={engine?.models.some((model) => model.path === settings.modelPath) ? settings.modelPath : settings.modelPath ? "custom" : ""}
                        onChange={(event) => event.target.value !== "custom" && store.update("modelPath", event.target.value)}>
                        <option value="">{t("speechModelDefault")}</option>
                        {engine?.models.map((model) => (
                          <option key={model.path} value={model.path}>{model.name} ({Math.round(model.bytes / 2 ** 20)} MB)</option>
                        ))}
                        <option value="custom" hidden={!settings.modelPath || engine?.models.some((model) => model.path === settings.modelPath)}>{t("speechModelCustom")}</option>
                      </select>
                    </label>
                    <label className="stacked">{t("localModelPath")}
                      <input value={settings.modelPath} placeholder="ggml-base.bin" maxLength={2048}
                        onChange={(event) => store.update("modelPath", event.target.value)} />
                    </label>
                  </div>
                  <p className="field-note">{t("localModelHint")}</p>
                  <label className="stacked">{t("endpointing")}
                    <select value={settings.endpointing}
                      onChange={(event) => store.update("endpointing", event.target.value as Settings["endpointing"])}>
                      {endpointingModes.map((mode) => <option key={mode} value={mode}>{t(endpointingLabels[mode])}</option>)}
                    </select>
                  </label>
                  <p className="field-note">{t("endpointingHint")}</p>
                  <Switch label={t("voiceModelSwitch")} checked={settings.voiceModel}
                    onChange={(checked) => store.update("voiceModel", checked)} />
                  <label className="stacked">{t("sensitivity")}
                    <select value={settings.sensitivity}
                      onChange={(event) => store.update("sensitivity", event.target.value as Settings["sensitivity"])}>
                      {sensitivityLevels.map((level) => <option key={level} value={level}>{t(sensitivityLabels[level])}</option>)}
                    </select>
                  </label>
                  <label className="stacked">{t("accelerator")}
                    <select value={settings.accelerator}
                      onChange={(event) => store.update("accelerator", event.target.value as Settings["accelerator"])}>
                      <option value="auto">{t("acceleratorAuto")}</option>
                      <option value="cpu">{t("acceleratorCpu")}</option>
                    </select>
                  </label>
                  <EngineStatus engine={engine} settings={settings} />
                  <label className="stacked">{t("intentMode")}
                    <select value={settings.intentMode}
                      onChange={(event) => store.update("intentMode", event.target.value as Settings["intentMode"])}>
                      {intentModes.map((mode) => <option key={mode} value={mode}>{t(intentLabels[mode])}</option>)}
                    </select>
                  </label>
                  <p className="field-note">{t("intentHint")}</p>
                </fieldset>
              </section>
            )}
            <details className="card diagnostics">
              <summary>{t("advDiagnostics")}</summary>
              <p className="field-note">{t("advDiagnosticsHint")}</p>
              {diagnostics}
            </details>
          </>
        )}
      </div>
    </div>
  );
}
