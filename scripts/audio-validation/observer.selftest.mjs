// Local self-test of observer.mjs against the real release exe (needs Windows and an output
// device; not part of CI). It checks: a normal close, an interrupted DevTools channel, partial
// evidence after a hard kill of the observer, and the refusal to write inside the repository.
// Usage: node observer.selftest.mjs <path-to-vozvi-desktop.exe>
import { spawn, execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const exe = process.argv[2];
const here = path.dirname(fileURLToPath(import.meta.url));
const observer = path.join(here, "observer.mjs");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const out = fs.mkdtempSync(path.join(os.tmpdir(), "vozvi-observer-selftest-"));
const results = [];
const check = (name, ok, detail = "") => {
  results.push(ok);
  console.log(ok ? "PASS" : "FAIL", name, detail);
};
const ps = (cmd) => {
  try {
    return execFileSync("powershell", ["-NoProfile", "-Command", cmd], { timeout: 15000 }).toString().trim();
  } catch {
    return "";
  }
};

function launch(label, extra = []) {
  const child = spawn("node", [observer, exe, out, label, ...extra], { stdio: ["ignore", "pipe", "pipe"] });
  const run = { child, log: "", exited: null, appPid: null, port: null };
  child.stdout.on("data", (d) => {
    run.log += d;
    const m = /OBSERVER app pid (\d+) devtools port (\d+)/.exec(run.log);
    if (m) [run.appPid, run.port] = [Number(m[1]), Number(m[2])];
  });
  child.stderr.on("data", (d) => (run.log += d));
  child.on("exit", (code) => (run.exited = code));
  return run;
}
async function until(cond, ms, what) {
  for (let t = 0; t < ms; t += 100) {
    if (cond()) return true;
    await sleep(100);
  }
  console.log("timeout waiting for", what);
  return false;
}
const summaryOf = (label) => {
  const f = fs.readdirSync(out).find((n) => n.startsWith(label + "-") && n.endsWith(".summary.json"));
  return f ? JSON.parse(fs.readFileSync(path.join(out, f), "utf8")) : null;
};
const closeApp = (pid) => ps(`$p = Get-Process -Id ${pid} -ErrorAction SilentlyContinue; if ($p) { $p.CloseMainWindow() | Out-Null }`);
const killTree = (pid) => ps(`taskkill /F /T /PID ${pid} 2>$null | Out-Null`);

async function cdpInvoke(port, cmd) {
  const list = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
  const ws = new WebSocket(list.find((t) => t.type === "page").webSocketDebuggerUrl);
  await new Promise((r) => (ws.onopen = r));
  const reply = new Promise((r) => (ws.onmessage = (m) => r(JSON.parse(m.data))));
  ws.send(JSON.stringify({ id: 1, method: "Runtime.evaluate", params: { expression: `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(cmd === "start_capture" ? { selection: { kind: "systemDefault" } } : {})}).then(v=>"ok",e=>"err")`, awaitPromise: true, returnByValue: true } }));
  const r = await reply;
  ws.close();
  return r.result?.result?.value;
}

// 1. Refuses to write evidence inside the repository.
const repoRun = spawn("node", [observer, exe, path.join(here, "..", "..", "evidence-should-not-exist"), "x"], { stdio: "ignore" });
const repoCode = await new Promise((r) => repoRun.on("exit", r));
check("refuses an evidence directory inside the repository", repoCode === 2 && !fs.existsSync(path.join(here, "..", "..", "evidence-should-not-exist")));

// 2. Normal close.
{
  const run = launch("normal", ["--snapshot-ms=1500"]);
  await until(() => run.port, 30000, "observer start");
  await sleep(3000);
  await cdpInvoke(run.port, "start_capture");
  await sleep(2500);
  closeApp(run.appPid);
  await until(() => run.exited !== null, 30000, "observer exit after normal close");
  const s = summaryOf("normal");
  check("normal close: summary complete, exit confirmed with code 0", s?.complete === true && s.appExit?.confirmed === true && s.appExit.code === 0, JSON.stringify(s?.appExit));
  check("normal close: capture lifecycle was recorded", s?.events.some((e) => e.state === "capturing"), `events=${s?.events.length}`);
  check("normal close: port is loopback-only and owned by the app tree", s?.devtools.ownerIsAppTree === true && s.devtools.listening.every((a) => a === "127.0.0.1" || a === "::1"), JSON.stringify(s?.devtools));
  check("normal close: resources sampled for main and children separately", s?.resources.samples >= 1 && "childWsMb" in s.resources);
  check("normal close: nothing sensitive in the summary", !/endpoint|deviceId|\{0\.0\./i.test(JSON.stringify(s)));
  if (run.appPid) killTree(run.appPid);
}

// 3. Interrupted communication: the process that owns the DevTools port is killed.
{
  const run = launch("interrupted", ["--snapshot-ms=1500"]);
  await until(() => run.port, 30000, "observer start");
  await sleep(3000);
  const owner = Number(ps(`(Get-NetTCPConnection -LocalPort ${run.port} -State Listen -ErrorAction SilentlyContinue | Select-Object -First 1).OwningProcess`));
  if (owner) ps(`Stop-Process -Id ${owner} -Force`);
  const ended = await until(() => run.exited !== null, 45000, "observer exit after interrupted channel");
  const s = summaryOf("interrupted");
  check("interrupted channel: the observer ends by itself with a summary", ended && !!s && !!s.observation.end, `end=${s?.observation.end}`);
  check("interrupted channel: exit state is stated honestly", !!s?.appExit && typeof s.appExit.confirmed === "boolean", JSON.stringify(s?.appExit));
  if (run.appPid) killTree(run.appPid);
}

// 4. Partial evidence after a hard kill of the observer.
{
  const run = launch("hardkill", ["--snapshot-ms=1000"]);
  await until(() => run.port, 30000, "observer start");
  await sleep(4000);
  killTree(run.child.pid);
  await until(() => run.exited !== null, 10000, "observer killed");
  const s = summaryOf("hardkill");
  check("hard kill: a partial summary exists and says it is incomplete", s?.complete === false && s.elapsedS >= 1 && s.events.length >= 1, `events=${s?.events.length}`);
  if (run.appPid) {
    closeApp(run.appPid);
    await sleep(1500);
    killTree(run.appPid);
  }
}

// 5. Cleanup facts.
await sleep(1000);
check("no Vozvi process left behind", ps("(Get-Process vozvi-desktop -ErrorAction SilentlyContinue | Measure-Object).Count") === "0");
fs.rmSync(out, { recursive: true, force: true });
console.log(results.every(Boolean) ? "ALL PASS" : "SOME FAILED");
process.exit(results.every(Boolean) ? 0 : 1);
