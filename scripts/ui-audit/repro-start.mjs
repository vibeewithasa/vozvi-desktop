// Timeline of "Start assistance", cold and warm, from the compiled executable: what the screen says and when, what the
// native controller reports, and whether the interface thread was blocked (longest gap between animation frames).
//   node --experimental-strip-types scripts/ui-audit/repro-start.mjs <exe> <outDir>
import { mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { launch, mockProvider, reachHome, until, wait } from "./harness.mjs";

const exe = resolve(process.argv[2]);
const out = resolve(process.argv[3]);
mkdirSync(out, { recursive: true });
const mock = await mockProvider();
const app = await launch(exe);
const runs = [];
try {
  const main = await app.connect();
  await reachHome(main, mock);
  for (const label of ["cold", "warm"]) {
    await main.run(`window.__gaps = []; window.__last = performance.now(); (function tick(){ const now = performance.now(); window.__gaps.push(now - window.__last); window.__last = now; window.__raf = requestAnimationFrame(tick); })();`);
    const timeline = [];
    const t0 = Date.now();
    const sample = async () => {
      const [native, ui] = await Promise.all([
        main.native("capture_status").then((s) => s.state).catch(() => "?"),
        main.run(`JSON.stringify({ status: document.querySelector('.capture [role=status]')?.textContent, start: (() => { const b = document.querySelector('.capture-actions button'); return b ? { text: b.textContent, disabled: b.disabled } : null; })(), busy: document.querySelector('.capture [aria-busy=true]') !== null })`).then(JSON.parse),
      ]);
      const key = JSON.stringify([native, ui.status, ui.start?.text, ui.start?.disabled, ui.busy]);
      if (timeline.at(-1)?.key !== key) timeline.push({ ms: Date.now() - t0, native, ...ui, key });
    };
    await main.click("Start assistance", ".capture");
    timeline.push({ ms: Date.now() - t0, note: "clicked" });
    const stop = Date.now() + 60000;
    while (Date.now() < stop) {
      await sample();
      if (timeline.at(-1).native === "capturing") break;
      await wait(40);
    }
    await wait(400);
    await sample();
    const gaps = await main.run("cancelAnimationFrame(window.__raf); JSON.stringify(window.__gaps)").then(JSON.parse);
    runs.push({ label, timeline: timeline.map((step) => { const rest = { ...step }; delete rest.key; return rest; }), longestFrameGapMs: Math.round(Math.max(...gaps)), framesOver100ms: gaps.filter((g) => g > 100).length });
    await main.click("End session");
    await until(async () => (await main.native("capture_status")).state === "idle", "idle", 20000);
    await wait(800);
  }
  writeFileSync(join(out, "start-timeline.json"), JSON.stringify(runs, null, 2));
  for (const run of runs) {
    console.log(`== ${run.label}: longest frame gap ${run.longestFrameGapMs} ms, frames over 100 ms: ${run.framesOver100ms}`);
    for (const step of run.timeline) console.log(String(step.ms).padStart(6), step.note ?? `${step.native} | ${step.status} | start=${JSON.stringify(step.start)}`);
  }
} finally {
  mock.close();
  await app.close();
}
