import { useEffect, useRef, useState } from "react";
import { useLocale } from "../i18n";
import type { MessageKey } from "../i18n/translations";
import { usePrivacy } from "../privacy/privacy";
import { ConfirmButton, Icon, Switch } from "../ui";
import { documentError, type Category, type DocumentView, type Library } from "./useLibrary";

const sizeText = (bytes: number) =>
  bytes < 1024 ? `${bytes} B` : bytes < 1024 * 1024 ? `${Math.round(bytes / 1024)} KB` : `${(bytes / 1024 / 1024).toFixed(1)} MB`;

function Preview({ document, library, close }: { document: DocumentView; library: Library; close: () => void }) {
  const { t } = useLocale();
  const [text, setText] = useState<string | null>(null);
  const [saved, setSaved] = useState("");
  const [error, setError] = useState<MessageKey | null>(null);
  const { readText } = library;
  useEffect(() => {
    let current = true;
    readText(document.id).then((value) => {
      if (!current) return;
      setText(value);
      setSaved(value);
    }).catch((reason) => { if (current) setError(documentError(reason)); });
    return () => { current = false; };
  }, [document.id, readText]);
  return (
    <div className="document-preview">
      {error && <p role="alert">{t(error)}</p>}
      {document.status === "partial" && <p className="field-note">{t("docPartialHint")}</p>}
      {text === null ? !error && <p role="status">{t("loading")}</p> : (
        <>
          <label className="stacked">{t("docPreviewLabel")}
            <textarea rows={12} value={text} onChange={(event) => setText(event.target.value)} />
          </label>
          <div className="row">
            <button type="button" className="primary" disabled={text === saved || !text.trim()}
              onClick={() => void library.update(document.id, { text }).then((ok) => { if (ok) setSaved(text); })}>
              {t("docSaveText")}
            </button>
            <label className="inline">{t("docCategory")}
              <select value={document.category}
                onChange={(event) => void library.update(document.id, { category: event.target.value as Category })}>
                <option value="profile">{t("localMyInformation")}</option>
                <option value="job">{t("localJobContext")}</option>
              </select>
            </label>
            <button type="button" onClick={close}>{t("docClose")}</button>
          </div>
        </>
      )}
    </div>
  );
}

export function DocumentLibrary({ category, library, shared }: {
  category: Category; library: Library; shared: boolean;
}) {
  const { t } = useLocale();
  const { hidden } = usePrivacy();
  const input = useRef<HTMLInputElement>(null);
  const [over, setOver] = useState(false);
  const [open, setOpen] = useState<string | null>(null);
  const documents = library.documents.filter((document) => document.category === category);
  const jobs = library.jobs.filter((job) => job.category === category);

  return (
    <section className="card documents" aria-label={t("docTitle")}
      onDragOver={(event) => { event.preventDefault(); setOver(true); }}
      onDragLeave={(event) => { if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setOver(false); }}
      onDrop={(event) => {
        event.preventDefault();
        setOver(false);
        library.importFiles(event.dataTransfer.files, category);
      }}>
      <h2>{t("docTitle")}</h2>
      <div className={over ? "drop-zone over" : "drop-zone"}>
        <Icon name="upload" />
        <div>
          <p className="drop-title">{t("docDrop")}</p>
          <p className="field-note">{t("docLimits")}</p>
        </div>
        <button type="button" className="primary" onClick={() => input.current?.click()}>{t("docAdd")}</button>
        <input ref={input} type="file" multiple hidden accept=".pdf,.docx,.txt,.md,.markdown"
          data-category={category}
          onChange={(event) => {
            library.importFiles(event.target.files ?? [], category);
            event.target.value = "";
          }} />
      </div>
      {library.error && <p role="alert">{t(library.error)}</p>}
      {documents.length > 0 && !shared && <p className="notice">{t("docNotShared")}</p>}
      {jobs.length > 0 && (
        <ul className="document-list" aria-live="polite">
          {jobs.map((job) => (
            <li key={job.key} className="document-row">
              <Icon name="file" />
              <div className="document-main">
                <span className="document-name">{hidden ? t("docHiddenName", { number: job.key }) : job.name}</span>
                {job.error ? <span role="alert" className="error-text">{t(job.error)}</span>
                  : <span className="field-note">{job.total ? t("docReadingPage", { done: job.done, total: job.total }) : t("docReading")}</span>}
                {!job.error && <progress max={job.total || undefined} value={job.total ? job.done : undefined} aria-label={t("docReading")} />}
              </div>
              <button type="button" onClick={() => library.dismiss(job.key)}>{t(job.error ? "docDismiss" : "docCancel")}</button>
            </li>
          ))}
        </ul>
      )}
      {documents.length === 0 && jobs.length === 0 && (
        <p className="empty">{t(category === "profile" ? "docEmptyProfile" : "docEmptyJob")}</p>
      )}
      {documents.length > 0 && (
        <ul className="document-list">
          {documents.map((document, index) => {
            const name = hidden ? t("docHiddenName", { number: index + 1 }) : document.name;
            const expanded = open === document.id && !hidden;
            return (
              <li key={document.id}>
                <div className={document.enabled ? "document-row" : "document-row off"}>
                  <span className="format" aria-hidden="true">{document.format.toUpperCase()}</span>
                  <div className="document-main">
                    <span className="document-name">{name}</span>
                    <span className="field-note">
                      {t("docMeta", { size: sizeText(document.size), characters: document.characters })}
                      {" · "}
                      <span className={document.status === "partial" ? "warn-text" : undefined}>
                        {t(document.status === "partial" ? "docPartial" : "docComplete")}
                      </span>
                    </span>
                  </div>
                  <Switch label={t("docUse")} checked={document.enabled}
                    onChange={(enabled) => void library.update(document.id, { enabled })} />
                  <button type="button" aria-expanded={expanded} disabled={hidden}
                    aria-label={t("docViewNamed", { name })}
                    onClick={() => setOpen(expanded ? null : document.id)}>{t("docView")}</button>
                  <ConfirmButton label={t("docDelete")} name={t("docDeleteNamed", { name })}
                    onConfirm={() => void library.remove(document.id)} />
                </div>
                {/* Stays mounted while content is hidden so that an unsaved correction survives. */}
                {open === document.id && (
                  <div hidden={hidden}><Preview document={document} library={library} close={() => setOpen(null)} /></div>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}
