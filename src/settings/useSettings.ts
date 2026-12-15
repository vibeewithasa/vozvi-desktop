import { useCallback, useEffect, useState } from "react";
import type { MessageKey } from "../i18n/translations";
import { localError, readSettings, saveSettings, type Settings, type SettingsView } from "../assistant/assistant";

/**
 * One draft of the saved settings shared by every section, so edits survive navigation.
 * `effective` is null while there are unsaved changes: nothing is sent with a stale view.
 */
export function useSettings() {
  const [saved, setSaved] = useState<SettingsView | null>(null);
  const [draft, setDraft] = useState<Settings | null>(null);
  const [credential, setCredential] = useState("");
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<MessageKey | null>(null);
  const [error, setError] = useState<MessageKey | null>(null);

  const accept = useCallback((view: SettingsView) => {
    setSaved(view);
    setDraft(view.settings);
    setCredential("");
  }, []);
  const load = useCallback(() => {
    readSettings().then((view) => {
      if (!view) return;
      setError(null);
      accept(view);
    }).catch(() => setError("localSettingsError"));
  }, [accept]);
  useEffect(load, [load]);

  // A confirmation leaves on its own; errors and unsaved changes stay.
  useEffect(() => {
    if (!note) return;
    const timer = setTimeout(() => setNote(null), 4000);
    return () => clearTimeout(timer);
  }, [note]);

  const dirty = (saved !== null && draft !== saved.settings) || credential !== "";

  const update = <K extends keyof Settings>(key: K, value: Settings[K]) => {
    setNote(null);
    setDraft((current) => current && { ...current, [key]: value });
  };

  /** Saves the draft, or `settings` for a one-off change such as deleting a context. */
  const save = async (settings: Settings | null = draft, forget = false, success: MessageKey | null = "localSaved") => {
    if (!settings || busy) return;
    setBusy(true);
    setError(null);
    setNote(null);
    try {
      accept(await saveSettings(settings, credential, forget));
      setNote(success);  // null: a change the person did not make themselves stays silent
    } catch (reason) {
      setError(localError(reason));
    } finally {
      setBusy(false);
    }
  };

  const discard = () => {
    if (saved) accept(saved);
    setError(null);
  };

  return {
    saved: saved?.settings ?? null,
    draft,
    effective: dirty || busy ? null : (saved?.settings ?? null),
    credentialConfigured: saved?.credentialConfigured ?? false,
    credential,
    setCredential,
    dirty,
    busy,
    note,
    error,
    update,
    save,
    discard,
    load,
  };
}

export type SettingsStore = ReturnType<typeof useSettings>;
