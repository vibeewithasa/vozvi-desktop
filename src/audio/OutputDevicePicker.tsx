import { useCallback, useEffect, useState } from "react";
import { useLocale } from "../i18n";
import { onDevicesChanged } from "./deviceEvents";
import { listOutputDevices, type DeviceSelection, type OutputDeviceList } from "./outputDevices";

type Load =
  | { state: "loading" }
  | { state: "ready"; list: OutputDeviceList }
  | { state: "error" };

type Props = {
  selection: DeviceSelection;
  onSelectionChange: (selection: DeviceSelection) => void;
  /** Locks the choice, for example while a capture is running. */
  disabled?: boolean;
};

/**
 * Output-device discovery and selection only. The selection is owned by the parent. The list
 * also refreshes by itself when Windows reports an output-device change. An explicit device
 * that disappears stays selected and is shown as unavailable until the user chooses another
 * one: it is never silently replaced by the system default.
 */
export function OutputDevicePicker({ selection, onSelectionChange, disabled = false }: Props) {
  const { t } = useLocale();
  const [load, setLoad] = useState<Load>({ state: "loading" });
  /** Last known friendly names, so a vanished device can still be named. */
  const [knownNames, setKnownNames] = useState<Record<string, string>>({});

  const apply = useCallback((next: OutputDeviceList) => {
    setKnownNames((prev) => ({
      ...prev,
      ...Object.fromEntries(next.devices.map((d) => [d.id, d.name])),
    }));
    setLoad({ state: "ready", list: next });
  }, []);

  // Initial load.
  useEffect(() => {
    let cancelled = false;
    listOutputDevices()
      .then((next) => !cancelled && apply(next))
      .catch(() => !cancelled && setLoad({ state: "error" }));
    return () => {
      cancelled = true;
    };
  }, [apply]);

  // A Windows device change refreshes the list in place (no loading flicker, no selection change).
  useEffect(() => {
    let cancelled = false;
    let latest = 0;
    const stop = onDevicesChanged(() => {
      const mine = ++latest;
      listOutputDevices()
        .then((next) => !cancelled && mine === latest && apply(next))
        .catch(() => {});
    });
    return () => {
      cancelled = true;
      stop();
    };
  }, [apply]);

  const refresh = async () => {
    setLoad({ state: "loading" });
    try {
      apply(await listOutputDevices());
    } catch {
      setLoad({ state: "error" });
    }
  };
  const choose = (next: DeviceSelection) => onSelectionChange(next);
  const list = load.state === "ready" ? load.list : null;
  const byId = (id: string | null) =>
    list?.devices.find((d) => d.id === id)?.name ?? null;
  const defaultName = byId(list?.defaultId ?? null);
  const communicationsName = byId(list?.communicationsId ?? null);
  // An explicit selection that is not among the active devices: keep showing it, as unavailable.
  const unavailableId =
    list && selection.kind === "endpoint" && !list.devices.some((d) => d.id === selection.id)
      ? selection.id
      : null;

  return (
    <section aria-labelledby="audio-output-heading" className="audio-output">
      <h2 id="audio-output-heading">{t("audioOutputHeading")}</h2>
      <p>{t("audioOutputHint")}</p>

      {load.state === "loading" && <p role="status">{t("devicesLoading")}</p>}
      {load.state === "error" && <p role="alert">{t("devicesError")}</p>}
      {unavailableId !== null && <p role="status">{t("selectionUnavailable")}</p>}
      {list && list.devices.length === 0 && unavailableId === null && (
        <p role="status">{t("devicesEmpty")}</p>
      )}

      {list && (list.devices.length > 0 || unavailableId !== null) && (
        <fieldset aria-labelledby="audio-output-heading" disabled={disabled}>
          <label>
            <input
              type="radio"
              name="output-device"
              checked={selection.kind === "systemDefault"}
              onChange={() => choose({ kind: "systemDefault" })}
            />{" "}
            {t("systemDefaultOption")}
            {" — "}
            {defaultName
              ? t("systemDefaultCurrent", { name: defaultName })
              : t("systemDefaultNone")}
          </label>
          <label>
            <input
              type="radio"
              name="output-device"
              disabled={communicationsName === null}
              checked={selection.kind === "communicationsDefault"}
              onChange={() => choose({ kind: "communicationsDefault" })}
            />{" "}
            {t("communicationsDefaultOption")}
            {" — "}
            {communicationsName
              ? t("communicationsDefaultCurrent", { name: communicationsName })
              : t("communicationsDefaultNone")}
          </label>
          {unavailableId !== null && (
            <label>
              <input type="radio" name="output-device" checked disabled readOnly />{" "}
              {t("deviceUnavailableOption", {
                name: knownNames[unavailableId] ?? t("deviceUnknownName"),
              })}
            </label>
          )}
          {list.devices.map((device) => (
            <label key={device.id}>
              <input
                type="radio"
                name="output-device"
                checked={
                  selection.kind === "endpoint" && selection.id === device.id
                }
                onChange={() => choose({ kind: "endpoint", id: device.id })}
              />{" "}
              {device.name}
              {device.isDefault ? ` (${t("windowsDefaultBadge")})` : ""}
            </label>
          ))}
        </fieldset>
      )}

      {list && list.devices.length > 0 && <p>{t("meetingAppHint")}</p>}

      <button type="button" onClick={() => void refresh()} disabled={disabled}>
        {t("refreshDevices")}
      </button>
    </section>
  );
}