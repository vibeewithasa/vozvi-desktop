import { useState } from "react";
import { useLocale } from "../i18n";
import { type DeviceSelection } from "./outputDevices";
import { useDeviceList } from "./useDeviceList";

type Props = {
  selection: DeviceSelection;
  onSelectionChange: (selection: DeviceSelection) => void;
  /** Locks the choice, for example while a capture is running. */
  disabled?: boolean;
};

/**
 * Output-device discovery and selection only. The selection is owned by the parent. The list
 * refreshes through one ordered path (initial load, manual refresh and Windows device-change
 * notifications; see `useDeviceList`). An explicit device that disappears stays selected and is
 * shown as unavailable until the user chooses another one: it is never silently replaced by
 * the system default.
 */
export function OutputDevicePicker({ selection, onSelectionChange, disabled = false }: Props) {
  const { t } = useLocale();
  const { load, refresh } = useDeviceList();
  const list = load.state === "ready" ? load.list : null;

  /** Name of the selected explicit device the last time it was listed (one entry, not a history). */
  const [remembered, setRemembered] = useState<{ id: string; name: string } | null>(null);
  const listed =
    selection.kind === "endpoint" ? list?.devices.find((d) => d.id === selection.id) : undefined;
  if (selection.kind !== "endpoint") {
    if (remembered) setRemembered(null);
  } else if (listed && (remembered?.id !== listed.id || remembered.name !== listed.name)) {
    setRemembered({ id: listed.id, name: listed.name });
  }

  const choose = (next: DeviceSelection) => onSelectionChange(next);
  /** A device whose name Windows did not give is shown with a neutral label, never its ID. */
  const label = (name: string) => (name.trim() ? name : t("deviceUnnamed"));
  const byId = (id: string | null) => {
    const device = list?.devices.find((d) => d.id === id);
    return device ? label(device.name) : null;
  };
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
                name:
                  remembered?.id === unavailableId && remembered.name.trim()
                    ? remembered.name
                    : t("deviceUnknownName"),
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
              {label(device.name)}
              {device.isDefault ? ` (${t("windowsDefaultBadge")})` : ""}
            </label>
          ))}
        </fieldset>
      )}

      {list && list.devices.length > 0 && <p>{t("meetingAppHint")}</p>}

      <button type="button" onClick={refresh} disabled={disabled}>
        {t("refreshDevices")}
      </button>
    </section>
  );
}