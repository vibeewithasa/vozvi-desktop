// Amplitude investigation (F1-06): plays generated tones of known amplitude to output endpoints
// WITHOUT changing any Windows setting (tone.ps1 picks the device through waveOut) and captures
// that endpoint explicitly with Vozvi. For every amplitude it prints ONE JSON line (streamed, so a
// stall never hides finished rows) with the scalar peaks of the pipeline stages: decoded source
// (raw), downmixed mono (= the frontend meter value) and the 16 kHz output. No samples are logged.
//
// Every wait is bounded: IPC requests (REQ_MS), tone processes (killed after TONE_MS), and the whole
// run (DEADLINE_MS, after which cleanup runs and the partial result is reported). Cleanup only
// touches processes this script created (the app it spawned and its tone children).
//
// Usage: node amplitude.mjs <exe> [--player=waveout|mediaplayer] [--amps=0.05,0.2]
//                           [--endpoints=1,2] (1-based, in list order; default 1) [--deadline=60]
import { spawn, execFileSync } from "node:child_process";
import net from "node:net";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
const exe = args.find((a) => !a.startsWith("--"));
const opt = (k, d) => (args.find((a) => a.startsWith(`--${k}=`)) ?? `--${k}=${d}`).split("=")[1];
const player = opt("player", "waveout");
const amps = opt("amps", "0.05").split(",").map(Number);
const wanted = opt("endpoints", "1").split(",").map(Number);
const DEADLINE_MS = Number(opt("deadline", 60)) * 1000;
const REQ_MS = 4000;
const TONE_MS = 9000;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const say = (o) => console.log(JSON.stringify(o));
const t0 = Date.now();
const left = () => DEADLINE_MS - (Date.now() - t0);

const kids = new Set(); // every child this script spawned
let app = null;
let appExit = null;
let ws = null;
let finished = false;

async function cleanup(reason) {
  if (finished) return;
  finished = true;
  const report = { cleanup: reason, appClosed: null, leftover: [] };
  try { ws?.close(); } catch {}
  if (app && appExit === null) {
    try {
      execFileSync("powershell", ["-NoProfile", "-Command", `(Get-Process -Id ${app.pid} -ErrorAction SilentlyContinue).CloseMainWindow() | Out-Null`], { timeout: 5000 });
    } catch {}
    for (let i = 0; i < 40 && appExit === null; i++) await sleep(100);
    report.appClosed = appExit !== null ? "graceful" : "forced";
    if (appExit === null) {
      try { execFileSync("taskkill", ["/PID", String(app.pid), "/T", "/F"], { timeout: 5000, stdio: "ignore" }); } catch {}
    }
  } else report.appClosed = app ? "already-exited" : "not-started";
  for (const k of kids) {
    if (k.exitCode === null) {
      try { execFileSync("taskkill", ["/PID", String(k.pid), "/T", "/F"], { timeout: 5000, stdio: "ignore" }); } catch {}
      report.leftover.push(`tone pid ${k.pid} force-killed`);
    }
  }
  say(report);
}

// Hard stop: whatever is stuck, report and leave.
const watchdog = setTimeout(async () => {
  say({ error: "deadline", ms: DEADLINE_MS });
  await cleanup("deadline");
  process.exit(2);
}, DEADLINE_MS + 8000);
process.on("SIGINT", async () => { await cleanup("sigint"); process.exit(130); });
process.on("uncaughtException", async (e) => { say({ error: String(e) }); await cleanup("exception"); process.exit(1); });

const port = await new Promise((res) => {
  const s = net.createServer().listen(0, "127.0.0.1", () => {
    const p = s.address().port;
    s.close(() => res(p));
  });
});
app = spawn(exe, [], { env: { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port} --remote-debugging-address=127.0.0.1` }, stdio: "ignore" });
app.on("exit", (c) => (appExit = c ?? -1));
say({ progress: "app started", pid: app.pid, port });

let page;
for (let i = 0; i < 40 && !page && left() > 0; i++) {
  try {
    const ctl = AbortSignal.timeout(1500);
    page = (await (await fetch(`http://127.0.0.1:${port}/json`, { signal: ctl })).json()).find((t) => t.type === "page");
  } catch {
    await sleep(500);
  }
}
if (!page) {
  say({ error: "devtools page not found" });
  await cleanup("no-page");
  process.exit(1);
}
ws = new WebSocket(page.webSocketDebuggerUrl);
await Promise.race([new Promise((r) => (ws.onopen = r)), sleep(5000).then(() => { throw new Error("ws open timeout"); })]);

let id = 0;
const waiting = new Map();
let wsClosed = false;
const failAll = (why) => { for (const [, f] of waiting) f({ error: why }); waiting.clear(); };
ws.onmessage = (m) => {
  const d = JSON.parse(m.data);
  const f = waiting.get(d.id);
  if (f) { waiting.delete(d.id); f(d); }
};
ws.onclose = () => { wsClosed = true; failAll("ws closed"); };
ws.onerror = () => failAll("ws error");

// Bounded request: always settles within REQ_MS and never leaves a pending entry behind.
const evalJs = (expression) =>
  new Promise((resolve) => {
    if (wsClosed) return resolve({ error: "ws closed" });
    const i = ++id;
    const timer = setTimeout(() => { waiting.delete(i); resolve({ error: "timeout" }); }, REQ_MS);
    waiting.set(i, (r) => { clearTimeout(timer); resolve(r); });
    try { ws.send(JSON.stringify({ id: i, method: "Runtime.evaluate", params: { expression, awaitPromise: true, returnByValue: true } })); }
    catch (e) { clearTimeout(timer); waiting.delete(i); resolve({ error: String(e) }); }
  });
const call = async (cmd, a = {}) => {
  const r = await evalJs(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(a)}).then(v=>JSON.stringify({ok:v}),e=>JSON.stringify({err:e}))`);
  const v = r?.result?.result?.value;
  return v ? JSON.parse(v) : { err: r?.error ?? "no-value" };
};

// A tone process that is waited on through a promise created BEFORE it can exit, with a kill timer.
function tone(amp, device, secs) {
  const p = spawn("powershell", ["-NoProfile", "-File", path.join(here, "tone.ps1"), "-Amp", String(amp), "-Seconds", String(secs), "-Device", device, "-Player", player], { stdio: "ignore" });
  kids.add(p);
  const done = new Promise((res) => {
    const kill = setTimeout(() => { try { execFileSync("taskkill", ["/PID", String(p.pid), "/T", "/F"], { timeout: 5000, stdio: "ignore" }); } catch {} res("killed"); }, TONE_MS);
    p.on("exit", (c) => { clearTimeout(kill); res(`exit ${c}`); });
    p.on("error", (e) => { clearTimeout(kill); res(`error ${e.code}`); });
  });
  return done;
}

try {
  const listed = await call("list_output_devices");
  if (!listed.ok) throw new Error(`list_output_devices: ${JSON.stringify(listed.err)}`);
  const devices = listed.ok.devices;
  say({ progress: "devices", count: devices.length });
  const targets = player === "mediaplayer"
    ? [{ name: "", id: null, label: "default (MediaPlayer path)" }]
    : wanted.map((n) => devices[n - 1] && { name: devices[n - 1].name, id: devices[n - 1].id, label: `endpoint ${n}${devices[n - 1].isDefault ? " (console default)" : ""}` }).filter(Boolean);
  for (const t of targets) {
    if (left() < 12000) { say({ skipped: t.label, reason: "budget" }); continue; }
    const started = await call("start_capture", { selection: t.id ? { kind: "endpoint", id: t.id } : { kind: "systemDefault" } });
    if (started.err) { say({ endpoint: t.label, error: started.err.code ?? started.err }); continue; }
    for (const amp of [0, ...amps]) {
      if (left() < 8000) { say({ skipped: `${t.label} amp ${amp}`, reason: "budget" }); break; }
      const toneDone = tone(amp, t.name, 2.6);
      await sleep(900);
      await call("capture_status"); // reset the since-read peaks
      const peaks = { raw: 0, mono: 0, out: 0 };
      for (let i = 0; i < 5; i++) {
        await sleep(250);
        const s = (await call("capture_status")).ok;
        if (!s) continue;
        peaks.raw = Math.max(peaks.raw, s.stats.rawLevel ?? 0);
        peaks.mono = Math.max(peaks.mono, s.stats.level ?? 0);
        peaks.out = Math.max(peaks.out, s.stats.outLevel ?? 0);
      }
      const meter = (await evalJs("document.querySelector('meter')?.value ?? null"))?.result?.result?.value ?? null;
      say({ endpoint: t.label, player, generatedAmp: amp, rawPeak: +peaks.raw.toFixed(4), monoPeak: +peaks.mono.toFixed(4), outPeak: +peaks.out.toFixed(4), uiMeterNow: meter, ratioMonoToGenerated: amp ? +(peaks.mono / amp).toFixed(2) : null, tone: await toneDone });
    }
    await call("stop_capture");
  }
} catch (e) {
  say({ error: String(e) });
} finally {
  clearTimeout(watchdog);
  await cleanup("done");
}
process.exit(0);
