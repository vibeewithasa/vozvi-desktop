import { providerReady, type ChatGptView } from "../assistant/assistant";
import { useLocale } from "../i18n";
import { LOCALE_NAMES, type Locale } from "../i18n/translations";
import { OutputDevicePicker } from "../audio/OutputDevicePicker";
import type { DeviceSelection } from "../audio/outputDevices";
import type { SettingsStore } from "../settings/useSettings";
import { Segmented, Switch } from "../ui";
import { lengthLabels, styleLabels } from "../views/InstructionsView";
import type { SettingsTab } from "../views/SettingsView";

export type Go = (section: "profile" | "job" | "responses" | "settings", tab?: SettingsTab) => void;
export type SendMode = "manual" | "auto";

/**
 * What a session will use, one row each, and the one place to change it before starting. The switches write the
 * same settings as the profile and vacancy pages, so both stay in step. Nothing here starts listening.
 */
export function HomeSetup({ store, documents, chat, selection, onSelection, capturing, sendMode, onSendMode, go }: {
  store: SettingsStore;
  documents: { category: string; enabled: boolean }[];
  chat: ChatGptView | null;
  selection: DeviceSelection;
  onSelection: (selection: DeviceSelection) => void;
  capturing: boolean;
  /** How the next session sends questions: the saved preference unless changed here. Starting authorizes it. */
  sendMode: SendMode;
  onSendMode: (mode: SendMode) => void;
  go: Go;
}) {
  const { t } = useLocale();
  const saved = store.saved;
  if (!saved) return null;
  const ready = providerReady(saved, chat);
  const busy = store.dirty || store.busy || capturing;
  const model = saved.provider === "chatgpt" ? chat?.models.find((item) => item.slug === chat.model)?.displayName ?? chat?.model : saved.model;
  const context = (category: "profile" | "job") => {
    const profile = category === "profile";
    const typed = Object.values(profile ? saved.profile : saved.job).some((text) => text.trim());
    const count = documents.filter((entry) => entry.category === category && entry.enabled).length;
    return {
      has: typed || count > 0,
      summary: t("homeContextShort", { documents: count, typed: t(typed ? "homeTyped" : "homeNoTyped") }),
      shared: profile ? saved.shareProfile : saved.shareJob,
      key: profile ? "shareProfile" : "shareJob",
    } as const;
  };
  const contexts = [
    ["profile", "homeUseProfile", context("profile"), "homeAdd"],
    ["job", "homeUseVacancy", context("job"), "homeOptional"],
  ] as const;
  const listening = selection.kind === "systemDefault" ? t("systemDefaultOption")
    : selection.kind === "communicationsDefault" ? t("communicationsDefaultOption") : t("homeAudioSelected");
  return (
    <section className="card setup" aria-label={t("homeSetup")}>
      <ul className="setup-list">
        <li>
          <div className="setup-main">
            <span className="setup-label">{t("homeRowAi")}</span>
            <span className={ready ? "setup-value" : "setup-value warn-text"}>
              {ready ? `${saved.provider === "chatgpt" ? "ChatGPT" : t("chatApiConnection")}${model ? ` · ${model}` : ""}` : t("homeAiMissing")}
            </span>
            {!ready && <span className="field-note">{t("homeNoAiNote")}</span>}
          </div>
          {ready && (
            <button type="button" disabled={capturing} aria-label={t("homeEdit", { name: t("homeRowAi") })}
              onClick={() => go("settings", "ai")}>{t("homeChange")}</button>
          )}
        </li>
        <li>
          <div className="setup-main">
            <span className="setup-label">{t("homeRowStyle")}</span>
            <span className="setup-value">{t(styleLabels[saved.answerStyle])} · {t(lengthLabels[saved.answerLength])}</span>
          </div>
          <button type="button" aria-label={t("homeEdit", { name: t("homeRowStyle") })} onClick={() => go("responses")}>{t("homeChange")}</button>
        </li>
        {ready && (
          <li className="send-mode">
            <div className="setup-main">
              <span className="setup-label">{t("homeRowSend")}</span>
              <Segmented label={t("sendModeLabel")} value={sendMode} disabled={capturing} onChange={onSendMode}
                options={[["manual", t("sendModeManual")], ["auto", t("sendModeAuto")]] as const} />
              <span className="field-note" role="status">{t(sendMode === "auto" ? "homeSendAutoNote" : "homeSendManualNote")}</span>
            </div>
            <button type="button" disabled={capturing} aria-label={t("homeEdit", { name: t("homeRowSend") })}
              onClick={() => go("responses")}>{t("homeSendSetDefault")}</button>
          </li>
        )}
        {contexts.map(([target, label, info, empty]) => (
          <li key={target}>
            <div className="setup-main">
              {info.has
                ? <Switch label={t(label)} checked={info.shared} disabled={busy}
                    onChange={(checked) => void store.save({ ...saved, [info.key]: checked })} />
                : <span className="setup-label">{t(label)}</span>}
              <span className="setup-value">{info.has ? info.summary : t("homeNothingYet")}</span>
            </div>
            {!info.has && <button type="button" onClick={() => go(target)}>{t(empty)}</button>}
          </li>
        ))}
        <li>
          <label className="setup-main">
            <span className="setup-label">{t("localSpeechLanguage")}</span>
            <select value={saved.speechLanguage} disabled={busy}
              onChange={(event) => void store.save({ ...saved, speechLanguage: event.target.value as Locale })}>
              {Object.entries(LOCALE_NAMES).map(([code, name]) => <option key={code} value={code}>{name}</option>)}
            </select>
          </label>
        </li>
        <li>
          <details className="setup-listen">
            <summary>
              <span className="setup-main"><span className="setup-label">{t("homeRowListen")}</span><span className="setup-value">{listening}</span></span>
              <span className="setup-change">{t("homeChange")}</span>
            </summary>
            <OutputDevicePicker selection={selection} onSelectionChange={onSelection} disabled={capturing} />
          </details>
        </li>
      </ul>
    </section>
  );
}
