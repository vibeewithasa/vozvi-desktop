// Passive observer for manual validation sessions (F1-06). Launches the release exe with a
// local-only DevTools port and records NON-SENSITIVE counters from `capture_status`: state,
// session/segment numbers, frame and chunk counters, queue depth, order violations, coarse peak
// level, and approximate CPU/RAM. It never starts, pauses or stops a capture and never reads
// audio samples, device IDs, names or content.
//
// Usage: node observer.mjs <exe> <evidenceDir> [label] [--snapshot-ms=30000]
//   <evidenceDir> must be outside the repository. Files are named <label>-<timestamp>.* and are
//   never overwritten. A partial summary is rewritten every snapshot interval, so a crash or a
//   hard kill still leaves evidence (`complete: false`).
import { spawn, execFile, execFileSync } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const probePs1 = path.join(here, "probe.ps1");
const repoRoot = path.resolve(here, "..", "..");
const args = process.argv.slice(2);
const snapshotMs = Number((args.find((a) => a.startsWith("--snapshot-ms=")) ?? "").split("=")[1]) || 30000;
const [exe, outDirArg, label = "session"] = args.filter((a) => !a.startsWith("--"));
if (!exe || !outDirArg) {
  console.error("usage: node observer.mjs <exe> <evidenceDir> [label] [--snapshot-ms=N]");
  process.exit(2);
}
const outDir = path.resolve(outDirArg);
if (outDir === repoRoot || outDir.startsWith(repoRoot + path.sep)) {
  console.error("refusing to write evidence inside the repository");
  process.exit(2);
}
fs.mkdirSync(outDir, { recursive: true });

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const stamp = new Date().toISOString().replace(/[-:]/g, "").replace(/\..*/, "");
const base = path.join(outDir, `${label}-${stamp}`);
const timelineFd = fs.openSync(base + ".jsonl", "wx"); // wx: never overwrite earlier evidence
const summaryFile = base + ".summary.json";
fs.closeSync(fs.openSync(summaryFile, "wx"));

const REQ_TIMEOUT_MS = 3000;
const MAX_PENDING = 4;
const MAX_FAILS = 5;
const t0 = Date.now();
const rel = () => Math.round((Date.now() - t0) / 100) / 10;

const probe = (mode, extra = []) =>
  JSON.parse(
    execFileSync("powershell", ["-NoProfile", "-File", probePs1, "-Mode", mode, "-AppPid", String(app.pid), ...extra], { timeout: 15000 })
      .toString()
      .trim(),
  );
const freePort = () =>
  new Promise((resolve, reject) => {
    const s = net.createServer();
    s.once("error", reject);
    s.listen(0, "127.0.0.1", () => {
      const { port } = s.address();
      s.close(() => resolve(port));
    });
  });

// ---- state ----
const state = {
  complete: false,
  startedAt: new Date().toISOString(),
  observation: { end: null, polls: 0, failures: 0, error: null },
  appExit: null,
  devtools: { port: null, listening: null, ownerIsAppTree: null, targetHost: null },
  events: [],
  sessions: {},
  paused: { intervals: 0, framesAdvancedWhilePaused: 0 },
  queue: { depthMax: 0, highWaterMax: 0, orderViolationsMax: 0 },
  samples: [],
  last: null,
};
let app = null;
let ws = null;
let stopRequested = false;
let wsLost = false;

const pending = new Map();
function failAll(err) {
  for (const [, p] of pending) {
    clearTimeout(p.timer);
    p.reject(err);
  }
  pending.clear();
}
let nextId = 0;
function request(method, params) {
  if (!ws || ws.readyState !== 1) return Promise.reject(new Error("channel closed"));
  if (pending.size >= MAX_PENDING) return Promise.reject(new Error("too many pending requests"));
  const id = ++nextId;
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      pending.delete(id);
      reject(new Error("request timeout"));
    }, REQ_TIMEOUT_MS);
    pending.set(id, { resolve, reject, timer });
    try {
      ws.send(JSON.stringify({ id, method, params }));
    } catch (e) {
      clearTimeout(timer);
      pending.delete(id);
      reject(e);
    }
  });
}
async function captureStatus() {
  const r = await request("Runtime.evaluate", {
    expression: 'window.__TAURI_INTERNALS__.invoke("capture_status").then(v=>JSON.stringify(v),e=>JSON.stringify({err:String(e)}))',
    awaitPromise: true,
    returnByValue: true,
  });
  if (r.error || r.result?.exceptionDetails) throw new Error("evaluate failed");
  return JSON.parse(r.result.result.value);
}

const bucket = (l) => (l === 0 ? "0" : l < 0.01 ? "<0.01" : l < 0.1 ? "<0.1" : l < 0.5 ? "<0.5" : l < 0.9 ? "<0.9" : ">=0.9");
function record(s) {
  state.last = s;
  const sess = s.session;
  if (sess) {
    const S = (state.sessions[sess.id] ??= { segments: {}, totals: null });
    S.totals = sess.totals;
    S.counts = { pauses: sess.pauses, resumes: sess.resumes, recoveries: sess.recoveries };
    const G = (S.segments[sess.segment] ??= {
      firstT: rel(), lastT: rel(), framesFirst: sess.totals.sourceFrames, framesLast: sess.totals.sourceFrames,
      pipeline: { produced: 0, consumed: 0, dropped: 0, depthMax: 0, highWater: 0, orderViolations: 0 },
      level: { reads: 0, nonNull: 0, max: 0, rawMax: 0, outMax: 0, buckets: {} }, silentBuffers: 0, buffers: 0,
    });
    G.lastT = rel();
    G.framesLast = sess.totals.sourceFrames;
    if (s.pipeline) {
      const p = s.pipeline;
      G.pipeline = { produced: p.chunksProduced, consumed: p.chunksConsumed, dropped: p.chunksDropped, depthMax: Math.max(G.pipeline.depthMax, p.queueDepth), highWater: p.queueHighWater, orderViolations: p.orderViolations };
      state.queue.depthMax = Math.max(state.queue.depthMax, p.queueDepth);
      state.queue.highWaterMax = Math.max(state.queue.highWaterMax, p.queueHighWater);
      state.queue.orderViolationsMax = Math.max(state.queue.orderViolationsMax, p.orderViolations);
    }
    G.silentBuffers = s.stats.silentBuffers;
    G.buffers = s.stats.buffers;
    G.level.reads++;
    if (s.stats.level != null) {
      G.level.nonNull++;
      G.level.max = Math.max(G.level.max, s.stats.level);
      G.level.rawMax = Math.max(G.level.rawMax, s.stats.rawLevel ?? 0);
      G.level.outMax = Math.max(G.level.outMax, s.stats.outLevel ?? 0);
      const b = bucket(s.stats.level);
      G.level.buckets[b] = (G.level.buckets[b] ?? 0) + 1;
    }
    // Frames must not advance while paused.
    if (s.state === "paused") {
      state.pausedBase ??= { frames: sess.totals.sourceFrames };
      state.paused.framesAdvancedWhilePaused = Math.max(state.paused.framesAdvancedWhilePaused, sess.totals.sourceFrames - state.pausedBase.frames);
    } else if (state.pausedBase) {
      state.pausedBase = null;
      state.paused.intervals++;
    }
  }
  const key = [s.state, sess?.id, sess?.segment, sess?.recoveries, sess?.pauses, sess?.resumes, s.error?.code, s.recovery?.attempt].join("|");
  if (key !== state.eventKey) {
    state.eventKey = key;
    const e = { t: rel(), state: s.state, session: sess?.id, segment: sess?.segment, pauses: sess?.pauses, resumes: sess?.resumes, recoveries: sess?.recoveries, attempt: s.recovery?.attempt, reason: s.recovery?.reason, error: s.error?.code, cleanup: s.cleanup, hasOutputName: !!s.outputName, devicesRevision: s.devicesRevision };
    state.events.push(e);
    console.log("EVENT", JSON.stringify(e));
  }
  fs.writeSync(timelineFd, JSON.stringify({ t: rel(), state: s.state, seg: sess?.segment, frames: sess?.totals.sourceFrames, prod: sess?.totals.chunksProduced, cons: sess?.totals.chunksConsumed, drop: sess?.totals.chunksDropped, disc: sess?.totals.chunksDiscarded, depth: s.pipeline?.queueDepth, hw: s.pipeline?.queueHighWater, level: r3(s.stats.level), raw: r3(s.stats.rawLevel), out: r3(s.stats.outLevel) }) + "\n");
}

const r3 = (v) => (v == null ? null : Math.round(v * 1000) / 1000);
let lastSample = null;
// Asynchronous on purpose: a slow process listing must never block the polling loop.
function sample() {
  return new Promise((resolve) => {
    execFile("powershell", ["-NoProfile", "-File", probePs1, "-Mode", "sample", "-AppPid", String(app.pid)], { timeout: 15000 }, (err, out) => {
      try {
        if (err) return resolve();
        const r = JSON.parse(out.trim());
        const t = Date.now();
        const cores = Number(process.env.NUMBER_OF_PROCESSORS) || 1;
        const pct = (cur, prev) => (prev == null || cur == null || cur < prev.cpu ? null : ((cur - prev.cpu) / ((t - prev.t) / 1000) / cores) * 100);
        state.samples.push({ t: rel(), mainCpuPct: pct(r.main?.cpuS, lastSample?.main), mainWsMb: r.main?.wsMb ?? null, childCount: r.children.count, childCpuPct: pct(r.children.cpuS, lastSample?.kids), childWsMb: r.children.wsMb });
        lastSample = { main: r.main ? { cpu: r.main.cpuS, t } : null, kids: { cpu: r.children.cpuS, t } };
      } catch {
        // a failed sample is simply missing
      }
      resolve();
    });
  });
}
const stats = (xs) => {
  const v = xs.filter((x) => x != null);
  return v.length ? { n: v.length, avg: v.reduce((a, b) => a + b, 0) / v.length, max: Math.max(...v) } : { n: 0 };
};

function summary(complete) {
  const s = state.samples;
  return {
    ...state,
    complete,
    finalized: undefined, eventKey: undefined, pausedBase: undefined, last: undefined, samples: undefined,
    endedAt: new Date().toISOString(),
    elapsedS: Math.round((Date.now() - t0) / 1000),
    lastState: state.last?.state ?? null,
    devicesRevision: state.last?.devicesRevision ?? null,
    resources: {
      samples: s.length,
      mainCpuPct: stats(s.map((x) => x.mainCpuPct)),
      mainWsMb: stats(s.map((x) => x.mainWsMb)),
      childCpuPct: stats(s.map((x) => x.childCpuPct)),
      childWsMb: stats(s.map((x) => x.childWsMb)),
      note: "sampled, not a benchmark; main = the Vozvi process, children = its WebView2 processes, reported separately",
    },
    levelNote: "peak since the previous capture_status read by ANY reader; the app UI polls too, so reads here can undercount short peaks",
  };
}
const writeSummary = (complete) => {
  try {
    fs.writeFileSync(summaryFile, JSON.stringify(summary(complete), null, 2));
  } catch {
    // nothing more can be done
  }
};

function finalize(reason, error) {
  if (state.finalized) return;
  state.finalized = true;
  state.observation.end ??= reason;
  if (error) state.observation.error = String(error?.message ?? error);
  if (!state.appExit) {
    let alive = false;
    try {
      process.kill(app.pid, 0);
      alive = true;
    } catch {
      // not running (or not ours to signal)
    }
    state.appExit = { confirmed: false, state: alive ? "still running at summary time" : "unknown: no exit event was received" };
  }
  try {
    ws?.close();
  } catch {
    // already closed
  }
  failAll(new Error("observer finished"));
  writeSummary(reason === "app exited" && !error);
  try {
    fs.closeSync(timelineFd);
  } catch {
    // already closed
  }
  console.log("OBSERVER done:", reason, "->", summaryFile);
}

process.on("uncaughtException", (e) => {
  finalize("observer error", e);
  process.exit(1);
});
process.on("unhandledRejection", (e) => {
  finalize("observer error", e);
  process.exit(1);
});
for (const sig of ["SIGINT", "SIGTERM", "SIGBREAK"]) process.on(sig, () => (stopRequested = true));

// ---- launch ----
const port = await freePort();
state.devtools.port = port;
app = spawn(exe, [], {
  env: { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port} --remote-debugging-address=127.0.0.1` },
  stdio: "ignore",
});
app.on("exit", (code, signal) => {
  state.appExit = { confirmed: true, code, signal };
});
console.log("OBSERVER app pid", app.pid, "devtools port", port, "evidence", base);
const snapshotTimer = setInterval(() => writeSummary(false), snapshotMs);

let target = null;
for (let i = 0; i < 60 && !state.appExit && !target; i++) {
  try {
    const list = await (await fetch(`http://127.0.0.1:${port}/json`, { signal: AbortSignal.timeout(1500) })).json();
    target = list.find((t) => t.type === "page") ?? null;
  } catch {
    // not up yet
  }
  if (!target) await sleep(500);
}
if (!target) {
  clearInterval(snapshotTimer);
  finalize(state.appExit ? "app exited before the debugging port opened" : "debugging port never opened");
  process.exit(1);
}
// Only the intended instance: the port must belong to this app's process tree and listen on loopback only.
const who = probe("owner", ["-Port", String(port)]);
state.devtools.listening = who.listening;
state.devtools.ownerIsAppTree = who.ownerIsAppTree;
const loopbackOnly = who.listening.every((a) => a === "127.0.0.1" || a === "::1");
const wsUrl = new URL(target.webSocketDebuggerUrl);
state.devtools.targetHost = wsUrl.hostname;
if (!who.ownerIsAppTree || !loopbackOnly || !["127.0.0.1", "localhost", "[::1]"].includes(wsUrl.hostname) || Number(wsUrl.port) !== port) {
  clearInterval(snapshotTimer);
  try {
    app.kill();
  } catch {
    // already gone
  }
  finalize("refused: the debugging port is not a loopback-only port of the launched app");
  process.exit(1);
}

ws = new WebSocket(target.webSocketDebuggerUrl);
ws.onclose = () => {
  wsLost = true;
  failAll(new Error("channel closed"));
};
ws.onmessage = (m) => {
  let d;
  try {
    d = JSON.parse(m.data);
  } catch {
    return; // not a reply we asked for
  }
  const p = pending.get(d.id);
  if (!p) return;
  clearTimeout(p.timer);
  pending.delete(d.id);
  p.resolve(d);
};
ws.onerror = () => {
  wsLost = true;
  failAll(new Error("channel error"));
};
await new Promise((resolve, reject) => {
  ws.onopen = resolve;
  setTimeout(() => reject(new Error("websocket did not open")), 5000);
});

let nextSample = 0;
let sampling = false;
let fails = 0;
while (!stopRequested && !state.appExit && !wsLost) {
  try {
    const s = await captureStatus();
    state.observation.polls++;
    fails = 0;
    if (!s.err) record(s);
  } catch (e) {
    state.observation.failures++;
    state.observation.lastFailure = String(e?.message ?? e);
    if (++fails >= MAX_FAILS) {
      state.observation.end = "channel lost or unresponsive";
      break;
    }
  }
  if (Date.now() >= nextSample && !sampling) {
    sampling = true;
    sample().finally(() => (sampling = false));
    nextSample = Date.now() + 10000;
  }
  await sleep(500);
}
clearInterval(snapshotTimer);
// A channel that drops because the app is closing must still count as a normal close, so give
// the exit event a moment before deciding why observation ended.
for (let i = 0; i < 30 && !state.appExit; i++) await sleep(100);
if (state.appExit && state.observation.end !== "stopped by the tester") state.observation.end = "app exited";
else state.observation.end ??= stopRequested ? "stopped by the tester" : "channel lost";
finalize(state.observation.end);
app.unref(); // the observer never keeps the app alive or kills it
process.exit(0);
