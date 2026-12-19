
import { createRequire } from "node:module";
const { chromium } = createRequire("/workspace/saaristo/tests/e2e/package.json")("playwright");
import http from "node:http"; import fs from "node:fs"; import path from "node:path";
const srv = http.createServer((q,r)=>{const u=(q.url||"/").split("?")[0]; const f=path.join("/workspace/korona/site", u==="/"?"index.html":u.slice(1)); if(!fs.existsSync(f)){r.writeHead(404);return r.end();} r.writeHead(200,{"Content-Type": f.endsWith(".wasm")?"application/wasm":f.endsWith(".js")?"application/javascript":"text/html"}); fs.createReadStream(f).pipe(r);}).listen(0); await new Promise(r=>srv.on("listening",r)); const URL0="http://127.0.0.1:"+srv.address().port+"/?debug=1";
const b = await chromium.launch({ args: ["--use-gl=angle","--use-angle=swiftshader","--ignore-gpu-blocklist"] });
const ctx = await b.newContext({ viewport: { width: 360, height: 780 }, isMobile: true, hasTouch: true });
const p = await ctx.newPage();
await p.goto(URL0); await p.waitForFunction(() => document.getElementById("load").classList.contains("done"), null, { timeout: 30000 });
await p.evaluate(() => { const b=[...document.querySelectorAll("#a11y-controls button")].find(e=>/Play Korona/i.test(e.textContent)); b && b.click(); });
await p.waitForTimeout(500);
await p.evaluate(() => window.__korona_debug.skipTeikkaus()); await p.waitForTimeout(500);
const s = JSON.parse(await p.evaluate(() => window.__korona_debug.getState()));
console.log(JSON.stringify({ms:s.moloScreen, phase:s.phase, shot:s.shotCount, dpr: await p.evaluate(()=>devicePixelRatio)}));
await p.screenshot({ path: "/tmp/probe.png" });
await b.close(); srv.close();
