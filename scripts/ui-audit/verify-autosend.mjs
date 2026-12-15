// Native check of the sending mode: the saved preference is the mode Home starts in, Start authorizes exactly that
// mode for the session, manual can be picked before starting without touching the saved preference, and nothing
// starts or is sent before Start.
//   node --experimental-strip-types scripts/ui-audit/verify-autosend.mjs <exe> <outDir>
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { launch, mockProvider, reachHome, until, wait } from "./harness.mjs";

const exe = resolve(process.argv[2]);
const out = resolve(process.argv[3]);
mkdirSync(out, { recursive: true });
const mock = await mockProvider();
const settingsDir = join(mkdtempSync(join(process.env.TEMP ?? ".", "vozvi-auto-")), "settings");
const report = {};
// Settings load a moment after the window opens: wait for the control instead of reading it early.
const mode = async (main) => {
  const read = () => main.run("document.querySelector('.send-mode input:checked')?.closest('label')?.textContent.trim() ?? null");
  for (let i = 0; i < 25; i++) { const value = await read(); if (value) return value; await wait(200); }
  return null;
};
const noteOf = (main) => main.run("document.querySelector('.composer [role=status], .live [role=status]')?.textContent ?? document.body.innerText.match(/(Automatic|Manual) sending[^.]*\\./)?.[0] ?? null");
const nav = (main, i) => main.run(`document.querySelectorAll('.sidebar nav > button:not(.return-session)')[${i}].click()`);
async function session(first) {
  const app = await launch(exe, { settingsDir });
  try { const main = await app.connect(); await reachHome(main, first ? mock : undefined); return { app, main }; }
  catch (e) { await app.close(); throw e; }
}
let { app, main } = await session(true);
try {
  report.freshInstallMode = await mode(main);
  await nav(main, 3);
  await until(async () => (await main.text()).includes("Send questions automatically by default"), "response style page");
  report.responseStyleNav = await main.run("document.querySelector('.sidebar nav > button[aria-current=page]')?.textContent.trim()");
  await main.change("Send questions automatically by default", true);
  await wait(200);
  await nav(main, 0); await wait(300);
  report.unsavedDraftHome = { mode: await mode(main), startDisabled: await main.run("document.querySelector('.capture-actions button')?.disabled") };
  await nav(main, 3); await wait(200);
  await main.click("Save settings", ".save-bar");
  await until(async () => (await main.text()).includes("Settings saved."), "saved");
  await nav(main, 0); await wait(300);
  report.savedHomeMode = await mode(main);
  await main.shot(join(out, "home-auto-saved.png"));
} finally { await app.close(); }
({ app, main } = await session(false));
try {
  report.afterRestartMode = await mode(main);
  report.stateOnOpen = (await main.native("capture_status")).state;
  report.callsOnOpen = mock.state.calls;
  await main.click("Start assistance", ".capture");
  await until(async () => (await main.native("capture_status")).state === "capturing", "capture", 60000);
  await wait(700);
  report.sessionNote = await noteOf(main);
  report.callsAfterStart = mock.state.calls;
  await main.shot(join(out, "session-auto.png"));
  await main.click("Stop capture", "body").catch(() => {});
} finally { await app.close(); }
({ app, main } = await session(false));
try {
  report.modeBeforeManualPick = await mode(main);
  await main.run("[...document.querySelectorAll('.send-mode label')].find((l) => /Manual/.test(l.textContent)).querySelector('input').click()");
  await wait(300);
  report.modeAfterManualPick = await mode(main);
  await main.click("Start assistance", ".capture");
  await until(async () => (await main.native("capture_status")).state === "capturing", "capture", 60000);
  await wait(700);
  report.manualSessionNote = await noteOf(main);
  report.callsManualSession = mock.state.calls;
  await main.shot(join(out, "session-manual.png"));
} finally { await app.close(); }
({ app, main } = await session(false));
try {
  report.savedPreferenceKept = await mode(main);
} finally { mock.close(); await app.close(); }
writeFileSync(join(out, "autosend.json"), JSON.stringify(report, null, 2));
console.log(JSON.stringify(report, null, 2));
