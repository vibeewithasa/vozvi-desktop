import { useLocale } from "../i18n";
import type { useFloatingAppearance } from "../assistant/floatingAppearance";
import { MATERIALS, OPACITY } from "../assistant/floatingAppearance";
import { THEMES, useTheme } from "../theme/theme";
import { Segmented } from "./index";

type Appearance = ReturnType<typeof useFloatingAppearance>;

export function ThemeControl() {
  const { t } = useLocale();
  const theme = useTheme();
  const labels = { system: t("themeSystem"), light: t("themeLight"), dark: t("themeDark") } as const;
  return (
    <div className="field">
      <span className="field-label">{t("themeLabel")}</span>
      <Segmented label={t("themeLabel")} value={theme.pref} options={THEMES.map((value) => [value, labels[value]] as const)} onChange={theme.choose} />
    </div>
  );
}

/** The material of the floating window and the opacity of its background. */
export function MaterialControls({ appearance }: { appearance: Appearance }) {
  const { t } = useLocale();
  const { material, opacity, setMaterial, setOpacity, refused } = appearance;
  const labels = { solid: t("materialSolid"), translucent: t("materialTranslucent"), clear: t("materialClear") } as const;
  const range = material === "solid" ? OPACITY.translucent : OPACITY[material];
  return (
    <div className="appearance">
      <div className="field">
        <span className="field-label">{t("floatingMaterial")}</span>
        <Segmented label={t("floatingMaterial")} value={material} options={MATERIALS.map((value) => [value, labels[value]] as const)} onChange={setMaterial} />
      </div>
      <label className="field slider">
        <span className="field-label">{t("floatingOpacity")} <output>{opacity}%</output></span>
        <input type="range" min={range.min} max={range.max} step={1} value={opacity} disabled={material === "solid"}
          onChange={(event) => setOpacity(Number(event.target.value))} />
      </label>
      {material === "clear" && <p className="field-note">{t("floatingClearHint")}</p>}
      {refused && <p className="field-note" role="status">{t("materialRefused")}</p>}
    </div>
  );
}

/** Theme and material together, for the small options panel of the floating window. */
export function AppearanceControls({ appearance }: { appearance: Appearance }) {
  return (
    <div className="appearance">
      <ThemeControl />
      <MaterialControls appearance={appearance} />
    </div>
  );
}
