// P-LOCAL-10B: capture start/stop cycles (finding 6) and a 300-exchange conversational load test
// against the real executable, with a loopback mock provider and no audio played. It does NOT
// prove hours of continuous capture; it proves the conversation, history and two-window machinery.
// Usage: node --experimental-strip-types session-load.mjs [exe] [cycles]
import assert from "node:assert/strict";
import { execFile, spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

const root = fileURLToPath(new URL("../../", import.meta.url));
const exe = resolve(root, process.argv[2] ?? "../dist-local/vozvi-desktop.exe");
const cycles = Number(process.argv[3] ?? 20);
const scratch = join(root, "src-tauri/target/session-load");
mkdirSync(scratch, { recursive: true });
const output = mkdtempSync(join(scratch, "run-"));
const exec = promisify(execFile);
const wait = (ms) => new Promise((done) => setTimeout(done, ms));
const report = { exe, cycles: [], memory: [], requests: 0, duplicates: 0, notes: [] };
const log = (line) => { console.log(line); report.notes.push(line); };

const until = async (action, label, timeout = 20000) => {
  const stop = Date.now() + timeout;
  while (Date.now() < stop) {
    const value = await action();
    if (value) return value;
    await wait(25);
  }
  throw Error("Timed out: " + label);
};

// ---- mock provider: records every request, answers at once; "slow" questions hang until closed.
const calls = [];
const mock = createServer(async (request, response) => {
  let raw = "";
  for await (const part of request) raw += part;
  const wire = JSON.parse(raw);
  const input = JSON.parse(wire.messages[1].content);
  const call = { question: input.question, input, system: wire.messages[0].content, aborted: false };
  calls.push(call);
  response.on("close", () => { call.aborted = !response.writableEnded; });
  if (input.question.includes("quota")) return response.writeHead(429).end();
  response.writeHead(200, { "content-type": "text/event-stream" });
  const frame = (content, reason = null) =>
    response.write("data: " + JSON.stringify({ choices: [{ delta: { content }, finish_reason: reason }] }) + "\n\n");
  frame("- Synthetic point for: " + input.question.slice(0, 40) + "\n");
  if (input.question.includes("slow")) { await wait(8000); if (response.destroyed) return; }
  frame("- Second synthetic point.\n", "stop");
  response.end("data: [DONE]\n\n");
});
const port = await new Promise((done) => mock.listen(0, "127.0.0.1", () => done(mock.address().port)));
const endpoint = "http://127.0.0.1:" + port + "/v1/chat/completions";

// ---- launch with a CDP port
const probe = createServer();
const debugPort = await new Promise((done) => probe.listen(0, "127.0.0.1", () => done(probe.address().port)));
await new Promise((done) => probe.close(done));
const child = spawn(exe, [], {
  cwd: dirname(exe), windowsHide: true, stdio: "ignore",
  env: {
    ...process.env,
    VOZVI_SETTINGS_DIR: join(output, "settings"),
    WEBVIEW2_USER_DATA_FOLDER: join(output, "webview"),
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: "--remote-debugging-address=127.0.0.1 --remote-debugging-port=" + debugPort,
  },
});
let exitCode;
child.on("exit", (code) => { exitCode = code; });
log("process " + child.pid + " started: " + exe);

async function connect(floating) {
  const target = await until(async () => {
    try {
      const list = await (await fetch("http://127.0.0.1:" + debugPort + "/json/list", { signal: AbortSignal.timeout(1000) })).json();
      return list.find((page) => page.type === "page" && page.url.includes("tauri.localhost") && page.url.includes("?assistant") === floating);
    } catch { return null; }
  }, "WebView2 target");
  const socket = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((done, reject) => { socket.addEventListener("open", done, { once: true }); socket.addEventListener("error", reject, { once: true }); });
  let serial = 0;
  const pending = new Map();
  socket.addEventListener("message", ({ data }) => { const message = JSON.parse(data); pending.get(message.id)?.(message); });
  const cdp = (method, params = {}) => new Promise((done, reject) => {
    const id = ++serial;
    const timer = setTimeout(() => { pending.delete(id); reject(Error(method + " timed out")); }, 60000);
    pending.set(id, (message) => {
      clearTimeout(timer); pending.delete(id);
      if (message.error || message.result?.exceptionDetails) reject(Error(message.result?.exceptionDetails?.exception?.description ?? message.error?.message ?? method));
      else done(message.result);
    });
    socket.send(JSON.stringify({ id, method, params }));
  });
  await cdp("Runtime.enable");
  const run = async (expression) => (await cdp("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true })).result.value;
  return {
    run, cdp, socket,
    native: (name, args = {}) => run("window.__TAURI_INTERNALS__.invoke(" + JSON.stringify(name) + "," + JSON.stringify(args) + ").then(v=>({ok:v}),e=>({err:typeof e==='string'?e:(e&&e.code)||JSON.stringify(e)}))"),
  };
}
const ok = async (page, name, args) => {
  const result = await page.native(name, args);
  if ("err" in result) throw Error(name + ": " + result.err);
  return result.ok;
};

// ---- measurements
const tree = `
param([int]$RootPid)
$all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId
# Each process is visited once and the walk is bounded: a reused parent id can form a cycle, and an
# unbounded walk of one never ends. The caller also kills the script after 60 s.
$deadline = (Get-Date).AddSeconds(20)
$seen = [System.Collections.Generic.HashSet[int]]::new(); [void]$seen.Add($RootPid)
$ids = @($RootPid); $queue = @($RootPid)
while ($queue.Count -and (Get-Date) -lt $deadline -and $ids.Count -lt 500) {
  $next = @()
  foreach ($p in $queue) { foreach ($c in @($all | Where-Object ParentProcessId -eq $p)) { if ($c.ProcessId -and $seen.Add([int]$c.ProcessId)) { $next += [int]$c.ProcessId } } }
  $ids += $next; $queue = $next
}
$ws = 0; $priv = 0
foreach ($id in $ids) { $q = Get-Process -Id $id -ErrorAction SilentlyContinue; if ($q) { $ws += $q.WorkingSet64; $priv += $q.PrivateMemorySize64 } }
$gpu = 0
try { $rows = Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory -ErrorAction Stop; foreach ($r in $rows) { foreach ($id in $ids) { if ($r.Name -like "pid_$($id)_*") { $gpu += $r.DedicatedUsage } } } } catch {}
"$ws $priv $gpu $($ids.Count)"`;
writeFileSync(join(output, "tree.ps1"), tree);
const folderSize = (path) => {
  if (!existsSync(path)) return 0;
  let total = 0;
  for (const entry of readdirSync(path, { withFileTypes: true })) {
    const full = join(path, entry.name);
    try { total += entry.isDirectory() ? folderSize(full) : statSync(full).size; } catch { /* locked */ }
  }
  return total;
};
const mb = (bytes) => Math.round(bytes / 1048576 * 10) / 10;
async function sample(label) {
  const { stdout } = await exec("powershell.exe", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", join(output, "tree.ps1"), "-RootPid", String(child.pid)], { windowsHide: true, timeout: 60000 });
  const [ws, priv, gpu, processes] = stdout.trim().split(" ").map(Number);
  const row = { label, workingSetMB: mb(ws), privateMB: mb(priv), gpuDedicatedMB: mb(gpu), processes, settingsMB: mb(folderSize(join(output, "settings"))), webviewMB: mb(folderSize(join(output, "webview"))) };
  report.memory.push(row);
  console.log(JSON.stringify(row));
  return row;
}

let main;
try {
  log("debug port " + debugPort);
  main = await connect(false);
  log("connected");
  await until(async () => (await main.run("document.body?.innerText.trim().length")) > 0, "first paint");
  if (await main.run("!document.querySelector('.sidebar')")) {
    // This disposable profile measures the session lifecycle after first-run setup.
    await main.run("localStorage.setItem('vozvi.ui.locale', 'en'); localStorage.setItem('vozvi.ui.onboarding', 'complete'); location.reload()");
  }
  await until(() => main.run("document.querySelector('.sidebar') !== null"), "application");
  log("application ready");
  await sample("initial");
  report.engine = await ok(main, "speech_engine").catch(() => null);

  // ---- Finding 6: repeated start/stop, recording every outcome.
  const selection = { kind: "systemDefault" };
  for (let n = 1; n <= cycles; n++) {
    const began = Date.now();
    const start = await main.native("start_capture", { selection });
    let state = start.ok?.state ?? "error:" + JSON.stringify(start.err);
    const deadline = Date.now() + 8000;
    while (state !== "capturing" && Date.now() < deadline && !String(state).startsWith("error")) {
      await wait(50);
      state = (await ok(main, "capture_status")).state;
    }
    const startedMs = Date.now() - began;
    const status = (await main.native("capture_status")).ok;
    const row = { cycle: n, state, startedMs, error: status?.error?.code ?? start.err?.code ?? null, sampleRate: status?.pipeline?.outputSampleRate ?? null };
    await wait(400);
    const stopped = await main.native("stop_capture");
    row.stopState = stopped.ok?.state ?? "error:" + JSON.stringify(stopped.err);
    row.cleanup = stopped.ok?.cleanup ?? null;
    report.cycles.push(row);
    console.log(JSON.stringify(row));
  }
  const failed = report.cycles.filter((row) => row.state !== "capturing" || row.stopState !== "idle");
  log(`start/stop cycles: ${report.cycles.length}, failed: ${failed.length}, first start ${report.cycles[0]?.startedMs} ms, median start ${report.cycles.map((r) => r.startedMs).sort((a, b) => a - b)[Math.floor(report.cycles.length / 2)]} ms`);

  // ---- Provider: the loopback mock.
  const view = await ok(main, "local_settings");
  await ok(main, "save_local_settings", { settings: { ...view.settings, provider: "api", endpoint, model: "fixture-model", shareProfile: true, profile: { ...view.settings.profile, role: "SYNTH-ROLE-MARKER" } }, credential: "fixture-only-credential", forget: false });

  // ---- Conversational load: one session, 300 exchanges. Started through the interface, which also loads the speech model.
const startFromUi = async () => {
  await main.run("[...document.querySelectorAll('.sidebar nav button')].find(b=>b.textContent.trim()==='Home')?.click(); 1");
  await until(() => main.run("(() => { const b = [...document.querySelectorAll('.capture button')].find(x => x.textContent.trim()==='Start assistance' && !x.disabled); if (!b) return false; b.click(); return true; })()"), "Start assistance button");
  // A new session replaces the previous conversation and asks first.
  await wait(400);
  await main.run("document.querySelector('.confirm-start button.danger')?.click(); 1");
};
  await startFromUi();
  const snapshot = () => ok(main, "assistant_snapshot");
  let live = await until(async () => { const s = await snapshot(); return s.capture === "capturing" && s.conversation.sessionId && s; }, "capturing snapshot");
  const identity = () => ({ sessionId: live.conversation.sessionId, segment: live.segment });
  const ask = async (text, id) => ok(main, "generate_answer", { question: { id, text, includeContext: true, ...identity() } });
  const settle = async (requestId) => until(async () => {
    const s = await snapshot();
    const done = s.conversation.changed.find((item) => item.requestId === requestId);
    return done && !done.running && done;
  }, "request " + requestId, 30000);

  await main.run(`window.__long = []; new PerformanceObserver(l => l.getEntries().forEach(e => window.__long.push(e.duration))).observe({entryTypes:['longtask']}); 1`);
  const startedAt = Date.now();
  let revised = 0, cancelled = 0, errored = 0;
  const wire = { sizes: [], ms: [] };
  for (let n = 1; n <= 300; n++) {
    const text = n === 80 ? "Synthetic slow question 80?" : n === 120 ? "Synthetic quota question 120?" : `Synthetic question ${n}?`;
    const requestId = await ask(text, "q" + n);
    if (n === 80) {
      await until(() => calls.some((call) => call.question === text), "slow request reached the provider");
      await ok(main, "cancel_answer", { requestId });
      cancelled++;
      await until(() => calls.find((call) => call.question === text)?.aborted, "cancelled request closed at the provider");
    }
    const done = await settle(requestId);
    if (n === 120) { assert.ok(done.error, "provider error is shown on the exchange"); errored++; }
    if (n === 40) {
      const before = calls.length;
      const exchange = (await snapshot()).conversation.changed.find((item) => item.requestId === requestId);
      const next = await ok(main, "revise_answer", { exchangeId: exchange.id, requestId, variation: "shorter" }).catch((error) => { log("revise_answer refused: " + error.message); return null; });
      if (next !== null) { await until(async () => calls.length > before, "revision request"); revised++; await wait(200); }
    }
    if (n % 25 === 0 || n === 1) {
      const timing = [];
      for (let i = 0; i < 20; i++) { const t = performance.now(); const s = await snapshot(); timing.push(performance.now() - t); wire.sizes.push(JSON.stringify(s).length); }
      wire.ms.push(timing.sort((a, b) => a - b)[10]);
      await sample("exchange " + n);
    }
  }
  // Polling cost of assistant_snapshot with no cursor (the worst case: the whole history every time).
  log(`assistant_snapshot median latency by checkpoint (ms): ${wire.ms.map((ms) => ms.toFixed(1)).join(", ")}; full payload at the last checkpoint: ${(wire.sizes.at(-1) / 1024).toFixed(0)} KiB`);
  const loadSeconds = (Date.now() - startedAt) / 1000;
  const total = (await snapshot()).conversation;
  log(`300 exchanges accepted in ${loadSeconds.toFixed(1)} s; conversation holds ${total.total ?? total.changed.length}`);

  // The 301st is refused and nothing else changes.
  const over = await main.native("generate_answer", { question: { id: "q301", text: "Synthetic question 301?", ...identity() } });
  log("301st exchange: " + JSON.stringify(over));
  assert.equal(over.err, "historyFull");

  // Retained generative memory: every payload carries at most the six most recent turns.
  const contexts = calls.filter((call) => call.input.conversationContext).map((call) => call.input.conversationContext);
  const longest = Math.max(0, ...contexts.map((context) => (Array.isArray(context) ? context.length : (context.turns ?? context.exchanges ?? []).length)));
  log(`payloads with context: ${contexts.length}, longest context: ${longest} turns`);
  assert.ok(longest <= 6, "memory stays at six turns");

  // Duplicates: how often did the provider see the same question text twice?
  const seen = new Map();
  for (const call of calls) seen.set(call.question, (seen.get(call.question) ?? 0) + 1);
  const duplicates = [...seen.entries()].filter(([, count]) => count > 1);
  report.requests = calls.length; report.duplicates = duplicates.length;
  log(`provider requests: ${calls.length} for 300 questions (+${revised} revision, ${cancelled} cancelled, ${errored} error); texts seen more than once: ${duplicates.length}`);

  // History rendering with 300 exchanges, both windows.
  await main.run("[...document.querySelectorAll('.sidebar nav button')].find(b=>b.textContent.trim()==='Home')?.click()");
  const shown = Date.now();
  await until(() => main.run("document.querySelectorAll('.conversation-card .exchange').length > 0"), "main window history", 30000);
  log(`main window showed the history ${Date.now() - shown} ms after opening Home`);
  await wait(300);
  const dom = await main.run(`(() => ({ exchanges: document.querySelectorAll('.conversation-card .exchange').length, nodes: document.querySelectorAll('*').length, longTasksMs: window.__long.slice(), scrollHeight: document.querySelector('.conversation-card .chat-scroll')?.scrollHeight }))()`);
  log("main window DOM: " + JSON.stringify({ ...dom, longTasks: dom.longTasksMs.length, longestMs: Math.max(0, ...dom.longTasksMs) }));
  const scrollTiming = await main.run(`(async () => { const el = document.querySelector('.conversation-card .chat-scroll'); const t = performance.now(); for (let i = 0; i < 20; i++) { el.scrollTop = (i % 2) ? el.scrollHeight : 0; await new Promise(r => requestAnimationFrame(r)); } return (performance.now() - t) / 20; })()`);
  log(`scroll between top and bottom: ${scrollTiming.toFixed(1)} ms per frame`);
  await main.run("[...document.querySelectorAll('.floating-controls button')].find(b=>/floating/i.test(b.textContent))?.click(); 1");
  const floating = await connect(true);
  await until(async () => (await floating.run("document.querySelectorAll('.exchange').length")) > 0, "floating window content");
  const floatingCount = await floating.run("document.querySelectorAll('.exchange').length");
  log(`floating window renders ${floatingCount} exchanges; main renders ${dom.exchanges}`);
  assert.equal(floatingCount, dom.exchanges);
  const floatMetrics = await floating.run(`(() => ({ nodes: document.querySelectorAll('*').length, scrollHeight: document.querySelector('.chat-scroll')?.scrollHeight }))()`);
  log("floating DOM: " + JSON.stringify(floatMetrics));
  await sample("both windows, 300 exchanges");

  // Revocation: stop sharing the profile; the next payload must not carry it. Then a new session.
  const current = await ok(main, "local_settings");
  // Settings are locked while a session runs (staleAnswer), so the change is made between sessions.
  const locked = await main.native("save_local_settings", { settings: { ...current.settings, shareProfile: false }, credential: null, forget: false });
  log("saving settings during a session: " + JSON.stringify(locked));
  assert.equal(locked.err, "staleAnswer");
  await ok(main, "stop_capture");
  await until(async () => (await ok(main, "capture_status")).state === "idle", "idle");
  await ok(main, "save_local_settings", { settings: { ...current.settings, shareProfile: false }, credential: null, forget: false });
  await startFromUi();
  live = await until(async () => { const s = await snapshot(); return s.capture === "capturing" && s.conversation.sessionId && s; }, "second session");
  const stale = await main.native("generate_answer", { question: { id: "old", text: "Old session?", sessionId: total.sessionId, segment: 1 } });
  log("question from the previous session: " + JSON.stringify(stale));
  assert.equal(stale.err, "staleAnswer");
  const fresh = await ask("After revocation?", "after");
  await settle(fresh);
  const last = calls.at(-1);
  log("payload after revoking the profile contains the marker: " + JSON.stringify(last.input).includes("SYNTH-ROLE-MARKER"));
  assert.ok(!JSON.stringify(last.input).includes("SYNTH-ROLE-MARKER"));
  assert.equal((await snapshot()).conversation.changed.length, 1, "a new session starts an empty history");
  await ok(main, "stop_capture");
  await wait(1500);
  await sample("after stop");
  log("RESULT: pass");
} catch (error) {
  log("RESULT: FAIL " + (error.stack ?? error));
  process.exitCode = 1;
} finally {
  writeFileSync(join(output, "report.json"), JSON.stringify(report, null, 2));
  console.log("report: " + join(output, "report.json"));
  if (exitCode === undefined) {
    exec("powershell.exe", ["-NoProfile", "-Command", `(Get-Process -Id ${child.pid}).CloseMainWindow() | Out-Null`]).catch(() => {});
    await Promise.race([until(() => exitCode !== undefined, "exit", 10000), wait(10000)]).catch(() => {});
    if (exitCode === undefined) child.kill();
  }
  mock.close();
  process.exit(process.exitCode ?? 0);
}
