// Shared driver for the UI audits: starts the compiled Windows executable with isolated settings and a loopback
// mock provider, and drives its WebView2 pages through DevTools. Synthetic data only; no real provider or quota.
/* global document */
import assert from "node:assert/strict";
import { execFile, spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { dirname, join } from "node:path";
import { promisify } from "node:util";

export const exec = promisify(execFile);
export const wait = (ms) => new Promise((done) => setTimeout(done, ms));
export const until = async (action, label, timeout = 15000) => {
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

/** A mock chat-completions provider. `delay` holds the second half of each answer; `calls` counts requests. */
export async function mockProvider({ delay = 250, status = 200 } = {}) {
  const state = { calls: 0, delay, status, questions: [] };
  const server = createServer(async (request, response) => {
    let raw = "";
    for await (const part of request) raw += part;
    state.calls++;
    try { state.questions.push(JSON.parse(JSON.parse(raw).messages[1].content).question); } catch { /* not a question */ }
    if (state.status !== 200) { response.writeHead(state.status, { "content-type": "application/json" }); response.end("{}"); return; }
    response.writeHead(200, { "content-type": "text/event-stream" });
    const frame = (delta, reason = null) => response.write("data: " + JSON.stringify({ choices: [{ delta, finish_reason: reason }] }) + "\n\n");
    // A question that mentions "long" gets a long, awkward answer: lists, code, an unbreakable token, many paragraphs.
    const long = /long/i.test(state.questions.at(-1) ?? "");
    const first = long
      ? "## A long synthetic answer\n\n- Lead with the outcome and the constraint that shaped it, in one sentence that keeps going so the line has to wrap in a narrow window.\n- Then the trade-off.\n\n```\nconst reallyLongIdentifierNameThatShouldScrollInsideItsOwnBlockNotTheWholeWindow = computeSomething(argumentNumberOne, argumentNumberTwo);\n```\n\nSee https://example.com/a/very/long/path/that/has/no/spaces/at/all/and/keeps/going/and/going/for/a/while/longer/than/any/window\n\n"
      : "Synthetic answer, first half. ";
    frame({ content: first });
    await wait(state.delay);
    if (response.destroyed) return;
    frame({ content: long ? Array.from({ length: 8 }, (_, i) => `Paragraph ${i + 1}: the answer continues with more words than a narrow window can show at once.`).join("\n\n") : "Second half." }, "stop");
    response.end("data: [DONE]\n\n");
  });
  const port = await listen(server);
  return { state, endpoint: `http://127.0.0.1:${port}/v1/chat/completions`, close: () => server.close() };
}

export async function launch(exe, { settingsDir, models } = {}) {
  assert.ok(existsSync(exe), exe);
  const scratch = mkdtempSync(join(process.env.TEMP ?? ".", "vozvi-audit-"));
  const probe = createServer();
  const debugPort = await listen(probe);
  await new Promise((done) => probe.close(done));
  const settings = settingsDir ?? join(scratch, "settings");
  mkdirSync(settings, { recursive: true });
  const child = spawn(exe, [], {
    cwd: dirname(exe), windowsHide: false, stdio: "ignore",
    env: {
      ...process.env, VOZVI_MODELS_DIR: models ?? process.env.VOZVI_MODELS_DIR ?? join(dirname(exe), "models"),
      VOZVI_SETTINGS_DIR: settings, WEBVIEW2_USER_DATA_FOLDER: settingsDir ? join(dirname(settingsDir), "webview") : join(scratch, "webview"),
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: "--remote-debugging-address=127.0.0.1 --remote-debugging-port=" + debugPort,
    },
  });
  let exited;
  child.on("exit", (code) => { exited = code; });
  const sockets = [];
  const consoleErrors = [];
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
      if (message.method === "Log.entryAdded" && message.params.entry.level === "error") consoleErrors.push(message.params.entry.text);
      if (message.method === "Runtime.exceptionThrown") consoleErrors.push(message.params.exceptionDetails.exception?.description ?? message.params.exceptionDetails.text);
      pending.get(message.id)?.(message);
    });
    const cdp = (method, params = {}) => new Promise((done, reject) => {
      const id = ++serial;
      const timer = setTimeout(() => { pending.delete(id); reject(Error(method + " timed out")); }, 20000);
      pending.set(id, (message) => {
        clearTimeout(timer); pending.delete(id);
        if (message.error || message.result?.exceptionDetails) {
          const thrown = message.result?.exceptionDetails?.exception;
          // A rejected native command arrives as a plain object: show its value and which call it was.
          reject(Error((thrown?.value !== undefined ? JSON.stringify(thrown.value) : thrown?.description) ?? message.error?.message ?? method, { cause: JSON.stringify(params).slice(0, 200) }));
        }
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
      /** Viewport emulation: layout width and height in CSS px, with an optional device scale factor. */
      size: (width, height, scale = 1) => cdp("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: scale, mobile: false }),
      unsize: () => cdp("Emulation.clearDeviceMetricsOverride"),
      theme: (theme) => run(`localStorage.setItem("vozvi.theme", ${JSON.stringify(theme)}); document.documentElement.dataset.theme = ${JSON.stringify(theme)};`),
      shot: async (file) => {
        const png = await cdp("Page.captureScreenshot", { format: "png" });
        mkdirSync(dirname(file), { recursive: true });
        writeFileSync(file, Buffer.from(png.data, "base64"));
      },
    };
    return page;
  }
  const close = async () => {
    for (const socket of sockets) socket.close();
    if (exited === undefined && child.pid) {
      // Only the process this script started, by its id.
      await exec("powershell.exe", ["-NoProfile", "-Command", `(Get-Process -Id ${child.pid} -ErrorAction SilentlyContinue).CloseMainWindow() | Out-Null`]).catch(() => {});
      await Promise.race([until(() => exited !== undefined, "exit", 8000), wait(8500)]).catch(() => {});
      if (exited === undefined) child.kill();
    }
  };
  return { child, connect, close, scratch, settings, consoleErrors };
}

/** Also supports older executables that advanced as soon as a language button was pressed. */
export async function chooseEnglish(main) {
  if (await main.run("Boolean(document.querySelector('input[name=welcome-language]'))")) {
    await main.choose("welcome-language", "en");
    await main.click("Continue", ".welcome");
  } else {
    await main.click("English");
  }
}

/** First run to the Home screen in English, with the AI left unconfigured unless `provider` is given. */
export async function reachHome(main, provider) {
  await until(async () => (await main.text()).trim().length > 0, "first paint");
  if (await main.run("document.querySelector('.welcome') !== null")) {
    await chooseEnglish(main);
    await until(() => main.run("document.querySelector('.onboarding') !== null"), "first-run setup");
  }
  if (await main.run("document.querySelector('.onboarding h1')?.textContent === 'Connect your AI'")) {
    await main.click("Skip for now");
    await until(async () => (await main.text()).includes("Add your résumé"), "profile step");
  }
  if (await main.run("document.querySelector('.onboarding h1')?.textContent === 'Add your résumé'")) {
    await main.click("Go to Home");
  }
  await until(() => main.run("document.querySelector('.sidebar') !== null"), "main application");
  if (provider) {
    await main.click("Settings", ".sidebar nav");
    await main.click("Artificial intelligence", ".settings-nav");
    await main.choose("provider", "api");
    await main.change("Chat Completions URL", provider.endpoint);
    await main.change("Provider model ID", "fixture-model");
    await main.change("New API credential", "fixture-only-credential");
    await main.click("Save settings", ".save-bar");
    await until(async () => (await main.text()).includes("Settings saved."), "settings saved");
    await main.click("Home", ".sidebar nav");
  }
}
