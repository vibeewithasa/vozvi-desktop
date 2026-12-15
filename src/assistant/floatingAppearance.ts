// How the floating window looks: solid, frosted glass (the system acrylic) or transparent (plain see-through
// background, no blur). Only the background is see-through; text and controls stay opaque. The choice is stored
// here and applied by the floating window itself (the main window only edits it), through the browser storage
// both windows share.
import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { useTheme } from "../theme/theme";

export const MATERIALS = ["solid", "translucent", "clear"] as const;
export type Material = (typeof MATERIALS)[number];
/** Background opacity per material, in percent. Below 10 % the window would be hard to find and to grab. */
export const OPACITY = {
  translucent: { min: 65, max: 100, initial: 86, key: "vozvi.floating.opacity" },
  clear: { min: 10, max: 100, initial: 40, key: "vozvi.floating.clearOpacity" },
} as const;
type Tinted = keyof typeof OPACITY;
const MATERIAL_KEY = "vozvi.floating.material";

const readMaterial = (): Material => MATERIALS.find((value) => value === window.localStorage.getItem(MATERIAL_KEY)) ?? "translucent";
const readOpacity = (kind: Tinted) => {
  const { min, max, initial, key } = OPACITY[kind];
  const saved = Number(window.localStorage.getItem(key));
  return Number.isFinite(saved) && saved >= min && saved <= max ? saved : initial;
};
const readLevels = () => ({ translucent: readOpacity("translucent"), clear: readOpacity("clear") });

/**
 * `apply` is true only in the floating window: it asks Windows for the frosted backdrop and reports back
 * whether it really is showing. `shown` is false when the system refused (older Windows, or transparency
 * effects off), and then frosted glass is drawn solid. The transparent material needs nothing from Windows.
 * `legible` is a temporary solid override for this window only; it is never stored.
 */
export function useFloatingAppearance(apply = false) {
  const { resolved } = useTheme();
  const [material, setMaterialState] = useState<Material>(readMaterial);
  const [levels, setLevels] = useState(readLevels);
  const [shown, setShown] = useState<boolean | null>(null);
  const [legible, setLegible] = useState(false);

  useEffect(() => {
    const sync = (event: StorageEvent) => {
      if (event.key === MATERIAL_KEY) setMaterialState(readMaterial());
      if (event.key === OPACITY.translucent.key || event.key === OPACITY.clear.key) setLevels(readLevels());
    };
    window.addEventListener("storage", sync);
    return () => window.removeEventListener("storage", sync);
  }, []);

  useEffect(() => {
    if (!apply) return;
    let current = true;
    const ask = () => Promise.resolve(invoke<boolean>("floating_material", { translucent: material === "translucent", dark: resolved === "dark" }))
      .then((accepted) => current && setShown(accepted), () => current && setShown(false));
    ask();
    // The user can switch Windows transparency effects while the window is open; look again when it is used.
    window.addEventListener("focus", ask);
    return () => { current = false; window.removeEventListener("focus", ask); };
  }, [apply, material, resolved]);

  const surface = legible || material === "solid" ? "solid" : material === "clear" ? "clear" : shown === true ? "glass" : "solid";
  const opacity = material === "solid" ? OPACITY.translucent.max : levels[material];
  useEffect(() => {
    if (!apply) return;
    const root = document.documentElement;
    root.dataset.material = surface;
    root.style.setProperty("--float-alpha", String(surface === "solid" ? 100 : opacity));
  }, [apply, surface, opacity]);

  const setMaterial = useCallback((next: Material) => {
    window.localStorage.setItem(MATERIAL_KEY, next);
    setMaterialState(next);
  }, []);
  const setOpacity = useCallback((next: number) => {
    if (material === "solid") return;
    window.localStorage.setItem(OPACITY[material].key, String(next));
    setLevels((current) => ({ ...current, [material]: next }));
  }, [material]);
  const toggleLegible = useCallback(() => setLegible((current) => !current), []);
  return {
    material, opacity, setMaterial, setOpacity, legible, toggleLegible,
    refused: apply && material === "translucent" && shown === false,
  };
}
