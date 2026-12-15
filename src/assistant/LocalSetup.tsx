import { useEffect, useState, type FormEvent } from "react";
import { useLocale } from "../i18n";
import { LOCALE_NAMES, type Locale, type MessageKey } from "../i18n/translations";
import { ChatGptConnection } from "./ChatGptConnection";
import {
  INSTRUCTIONS_BYTES, answerLengths, answerStyles, emptyJob, emptyProfile, jobFields,
  localError, profileFields, readSettings, saveSettings, type ChatGptView, type Settings, type SettingsView,
} from "./assistant";

const profileLabels: Record<(typeof profileFields)[number], MessageKey> = {
  about: "localAbout", experience: "localExperience", technologies: "localTechnologies",
  projects: "localProjects", education: "localEducation", certifications: "localCertifications",
  skills: "localSkills", achievements: "localAchievements", resume: "localResume", additional: "localAdditional",
};

const jobLabels: Record<(typeof jobFields)[number], MessageKey> = {
  title: "localJobTitle", company: "localCompany", description: "localVacancy",
  requirements: "localRequirements", responsibilities: "localResponsibilities",
  technologies: "localJobTech", companyInfo: "localCompanyInfo", notes: "localAdditional",
};

const styleLabels: Record<Settings["answerStyle"], MessageKey> = {
  natural: "localNatural", concise: "localConcise", keyPoints: "localKeyPoints",
  technical: "localTechnical", star: "localStar", custom: "localCustom",
};

const lengthLabels: Record<Settings["answerLength"], MessageKey> = {
  short: "localShort", medium: "localMedium", long: "localLong",
};

function TextFields<K extends string>({ fields, values, labels, update }: {
  fields: readonly K[];
  values: Record<K, string>;
  labels: Record<K, MessageKey>;
  update: (field: K, value: string) => void;
}) {
  const { t } = useLocale();
  return fields.map((field) => (
    <label key={field}>{t(labels[field])}
      <textarea rows={field === "resume" || field === "description" ? 7 : 3} value={values[field]}
        onChange={(event) => update(field, event.target.value)} />
    </label>
  ));
}

export function LocalSetup({ active, onSettings, chat, onChat, chatBusy, onChatBusy }: {
  active: boolean;
  onSettings: (settings: Settings | null) => void;
  chat: ChatGptView | null;
  onChat: (view: ChatGptView | null) => void;
  chatBusy: boolean;
  onChatBusy: (busy: boolean) => void;
}) {
  const { t } = useLocale();
  const [view, setView] = useState<SettingsView | null>(null);
  const [credential, setCredential] = useState("");
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<MessageKey | null>(null);
  const [error, setError] = useState<MessageKey | null>(null);
  const [reload, setReload] = useState(0);

  useEffect(() => {
    let live = true;
    readSettings().then((loaded) => {
      if (live && loaded) {
        setView(loaded);
        onSettings(loaded.settings);
      }
    }).catch(() => {
      if (live) setError("localSettingsError");
    });
    return () => { live = false; };
  }, [onSettings, reload]);

  const dirty = note === "localUnsaved";
  const byteCount = new TextEncoder().encode(view?.settings.custom.text ?? "").length;
  const instructionsTooLong = byteCount > INSTRUCTIONS_BYTES;
  const markDirty = () => {
    setNote("localUnsaved");
    onSettings(null);
  };
  const update = <K extends keyof Settings>(key: K, value: Settings[K]) => {
    setView((previous) => previous && ({ ...previous, settings: { ...previous.settings, [key]: value } }));
    markDirty();
  };

  const save = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!view || busy || active || chatBusy || instructionsTooLong) return;
    const action = (event.nativeEvent as SubmitEvent).submitter?.getAttribute("value");
    const settings = action === "delete-profile"
      ? { ...view.settings, profile: emptyProfile, shareProfile: false }
      : action === "delete-job" ? { ...view.settings, job: emptyJob, shareJob: false } : view.settings;
    setBusy(true);
    onSettings(null);
    setError(null);
    try {
      const saved = await saveSettings(settings, credential, action === "forget-key");
      setView(saved);
      onSettings(saved.settings);
      setCredential("");
      setNote(action === "delete-profile" ? "localProfileDeleted" : action === "delete-job" ? "localJobDeleted" : "localSaved");
    } catch (reason) {
      setError(localError(reason));
    } finally {
      setBusy(false);
    }
  };

  const settings = view?.settings;

  return (
    <details className="utility-card setup">
      <summary>{t("localSetup")}</summary>
      {!settings && (error
        ? <button type="button" onClick={() => { setError(null); setReload(reload + 1); }}>{t("localRetry")}</button>
        : <p role="status">{t("loading")}</p>)}
      {active && <p>{t("localSettingsLocked")}</p>}
      {settings && view && (
        <form onSubmit={(event) => void save(event)}>
          <details className="setup-group profile">
            <summary>{t("localMyInformation")}</summary>
            <fieldset disabled={busy || active}>
              <legend className="visually-hidden">{t("localMyInformation")}</legend>
              <p className="field-note">{t("localPrivateEditor")}</p>
              <div className="context-fields">
                <TextFields fields={["about", "resume"]} values={settings.profile} labels={profileLabels}
                  update={(field, value) => update("profile", { ...settings.profile, [field]: value })} />
              </div>
              <details className="setup-extra">
                <summary>{t("localMoreProfile")}</summary>
                <div className="field-grid">
                  <TextFields fields={profileFields.filter((field) => field !== "about" && field !== "resume")}
                    values={settings.profile} labels={profileLabels}
                    update={(field, value) => update("profile", { ...settings.profile, [field]: value })} />
                </div>
              </details>
              <label className="checkbox">
                <input type="checkbox" checked={settings.shareProfile}
                  onChange={(event) => update("shareProfile", event.target.checked)} />
                {t("localShareMyInfo")}
              </label>
              <button type="submit" value="delete-profile" disabled={dirty}>{t("localDeleteProfile")}</button>
            </fieldset>
          </details>
          <details className="setup-group job-context">
            <summary>{t("localJobContext")}</summary>
            <fieldset disabled={busy || active}>
              <legend className="visually-hidden">{t("localJobContext")}</legend>
              <div className="field-grid">
                <TextFields fields={["title", "company"]} values={settings.job} labels={jobLabels}
                  update={(field, value) => update("job", { ...settings.job, [field]: value })} />
              </div>
              <div className="context-fields">
                <TextFields fields={["description"]} values={settings.job} labels={jobLabels}
                  update={(field, value) => update("job", { ...settings.job, [field]: value })} />
              </div>
              <details className="setup-extra">
                <summary>{t("localMoreJob")}</summary>
                <div className="field-grid">
                  <TextFields fields={jobFields.filter((field) => !["title", "company", "description"].includes(field))}
                    values={settings.job} labels={jobLabels}
                    update={(field, value) => update("job", { ...settings.job, [field]: value })} />
                </div>
              </details>
              <label className="checkbox">
                <input type="checkbox" checked={settings.shareJob} onChange={(event) => update("shareJob", event.target.checked)} />
                {t("localShareJob")}
              </label>
              <button type="submit" value="delete-job" disabled={dirty}>{t("localDeleteJob")}</button>
            </fieldset>
          </details>
          <details className="setup-group instructions">
            <summary>{t("localInstructions")}</summary>
            <fieldset disabled={busy || active}>
              <legend className="visually-hidden">{t("localInstructions")}</legend>
              <label className="checkbox">
                <input type="checkbox" checked={settings.custom.enabled}
                  onChange={(event) => update("custom", { ...settings.custom, enabled: event.target.checked })} />
                {t("localEnableCustom")}
              </label>
              <div className="context-fields">
                <label>{t("localCustomEditor")}
                  <textarea rows={8} value={settings.custom.text} aria-describedby="instructions-guidance"
                    aria-invalid={instructionsTooLong}
                    onChange={(event) => update("custom", { ...settings.custom, text: event.target.value })} />
                </label>
              </div>
              <p className="field-note" id="instructions-guidance">{t("localInstructionPriority")}</p>
              <p className="field-note" role={instructionsTooLong ? "alert" : undefined}>
                {t("localInstructionBytes", { count: byteCount, max: INSTRUCTIONS_BYTES })}
              </p>
              <div className="assistant-actions">
                <button type="button" disabled={!settings.custom.text}
                  onClick={() => update("custom", { ...settings.custom, text: "" })}>{t("localClearInstructions")}</button>
                <button type="button" disabled={!settings.custom.enabled && !settings.custom.text}
                  onClick={() => update("custom", { enabled: false, text: "" })}>{t("localRestoreInstructions")}</button>
              </div>
            </fieldset>
          </details>
          <details className="setup-group preferences">
            <summary>{t("localPreferences")}</summary>
            <fieldset className="field-grid" disabled={busy || active}>
              <legend className="visually-hidden">{t("localPreferences")}</legend>
              <label>{t("localStyle")}
                <select value={settings.answerStyle}
                  onChange={(event) => update("answerStyle", event.target.value as Settings["answerStyle"])}>
                  {answerStyles.map((style) => <option key={style} value={style}>{t(styleLabels[style])}</option>)}
                </select>
              </label>
              <label>{t("localLength")}
                <select value={settings.answerLength}
                  onChange={(event) => update("answerLength", event.target.value as Settings["answerLength"])}>
                  {answerLengths.map((length) => <option key={length} value={length}>{t(lengthLabels[length])}</option>)}
                </select>
              </label>
              <label>{t("localAnswerLanguage")}
                <select value={settings.answerLanguage}
                  onChange={(event) => update("answerLanguage", event.target.value as Settings["answerLanguage"])}>
                  <option value="auto">{t("localAutomatic")}</option>
                  {Object.entries(LOCALE_NAMES).map(([code, name]) => <option key={code} value={code}>{name}</option>)}
                </select>
              </label>
            </fieldset>
          </details>
          <details className="setup-group connection">
            <summary>{t("localConnection")}</summary>
            <fieldset disabled={busy || active || chatBusy}>
              <legend className="visually-hidden">{t("localConnection")}</legend>
              <label className="connection-field">{t("chatProvider")}
                <select value={settings.provider ?? "api"} onChange={(event) => {
                  update("provider", event.target.value === "chatgpt" ? "chatgpt" : "api");
                }}>
                  <option value="api">{t("chatApiConnection")}</option>
                  <option value="chatgpt">ChatGPT</option>
                </select>
              </label>
            </fieldset>
            {settings.provider === "chatgpt" ? (
              <ChatGptConnection disabled={busy || active} view={chat} onView={onChat} onBusy={onChatBusy} />
            ) : (
              <fieldset disabled={busy || active || chatBusy}>
              <legend className="visually-hidden">{t("chatApiConnection")}</legend>
              <div className="field-grid">
                <label>{t("localEndpoint")}
                  <input type="url" value={settings.endpoint} maxLength={1024}
                    onChange={(event) => update("endpoint", event.target.value)} />
                </label>
                <label>{t("localProviderModel")}
                  <input value={settings.model} maxLength={128} onChange={(event) => update("model", event.target.value)} />
                </label>
                <label>{t("localCredential")}
                  <input type="password" autoComplete="off" spellCheck={false} value={credential} maxLength={4096}
                    onChange={(event) => { setCredential(event.target.value); markDirty(); }} />
                </label>
              </div>
              <p className="field-note">{t(view.credentialConfigured ? "localKeySaved" : "localKeyEmpty")}</p>
              {view.credentialConfigured && <button type="submit" value="forget-key" disabled={dirty}>{t("localForgetKey")}</button>}
              </fieldset>
            )}
          </details>
          <details className="setup-group speech-settings">
            <summary>{t("localAudioTranscription")}</summary>
            <fieldset disabled={busy || active}>
              <legend className="visually-hidden">{t("localAudioTranscription")}</legend>
              <div className="field-grid">
                <label>{t("localSpeechLanguage")}
                  <select value={settings.speechLanguage}
                    onChange={(event) => update("speechLanguage", event.target.value as Locale)}>
                    {Object.entries(LOCALE_NAMES).map(([code, name]) => <option key={code} value={code}>{name}</option>)}
                  </select>
                </label>
                <label>{t("localModelPath")}
                  <input value={settings.modelPath} placeholder="ggml-base.bin" maxLength={2048}
                    onChange={(event) => update("modelPath", event.target.value)} />
                </label>
              </div>
              <p className="field-note">{t("localModelHint")}</p>
            </fieldset>
          </details>
          <div className="assistant-actions">
            <button className="primary-action" type="submit" disabled={busy || active || chatBusy || instructionsTooLong}>{t("localSave")}</button>
            {note && <p role="status">{t(note)}</p>}
          </div>
        </form>
      )}
      {error && <p role="alert">{t(error)}</p>}
    </details>
  );
}
