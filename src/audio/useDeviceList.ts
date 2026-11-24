import { useCallback, useEffect, useRef, useState } from "react";
import { onDevicesChanged } from "./deviceEvents";
import { listOutputDevices, type OutputDeviceList } from "./outputDevices";

export type DeviceListLoad =
  | { state: "loading" }
  | { state: "ready"; list: OutputDeviceList }
  | { state: "error" };

/**
 * One path for every way the device list gets refreshed: the initial load, the manual button
 * and Windows device-change notifications.
 *
 * - At most one enumeration is in flight. Requests that arrive meanwhile (a burst of events, a
 *   click) coalesce into a single trailing enumeration, so work is bounded and results are
 *   applied in request order: an older answer can never overwrite a newer one.
 * - A failure of an enumeration that a newer request already superseded is ignored, and an
 *   automatic (event-driven) failure keeps the last known list instead of showing an error.
 * - The initial load and manual refresh failures are shown as an error.
 */
export function useDeviceList() {
  const [load, setLoad] = useState<DeviceListLoad>({ state: "loading" });
  const inFlight = useRef(false);
  /** A request waiting for the running enumeration; `visible` if a person asked for it. */
  const queued = useRef<{ visible: boolean } | null>(null);
  const alive = useRef(true);

  /** Runs the enumeration, then every request queued meanwhile as one trailing enumeration. */
  const drain = useCallback(async (first: boolean) => {
    inFlight.current = true;
    let visible = first;
    for (;;) {
      try {
        const list = await listOutputDevices();
        if (alive.current) setLoad({ state: "ready", list });
      } catch {
        // Stale (a newer request is queued) or automatic failures never replace what is shown.
        if (alive.current && visible && queued.current === null) setLoad({ state: "error" });
      }
      const next = queued.current;
      queued.current = null;
      if (!next || !alive.current) break;
      visible = next.visible;
    }
    inFlight.current = false;
  }, []);

  const run = useCallback(
    (visible: boolean) => {
      if (inFlight.current) {
        queued.current = { visible: (queued.current?.visible ?? false) || visible };
      } else {
        void drain(visible);
      }
    },
    [drain],
  );

  useEffect(() => {
    alive.current = true;
    run(true);
    const stop = onDevicesChanged(() => run(false));
    return () => {
      alive.current = false;
      stop();
    };
  }, [run]);

  const refresh = useCallback(() => {
    setLoad({ state: "loading" });
    run(true);
  }, [run]);

  return { load, refresh };
}
