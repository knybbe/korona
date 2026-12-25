import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
const __dirname = path.dirname(fileURLToPath(import.meta.url));
function loadPlaywright() {
  const candidates = [
    process.env.PW_PACKAGE,
    "/workspace/saaristo/tests/e2e/package.json",
    path.resolve(__dirname, "../../saaristo/tests/e2e/package.json"),
    "/Users/kny/pettu-lighthouse-011/tests/e2e/package.json",
    path.resolve(__dirname, "../package.json"),
  ].filter(Boolean);
  for (const cand of candidates) {
    if (fs.existsSync(cand)) {
      try {
        return createRequire(cand)("playwright");
      } catch (_) {}
    }
  }
  return createRequire(import.meta.url)("playwright");
}
const { chromium } = loadPlaywright();

const SITE_DIR = process.env.SITE_DIR || (fs.existsSync("/workspace/korona/site") ? "/workspace/korona/site" : path.resolve(__dirname, "../site"));
const SETTINGS_SHOTS_DIR = path.resolve(__dirname, "screenshots");
const LIVE_URL = process.env.LIVE_URL || "";


const MIME = {
  ".html": "text/html; charset=utf-8",
  ".js": "application/javascript; charset=utf-8",
  ".wasm": "application/wasm",
  ".css": "text/css; charset=utf-8",
  ".png": "image/png",
  ".svg": "image/svg+xml",
};

function startServer() {
  return new Promise((resolve) => {
    const server = http.createServer((req, res) => {
      const urlPath = (req.url || "/").split("?")[0];
      const rel = urlPath === "/" ? "index.html" : urlPath.replace(/^\/+/, "");
      const fp = path.join(SITE_DIR, rel);
      if (fs.existsSync(fp) && fs.statSync(fp).isFile()) {
        const ext = path.extname(fp);
        res.writeHead(200, { "Content-Type": MIME[ext] || "application/octet-stream" });
        fs.createReadStream(fp).pipe(res);
      } else {
        res.writeHead(404);
        res.end("Not found");
      }
    });
    server.listen(0, "127.0.0.1", () => {
      const addr = server.address();
      resolve({ server, url: "http://127.0.0.1:" + addr.port + "/" });
    });
  });
}

const VIEWPORTS = [
  { name: "phone360", width: 360, height: 780, isMobile: true, hasTouch: true },
  { name: "phone412", width: 412, height: 915, isMobile: true, hasTouch: true },
  { name: "phone_land", width: 844, height: 390, isMobile: true, hasTouch: true },
  { name: "tablet", width: 820, height: 1180, isMobile: false, hasTouch: true },
  { name: "desktop", width: 1440, height: 900, isMobile: false, hasTouch: false },
];

const THEMES = ["light", "dark"];

async function waitReady(page) {
  await page.waitForFunction(() => {
    const l = document.getElementById("load");
    return l && l.classList.contains("done");
  }, { timeout: 20000 });
  await page.waitForTimeout(450);
}

async function getState(page) {
  const s = await page.evaluate(() => window.__korona_debug && window.__korona_debug.getState());
  try { return JSON.parse(s || "{}"); } catch { return {}; }
}

async function clickA11y(page, labelRegex) {
  const clicked = await page.evaluate((src) => {
    const re = new RegExp(src, "i");
    const btns = Array.from(document.querySelectorAll("#a11y-controls button"));
    const b = btns.find(el => re.test(el.textContent || "") && !el.disabled);
    if (b) { b.click(); return b.textContent; }
    return null;
  }, labelRegex.source);
  await page.waitForTimeout(350);
  return clicked;
}


const OUT = process.env.OUT_DIR || "/workspace/korona/qa-screenshots-v0110";
fs.mkdirSync(OUT, { recursive: true });
async function touch(page, type, x, y, useMouse) {
  if (useMouse) {
    if (type === "start") { await page.mouse.move(x, y); await page.mouse.down(); }
    else if (type === "move") await page.mouse.move(x, y);
    else await page.mouse.up();
    return;
  }
  await page.evaluate(({ type, x, y }) => {
    const c = document.getElementById("glcanvas");
    const t = new Touch({ identifier: 9, target: c, clientX: x, clientY: y, pageX: x, pageY: y });
    const ev = { start: "touchstart", move: "touchmove", end: "touchend" }[type];
    c.dispatchEvent(new TouchEvent(ev, { touches: type === "end" ? [] : [t], changedTouches: [t], bubbles: true, cancelable: true }));
  }, { type, x, y });
}
const results = [];
(async () => {
  const srv = LIVE_URL ? null : await startServer();
  const baseUrl = LIVE_URL || srv.url;
  const browser = await chromium.launch({ headless: true, args: ["--use-gl=angle", "--use-angle=swiftshader", "--enable-webgl", "--ignore-gpu-blocklist"] });
  const fails = [];
  for (const vp of VIEWPORTS) for (const theme of THEMES) {
    const ctx = await browser.newContext({ viewport: { width: vp.width, height: vp.height }, isMobile: vp.isMobile, hasTouch: vp.hasTouch, colorScheme: theme, reducedMotion: "reduce" });
    const page = await ctx.newPage();
    const errors = [];
    page.on("console", (m) => { if (m.type() === "error") errors.push("console: " + m.text()); });
    page.on("pageerror", (e) => errors.push("pageerror: " + e.message));
    const um = !vp.hasTouch;
    const pre = vp.name + "-" + theme;
    const shot = async (n) => { if (vp.name === "phone412" || theme === "light") await page.screenshot({ path: path.join(OUT, pre + "-" + n + ".png") }); };
    try {
      await page.goto(baseUrl + "?debug=1", { waitUntil: "domcontentloaded" });
      const badge = await page.locator(".badge").textContent().catch(() => "");
      if (!badge.includes("v0.1.17")) errors.push("badge " + badge);
      await waitReady(page);
      await page.locator("dialog.ngl-settings-dialog .k-actions-row .ngl-btn-primary").click();
      await page.waitForTimeout(250);
      await page.evaluate(() => window.__korona_debug.skipTeikkaus());
      await page.waitForTimeout(450);
      const s0 = await getState(page);
      const [mx, my] = s0.moloScreen;
      const span = Math.min(vp.width, vp.height) * 0.25;
      const gx = mx, gy = my + 30;
      // (1) straight pull: down 0.5 span, then sweep sideways at the same distance (circular)
      await touch(page, "start", gx, gy, um);
      await touch(page, "move", gx, gy + span * 0.5, um);
      await page.waitForTimeout(100);
      const a = await getState(page);
      await shot("1-aim-power");
      if (!(a.aiming && a.aimPower > 0.3 && a.aimPower < 0.7)) errors.push("partial pull " + a.aimPower);
      // (2) steep side shot: full span sideways => 1.0
      const sideX = gx + span * 1.05 <= vp.width - 3 ? gx + span * 1.05 : gx - span * 1.05;
      await touch(page, "move", sideX, gy + 4, um);
      await page.waitForTimeout(100);
      const b = await getState(page);
      await shot("2-side-full-power");
      if (!(b.aiming && b.aimPower >= 0.95)) errors.push("side full " + JSON.stringify([b.aimPower, b.aimAngleDeg]));
      // small upward drift on side shot must not warn
      await touch(page, "move", sideX, gy - span * 0.35, um);
      await page.waitForTimeout(100);
      const b2 = await getState(page);
      if (!(b2.aiming && b2.aimPower > 0.5 && !/cancel/i.test(b2.status))) errors.push("side drift warned " + JSON.stringify([b2.aimPower, b2.status]));
      // (2b) Cancel button after steep side aim -> stick straight (0 deg)
      await shot("2b-side-before-cancel");
      let st;
      const sa = await getState(page);
      await page.evaluate(() => { const b = Array.from(document.querySelectorAll("#a11y-controls button")).find(x => /Cancel shot/.test(x.textContent)); if (b) b.click(); else throw new Error("no cancel btn"); });
      await page.waitForTimeout(120);
      st = await getState(page);
      await shot("2c-after-cancel-button");
      if (Math.abs(sa.aimAngleDeg) < 30 || st.aimAngleDeg !== 0 || st.aiming) errors.push("cancel btn reset " + JSON.stringify([sa.aimAngleDeg, st.aimAngleDeg, st.aiming]));
      await touch(page, "end", sideX, gy + 4, um);
      await page.waitForTimeout(120);
      if ((await getState(page)).shotCount !== s0.shotCount) errors.push("cancel btn then release fired");
      // Esc after steep side aim
      await touch(page, "start", gx, gy, um);
      await touch(page, "move", sideX, gy + 4, um);
      await page.waitForTimeout(80);
      await page.keyboard.press("Escape");
      await page.waitForTimeout(150);
      st = await getState(page);
      if (st.aimAngleDeg !== 0) errors.push("esc reset " + st.aimAngleDeg);
      await touch(page, "end", sideX, gy + 4, um);
      await page.waitForTimeout(100);
      // close settings modal if Esc opened it
      if (await page.evaluate(() => { const d = document.querySelector("dialog.ngl-settings-dialog"); return !!(d && d.open); })) { await page.keyboard.press("Escape"); await page.waitForTimeout(150); }
      if ((await getState(page)).shotCount !== s0.shotCount) errors.push("esc then release fired");
      // re-grab steep side for the push-up path
      await touch(page, "start", gx, gy, um);
      await touch(page, "move", sideX, gy + 4, um);
      await page.waitForTimeout(80);
      // (3) push up into warn zone
      await touch(page, "move", gx, gy - span * 0.6, um);
      await page.waitForTimeout(100);
      const c = await getState(page);
      await shot("3-cancel-warning");
      if (!(c.aiming && c.aimPower === 0 && /Keep sliding up to cancel/.test(c.status))) errors.push("warn " + JSON.stringify([c.aimPower, c.status]));
      // (4) past -100% => reset; continue gesture and release => no shot, molo unchanged
      await touch(page, "move", gx, gy - span - 20, um);
      await page.waitForTimeout(100);
      const d = await getState(page);
      await touch(page, "move", gx + 40, gy - span - 20, um);
      await touch(page, "end", gx + 40, gy - span - 20, um);
      await page.waitForTimeout(150);
      const e = await getState(page);
      await shot("4-reset-place-molo");
      if (d.aiming || d.status !== "Your turn: place the molo" || d.aimAngleDeg !== 0) errors.push("reset " + JSON.stringify([d.aiming, d.status, d.aimAngleDeg]));
      if (e.shotCount !== s0.shotCount || e.moloNormX !== s0.moloNormX) errors.push("gesture leaked " + JSON.stringify([e.shotCount, e.moloNormX]));
      // next touch drags the molo
      await touch(page, "start", mx, my, um);
      await touch(page, "move", mx + 40, my, um);
      await touch(page, "end", mx + 40, my, um);
      await page.waitForTimeout(120);
      const f = await getState(page);
      if (Math.abs(f.moloNormX - s0.moloNormX) < 0.05) errors.push("molo not draggable after reset");
      // warn-zone release does not fire
      const g2y = f.moloScreen[1] + 30, g2x = f.moloScreen[0];
      await touch(page, "start", g2x, g2y, um);
      await touch(page, "move", g2x + span * 0.9, g2y + 6, um);
      await touch(page, "move", g2x, g2y + span * 0.6, um);
      await touch(page, "move", g2x, g2y - span * 0.6, um);
      await touch(page, "end", g2x, g2y - span * 0.6, um);
      await page.waitForTimeout(150);
      const h = await getState(page);
      if (h.shotCount !== s0.shotCount) errors.push("warn release fired");
      if (h.aimAngleDeg !== 0) errors.push("warn release angle " + h.aimAngleDeg);
      // normal shot still fires
      await touch(page, "start", g2x, g2y, um);
      await touch(page, "move", g2x + 10, g2y + span * 0.8, um);
      await touch(page, "end", g2x + 10, g2y + span * 0.8, um);
      await page.waitForTimeout(200);
      const k = await getState(page);
      if (k.shotCount === s0.shotCount) errors.push("normal shot did not fire");
      const pct = await page.evaluate(() => document.body.innerText.includes("%"));
      if (pct) errors.push("% text in DOM");
      results.push(pre + " partial=" + a.aimPower.toFixed(3) + " side=" + b.aimPower.toFixed(3) + " ang=" + b.aimAngleDeg + " drift=" + b2.aimPower.toFixed(3));
    } catch (err) { errors.push("exc " + err.message); }
    if (errors.length) fails.push({ pre, errors });
    await ctx.close();
  }
  await browser.close(); if (srv) srv.server.close();
  console.log(results.join("\n"));
  console.log("FAILS", JSON.stringify(fails, null, 1));
  process.exit(fails.length ? 1 : 0);
})();
