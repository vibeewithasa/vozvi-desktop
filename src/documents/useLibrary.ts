import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";
import type { MessageKey } from "../i18n/translations";
import { ExtractError, extractDocument, type DocumentFormat, type ExtractCode } from "./extract";

export type Category = "profile" | "job";
export type DocumentView = {
  id: string;
  name: string;
  format: DocumentFormat;
  size: number;
  category: Category;
  status: "complete" | "partial";
  enabled: boolean;
  characters: number;
};
export type ImportJob = {
  key: number;
  name: string;
  category: Category;
  done: number;
  total: number;
  error: MessageKey | null;
};

const extractionErrors: Record<ExtractCode, MessageKey> = {
  unsupported: "docUnsupported",
  corrupt: "docCorrupt",
  encrypted: "docEncrypted",
  scanned: "docScanned",
  empty: "docNoText",
  tooLarge: "docTooLarge",
  timeout: "docTimeout",
  cancelled: "localCancelled",
};
const storeErrors: Record<string, MessageKey> = {
  documentDuplicate: "docDuplicate",
  documentEmpty: "docNoText",
  documentTooLarge: "docTooLarge",
  documentMissing: "docMissing",
  libraryFull: "docFull",
};
export const documentError = (error: unknown): MessageKey =>
  error instanceof ExtractError ? extractionErrors[error.code]
    : typeof error === "string" && Object.prototype.hasOwnProperty.call(storeErrors, error) ? storeErrors[error]
    : "docStorage";

/** The saved library plus the files being read. One file is extracted at a time. */
export function useLibrary() {
  const [documents, setDocuments] = useState<DocumentView[]>([]);
  const [error, setError] = useState<MessageKey | null>(null);
  const [jobs, setJobs] = useState<ImportJob[]>([]);
  const queue = useRef(Promise.resolve());
  const controllers = useRef(new Map<number, AbortController>());
  const serial = useRef(0);

  const apply = useCallback((list: DocumentView[] | undefined) => {
    if (Array.isArray(list)) setDocuments(list);
  }, []);

  const reload = useCallback(() => {
    invoke<DocumentView[]>("documents_list").then((list) => { setError(null); apply(list); }).catch(() => setError("docStorage"));
  }, [apply]);
  useEffect(reload, [reload]);

  const change = useCallback(async (command: "document_update" | "document_delete", args: Record<string, unknown>) => {
    setError(null);
    try {
      apply(await invoke<DocumentView[]>(command, args));
      return true;
    } catch (reason) {
      setError(documentError(reason));
      return false;
    }
  }, [apply]);

  const importFiles = useCallback((files: Iterable<File>, category: Category) => {
    for (const file of files) {
      const key = ++serial.current;
      const controller = new AbortController();
      controllers.current.set(key, controller);
      setJobs((current) => [...current, { key, name: file.name, category, done: 0, total: 0, error: null }]);
      const patch = (values: Partial<ImportJob>) =>
        setJobs((current) => current.map((job) => (job.key === key ? { ...job, ...values } : job)));
      queue.current = queue.current.then(async () => {
        if (controller.signal.aborted) return;
        try {
          const { format, text, status } = await extractDocument(file, controller.signal, (done, total) => patch({ done, total }));
          if (controller.signal.aborted) return;
          apply(await invoke<DocumentView[]>("document_add", {
            document: { name: file.name, format, size: file.size, category, status, text },
          }));
          setJobs((current) => current.filter((job) => job.key !== key));
        } catch (reason) {
          if (!controller.signal.aborted) patch({ error: documentError(reason) });
        } finally {
          controllers.current.delete(key);
        }
      });
    }
  }, [apply]);

  /** Cancels a running import, or dismisses a failed one. */
  const dismiss = useCallback((key: number) => {
    controllers.current.get(key)?.abort();
    setJobs((current) => current.filter((job) => job.key !== key));
  }, []);

  const readText = useCallback((id: string) => invoke<string>("document_text", { id }), []);

  return {
    documents,
    jobs,
    error,
    reload,
    importFiles,
    dismiss,
    update: (id: string, values: { enabled?: boolean; category?: Category; text?: string }) =>
      change("document_update", { id, change: values }),
    remove: (id: string) => change("document_delete", { id }),
    readText,
  };
}

export type Library = ReturnType<typeof useLibrary>;
