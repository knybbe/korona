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



const OUT = process.env.OUT_DIR || "/workspace/korona/qa-screenshots-v0111";
fs.mkdirSync(OUT, { recursive: true });
const LEVELS = ["Easy", "Casual", "Normal", "Hard", "Expert"];
(async () => {
  const srv = LIVE_URL ? null : await startServer();
  const baseUrl = LIVE_URL || srv.url;
  const browser = await chromium.launch({ headless: true, args: ["--use-gl=angle", "--use-angle=swiftshader", "--enable-webgl", "--ignore-gpu-blocklist"] });
  const fails = [], notes = [];
  for (const vp of VIEWPORTS) for (const theme of THEMES) {
    const ctx = await browser.newContext({ viewport: { width: vp.width, height: vp.height }, isMobile: vp.isMobile, hasTouch: vp.hasTouch, colorScheme: theme, reducedMotion: "reduce" });
    const page = await ctx.newPage();
    const errors = [];
    page.on("console", (m) => { if (m.type() === "error") errors.push("console: " + m.text()); });
    page.on("pageerror", (e) => errors.push("pageerror: " + e.message));
    const pre = vp.name + "-" + theme;
    try {
      await page.goto(baseUrl + "?debug=1", { waitUntil: "domcontentloaded" });
      const badge = await page.locator(".badge").textContent().catch(() => "");
      if (!badge.includes("v0.1.16")) errors.push("badge " + badge);
      await waitReady(page);
      const s0 = await getState(page);
      if ((s0.draft || {}).ai !== "Normal") errors.push("default not Normal: " + JSON.stringify(s0.draft));
      await page.screenshot({ path: path.join(OUT, pre + "-lobby-normal.png") });
      const ids = await page.evaluate(() => Array.from(document.querySelectorAll("#a11y-controls button")).map(b => b.textContent));
      for (const L of LEVELS) if (!ids.includes("AI: " + L)) errors.push("missing a11y AI: " + L);
      for (const L of LEVELS) {
        await clickA11y(page, new RegExp("^AI: " + L + "$"));
        const st = await getState(page);
        if ((st.draft || {}).ai !== L) errors.push("tap " + L + " -> " + JSON.stringify(st.draft));
        if (L === "Casual" || L === "Expert") await page.screenshot({ path: path.join(OUT, pre + "-lobby-" + L.toLowerCase() + ".png") });
      }
      const overflow = await page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth);
      if (overflow) errors.push("page overflow");
      // Settings modal Game tab: 5-button row fits
      await clickA11y(page, /^AI: Normal$/);
      await page.keyboard.press("Escape");
      const dialog = page.locator("dialog.ngl-settings-dialog");
      await dialog.waitFor({ state: "visible", timeout: 4000 }).catch(() => {});
      if (await dialog.evaluate((el) => el.open).catch(() => false)) {
        const tab = dialog.locator('button[role="tab"]', { hasText: "Game" });
        if (await tab.count()) { await tab.first().click(); await page.waitForTimeout(200); }
        const fit = await page.evaluate(() => {
          const w = document.querySelector(".k-seg-5");
          if (!w) return "no k-seg-5";
          const bs = Array.from(w.querySelectorAll("button"));
          const bad = bs.filter(b => b.scrollWidth > b.clientWidth + 1).map(b => b.textContent);
          return bs.map(b => b.textContent).join(",") + (bad.length ? " CLIPPED " + bad : "");
        });
        if (/CLIPPED|no k-seg/.test(fit) || !fit.includes("Expert")) errors.push("settings ai row: " + fit);
        await page.screenshot({ path: path.join(OUT, pre + "-settings-game.png") });
        notes.push(pre + " settings: " + fit);
      } else errors.push("settings did not open");
    } catch (err) { errors.push("exc " + err.message); }
    if (errors.length) fails.push({ pre, errors });
    await ctx.close();
  }
  await browser.close(); if (srv) srv.server.close();
  console.log(notes.join("\n"));
  console.log("FAILS", JSON.stringify(fails, null, 1));
  process.exit(fails.length ? 1 : 0);
})();
