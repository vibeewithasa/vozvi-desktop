import { useEffect, useState } from "react";
import { useLocale } from "../i18n";
import {
  listOutputDevices,
  validateDeviceSelection,
  type DeviceSelection,
  type OutputDeviceList,
} from "./outputDevices";

type Load =
  | { state: "loading" }
  | { state: "ready"; list: OutputDeviceList }
  | { state: "error" };

const SYSTEM_DEFAULT: DeviceSelection = { kind: "systemDefault" };

type Props = {
  selection: DeviceSelection;
  onSelectionChange: (selection: DeviceSelection) => void;
  /** Locks the choice, for example while a capture is running. */
  disabled?: boolean;
};

/** Output-device discovery and selection only. The selection is owned by the parent. */
export function OutputDevicePicker({ selection, onSelectionChange, disabled = false }: Props) {
  const { t } = useLocale();
  const [load, setLoad] = useState<Load>({ state: "loading" });
  const [selectionLost, setSelectionLost] = useState(false);
  // Initial load. The default selection needs no validation.
  useEffect(() => {
    let cancelled = false;
    listOutputDevices()
      .then((list) => !cancelled && setLoad({ state: "ready", list }))
      .catch(() => !cancelled && setLoad({ state: "error" }));
    return () => {
      cancelled = true;
    };
  }, []);

  const refresh = async () => {
    setLoad({ state: "loading" });
    try {
      const list = await listOutputDevices();
      if (selection.kind === "endpoint") {
        const status = await validateDeviceSelection(selection);
        if (status === "endpointUnavailable") {
          onSelectionChange(SYSTEM_DEFAULT);
          setSelectionLost(true);
        }
      }
      setLoad({ state: "ready", list });
    } catch {
      setLoad({ state: "error" });
    }
  };
  const choose = (next: DeviceSelection) => {
    onSelectionChange(next);
    setSelectionLost(false);
  };

  const list = load.state === "ready" ? load.list : null;
  const byId = (id: string | null) =>
    list?.devices.find((d) => d.id === id)?.name ?? null;
  const defaultName = byId(list?.defaultId ?? null);
  const communicationsName = byId(list?.communicationsId ?? null);

  return (
    <section aria-labelledby="audio-output-heading" className="audio-output">
      <h2 id="audio-output-heading">{t("audioOutputHeading")}</h2>
      <p>{t("audioOutputHint")}</p>

      {load.state === "loading" && <p role="status">{t("devicesLoading")}</p>}
      {load.state === "error" && <p role="alert">{t("devicesError")}</p>}
      {selectionLost && <p role="status">{t("selectionUnavailable")}</p>}
      {list && list.devices.length === 0 && (
        <p role="status">{t("devicesEmpty")}</p>
      )}

      {list && list.devices.length > 0 && (
        <fieldset aria-labelledby="audio-output-heading" disabled={disabled}>
          <label>
            <input
              type="radio"
              name="output-device"
              checked={selection.kind === "systemDefault"}
              onChange={() => choose(SYSTEM_DEFAULT)}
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