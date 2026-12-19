
import { createRequire } from "node:module";
const { chromium } = createRequire("/workspace/saaristo/tests/e2e/package.json")("playwright");
const OUT = process.argv[2] || "/workspace/korona/shots-015-probe";
const URL_ = process.argv[3] || "https://knybbe.github.io/korona/?debug=1";
import fs from "node:fs"; fs.mkdirSync(OUT, { recursive: true });
const b = await chromium.launch({ args: ["--use-gl=angle","--use-angle=swiftshader","--ignore-gpu-blocklist"] });
const ctx = await b.newContext({ viewport: { width: 360, height: 780 }, isMobile: true, hasTouch: true });
await ctx.addInitScript(() => { try { localStorage.clear(); } catch(e){} });
const p = await ctx.newPage();
await p.goto(URL_); await p.waitForFunction(() => document.getElementById("load").classList.contains("done"), null, { timeout: 30000 });
const st = async () => JSON.parse(await p.evaluate(() => window.__korona_debug.getState()) || "{}");
await p.touchscreen.tap(124, 559);
await p.waitForTimeout(600);
const log = [];
const snap = async (n) => { const s = await st(); log.push(n + " " + JSON.stringify({phase:s.phase,seat:s.activeSeatName,human:s.isHuman,shot:s.shotCount,status:s.status,hint:s.hint,banner:s.banner,cam:s.cameraAngle})); await p.screenshot({ path: OUT + "/" + n + ".png" }); };
await snap("00-start");
const touch = async (pts, end = true) => p.evaluate(({ pts, end }) => { const c=document.getElementById("glcanvas"); const mk=(x,y)=>new Touch({identifier:3,target:c,clientX:x,clientY:y,pageX:x,pageY:y});
  c.dispatchEvent(new TouchEvent("touchstart",{touches:[mk(...pts[0])],changedTouches:[mk(...pts[0])],bubbles:true,cancelable:true}));
  for (const q of pts.slice(1)) c.dispatchEvent(new TouchEvent("touchmove",{touches:[mk(...q)],changedTouches:[mk(...q)],bubbles:true,cancelable:true}));
  if (end) { const l=pts[pts.length-1]; c.dispatchEvent(new TouchEvent("touchend",{touches:[],changedTouches:[mk(...l)],bubbles:true,cancelable:true})); } }, { pts, end });
const s0 = await st(); const mx = 180 + (s0.moloNormX||0)*80; const my = Math.round(780*0.596);
await touch([[mx, my+50],[mx+10, my+100],[mx+14, my+130]], false);
await p.waitForTimeout(150); await snap("01-aiming");
await touch([[mx+14,my+130],[mx+14,my+130]]);
for (let i=0;i<16;i++){ await p.waitForTimeout(500); await snap(String(2+i).padStart(2,"0")+"-after"); }
console.log(log.join("\n"));
await b.close();
