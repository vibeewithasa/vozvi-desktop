import { emptyJob, emptyProfile, jobFields, profileFields } from "../assistant/assistant";
import { DocumentLibrary } from "../documents/DocumentLibrary";
import type { Category, Library } from "../documents/useLibrary";
import { useLocale } from "../i18n";
import type { MessageKey } from "../i18n/translations";
import { usePrivacy } from "../privacy/privacy";
import type { SettingsStore } from "../settings/useSettings";
import { ConfirmButton, Switch } from "../ui";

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

function TextFields<K extends string>({ fields, values, labels, update }: {
  fields: readonly K[];
  values: Record<K, string>;
  labels: Record<K, MessageKey>;
  update: (field: K, value: string) => void;
}) {
  const { t } = useLocale();
  return fields.map((field) => (
    <label key={field} className="stacked">{t(labels[field])}
      <textarea rows={field === "resume" || field === "description" ? 6 : 2} value={values[field]}
        onChange={(event) => update(field, event.target.value)} />
    </label>
  ));
}

/** My Information and Job Context: sharing consent, documents and typed details. */
export function ContextView({ category, store, library, locked }: {
  category: Category; store: SettingsStore; library: Library; locked: boolean;
}) {
  const { t } = useLocale();
  const privacy = usePrivacy();
  const settings = store.draft;
  if (!settings) return null;
  const profile = category === "profile";
  const shared = profile ? settings.shareProfile : settings.shareJob;
  // An imported résumé already says what the "Résumé details" box would: it moves out of the way.
  const hasDocuments = library.documents.some((entry) => entry.category === category && entry.enabled);
  const typed = Object.values(profile ? settings.profile : settings.job).some((text) => text.trim());
  // What a question carries now: the saved switch, the documents selected one by one, and the typed details.
  const savedShared = Boolean(profile ? store.saved?.shareProfile : store.saved?.shareJob);
  const savedTyped = Object.values((profile ? store.saved?.profile : store.saved?.job) ?? {}).some((text) => String(text).trim());
  const selected = library.documents.filter((entry) => entry.category === category && entry.enabled).length;
  const summaryParts = [...(selected > 0 ? [t("ctxNowDocs", { count: selected })] : []), ...(savedTyped ? [t("ctxNowTyped")] : [])];
  const summaryKey = !savedShared ? "ctxNowOff" : summaryParts.length ? "ctxNowUsing" : "ctxNowEmpty";
  const editProfile = (field: (typeof profileFields)[number], value: string) =>
    store.update("profile", { ...settings.profile, [field]: value });
  const editJob = (field: (typeof jobFields)[number], value: string) =>
    store.update("job", { ...settings.job, [field]: value });

  return (
    <>
      <section className="card consent">
        <Switch label={t(profile ? "localShareMyInfo" : "localShareJob")} checked={shared} disabled={locked || store.busy}
          onChange={(checked) => store.update(profile ? "shareProfile" : "shareJob", checked)} />
        <p className="field-note">{t(profile ? "shareHintProfile" : "shareHintJob")}</p>
        <p className="field-note" role="status">{t(summaryKey, { parts: summaryParts.join(", ") })}</p>
        {locked && <p className="field-note">{t("localSettingsLocked")}</p>}
      </section>
      <DocumentLibrary category={category} library={library} shared={Boolean(profile ? store.saved?.shareProfile : store.saved?.shareJob)} />
      <section className="card typed" aria-label={t("typedTitle")}>
        <h2>{t("typedTitle")}</h2>
        {privacy.hidden ? <p className="empty">{t("privacyHidden")}</p> : (
          <fieldset disabled={locked || store.busy}>
            <legend className="visually-hidden">{t(profile ? "localMyInformation" : "localJobContext")}</legend>
            <p className="field-note">{t("localPrivateEditor")}</p>
            {profile ? (
              <>
                <TextFields fields={hasDocuments ? ["about"] : ["about", "resume"]} values={settings.profile} labels={profileLabels} update={editProfile} />
                <details>
                  <summary>{t("localMoreProfile")}</summary>
                  <div className="field-grid">
                    <TextFields fields={profileFields.filter((field) => field !== "about" && (hasDocuments || field !== "resume"))}
                      values={settings.profile} labels={profileLabels} update={editProfile} />
                  </div>
                </details>
              </>
            ) : (
              <>
                <div className="field-grid">
                  <TextFields fields={["title", "company"]} values={settings.job} labels={jobLabels} update={editJob} />
                </div>
                <TextFields fields={["description"]} values={settings.job} labels={jobLabels} update={editJob} />
                <details>
                  <summary>{t("localMoreJob")}</summary>
                  <div className="field-grid">
                    <TextFields fields={jobFields.filter((field) => !["title", "company", "description"].includes(field))}
                      values={settings.job} labels={jobLabels} update={editJob} />
                  </div>
                </details>
              </>
            )}
            <div className="row">
              <ConfirmButton label={t(profile ? "localDeleteProfile" : "localDeleteJob")} disabled={store.dirty || !typed}
                onConfirm={() => void store.save(
                  profile ? { ...settings, profile: emptyProfile, shareProfile: false } : { ...settings, job: emptyJob, shareJob: false },
                  false, profile ? "localProfileDeleted" : "localJobDeleted")} />
              <span className="field-note">{t("typedDeleteHint")}</span>
            </div>
          </fieldset>
        )}
      </section>
    </>
  );
}
