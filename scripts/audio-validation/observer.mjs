// Passive observer for a manual validation session. Starts the release exe with a local
// DevTools port and records NON-SENSITIVE counters only (state, segment, counts, CPU/RAM).
// It never starts, pauses or stops anything: the tester uses the app's own buttons.
// Usage: node observer.mjs <exe> <outPrefix> [port]
import { spawn, execSync } from "node:child_process";
import { appendFileSync, writeFileSync } from "node:fs";

const [exe, prefix, port = "9444"] = process.argv.slice(2);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const jl = prefix + ".jsonl", sumFile = prefix + ".summary.json";
writeFileSync(jl, "");
const app = spawn(exe, [], { env: { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}` }, stdio: "ignore" });
let exited = false; app.on("exit", (c) => { exited = c; });
console.log("OBSERVER app pid", app.pid, "started", new Date().toISOString());

let targets;
for (let i = 0; i < 60; i++) { try { targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json(); if (targets.some((t) => t.type === "page")) break; } catch {} await sleep(500); }
const ws = new WebSocket(targets.find((t) => t.type === "page").webSocketDebuggerUrl);
await new Promise((r) => (ws.onopen = r));
let id = 0; const waiting = new Map();
ws.onmessage = (m) => { const d = JSON.parse(m.data); waiting.get(d.id)?.(d); };
const status = () => new Promise((r) => { const i = ++id; waiting.set(i, r); ws.send(JSON.stringify({ id: i, method: "Runtime.evaluate", params: { expression: `window.__TAURI_INTERNALS__.invoke("capture_status").then(v=>JSON.stringify(v),e=>JSON.stringify({err:String(e)}))`, awaitPromise: true, returnByValue: true } })); }).then((r) => JSON.parse(r.result.result.value));

const cores = Number(execSync(`powershell -NoProfile -Command "(Get-CimInstance Win32_ComputerSystem).NumberOfLogicalProcessors"`).toString().trim());
let lastCpu = null, lastT = null;
function sample() {
  try {
    const o = execSync(`powershell -NoProfile -Command "$p=Get-Process -Id ${app.pid}; '{0} {1}' -f $p.TotalProcessorTime.TotalSeconds,$p.WorkingSet64"`).toString().trim().split(" ");
    const cpu = Number(o[0]), t = Date.now();
    const pct = lastCpu === null ? null : ((cpu - lastCpu) / ((t - lastT) / 1000) / cores) * 100;
    lastCpu = cpu; lastT = t;
    return { cpuPct: pct, wsMb: Number(o[1]) / 1048576 };
  } catch { return null; }
}

const events = []; let prev = "", max = { hw: 0, depth: 0, order: 0 }, last = null, res = [];
const t0 = Date.now(); let nextRes = 0;
while (exited === false) {
  let s;
  try { s = await status(); } catch { break; }
  if (s.err) { await sleep(500); continue; }
  last = s;
  const key = [s.state, s.session?.segment, s.session?.recoveries, s.session?.pauses, s.session?.resumes, s.error?.code, s.recovery?.attempt].join("|");
  const el = Math.round((Date.now() - t0) / 100) / 10;
  if (key !== prev) {
    prev = key;
    const e = { t: el, state: s.state, session: s.session?.id, segment: s.session?.segment, pauses: s.session?.pauses, resumes: s.session?.resumes, recoveries: s.session?.recoveries, recoveryAttempt: s.recovery?.attempt, reason: s.recovery?.reason, error: s.error?.code, cleanup: s.cleanup, hasOutputName: !!s.outputName, frames: s.session?.totals.sourceFrames, disc: s.session?.totals.discontinuities };
    events.push(e); console.log("EVENT", JSON.stringify(e));
  }
  if (s.pipeline) { max.hw = Math.max(max.hw, s.pipeline.queueHighWater); max.depth = Math.max(max.depth, s.pipeline.queueDepth); max.order = Math.max(max.order, s.pipeline.orderViolations); }
  appendFileSync(jl, JSON.stringify({ t: el, state: s.state, seg: s.session?.segment, frames: s.session?.totals.sourceFrames, prod: s.session?.totals.chunksProduced, cons: s.session?.totals.chunksConsumed, drop: s.session?.totals.chunksDropped, disc: s.session?.totals.chunksDiscarded, depth: s.pipeline?.queueDepth, hw: s.pipeline?.queueHighWater }) + "\n");
  if (Date.now() >= nextRes) { const r = sample(); if (r) res.push({ t: el, ...r }); nextRes = Date.now() + 10000; }
  await sleep(500);
}
const cpus = res.map((r) => r.cpuPct).filter((x) => x != null);
const summary = {
  elapsedS: Math.round((Date.now() - t0) / 1000), appExitCode: exited,
  events, lastSession: last?.session ?? null, lastState: last?.state, devicesRevision: last?.devicesRevision,
  queue: max, resources: { samples: res.length, cpuAvgPct: cpus.length ? cpus.reduce((a, b) => a + b, 0) / cpus.length : null, cpuMaxPct: cpus.length ? Math.max(...cpus) : null, wsMbMax: res.length ? Math.max(...res.map((r) => r.wsMb)) : null, wsMbLast: res.at(-1)?.wsMb ?? null },
};
writeFileSync(sumFile, JSON.stringify(summary, null, 2));
console.log("OBSERVER done", sumFile);
