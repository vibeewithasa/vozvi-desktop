// Measures the floating window's options menu at the reported sizes, from the compiled executable.
//   node scripts/ui-audit/repro-floating.mjs <exe> <outDir>
/* global document, innerWidth, innerHeight */
import { mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { launch, reachHome, wait } from "./harness.mjs";

const exe = resolve(process.argv[2]);
const out = resolve(process.argv[3]);
mkdirSync(out, { recursive: true });
const app = await launch(exe);
const results = [];
try {
  const main = await app.connect();
  await reachHome(main);
  await main.native("open_assistant", { alwaysOnTop: false });
  const floating = await app.connect(true);
  await wait(1500);
  const sizes = [[320, 280], [360, 400], [400, 500], [477, 560], [480, 560], [640, 800], [477, 330], [477, 280]];
  for (const text of ["regular", "larger"]) {
    await floating.run(`localStorage.setItem("vozvi.textSize", ${JSON.stringify(text)}); location.reload()`); await wait(1500);
    for (const theme of ["dark"]) {
      await floating.theme(theme);
      for (const [width, height] of sizes) {
        await floating.size(width, height);
        await wait(300);
        const opened = await floating.run("document.querySelector('.options-panel') !== null");
        if (!opened) await floating.click("Window options");
        await wait(350);
        const m = await floating.call((() => {
          const rect = (n) => { const r = n.getBoundingClientRect(); return { l: Math.round(r.left), t: Math.round(r.top), r: Math.round(r.right), b: Math.round(r.bottom), w: Math.round(r.width) }; };
          const panel = document.querySelector(".options-panel");
          const head = document.querySelector(".floating-head");
          const seg = [...document.querySelectorAll(".options-panel .segmented")].map((s) => ({ ...rect(s), scrollW: s.scrollWidth, clientW: s.clientWidth }));
          const out = {
            viewport: [innerWidth, innerHeight],
            textClass: document.querySelector(".floating")?.className,
            panel: panel && { ...rect(panel), scrollW: panel.scrollWidth, clientW: panel.clientWidth, scrollH: panel.scrollHeight, clientH: panel.clientHeight },
            segments: seg,
            head: { ...rect(head), scrollW: head.scrollWidth, clientW: head.clientWidth },
            headChildren: [...head.children].map((c) => ({ cls: c.className, ...rect(c) })),
            pageScrollW: document.documentElement.scrollWidth,
          };
          out.panelHorizontalScroll = panel ? panel.scrollWidth > panel.clientWidth : null;
          out.panelOffRight = panel ? panel.getBoundingClientRect().right > innerWidth : null;
          out.headOverflow = head.scrollWidth > head.clientWidth;
          return out;
        }).toString());
        results.push({ size: [width, height], text, theme, ...m });
        await floating.shot(join(out, `floating-options-${text}-${width}x${height}.png`));
      }
    }
  }
  writeFileSync(join(out, "floating-options-measurements.json"), JSON.stringify(results, null, 2));
  for (const r of results) {
    console.log(r.text.padEnd(8), r.size.join("x").padEnd(8), "panel", r.panel ? `${r.panel.l}-${r.panel.r} h${r.panel.clientH}/${r.panel.scrollH} hScroll=${r.panelHorizontalScroll} off=${r.panelOffRight}` : "none", "| headOverflow", r.headOverflow, "| segs", r.segments.map((s) => `${s.clientW}/${s.scrollW}`).join(","));
  }
} finally {
  await app.close();
}
