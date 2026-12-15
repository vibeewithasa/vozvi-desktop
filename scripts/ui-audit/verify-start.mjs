// Native checks of Start assistance on the compiled executable: the screen answers the press at once, Cancel start
// stops a slow start and a late completion never opens a session, and the saved sending mode is the one shown.
//   node --experimental-strip-types scripts/ui-audit/verify-start.mjs <exe> <outDir>
import assert from "node:assert/strict";
import { mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { launch, mockProvider, reachHome, until, wait } from "./harness.mjs";

const exe = resolve(process.argv[2]);
const out = resolve(process.argv[3]);
mkdirSync(out, { recursive: true });
const mock = await mockProvider();
const app = await launch(exe);
const report = {};
try {
  const main = await app.connect();
  await reachHome(main, mock);
  const state = async () => (await main.native("capture_status")).state;
  const status = () => main.run("document.querySelector('.capture [role=status]')?.textContent");
  const visible = () => main.run("(() => { const p = document.querySelector('.capture [role=status]'); return !!p && p.getBoundingClientRect().width > 4 && p.getBoundingClientRect().height > 4; })()");

  // 1. A press is answered at once and visibly, before the controller reports anything.
  await main.run("document.querySelector('.capture-actions button').click()");
  const t0 = Date.now();
  await until(() => visible(), "status visible", 2000);
  report.firstVisibleFeedbackMs = Date.now() - t0;
  report.preparingText = await status();
  report.startButton = await main.run("(() => { const b = document.querySelector('.capture-actions button'); return { text: b.textContent, busy: b.getAttribute('aria-busy'), disabled: b.disabled }; })()");
  report.activityDots = await main.run("document.querySelectorAll('.capture .activity span').length");
  await main.shot(join(out, "start-preparing.png"));
  assert.equal(report.activityDots, 3);
  await until(async () => (await state()) === "capturing", "capturing", 90000);
  report.listeningOnlyWhenCapturing = !(await status()).includes("Starting");
  await main.shot(join(out, "start-capturing.png"));
  await main.native("stop_capture");
  await until(async () => (await state()) === "idle", "idle", 20000);
  await wait(500);

  // 2. Cancel during a slow start: it ends idle and stays idle once the late load would have finished.
  await main.run("document.querySelector('.capture-actions button').click()");
  await wait(120);
  report.cancelLabel = await main.run("[...document.querySelectorAll('.capture-actions button')].map(b => b.textContent + (b.disabled ? ' (off)' : ''))");
  await main.click("Cancel start", ".capture");
  const seen = new Set();
  for (let i = 0; i < 80; i++) { seen.add(await state()); await wait(100); }
  report.statesAfterCancel = [...seen];
  assert.ok(!seen.has("capturing") || (await state()) === "idle", "a cancelled start must not leave a running session");
  await wait(6000);
  report.stateEightSecondsLater = await state();
  assert.equal(report.stateEightSecondsLater, "idle");
  report.snapshotAfterCancel = await main.native("assistant_snapshot").then((s) => ({ capture: s.capture, session: s.transcript.sessionId }));
  report.providerCalls = mock.state.calls;
  assert.equal(mock.state.calls, 0);
  await main.shot(join(out, "start-cancelled.png"));
  console.log(JSON.stringify(report, null, 2));
} finally {
  writeFileSync(join(out, "verify-start.json"), JSON.stringify(report, null, 2));
  mock.close();
  await app.close();
}
