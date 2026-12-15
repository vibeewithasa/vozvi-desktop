import { useEffect, useState } from "react";
import { captureStatus } from "./capture";

const BARS = 48;
const POLL_MS = 500;

/** Adds one reading to the recent history. Silence is a real reading (0), so the line stays honest. */
export const appendLevel = (levels: number[], level: number | null | undefined) => [...levels, level ?? 0].slice(-BARS);

/**
 * The peak of the captured audio, one bar per half second. It draws only what the native session
 * reported; when nothing is being captured every bar rests at its minimum and nothing moves.
 */
export function LevelWave({ levels, live }: { levels: number[]; live: boolean }) {
  const shown = live ? levels.slice(-BARS) : [];
  return (
    <div className="wave" data-live={live} aria-hidden="true">
      {Array.from({ length: BARS }, (_, index) => {
        const value = shown[index - (BARS - shown.length)] ?? 0;
        return <i key={index} style={{ height: `${Math.max(3, Math.round(Math.sqrt(Math.min(1, value)) * 100))}%` }} />;
      })}
    </div>
  );
}

/**
 * Levels for a window that does not run the capture panel (the floating window). It asks the native
 * session for its status twice a second, only while something is captured and the window is visible.
 */
export function useCaptureLevels(active: boolean) {
  const [levels, setLevels] = useState<number[]>([]);
  useEffect(() => {
    if (!active) return;
    let alive = true;
    const tick = () => {
      if (document.visibilityState !== "visible") return;
      captureStatus().then(
        (status) => alive && setLevels((previous) => appendLevel(previous, status.stats?.level)),
        () => {},
      );
    };
    const timer = setInterval(tick, POLL_MS);
    return () => {
      alive = false;
      clearInterval(timer);
      setLevels([]);
    };
  }, [active]);
  return levels;
}
