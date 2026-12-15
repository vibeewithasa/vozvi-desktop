// The choice to send questions automatically is made in the main window. The floating window only
// shows it, so both windows say the same thing: the main window publishes the choice and answers
// a floating window that asks for it when it opens.
import { emit, listen } from "@tauri-apps/api/event";

export type AutoState = { session: number; on: boolean };
const STATE = "auto-send-state";
const QUERY = "auto-send-query";

const quietly = (action: () => Promise<unknown>) => { void action().catch(() => {}); };

export const publishAutoState = (state: AutoState | null) => quietly(() => emit(STATE, state));
export const askAutoState = () => quietly(() => emit(QUERY));

function subscribe<T>(event: string, handler: (payload: T) => void) {
  let stop: (() => void) | undefined;
  let active = true;
  void Promise.resolve().then(() => listen<T>(event, (message) => handler(message.payload)))
    .then((unlisten) => { if (active) stop = unlisten; else unlisten(); })
    .catch(() => {});
  return () => { active = false; stop?.(); };
}

export const onAutoState = (handler: (state: AutoState | null) => void) => subscribe(STATE, handler);
export const onAutoQuery = (handler: () => void) => subscribe(QUERY, handler);
