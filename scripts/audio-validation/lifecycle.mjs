// H06 + privacy runtime checks on the release exe (local, generated tone, no setting changes):
// repeated pause/resume, stop, close during capture, residual processes, debug port, microphone
// consent registry entry, TCP connections of the main process and audio-type files written.
// Usage: node lifecycle.mjs <path-to-vozvi-desktop.exe> [pauseResumeCycles]
import { spawn, execSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const exe = process.argv[2], port = "9555", CYCLES = Number(process.argv[3] ?? 20);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const ps = (c) => { try { return execSync(`powershell -NoProfile -Command "${c.replace(/"/g, '\\"')} ; exit 0"`).toString().trim(); } catch (e) { return String(e.stdout ?? "").trim(); } };
const regKey = "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\microphone\\NonPackaged\\" + exe.replaceAll("\\", "#");
const micBefore = ps(`Get-ItemProperty -Path '${regKey}' -ErrorAction SilentlyContinue | Select LastUsedTimeStart,LastUsedTimeStop | ConvertTo-Json -Compress`);
console.log("mic consent entry before:", micBefore || "(no entry for this exe)");

const startMark = new Date();
const rate = 44100, secs = 40, n = rate * secs, buf = Buffer.alloc(44 + n * 2);
buf.write("RIFF", 0); buf.writeUInt32LE(36 + n * 2, 4); buf.write("WAVEfmt ", 8); buf.writeUInt32LE(16, 16); buf.writeUInt16LE(1, 20); buf.writeUInt16LE(1, 22);
buf.writeUInt32LE(rate, 24); buf.writeUInt32LE(rate * 2, 28); buf.writeUInt16LE(2, 32); buf.writeUInt16LE(16, 34); buf.write("data", 36); buf.writeUInt32LE(n * 2, 40);
for (let i = 0; i < n; i++) buf.writeInt16LE(Math.round(Math.sin((2 * Math.PI * 440 * i) / rate) * 0.05 * 32767), 44 + i * 2);
const wav = join(tmpdir(), "vozvi-h06-tone.wav"); writeFileSync(wav, buf);

const app = spawn(exe, [], { env: { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}` }, stdio: "ignore" });
let exitCode = null; app.on("exit", (c) => (exitCode = c));
let targets;
for (let i = 0; i < 60; i++) { try { targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json(); if (targets.some((t) => t.type === "page")) break; } catch {} await sleep(500); }
const ws = new WebSocket(targets.find((t) => t.type === "page").webSocketDebuggerUrl);
await new Promise((r) => (ws.onopen = r));
let id = 0; const waiting = new Map();
ws.onmessage = (m) => { const d = JSON.parse(m.data); waiting.get(d.id)?.(d); };
const call = (cmd, args) => new Promise((r) => { const i = ++id; waiting.set(i, r); ws.send(JSON.stringify({ id: i, method: "Runtime.evaluate", params: { expression: `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(args ?? {})}).then(v=>JSON.stringify({ok:v}),e=>JSON.stringify({err:e}))`, awaitPromise: true, returnByValue: true } })); }).then((r) => JSON.parse(r.result.result.value));

const player = spawn("powershell", ["-NoProfile", "-Command", `(New-Object Media.SoundPlayer '${wav}').PlaySync()`], { stdio: "ignore" });
await sleep(400);
const sel = { kind: "systemDefault" };
let r = await call("start_capture", { selection: sel });
const sid = r.ok.session.id;
await sleep(1500);
let bad = [];
const t0 = Date.now();
for (let i = 0; i < CYCLES; i++) {
  const p = await call("pause_capture");
  if (p.err || p.ok.state !== "paused" || p.ok.cleanup !== "clean") bad.push(["pause", i, p]);
  const q = await call("resume_capture");
  if (q.err || q.ok.state !== "capturing") bad.push(["resume", i, q]);
  await sleep(300);
}
await sleep(1500);
const s = (await call("capture_status")).ok;
const t = s.session.totals;
console.log(`cycles=${CYCLES} elapsedMs=${Date.now() - t0} failures=${bad.length}`, bad.length ? JSON.stringify(bad[0]) : "");
console.log("session", s.session.id === sid ? "same id" : "ID CHANGED", "segment", s.session.segment, "pauses", s.session.pauses, "resumes", s.session.resumes, "recoveries", s.session.recoveries);
console.log("totals", JSON.stringify(t), "live pipeline", JSON.stringify({ prod: s.pipeline.chunksProduced, cons: s.pipeline.chunksConsumed, drop: s.pipeline.chunksDropped, order: s.pipeline.orderViolations, hw: s.pipeline.queueHighWater }));
// Privacy runtime checks while capturing.
const conns = ps(`Get-NetTCPConnection -OwningProcess ${app.pid} -ErrorAction SilentlyContinue | Select State,RemoteAddress,RemotePort,LocalPort | ConvertTo-Json -Compress`);
console.log("main process TCP connections:", conns || "(none)");
const kids = ps(`Get-CimInstance Win32_Process -Filter 'ParentProcessId=${app.pid}' | Select Name | ConvertTo-Json -Compress`);
console.log("child processes:", kids);
const stop = await call("stop_capture");
console.log("stop ->", stop.ok.state, stop.ok.cleanup);
// Stop during recovery cannot be forced here without changing devices; covered by automated tests.
await call("start_capture", { selection: sel });
await sleep(1000);
ws.close();
const t1 = Date.now();
ps(`(Get-Process -Id ${app.pid}).CloseMainWindow() | Out-Null`);
for (let i = 0; i < 100 && exitCode === null; i++) await sleep(100);
console.log("exit while capturing:", exitCode, "after ms", Date.now() - t1);
player.kill();
await sleep(1500);
console.log("residual vozvi processes:", ps(`(Get-Process vozvi-desktop -ErrorAction SilentlyContinue | Measure-Object).Count`));
console.log("residual webview2 with our debug port:", ps(`(Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" | Where-Object { $_.CommandLine -match 'remote-debugging-port=${port}' } | Measure-Object).Count`));
console.log("listening on debug port:", ps(`(Get-NetTCPConnection -LocalPort ${port} -State Listen -ErrorAction SilentlyContinue | Measure-Object).Count`));
const micAfter = ps(`Get-ItemProperty -Path '${regKey}' -ErrorAction SilentlyContinue | Select LastUsedTimeStart,LastUsedTimeStop | ConvertTo-Json -Compress`);
console.log("mic consent entry after:", micAfter || "(no entry for this exe)");
// Audio-like files created during the run anywhere user-writable that we know of.
const files = execSync(`powershell -NoProfile -File "${fileURLToPath(new URL("./scan.ps1", import.meta.url))}" -Since "${startMark.toISOString()}"`).toString().trim();
console.log("file scan (generated tone excluded):", files);
try { ps(`Remove-Item '${wav}' -ErrorAction SilentlyContinue`); } catch {}
