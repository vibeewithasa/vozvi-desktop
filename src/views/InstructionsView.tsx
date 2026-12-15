import { INSTRUCTIONS_BYTES, answerLengths, answerStyles, type Settings } from "../assistant/assistant";
import { useLocale } from "../i18n";
import { LOCALE_NAMES, type MessageKey } from "../i18n/translations";
import { usePrivacy } from "../privacy/privacy";
import type { SettingsStore } from "../settings/useSettings";
import { Switch } from "../ui";

export const styleLabels: Record<Settings["answerStyle"], MessageKey> = {
  natural: "localNatural", concise: "localConcise", keyPoints: "localKeyPoints",
  technical: "localTechnical", star: "localStar", custom: "localCustom",
};
const styleHints: Record<Settings["answerStyle"], MessageKey> = {
  natural: "hintNatural", concise: "hintConcise", keyPoints: "hintKeyPoints",
  technical: "hintTechnical", star: "hintStar", custom: "hintCustom",
};
export const lengthLabels: Record<Settings["answerLength"], MessageKey> = {
  short: "localShort", medium: "localMedium", long: "localLong",
};

export const instructionsTooLong = (settings: Settings) =>
  new TextEncoder().encode(settings.custom.text).length > INSTRUCTIONS_BYTES;

/** Response style: how answers sound, when questions are sent by default, and the advanced custom prompt. */
export function InstructionsView({ store, locked }: { store: SettingsStore; locked: boolean }) {
  const { t } = useLocale();
  const privacy = usePrivacy();
  const settings = store.draft;
  if (!settings) return null;
  const bytes = new TextEncoder().encode(settings.custom.text).length;
  const tooLong = bytes > INSTRUCTIONS_BYTES;
  const custom = (value: Partial<Settings["custom"]>) => store.update("custom", { ...settings.custom, ...value });
  return (
    <fieldset className="plain" disabled={locked || store.busy}>
      <legend className="visually-hidden">{t("navResponses")}</legend>
      {locked && <p className="notice">{t("localSettingsLocked")}</p>}
      <section className="card">
        <h2>{t("localPreferences")}</h2>
        <p className="field-note">{t("respHint")}</p>
        <fieldset className="plain">
          <legend>{t("localStyle")}</legend>
          <div className="choices">
            {answerStyles.map((style) => (
              <label key={style} className="choice">
                <input type="radio" name="style" value={style} checked={settings.answerStyle === style}
                  aria-label={t(styleLabels[style])} aria-describedby={`style-${style}`}
                  onChange={() => store.update("answerStyle", style)} />
                <span>{t(styleLabels[style])}</span>
                <small id={`style-${style}`}>{t(styleHints[style])}</small>
              </label>
            ))}
          </div>
        </fieldset>
        <div className="field-grid">
          <label className="stacked">{t("localLength")}
            <select value={settings.answerLength}
              onChange={(event) => store.update("answerLength", event.target.value as Settings["answerLength"])}>
              {answerLengths.map((length) => <option key={length} value={length}>{t(lengthLabels[length])}</option>)}
            </select>
          </label>
          <label className="stacked">{t("localAnswerLanguage")}
            <select value={settings.answerLanguage}
              onChange={(event) => store.update("answerLanguage", event.target.value as Settings["answerLanguage"])}>
              <option value="auto">{t("localAutomatic")}</option>
              {Object.entries(LOCALE_NAMES).map(([code, name]) => <option key={code} value={code}>{name}</option>)}
            </select>
          </label>
        </div>
        <p className="field-note">{t("respLanguageNote")}</p>
        <div className="row">
          <button type="button" onClick={() => {
            store.update("answerStyle", "natural");
            store.update("answerLength", "medium");
            store.update("answerLanguage", "auto");
          }}>{t("restorePreferences")}</button>
        </div>
      </section>
      <section className="card">
        <h2>{t("sendTitle")}</h2>
        <Switch label={t("autoSendDefault")} checked={settings.autoSend} onChange={(checked) => store.update("autoSend", checked)} />
        <p className="field-note">{t("autoSendDefaultNote")}</p>
        <p className="field-note">{t("localAutoConsent")}</p>
      </section>
      <details className="card" open={settings.custom.enabled || Boolean(settings.custom.text)}>
        <summary>{t("respCustomAdvanced")}</summary>
        <div className="card">
          <Switch label={t("localEnableCustom")} checked={settings.custom.enabled} onChange={(enabled) => custom({ enabled })} />
          {privacy.hidden ? <p className="empty">{t("privacyHidden")}</p> : (
            <textarea className="editor" rows={9} value={settings.custom.text} aria-label={t("localCustomEditor")}
              aria-describedby="instructions-guidance" aria-invalid={tooLong} placeholder={t("instructionsExample")}
              onChange={(event) => custom({ text: event.target.value })} />
          )}
          <p className="field-note" id="instructions-guidance">{t("localInstructionPriority")}</p>
          <div className="row">
            <span className={tooLong ? "error-text" : "field-note"} role={tooLong ? "alert" : undefined}>
              {t("localInstructionBytes", { count: bytes, max: INSTRUCTIONS_BYTES })}
            </span>
            <button type="button" disabled={!settings.custom.text} onClick={() => custom({ text: "" })}>{t("localClearInstructions")}</button>
            <button type="button" disabled={!settings.custom.enabled && !settings.custom.text}
              onClick={() => store.update("custom", { enabled: false, text: "" })}>{t("localRestoreInstructions")}</button>
          </div>
        </div>
      </details>
    </fieldset>
  );
}
