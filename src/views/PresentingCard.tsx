import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { useLocale } from "../i18n";

type Monitor = { index: number; name: string; width: number; height: number; current: boolean };

/** What each way of sharing a screen shows, and where the floating window can be kept. */
export function PresentingCard() {
  const { t } = useLocale();
  const [monitors, setMonitors] = useState<Monitor[]>([]);
  const [choice, setChoice] = useState<number | null>(null);
  const [failed, setFailed] = useState(false);
  const refresh = () => invoke<Monitor[]>("floating_monitors").then((list) => setMonitors(Array.isArray(list) ? list : []), () => setFailed(true));
  useEffect(() => { void refresh(); }, []);
  const selected = choice ?? monitors.find((item) => !item.current)?.index ?? monitors[0]?.index ?? 0;
  return (
    <section className="card presenting" aria-labelledby="presenting-heading">
      <h2 id="presenting-heading">{t("presentTitle")}</h2>
      <p className="field-note">{t("presentNoGuarantee")}</p>
      <dl className="share-modes">
        {(["Tab", "App", "Screen", "Desktop"] as const).map((mode) => (
          <div key={mode}>
            <dt>{t(`presentMode${mode}`)}</dt>
            <dd>{t(`presentMode${mode}Note`)}</dd>
          </div>
        ))}
      </dl>
      <p className="field-note">{t("presentIndicator")}</p>
      {monitors.length > 1 && (
        <div className="row">
          <label className="stacked">{t("presentMonitor")}
            <select value={selected} onChange={(event) => setChoice(Number(event.target.value))}>
              {monitors.map((item) => (
                <option key={item.index} value={item.index}>
                  {t("presentMonitorOption", { number: item.index + 1, width: item.width, height: item.height })}
                  {item.current ? ` · ${t("presentMonitorCurrent")}` : ""}
                </option>
              ))}
            </select>
          </label>
          <button type="button" onClick={() => {
            setFailed(false);
            void invoke("floating_move", { monitor: selected }).then(refresh, () => setFailed(true));
          }}>{t("presentMove")}</button>
        </div>
      )}
      {failed && <p role="alert">{t("localWindowError")}</p>}
    </section>
  );
}
