// Floating window during a real session (mock provider): header and options at several sizes, both languages.
//   node --experimental-strip-types scripts/ui-audit/repro-session.mjs <exe> <outDir>
import { join, resolve } from "node:path";
import { launch, mockProvider, reachHome, until, wait } from "./harness.mjs";

const exe = resolve(process.argv[2]);
const out = resolve(process.argv[3]);
const mock = await mockProvider();
const app = await launch(exe);
try {
  const main = await app.connect();
  await reachHome(main, mock);
  await main.click("Start assistance", ".capture");
  await until(async () => (await main.native("capture_status")).state === "capturing", "capture", 60000);
  await main.native("open_assistant", { alwaysOnTop: false });
  const floating = await app.connect(true);
  await wait(1500);
  for (const locale of ["en", "es"]) {
    await floating.run(`localStorage.setItem("vozvi.ui.locale", ${JSON.stringify(locale)}); location.reload()`);
    await wait(1500);
    for (const [width, height] of [[477, 560], [360, 400], [320, 280]]) {
      await floating.size(width, height);
      await wait(400);
      await floating.shot(join(out, `session-${locale}-${width}x${height}.png`));
      console.log(locale, width, height, await floating.run(`JSON.stringify([...document.querySelectorAll('.floating-head > *, .head-tools > *')].map(n => [n.className.split(' ')[0] || n.tagName, Math.round(n.getBoundingClientRect().width), (n.textContent||'').trim().slice(0,30)]))`));
    }
  }
} finally {
  mock.close();
  await app.close();
}
