// Layout audit of the compiled executable: every screen of the main window and the floating window, at the supported
// sizes, in both languages and themes, with menus open. Synthetic data only. Viewport sizes are emulated through
// DevTools (CSS pixels); native window sizing and Windows scaling are checked separately with real input.
//   node --experimental-strip-types scripts/ui-audit/layout-audit.mjs <exe> <outDir> [--quick] [--shots]
/* global document, HTMLTextAreaElement */
import { mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { chooseEnglish, launch, mockProvider, reachHome, until, wait } from "./harness.mjs";
import { auditPage } from "./layout-checks.mjs";

const args = process.argv.slice(2).filter((a) => !a.startsWith("--"));
const flag = (name) => process.argv.includes("--" + name);
const exe = resolve(args[0]);
const out = resolve(args[1]);
mkdirSync(out, { recursive: true });

const MAIN_SIZES = [[460, 480], [460, 640], [640, 480], [800, 600], [1024, 768], [1280, 720], [1366, 768], [1920, 1080]];
const FLOAT_SIZES = [[320, 280], [360, 400], [400, 500], [477, 560], [480, 560], [640, 800], [477, 330]];
const quick = flag("quick");
const mainSizes = quick ? [[460, 480], [640, 480], [1280, 720]] : MAIN_SIZES;
const floatSizes = quick ? [[320, 280], [477, 560]] : FLOAT_SIZES;

const mock = await mockProvider({ delay: 600 });
const app = await launch(exe);
const findings = [];
let checks = 0;

/** Runs the in-page audit at each size and records anything found. */
async function sweep(page, label, sizes, context) {
  for (const [width, height] of sizes) {
    await page.size(width, height);
    await wait(140);
    const issues = await page.call(auditPage.toString());
    checks++;
    if (issues.length) {
      findings.push({ screen: label, size: `${width}x${height}`, ...context, issues });
      if (flag("shots")) await page.shot(join(out, "shots", `${label}-${context.locale}-${context.theme}-${width}x${height}.png`.replace(/[^\w.-]+/g, "_")));
    }
  }
  await page.unsize();
}

const nav = (page, index) => page.call(((i) => {
  const items = [...document.querySelectorAll(".sidebar nav > button:not(.return-session)")];
  items[i]?.click();
  return items.length;
}).toString(), index);
const settingsTab = (page, index) => page.call(((i) => { [...document.querySelectorAll(".settings-nav button")][i]?.click(); return document.querySelectorAll(".settings-nav button").length; }).toString(), index);
const screenName = (page) => page.run("document.querySelector('.view:not([hidden]) h1, .page-title, h1:not(.visually-hidden)')?.textContent ?? document.querySelector('h1')?.textContent ?? ''");

async function mainTour(main, context) {
  const count = await nav(main, 0);
  for (let i = 0; i < count; i++) {
    await nav(main, i);
    await wait(250);
    const name = (await screenName(main)) || `section${i}`;
    const last = i === count - 1;
    if (!last) {
      await sweep(main, `main-${i}-${name}`, mainSizes, context);
      continue;
    }
    const tabs = await settingsTab(main, 0);
    for (let t = 0; t < tabs; t++) {
      await settingsTab(main, t);
      await wait(250);
      if (t === tabs - 1) await main.run("document.querySelector('details.diagnostics:not([open]) summary')?.click()");
      await sweep(main, `main-settings-tab${t}`, mainSizes, context);
    }
  }
  // Home with the listening picker open, the one disclosure on the start screen.
  await nav(main, 0);
  await main.run("document.querySelector('.setup-listen:not([open]) summary')?.click()");
  await wait(250);
  await sweep(main, "main-home-listen-open", mainSizes, context);
}

async function floatingTour(floating, context) {
  for (const options of [false, true]) {
    await floating.run(`(() => { const open = document.querySelector('.options-panel') !== null; if (open !== ${options}) document.querySelector('[aria-controls=floating-options]').click(); })()`);
    await wait(350);
    await sweep(floating, `floating-${options ? "options" : "closed"}`, floatSizes, context);
  }
  await floating.run("document.querySelector('.options-panel') && document.querySelector('[aria-controls=floating-options]').click()");
}

/** Types a question in the composer and sends it by hand, then waits for the mock provider's answer to be on screen. */
async function ask(main, text, expected) {
  await until(() => main.run("document.querySelector('.composer textarea')?.disabled === false"), "composer ready", 20000);
  await main.call(((value) => {
    const box = document.querySelector(".composer textarea");
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value").set.call(box, value);
    box.dispatchEvent(new Event("input", { bubbles: true }));
  }).toString(), text);
  await until(() => main.run("document.querySelector('.composer button[type=submit]')?.disabled === false"), "send enabled");
  await main.run("document.querySelector('.composer button[type=submit]').click()");
  await until(async () => (await main.text()).includes(expected), "answer: " + expected, 20000).catch(async (error) => {
    console.log("no answer; alerts:", await main.run("[...document.querySelectorAll('[role=alert]')].map((n) => n.textContent).join(' | ')"), "| box:", await main.run("document.querySelector('.composer textarea')?.value"));
    throw error;
  });
}

/** A live session: start, answers (short and long), the floating window over them, pause, end, and the replace dialog. */
async function sessionTour(main, context) {
  mock.state.status = 200;
  await nav(main, 0);
  await wait(300);
  await main.run("document.querySelector('.capture-actions button').click()");
  await wait(300);
  // An earlier pass left its conversation on screen: starting again asks before replacing it.
  await main.run("document.querySelector('.confirm-start .danger')?.click()");
  await until(async () => (await main.native("capture_status")).state === "capturing", "capture", 30000).catch(async (error) => {
    console.log("start did not reach capturing:", await main.run("document.querySelector('.capture')?.innerText.slice(0, 400)"), "|", JSON.stringify(await main.native("capture_status")).slice(0, 300));
    throw error;
  });
  await wait(500);
  await sweep(main, "session-empty", mainSizes, context);
  await ask(main, "Tell me about a system you scaled.", "Second half.");
  await sweep(main, "session-answer", mainSizes, context);
  await ask(main, "Show a long answer please.", "Paragraph 8");
  await sweep(main, "session-long-answer", mainSizes, context);
  // The provider refuses (quota): the failure, its note and the retry controls must still fit, floating window included.
  mock.state.status = 429;
  await ask(main, "One more question after the limit.", context.locale === "es" ? "cuota" : "quota");
  await sweep(main, "session-quota-error", mainSizes, context);

  await main.native("open_assistant", { alwaysOnTop: false });
  const floating = await app.connect(true);
  await floating.run(`localStorage.setItem("vozvi.ui.locale", ${JSON.stringify(context.locale)}); localStorage.setItem("vozvi.theme", ${JSON.stringify(context.theme)}); location.reload()`);
  await wait(1500);
  for (const text of quick ? ["larger"] : ["regular", "larger"]) {
    await floating.run(`localStorage.setItem("vozvi.textSize", ${JSON.stringify(text)}); location.reload()`);
    await wait(1300);
    await floatingTour(floating, { ...context, text, state: "session" });
  }
  await main.native("pause_capture").catch(async (error) => {
    console.log("pause refused; status:", JSON.stringify(await main.native("capture_status")).slice(0, 400));
    throw error;
  });
  await wait(700);
  await sweep(main, "session-paused", mainSizes, context);
  await floating.run("location.reload()");
  await wait(1300);
  await floatingTour(floating, { ...context, text: "larger", state: "paused" });
  await main.native("stop_capture");
  await until(async () => (await main.native("capture_status")).state === "idle", "idle", 20000);
  await wait(700);
  await sweep(main, "session-ended", mainSizes, context);
  await main.run("document.querySelector('.capture-actions button').click()");
  await wait(400);
  await sweep(main, "session-replace-dialog", mainSizes, context);
  await main.run("document.querySelector('.confirm-start button').click()");
  await floating.run("location.reload()");
  await wait(1300);
  await floatingTour(floating, { ...context, text: "regular", state: "ended" });
}

try {
  // First run: language choice and the two setup steps, on a fresh profile.
  const first = await app.connect();
  await until(async () => (await first.text()).trim().length > 0, "first paint");
  const ctx0 = { locale: "-", theme: "dark" };
  await first.theme("dark");
  await sweep(first, "welcome", [[460, 480], [640, 480], [1280, 720]], ctx0);
  await chooseEnglish(first);
  await until(() => first.run("document.querySelector('.onboarding') !== null"), "first-run setup");
  await sweep(first, "onboarding-1", mainSizes, { locale: "en", theme: "dark" });
  await first.click("Skip for now");
  await until(async () => (await first.text()).includes("Add your résumé"), "second step");
  await sweep(first, "onboarding-2", mainSizes, { locale: "en", theme: "dark" });
  await first.click("Go to Home");
  await reachHome(first, mock);

  for (const locale of ["en", "es"]) for (const theme of ["dark", "light"]) {
    if (quick && !(theme === "dark")) continue;
    await first.run(`localStorage.setItem("vozvi.ui.locale", ${JSON.stringify(locale)}); localStorage.setItem("vozvi.theme", ${JSON.stringify(theme)}); location.reload()`);
    await until(() => first.run("document.querySelector('.sidebar') !== null"), "reload");
    await wait(600);
    const context = { locale, theme };
    // The light theme changes colour only; one representative sweep covers it.
    if (theme === "dark") await mainTour(first, context);
    else await sweep(first, "main-home", mainSizes.filter((_, i) => i % 3 === 0), context);

    await first.native("open_assistant", { alwaysOnTop: false });
    const floating = await app.connect(true);
    await floating.run(`localStorage.setItem("vozvi.ui.locale", ${JSON.stringify(locale)}); localStorage.setItem("vozvi.theme", ${JSON.stringify(theme)}); location.reload()`);
    await wait(1500);
    for (const text of quick ? ["regular", "larger"] : ["regular", "large", "larger"]) {
      await floating.run(`localStorage.setItem("vozvi.textSize", ${JSON.stringify(text)}); location.reload()`);
      await wait(1300);
      await floatingTour(floating, { ...context, text, state: "idle" });
    }
    if (theme === "dark") await sessionTour(first, context);
  }
  writeFileSync(join(out, "layout-audit.json"), JSON.stringify({ generated: new Date().toISOString(), checks, findings, consoleErrors: app.consoleErrors }, null, 2));
  const byKind = {};
  for (const f of findings) for (const i of f.issues) byKind[i.kind] = (byKind[i.kind] ?? 0) + 1;
  console.log("checks:", checks, "screens with issues:", findings.length, "by kind:", JSON.stringify(byKind), "console errors:", app.consoleErrors.length);
} finally {
  mock.close();
  await app.close();
}
