import { useCallback, useEffect, useState } from "react";

export const TEXT_SIZES = ["regular", "large", "larger"] as const;
export type TextSize = (typeof TEXT_SIZES)[number];
const KEY = "vozvi.textSize";
const read = (): TextSize => {
  const saved = window.localStorage.getItem(KEY);
  return TEXT_SIZES.find((size) => size === saved) ?? "regular";
};

/** The reading size, shared by both windows through the browser storage they have in common. */
export function useTextSize() {
  const [size, setSize] = useState<TextSize>(read);
  useEffect(() => {
    const sync = (event: StorageEvent) => { if (event.key === KEY) setSize(read()); };
    window.addEventListener("storage", sync);
    return () => window.removeEventListener("storage", sync);
  }, []);
  const choose = useCallback((next: TextSize) => {
    window.localStorage.setItem(KEY, next);
    setSize(next);
  }, []);
  const cycle = useCallback(() => choose(TEXT_SIZES[(TEXT_SIZES.indexOf(size) + 1) % TEXT_SIZES.length]), [choose, size]);
  return { size, choose, cycle };
}
