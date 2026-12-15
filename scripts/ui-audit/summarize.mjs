// Groups a layout-audit.json by defect, so one cause is read once.  node scripts/ui-audit/summarize.mjs <layout-audit.json> [limit]
import { readFileSync } from "node:fs";
const data = JSON.parse(readFileSync(process.argv[2], "utf8"));
const groups = {};
for (const f of data.findings) for (const i of f.issues) {
  const key = `${i.kind} | ${i.el.slice(0, 52)} | ${i.detail.replace(/[\d.]+/g, "#").slice(0, 50)}`;
  (groups[key] ??= new Set()).add(`${f.screen}@${f.size}${f.locale ? "/" + f.locale : ""}${f.text ? "/" + f.text : ""}`);
}
const rows = Object.entries(groups).sort((a, b) => b[1].size - a[1].size);
for (const [key, where] of rows.slice(0, Number(process.argv[3] ?? 40))) console.log(String(where.size).padStart(3), key, "::", [...where].slice(0, 2).join(" ; "));
console.log("distinct defects:", rows.length, "| checks:", data.checks, "| console errors:", data.consoleErrors?.length ?? 0);
