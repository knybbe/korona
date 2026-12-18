import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";
const { chromium } = createRequire("/workspace/saaristo/tests/e2e/package.json")("playwright");

const SITE_DIR = process.env.SITE_DIR || "/workspace/korona/site";
const OUT_DIR = process.env.OUT_DIR || "/workspace/korona/shots-010";
const LIVE_URL = process.env.LIVE_URL || "";

fs.mkdirSync(OUT_DIR, { recursive: true });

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

(async () => {
  const srv = LIVE_URL ? null : await startServer();
  const baseUrl = LIVE_URL || srv.url;
  const browser = await chromium.launch({
    headless: true,
    args: ["--use-gl=angle", "--use-angle=swiftshader", "--enable-webgl", "--ignore-gpu-blocklist"],
  });

  const failures = [];
  const summary = [];

  try {
    for (const vp of VIEWPORTS) {
      for (const theme of THEMES) {
        const ctx = await browser.newContext({
          viewport: { width: vp.width, height: vp.height },
          isMobile: vp.isMobile,
          hasTouch: vp.hasTouch,
          colorScheme: theme,
          reducedMotion: "reduce",
        });
        const page = await ctx.newPage();
        const errors = [];
        page.on("console", (m) => { if (m.type() === "error") errors.push("console: " + m.text()); });
        page.on("pageerror", (e) => errors.push("pageerror: " + e.message));

        await page.goto(baseUrl + "?debug=1", { waitUntil: "domcontentloaded" });
        const badgeText = await page.locator(".badge").textContent().catch(() => "");
        if (!badgeText || !badgeText.includes("v0.1.0")) {
          errors.push("Bad version badge: " + badgeText);
        }
        await waitReady(page);

        const prefix = `${vp.name}-${theme}`;
        const stSetup = await getState(page);
        await page.screenshot({ path: path.join(OUT_DIR, `${prefix}-setup.png`) });

        // Click Play via a11y controls
        const playClicked = await clickA11y(page, /Play/i);
        if (!playClicked) errors.push("Play button not found");
        await page.waitForTimeout(350);

        const stTeik = await getState(page);
        if (vp.name === "phone412" || vp.name === "desktop") {
          await page.screenshot({ path: path.join(OUT_DIR, `${prefix}-teikkaus.png`) });
        }

        // Skip Teikkaus to enter regular play
        await page.evaluate(() => window.__korona_debug.skipTeikkaus());
        await page.waitForTimeout(450);
        const stAim = await getState(page);
        await page.screenshot({ path: path.join(OUT_DIR, `${prefix}-board.png`) });

        // First-five-minutes interactive checks on phone412 & desktop (both themes)
        let shotWorked = true;
        if (vp.name === "phone412" || vp.name === "desktop") {
          await page.evaluate(() => {
            window.__korona_debug.setSeed(42);
            window.__korona_debug.moveMolo(0.18);
          });
          await page.waitForTimeout(200);
          await page.evaluate(() => window.__korona_debug.shoot(3.0, 0.85));
          await page.waitForTimeout(2400);
          const stAfter = await getState(page);
          if (!(stAfter.shotCount >= 1 || stAfter.phase !== stAim.phase || stAfter.activeSeat !== stAim.activeSeat)) {
            shotWorked = false;
            errors.push("Shot did not advance state: " + JSON.stringify(stAfter));
          }
          await page.screenshot({ path: path.join(OUT_DIR, `${prefix}-aftershot.png`) });

          // Open Rules
          await page.evaluate(() => window.__korona_debug.openRules());
          await page.waitForTimeout(350);
          await page.screenshot({ path: path.join(OUT_DIR, `${prefix}-rules.png`) });

          // Close Rules
          const closeClicked = await clickA11y(page, /Close|Got it/i);
          if (!closeClicked) errors.push("Rules close button not found");
          await page.waitForTimeout(250);

          // Reload check on phone412-light and desktop-dark
          if ((vp.name === "phone412" && theme === "light") || (vp.name === "desktop" && theme === "dark")) {
            await page.reload({ waitUntil: "domcontentloaded" });
            await waitReady(page);
          }
        }

        // Also capture rules on phone_land-light to verify landscape modal fit
        if (vp.name === "phone_land" && theme === "light") {
          await page.evaluate(() => window.__korona_debug.openRules());
          await page.waitForTimeout(350);
          await page.screenshot({ path: path.join(OUT_DIR, `${prefix}-rules.png`) });
        }

        summary.push({
          case: prefix,
          badge: badgeText.trim(),
          setupScreen: stSetup.screen,
          teikkausPhase: stTeik.phase,
          aimPhase: stAim.phase,
          shotWorked,
          errors,
        });
        if (errors.length > 0) failures.push({ case: prefix, errors });
        await ctx.close();
      }
    }
  } finally {
    await browser.close();
    if (srv) srv.server.close();
  }

  console.log("GATE_SUMMARY:", JSON.stringify(summary, null, 2));
  if (failures.length > 0) {
    console.error("GATE_FAILURES:", JSON.stringify(failures, null, 2));
    process.exit(1);
  }
  console.log("ALL_GATE_CHECKS_PASSED");
})();
