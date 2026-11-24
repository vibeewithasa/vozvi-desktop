import { listen } from "@tauri-apps/api/event";

/** Name of the event the native device monitor emits when Windows reports an output change. */
export const DEVICES_CHANGED_EVENT = "devices-changed";

/**
 * Calls `handler` whenever the native layer reports an output-device change. The event carries
 * no data: it only means "list the devices again". Returns a function that stops listening.
 * Outside the Tauri runtime (for example in tests without a mock) it quietly does nothing.
 */
export function onDevicesChanged(handler: () => void): () => void {
  let stopped = false;
  let unlisten: (() => void) | null = null;
  try {
    listen(DEVICES_CHANGED_EVENT, () => handler())
      .then((fn) => {
        if (stopped) fn();
        else unlisten = fn;
      })
      .catch(() => {});
  } catch {
    // no Tauri event bridge available
  }
  return () => {
    stopped = true;
    unlisten?.();
  };
}
