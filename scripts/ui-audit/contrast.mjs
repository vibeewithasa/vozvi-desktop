// Checks the colour tokens of src/styles/tokens.css against WCAG 2.2 AA (text 4.5:1, controls and focus 3:1).
//   node scripts/ui-audit/contrast.mjs
import { readFileSync } from "node:fs";

const css = readFileSync(new URL("../../src/styles/tokens.css", import.meta.url), "utf8");
const block = (source) => Object.fromEntries([...source.matchAll(/--([a-z0-9-]+):\s*(#[0-9a-f]{3,6})\s*;/gi)].map(([, name, value]) => [name, value]));
const darkStart = css.indexOf(':root, :root[data-theme="dark"]');
const lightStart = css.indexOf(':root[data-theme="light"]');
const dark = block(css.slice(darkStart, lightStart));
const light = block(css.slice(lightStart, css.indexOf("@media (forced-colors")));

const channel = (value) => { const v = value / 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; };
const luminance = (hex) => {
  const h = hex.length === 4 ? "#" + [...hex.slice(1)].map((c) => c + c).join("") : hex;
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16));
  return 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
};
const ratio = (a, b) => { const [x, y] = [luminance(a), luminance(b)].sort((m, n) => n - m); return (x + 0.05) / (y + 0.05); };

// [foreground, background, minimum, what it is used for]
const pairs = [
  ["ink", "canvas", 4.5, "body text on the sheet"], ["ink", "raised", 4.5, "text on fields and the composer"], ["ink", "raised-2", 4.5, "text on selected rows and secondary buttons"],
  ["ink", "thumb", 4.5, "selected segment"], ["ink-2", "raised", 4.5, "unselected segment"], ["ink", "frame", 4.5, "navigation text"], ["ink", "glass", 4.5, "floating window text"],
  ["ink-2", "canvas", 4.5, "secondary text"], ["ink-2", "raised", 4.5, "secondary text on fields"], ["ink-2", "raised-2", 4.5, "secondary text on selected rows"],
  ["ink-2", "frame", 4.5, "secondary text in the rail"], ["ink-2", "glass", 4.5, "question labels in the floating window"],
  ["ink-3", "canvas", 4.5, "metadata"], ["ink-3", "raised", 4.5, "metadata on fields"], ["ink-3", "frame", 4.5, "metadata in the rail"], ["ink-3", "glass", 4.5, "metadata in the floating window"],
  ["accent-ink", "accent", 4.5, "primary button label"], ["accent-ink", "accent-hover", 4.5, "primary button label, hover"],
  ["danger", "canvas", 4.5, "error text"], ["danger", "glass", 4.5, "End label in the floating window"], ["danger", "raised", 4.5, "error text on fields"],
  ["warn", "canvas", 4.5, "warning text"], ["warn", "raised", 4.5, "pending notice"],
  ["control", "canvas", 3, "control boundaries"], ["control", "raised", 3, "control boundaries on fields"], ["control", "glass", 3, "control boundaries in the floating window"],
  ["focus", "canvas", 3, "focus ring"], ["focus", "frame", 3, "focus ring in the rail"], ["focus", "glass", 3, "focus ring in the floating window"],
];
let failures = 0;
for (const [name, theme] of [["light", light], ["dark", dark]]) {
  for (const [fg, bg, minimum, use] of pairs) {
    if (!theme[fg] || !theme[bg]) { console.log(`SKIP  ${name} ${fg}/${bg}: token missing`); failures++; continue; }
    const value = ratio(theme[fg], theme[bg]);
    const pass = value >= minimum;
    if (!pass) failures++;
    console.log(`${pass ? "PASS" : "FAIL"}  ${name.padEnd(5)} ${fg.padEnd(10)} on ${bg.padEnd(9)} ${value.toFixed(2).padStart(5)}:1 (needs ${minimum})  ${use}`);
  }
}
console.log(failures ? `${failures} pair(s) below AA` : "all pairs meet AA");
process.exit(failures ? 1 : 0);
