// Real screenshots of the compiled Windows executable with synthetic data only (no real provider, no real quota).
//   node --experimental-strip-types scripts/ui-audit/capture.mjs <exe> <outDir>
// Starts the app with isolated settings and a loopback mock provider, drives it through DevTools and saves the
// WebView pixels. Native window composition (acrylic over other apps) is not visible to DevTools; see backdrop.ps1.
// Functions passed through toString() run inside the WebView.
/* global document, getComputedStyle, innerWidth */
import assert from "node:assert/strict";
import { execFile, spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { makeDocx, makePdf } from "../../src/documents/fixtures.ts";
import { chooseEnglish } from "./harness.mjs";

const root = fileURLToPath(new URL("../../", import.meta.url));
const exe = resolve(root, process.argv[2] ?? "../gt/release/vozvi-desktop.exe");
const out = resolve(root, process.argv[3] ?? "../evidence/ui-obsidian/final");
const models = process.env.VOZVI_MODELS_DIR ?? join(dirname(exe), "models");
assert.ok(existsSync(exe), exe);
mkdirSync(out, { recursive: true });
const scratch = mkdtempSync(join(process.env.TEMP ?? ".", "vozvi-capture-"));
const docs = join(scratch, "docs");
mkdirSync(docs);
const exec = promisify(execFile);
const wait = (ms) => new Promise((done) => setTimeout(done, ms));
const report = { shots: [], consoleErrors: [], layout: [] };

const until = async (action, label, timeout = 15000) => {
  const stop = Date.now() + timeout;
  while (Date.now() < stop) {
    const value = await action();
    if (value) return value;
    await wait(100);
  }
  throw Error("Timed out: " + label);
};
const listen = (server) => new Promise((done, reject) => {
  server.once("error", reject);
  server.listen(0, "127.0.0.1", () => done(server.address().port));
});

const answers = [
  "- Lead with the outcome: the service moved from nightly batches to streaming and cut reconciliation lag from hours to seconds.\n- Then name the constraint that shaped it: exactly-once effects on top of an at-least-once log.\n\nClose with what you would change next time: add replay tooling earlier, before the first incident.",
  "- Start with the failure you were guarding against, not the tool.\n- Say what you measured before and after.\n\nAn example: partition keys by account so one noisy tenant cannot stall the rest, then verify with a lag dashboard per partition.",
  "I would frame it in three beats: the situation, the decision and its trade-off, and the result in one number. Keep it under a minute, and offer to go deeper on the part they ask about.",
  "- Be honest about the gap.\n- Show how you would close it in the first weeks.\n\nThen point to the closest thing you have shipped and why it transfers.",
];
let served = 0;
const mock = createServer(async (request, response) => {
  let raw = "";
  for await (const part of request) raw += part;
  const input = JSON.parse(JSON.parse(raw).messages[1].content);
  response.writeHead(200, { "content-type": "text/event-stream" });
  const text = input.question.startsWith("Show a long") ? answers.join("\n\n") : answers[served++ % answers.length];
  const frame = (delta, reason = null) => response.write("data: " + JSON.stringify({ choices: [{ delta, finish_reason: reason }] }) + "\n\n");
  const cut = Math.floor(text.length / 2);
  frame({ content: text.slice(0, cut) });
  await wait(input.question.startsWith("Show a long") ? 60000 : 250);
  if (response.destroyed) return;
  frame({ content: text.slice(cut) }, "stop");
  response.end("data: [DONE]\n\n");
});
const mockPort = await listen(mock);
const endpoint = `http://127.0.0.1:${mockPort}/v1/chat/completions`;

const file = (name, content) => { const path = join(docs, name); writeFileSync(path, content); return path; };
const resumePdf = file("resume-synthetic.pdf", makePdf([["SYNTHETIC RESUME", "Built a Kafka ingestion service.", "Led a team of three engineers."], ["Education", "Synthetic University, Computer Science."]]));
const portfolioDocx = file("portfolio-synthetic.docx", makeDocx({ heading: "Portfolio", paragraphs: ["Designed a payments reconciliation tool."], item: "Reduced manual review time", table: [["Skill", "Years"], ["TypeScript", "5"]] }));
const notesTxt = file("notes-synthetic.txt", "Mentors new developers.\n\nPrefers small, reviewable changes.");
const jobMd = file("vacancy-synthetic.md", "# Vacancy\n\nSenior platform engineer. Go and Kubernetes experience required.\n");

const VIEW = ".view:not([hidden])";
// Where each screen of the tour lives: a main section, then optionally a Settings section and the diagnostics disclosure.
const ROUTES = {
  "AI Connections": ["Settings", "Artificial intelligence"], "AI Instructions": ["Response style"], "Test AI": ["Settings", "Advanced", "Diagnostics"],
  "My Information": ["My profile"], "Job Context": ["Vacancy"], Settings: ["Settings", "General"],
  "Settings Floating": ["Settings", "Floating window"], "Settings Audio": ["Settings", "Audio"], "Settings Privacy": ["Settings", "Privacy & data"], "Settings Advanced": ["Settings", "Advanced"],
  Inicio: ["Inicio"], Configuración: ["Ajustes", "General"], "Ajustes IA": ["Ajustes", "Inteligencia artificial"],
};
const portProbe = createServer();
const debugPort = await listen(portProbe);
await new Promise((done) => portProbe.close(done));
const child = spawn(exe, [], {
  cwd: dirname(exe), windowsHide: false, stdio: "ignore",
  env: {
    ...process.env, VOZVI_MODELS_DIR: models,
    VOZVI_SETTINGS_DIR: join(scratch, "settings"), WEBVIEW2_USER_DATA_FOLDER: join(scratch, "webview"),
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: "--remote-debugging-address=127.0.0.1 --remote-debugging-port=" + debugPort,
  },
});
let exited;
child.on("exit", (code) => { exited = code; });
const sockets = [];
const targets = async () => {
  try {
    const response = await fetch(`http://127.0.0.1:${debugPort}/json/list`, { signal: AbortSignal.timeout(1000) });
    return (await response.json()).filter((target) => target.type === "page" && target.url.includes("tauri.localhost"));
  } catch { return []; }
};

async function connect(floating = false) {
  const target = await until(async () => (await targets()).find((page) => page.url.includes("?assistant") === floating), "WebView2 target");
  const socket = new WebSocket(target.webSocketDebuggerUrl);
  sockets.push(socket);
  await new Promise((done, reject) => { socket.addEventListener("open", done, { once: true }); socket.addEventListener("error", reject, { once: true }); });
  let serial = 0;
  const pending = new Map();
  socket.addEventListener("message", ({ data }) => {
    const message = JSON.parse(data);
    if (message.method === "Log.entryAdded" && message.params.entry.level === "error") report.consoleErrors.push(message.params.entry.text);
    if (message.method === "Runtime.exceptionThrown") report.consoleErrors.push(message.params.exceptionDetails.exception?.description ?? message.params.exceptionDetails.text);
    pending.get(message.id)?.(message);
  });
  const cdp = (method, params = {}) => new Promise((done, reject) => {
    const id = ++serial;
    const timer = setTimeout(() => { pending.delete(id); reject(Error(method + " timed out")); }, 20000);
    pending.set(id, (message) => {
      clearTimeout(timer); pending.delete(id);
      if (message.error || message.result?.exceptionDetails) reject(Error(message.result?.exceptionDetails?.exception?.description ?? message.error?.message ?? method));
      else done(message.result);
    });
    socket.send(JSON.stringify({ id, method, params }));
  });
  await cdp("Runtime.enable");
  await cdp("Log.enable");
  const run = async (expression) => (await cdp("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true })).result.value;
  const call = (body, ...args) => run("(" + body + ")(..." + JSON.stringify(args) + ")");
  const page = {
    run, cdp, call,
    native: (name, args = {}) => run(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(name)},${JSON.stringify(args)})`),
    text: () => run("document.body?.innerText ?? ''"),
    click: (name, area = "body") => until(() => call(((name, area) => {
      const button = [...document.querySelectorAll(area)].flatMap((node) => [...node.querySelectorAll("button, summary")])
        .find((item) => (item.getAttribute("aria-label") ?? item.textContent.trim()) === name && item.getClientRects().length);
      if (!button || button.disabled) return false;
      button.click();
      return true;
    }).toString(), name, area), "button " + name),
    go: async (section) => {
      const [first, tab, summary] = ROUTES[section] ?? [section];
      await page.click(first, ".sidebar nav");
      if (tab) await page.click(tab, ".settings-nav");
      if (summary && !(await page.run("document.querySelector('details.diagnostics')?.open"))) await page.click(summary, ".diagnostics");
    },
    change: (label, value, area = "body") => until(() => call(((label, value, area) => {
      const item = [...document.querySelectorAll(area)].flatMap((node) => [...node.querySelectorAll("label")])
        .find((node) => (node.firstChild?.textContent.trim() === label || node.textContent.trim() === label) && node.getClientRects().length);
      const control = item?.querySelector("input,select,textarea");
      if (!control || control.matches(":disabled")) return false;
      if (control.type === "checkbox") { if (control.checked !== value) control.click(); return control.checked === value; }
      Object.getOwnPropertyDescriptor(Object.getPrototypeOf(control), "value").set.call(control, value);
      control.dispatchEvent(new Event(control.tagName === "SELECT" ? "change" : "input", { bubbles: true }));
      return true;
    }).toString(), label, value, area), "control " + label),
    choose: (name, value) => until(() => call(((name, value) => {
      const radio = document.querySelector(`input[name="${name}"][value="${value}"]`);
      if (!radio || radio.matches(":disabled") || !radio.getClientRects().length) return false;
      if (!radio.checked) radio.click();
      return radio.checked;
    }).toString(), name, value), name + " " + value),
    pick: async (selector, paths) => {
      const { root: dom } = await cdp("DOM.getDocument", { depth: -1 });
      const { nodeId } = await cdp("DOM.querySelector", { nodeId: dom.nodeId, selector });
      assert.ok(nodeId, selector);
      await cdp("DOM.setFileInputFiles", { nodeId, files: paths });
    },
    /** `theme` forces data-theme so both palettes are shot whatever the OS prefers. */
    shot: async (name, width, height, theme = "dark", scale = 1) => {
      await cdp("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: scale, mobile: false });
      await run(`localStorage.setItem("vozvi.theme", ${JSON.stringify(theme)}); document.documentElement.dataset.theme = ${JSON.stringify(theme)};`);
      await wait(450);
      const problems = await call((() => ({
        horizontalScroll: document.documentElement.scrollWidth > innerWidth,
        clipped: [...document.querySelectorAll("button, label, h1, h2, .pill, dd")].filter((n) => n.getClientRects().length && n.scrollWidth > n.clientWidth + 2
          && getComputedStyle(n).overflow === "visible").map((n) => n.tagName + " " + n.textContent.trim().slice(0, 50)).slice(0, 8),
      })).toString());
      if (problems.horizontalScroll || problems.clipped.length) report.layout.push({ name, ...problems });
      const png = await cdp("Page.captureScreenshot", { format: "png" });
      writeFileSync(join(out, name + ".png"), Buffer.from(png.data, "base64"));
      report.shots.push(name);
      await cdp("Emulation.clearDeviceMetricsOverride");
    },
    top: () => run("document.querySelector('.content')?.scrollTo(0, 0); scrollTo(0, 0)"),
  };
  return page;
}

const SECTIONS = [["home", "Home"], ["profile", "My Information"], ["job", "Job Context"], ["settings", "Settings"], ["settings-floating", "Settings Floating"], ["settings-audio", "Settings Audio"], ["instructions", "AI Instructions"], ["connections", "AI Connections"], ["settings-privacy", "Settings Privacy"], ["settings-advanced", "Settings Advanced"], ["test", "Test AI"]];
const tour = async (app, prefix, theme, [w, h] = [1280, 780], only) => {
  for (const [id, label] of SECTIONS) {
    if (only && !only.includes(id)) continue;
    await app.go(label);
    await app.top();
    await app.shot(`${prefix}-${id}-${theme}`, w, h, theme);
  }
};

try {
  const main = await connect();
  await until(async () => (await main.text()).trim().length > 0, "first paint");
  if (await main.run("document.querySelector('.welcome') !== null")) {
    await main.shot("welcome-dark", 1280, 780, "dark");
    await main.shot("welcome-light", 1280, 780, "light");
    await chooseEnglish(main);
    await until(() => main.run("document.querySelector('.onboarding') !== null"), "first-run setup");
    for (const theme of ["dark", "light"]) await main.shot(`onboarding-ai-${theme}`, 1280, 780, theme);
    await main.shot("onboarding-ai-min-dark", 460, 700, "dark");
    await main.click("Skip for now");
    await until(async () => (await main.text()).includes("Add your résumé"), "second step");
    await main.shot("onboarding-profile-dark", 1280, 780, "dark");
    await main.click("Go to Home");
  }
  await until(() => main.run("document.querySelector('.sidebar') !== null"), "main application");
  await main.go("Home");
  for (const theme of ["dark", "light"]) await main.shot(`home-idle-${theme}`, 1280, 780, theme);
  await main.shot("home-idle-min-dark", 460, 700, "dark");
  await main.shot("home-idle-hidpi-dark", 1536, 864, "dark", 1.25);

  await main.go("AI Connections");
  await main.choose("provider", "api");
  await main.change("Chat Completions URL", endpoint);
  await main.change("Provider model ID", "fixture-model");
  await main.change("New API credential", "fixture-only-credential");
  await main.click("Save settings", ".save-bar");
  await until(async () => (await main.text()).includes("Settings saved."), "settings saved");
  await main.shot("ai-before-test-dark", 1280, 780, "dark");
  await main.click("Test the connection");
  await until(async () => /Last test completed/.test(await main.text()), "connection test", 20000);
  await main.shot("ai-after-test-dark", 1280, 780, "dark");
  await main.go("My Information");
  await main.change("Résumé details", "Senior backend engineer, 8 years: Kafka, Go, PostgreSQL.", VIEW);
  await main.pick("input[type=file][data-category=profile]", [resumePdf, portfolioDocx, notesTxt]);
  await until(async () => (await main.native("documents_list")).length === 3, "profile documents", 60000);
  await main.go("Job Context");
  await main.change("Job description", "Senior platform engineer. Go, Kubernetes, incident response.", VIEW);
  await main.pick("input[type=file][data-category=job]", [jobMd]);
  await until(async () => (await main.native("documents_list")).length === 4, "job document", 60000);
  await main.click("Save settings", ".save-bar");
  await until(async () => (await main.text()).includes("Settings saved."), "settings saved");

  for (const theme of ["dark", "light"]) await tour(main, "page", theme);
  await tour(main, "page-min", "dark", [460, 700], ["home", "profile", "connections", "settings"]);
  await main.go("Test AI");
  await main.change("Test question", "How would you design a rate limiter?", ".test-ai");
  await main.click("Send test question", ".test-ai");
  await until(async () => !(await main.text()).includes("Thinking"), "test answer", 20000).catch(() => {});
  await wait(900);
  await main.shot("page-test-answer-dark", 1280, 780, "dark");

  await main.go("Home");
  await main.click("Start assistance", ".capture");
  await until(async () => (await main.native("capture_status")).state === "capturing", "capture", 90000).catch(async (error) => {
    console.log("capture state:", JSON.stringify(await main.native("capture_status")).slice(0, 600), "| screen:", (await main.run("document.querySelector('.capture')?.innerText ?? ''")).slice(0, 400));
    throw error;
  });
  await wait(600);
  await main.shot("session-empty-dark", 1280, 780, "dark");
  await main.shot("session-empty-light", 1280, 780, "light");
  const ask = async (question) => {
    await main.go("Home");
    if (await main.run("Boolean(document.querySelector('.question-card select'))")) await main.change("Detected questions", "", ".question-card");
    await main.change("Edit or type a question", question, ".question-card");
    await main.click("Send question", ".question-card");
  };
  const questions = ["Tell me about a system you scaled under load.", "How do you decide between a queue and a stream?", "Walk me through how you would explain a trade-off to a non-technical stakeholder.", "How would you handle a gap in your Kubernetes experience?"];
  await ask(questions[0]);
  await until(async () => { const text = await main.text(); return answers.some((answer) => text.includes(answer.slice(2, 40))); }, "first answer", 20000);
  await wait(500);
  await main.shot("session-one-dark", 1280, 780, "dark");
  await main.shot("session-one-light", 1280, 780, "light");
  for (const question of questions.slice(1)) { await ask(question); await wait(900); }
  await wait(900);
  for (const theme of ["dark", "light"]) {
    await main.shot(`session-history-${theme}`, 1280, 780, theme);
    await main.shot(`session-narrow-${theme}`, 760, 700, theme);
  }
  await main.shot("session-min-dark", 460, 700, "dark");
  await main.shot("session-hidpi-dark", 1536, 864, "dark", 1.25);
  await ask("Show a long streaming answer?");
  await wait(500);
  await main.shot("session-streaming-dark", 1280, 780, "dark");

  await main.click("Open floating window", ".floating-controls");
  const floating = await connect(true);
  await until(async () => (await floating.text()).includes("Question") || (await floating.text()).includes("streaming"), "floating content");
  await wait(600);
  for (const theme of ["dark", "light"]) {
    await floating.shot(`floating-${theme}-480x560`, 480, 560, theme);
    await floating.shot(`floating-${theme}-320x280`, 320, 280, theme);
    await floating.shot(`floating-${theme}-420x700`, 420, 700, theme);
  }
  if (process.env.VOZVI_BACKDROP) {
    // Real screen pixels of the floating window over known backdrops (native acrylic included).
    for (const [material, opacity, theme] of [["translucent", 86, "dark"], ["translucent", 86, "light"], ["translucent", 65, "dark"], ["solid", 100, "dark"],
      ["clear", 60, "dark"], ["clear", 40, "dark"], ["clear", 25, "dark"], ["clear", 10, "dark"], ["clear", 40, "light"], ["clear", 10, "light"]]) {
      const key = material === "clear" ? "vozvi.floating.clearOpacity" : "vozvi.floating.opacity";
      await floating.run(`localStorage.setItem("vozvi.floating.material", ${JSON.stringify(material)}); localStorage.setItem(${JSON.stringify(key)}, "${opacity}"); localStorage.setItem("vozvi.theme", ${JSON.stringify(theme)}); location.reload();`);
      await wait(2500);
      for (const kind of ["light", "dark", "photo", "text"]) for (const focus of ["active", "inactive"]) {
        await exec("powershell.exe", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", join(root, "scripts/ui-audit/backdrop.ps1"), "-AppPid", String(child.pid), "-Kind", kind, "-Out", join(out, `os-${material}${opacity}-${theme}-over-${kind}-${focus}.png`), ...(focus === "inactive" ? ["-Inactive"] : [])], { timeout: 30000 });
      }
    }
    await floating.run(`localStorage.setItem("vozvi.floating.material", "translucent"); localStorage.setItem("vozvi.floating.opacity", "86"); localStorage.setItem("vozvi.theme", "dark"); location.reload();`);
    await wait(1500);
  }
  await floating.run(`document.documentElement.dataset.material = "solid"`);
  await floating.shot("floating-solid-dark-480x560", 480, 560, "dark");
  await floating.shot("floating-solid-light-480x560", 480, 560, "light");
  await floating.click("Window options");
  await wait(400);
  await floating.shot("floating-options-dark-480x560", 480, 560, "dark");
  await floating.run("document.dispatchEvent(new KeyboardEvent('keydown', {key:'Escape', bubbles:true}))");
  await main.go("Settings");
  await main.click("Español", ".settings-body");
  await main.go("Inicio");
  await main.shot("es-session-dark", 1280, 780, "dark");
  await main.go("Configuración");
  await main.shot("es-settings-dark", 1280, 780, "dark");
  await main.click("English", ".settings-body");
  console.log("shots:", report.shots.length, "layout issues:", report.layout.length, "console errors:", report.consoleErrors.length);
} finally {
  report.generated = new Date().toISOString();
  writeFileSync(join(out, "capture-report.json"), JSON.stringify(report, null, 2));
  for (const socket of sockets) socket.close();
  if (exited === undefined && child.pid) {
    // Only the process this script started, by its id.
    await exec("powershell.exe", ["-NoProfile", "-Command", `(Get-Process -Id ${child.pid} -ErrorAction SilentlyContinue).CloseMainWindow() | Out-Null`]).catch(() => {});
    await Promise.race([until(() => exited !== undefined, "exit", 8000), wait(8500)]).catch(() => {});
    if (exited === undefined) child.kill();
  }
  mock.close();
}
