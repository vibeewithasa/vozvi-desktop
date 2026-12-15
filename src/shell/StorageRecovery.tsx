import { useCallback, useEffect, useState } from "react";
import { storageHealth, storageRecover, type StorageHealth } from "../assistant/assistant";
import { useLocale } from "../i18n";
import { Activity } from "../ui";

type Store = "settings" | "documents";

/**
 * Shown only when a saved file (settings or documents) cannot be read. Nothing is repaired on its own: the
 * person chooses to restore the last good copy or to start that one file fresh, and the unreadable file is kept.
 * `check` changes whenever a load failed, so the file is looked at again.
 */
export function StorageRecovery({ check, onRecovered }: { check: unknown; onRecovered: () => void }) {
  const { t } = useLocale();
  const [health, setHealth] = useState<StorageHealth | null>(null);
  const [confirming, setConfirming] = useState<Store | null>(null);
  const [failed, setFailed] = useState(false);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    storageHealth().then(setHealth).catch(() => setHealth(null));
  }, [check]);

  const recover = useCallback(async (store: Store, action: "restore" | "reset") => {
    setBusy(true);
    setFailed(false);
    try {
      setHealth(await storageRecover(store, action));
      setConfirming(null);
      onRecovered();
    } catch {
      setFailed(true);
    } finally {
      setBusy(false);
    }
  }, [onRecovered]);

  const broken = health ? (["settings", "documents"] as const).filter((store) => health[store].damaged) : [];
  if (!health || !broken.length) return null;
  return (
    <section className="card storage-recovery" role="alert" aria-labelledby="storage-title">
      <h2 id="storage-title">{t("storageTitle")}</h2>
      <p>{t("storageBody")}</p>
      {broken.map((store) => (
        <div className="storage-item" key={store}>
          <p><strong>{t(store === "settings" ? "storageSettings" : "storageDocuments")}</strong></p>
          {confirming === store ? (
            <div className="confirm-start" role="alertdialog" aria-label={t("storageReset")}>
              <p>{t(store === "settings" ? "storageResetSettings" : "storageResetDocuments")}</p>
              <button type="button" className="danger" disabled={busy} onClick={() => void recover(store, "reset")}>{t("storageReset")}</button>
              <button type="button" autoFocus disabled={busy} onClick={() => setConfirming(null)}>{t("storageCancel")}</button>
            </div>
          ) : (
            <div className="row">
              {health[store].backup && (
                <button type="button" className="primary" disabled={busy} onClick={() => void recover(store, "restore")}>{t("storageRestore")}</button>
              )}
              <button type="button" disabled={busy} onClick={() => setConfirming(store)}>{t("storageReset")}</button>
            </div>
          )}
        </div>
      ))}
      {busy && <p role="status"><Activity />{t("storageWorking")}</p>}
      {failed && <p role="status">{t("storageFailed")}</p>}
    </section>
  );
}
