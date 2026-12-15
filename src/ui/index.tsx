import { useId, useLayoutEffect, useRef, useState, type CSSProperties } from "react";
import { useLocale } from "../i18n";

const PATHS = {
  home: "M4 11.5 12 5l8 6.5V19a1 1 0 0 1-1 1h-4v-5h-6v5H5a1 1 0 0 1-1-1z",
  profile: "M12 12a3.5 3.5 0 1 0 0-7 3.5 3.5 0 0 0 0 7zM5 20c.8-3.6 3.6-5.5 7-5.5s6.2 1.9 7 5.5",
  job: "M4 8h16v11H4zM9 8V5h6v3M4 13h16",
  instructions: "M5 6h14M5 11h14M5 16h9",
  connections: "M9 4v5M15 4v5M7 9h10v3a5 5 0 0 1-10 0zM12 17v4",
  test: "M5 5h14v10H10l-5 4z",
  settings: "M5 7h9M18 7h1M5 17h3M12 17h7M16 7a2 2 0 1 0 .01 0M10 17a2 2 0 1 0 .01 0",
  upload: "M12 15V5M8 9l4-4 4 4M5 15v4h14v-4",
  file: "M7 3h7l4 4v14H7zM14 3v4h4",
  eye: "M3 12s3.5-6 9-6 9 6 9 6-3.5 6-9 6-9-6-9-6zM12 14.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5z",
  eyeOff: "M4 4l16 16M10 6.2c.6-.1 1.3-.2 2-.2 5.500 0 9 6 9 6a16 16 0 0 1-3 3.600M6.500 7.800C4.300 9.500 3 12 3 12s3.500 6 9 6c1.300 0 2.500-.3 3.500-.8",
  minimize: "M6 12h12",
  maximize: "M6.5 6.5h11v11h-11z",
  restore: "M9 9V6.500h8.500V15H15M6.500 9h8.500v8.500H6.500z",
  more: "M5.5 12h1M11.5 12h1M17.5 12h1",
  close: "M6 6l12 12M18 6 6 18",
  down: "M12 5v13M7 13l5 5 5-5",
  pin: "M9 4h6l-1 6 3 3H7l3-3zM12 13v7",
  contrast: "M12 4a8 8 0 1 0 0 16 8 8 0 0 0 0-16zM12 4v16M12 8h3M12 12h4M12 16h3",
  textSize: "M4 18 9 6l5 12M6 14h6M15 18l3-8 3 8M16.500 16h3",
} as const;
export type IconName = keyof typeof PATHS;

export function Icon({ name }: { name: IconName }) {
  return (
    <svg className="icon" viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor"
      strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d={PATHS[name]} />
    </svg>
  );
}

export function Switch({ label, checked, onChange, disabled }: {
  label: string; checked: boolean; onChange: (checked: boolean) => void; disabled?: boolean;
}) {
  return (
    <label className="switch">
      <input type="checkbox" role="switch" checked={checked} disabled={disabled}
        onChange={(event) => onChange(event.target.checked)} />
      <span>{label}</span>
    </label>
  );
}

/** A destructive action that needs a second, explicit click. */
export function ConfirmButton({ label, name, onConfirm, disabled }: {
  label: string; name?: string; onConfirm: () => void; disabled?: boolean;
}) {
  const { t } = useLocale();
  const [asking, setAsking] = useState(false);
  if (!asking) {
    return <button type="button" aria-label={name} disabled={disabled} onClick={() => setAsking(true)}>{label}</button>;
  }
  return (
    <span className="confirm">
      {/* Keeping is the safe default: Enter on a stray focus must not delete. */}
      <button type="button" className="danger" onClick={() => { setAsking(false); onConfirm(); }}>{t("confirmDelete")}</button>
      <button type="button" autoFocus onClick={() => setAsking(false)}>{t("keep")}</button>
    </span>
  );
}

/** The Vozvi mark: five bars of an audio envelope. It is a drawing, never a live indicator. */
/** The mark is a drawing of a waveform. It never moves: live activity is shown by the level line, not by the logo. */
export function Mark({ size = 20 }: { size?: number }) {
  return (
    <svg viewBox="0 0 20 16" width={size} height={size * 0.8} fill="currentColor" aria-hidden="true">
      {[[1, 5], [5, 10], [9, 14], [13, 8], [17, 4]].map(([x, h]) => <rect key={x} x={x} y={(16 - h) / 2} width="2.4" height={h} rx="1.2" />)}
    </svg>
  );
}

export function Wordmark() {
  return (
    <span className="wordmark" aria-label="Vozvi">
      <Mark />
      <span aria-hidden="true">vozvi</span>
    </span>
  );
}

/** Activity with no measurable progress: three breathing dots (still when the person asks for less motion). Decoration only; the text beside it says what is happening. */
export function Activity() {
  return <span className="activity" aria-hidden="true"><span /><span /><span /></span>;
}

/**
 * A small set of exclusive choices: native radios in a labelled group, with one sliding highlight. The segments sit in
 * one row while every label fits its share of the width; otherwise they stack, so no label is ever cut or pushed out.
 */
export function Segmented<T extends string>({ label, value, options, onChange, disabled }: {
  label: string; value: T; options: readonly (readonly [T, string])[]; onChange: (value: T) => void; disabled?: boolean;
}) {
  const name = useId();
  const labels = options.map(([, text]) => text).join("\u0000");
  const group = useRef<HTMLDivElement>(null);
  const [stacked, setStacked] = useState(false);
  useLayoutEffect(() => {
    const element = group.current;
    if (!element) return;
    // Each segment is as wide as the widest label plus its padding; the row needs that times the number of segments.
    const fit = () => {
      const texts = [...element.querySelectorAll<HTMLElement>("label > span")];
      const first = element.querySelector("label");
      if (!first || !texts.length) return;
      const pad = parseFloat(getComputedStyle(first).paddingInlineStart) * 2;
      const widest = Math.max(...texts.map((text) => text.offsetWidth)) + pad;
      setStacked(widest * texts.length + 4 > element.clientWidth);
    };
    fit();
    const watch = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(fit);
    watch?.observe(element);
    // Labels change width when the language does or when the interface font arrives.
    void document.fonts?.ready.then(fit);
    return () => watch?.disconnect();
  }, [labels]);
  const index = Math.max(0, options.findIndex(([option]) => option === value));
  return (
    <div className="segmented" ref={group} data-stacked={stacked || undefined} role="radiogroup" aria-label={label} style={{ "--n": options.length, "--i": index } as CSSProperties}>
      {options.map(([option, text]) => (
        <label key={option}>
          <input type="radio" name={name} value={option} checked={option === value} disabled={disabled} onChange={() => onChange(option)} />
          <span>{text}</span>
        </label>
      ))}
    </div>
  );
}
