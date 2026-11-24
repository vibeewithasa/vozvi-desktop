// Starts and stops a capture on every output endpoint (and both default roles) of this machine
// through the release exe, without changing any Windows setting. Prints counters only.
// Usage: node endpoints.mjs <path-to-vozvi-desktop.exe>
import { spawn, execSync } from "node:child_process";
const exe=process.argv[2], port="9999", sleep=(ms)=>new Promise(r=>setTimeout(r,ms));
const app=spawn(exe,[],{env:{...process.env,WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:`--remote-debugging-port=${port}`},stdio:"ignore"});
let ex=null; app.on("exit",c=>ex=c);
let t; for(let i=0;i<60;i++){try{t=await(await fetch(`http://127.0.0.1:${port}/json`)).json(); if(t.some(x=>x.type==="page"))break;}catch{} await sleep(500);}
const ws=new WebSocket(t.find(x=>x.type==="page").webSocketDebuggerUrl); await new Promise(r=>ws.onopen=r);
let id=0; const w=new Map(); ws.onmessage=m=>{const d=JSON.parse(m.data); w.get(d.id)?.(d);};
const call=(c,a)=>new Promise(r=>{const i=++id; w.set(i,r); ws.send(JSON.stringify({id:i,method:"Runtime.evaluate",params:{expression:`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(c)},${JSON.stringify(a??{})}).then(v=>JSON.stringify({ok:v}),e=>JSON.stringify({err:e}))`,awaitPromise:true,returnByValue:true}}));}).then(r=>JSON.parse(r.result.result.value));
const list=(await call("list_output_devices")).ok;
console.log("render endpoints:",list.devices.length,"| console default present:",!!list.defaultId,"| comms default present:",!!list.communicationsId);
const targets=[{label:"system default",sel:{kind:"systemDefault"}},{label:"communications default",sel:{kind:"communicationsDefault"}},...list.devices.map((d,i)=>({label:`explicit #${i+1}${d.isDefault?" (is console default)":""}`,sel:{kind:"endpoint",id:d.id},name:d.name}))];
for(const x of targets){
  const s=await call("start_capture",{selection:x.sel});
  if(s.err){console.log(x.label,"-> start error",JSON.stringify(s.err.code));continue;}
  await sleep(1500); const c=(await call("capture_status")).ok;
  const stop=(await call("stop_capture")).ok;
  console.log(x.label,"->",c.state,"fmt",c.format&&`${c.format.sampleRate}Hz/${c.format.channels}ch/${c.format.sampleFormat}`,"frames",c.session.totals.sourceFrames,"buffers",c.stats.buffers,"silentBuf",c.stats.silentBuffers,"| after stop:",stop.state,stop.cleanup);
}
await call("stop_capture"); ws.close();
execSync(`powershell -NoProfile -Command "(Get-Process -Id ${app.pid}).CloseMainWindow() | Out-Null"`);
for(let i=0;i<80&&ex===null;i++) await sleep(100); console.log("exit",ex);
