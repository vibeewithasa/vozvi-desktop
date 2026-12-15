import { useLocale } from "../i18n";
import { Activity } from "../ui";
import type { SettingsStore } from "../settings/useSettings";

/** Unsaved changes, errors and the confirmation of a save. Shown under whichever screen is editing the settings. */
export function SaveBar({ store, blocked, capturing }: { store: SettingsStore; blocked: boolean; capturing: boolean }) {
  const { t } = useLocale();
  if (!store.dirty && !store.note && !store.error) return null;
  return (
    <div className="save-bar">
      {store.error ? <p role="alert">{t(store.error)}</p>
        : <p role="status">{store.busy && <Activity />}{t(store.busy ? "saving" : store.dirty ? "localUnsaved" : store.note!)}</p>}
      {store.dirty && (
        <>
          {blocked && capturing && <span className="field-note">{t("localSettingsLocked")}</span>}
          <button type="button" disabled={store.busy} onClick={store.discard}>{t("discard")}</button>
          <button type="button" className="primary" disabled={store.busy || blocked} onClick={() => void store.save()}>
            {t("localSave")}
          </button>
        </>
      )}
    </div>
  );
}
