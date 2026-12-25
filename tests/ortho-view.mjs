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

const SITE_DIR = process.env.SITE_DIR || path.resolve(__dirname, "../site");
const SHOTS_DIR = process.env.SHOTS_DIR || path.resolve(__dirname, "../qa-screenshots-v0116");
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
      const rel = urlPath === "/" ? "/index.html" : urlPath;
      const full = path.join(SITE_DIR, path.normalize(rel));
      if (!full.startsWith(SITE_DIR) || !fs.existsSync(full) || fs.statSync(full).isDirectory()) {
        res.writeHead(404);
        res.end("Not found");
        return;
      }
      const ext = path.extname(full);
      res.writeHead(200, { "Content-Type": MIME[ext] || "application/octet-stream" });
      fs.createReadStream(full).pipe(res);
    });
    server.listen(0, "127.0.0.1", () => resolve({ server, port: server.address().port }));
  });
}

async function getState(page) {
  return page.evaluate(() => {
    try { return JSON.parse(window.__korona_debug.getState() || "{}"); } catch { return {}; }
  });
}

async function waitForReady(page) {
  await page.waitForFunction(() => {
    if (!window.__korona_debug) return false;
    try { return !!JSON.parse(window.__korona_debug.getState() || "{}").phase; } catch { return false; }
  }, { timeout: 25000 });
}

async function waitForIdle(page, timeoutMs = 12000) {
  await page.waitForFunction(() => {
    try {
      const s = JSON.parse(window.__korona_debug.getState() || "{}");
      return s.phase === "aim" && !s.postShotBlocking;
    } catch { return false; }
  }, { timeout: timeoutMs });
}

async function openSettings(page) {
  const isOpen = await page.evaluate(() => {
    const d = document.querySelector("dialog.ngl-settings-dialog");
    return Boolean(d && d.open);
  });
  if (!isOpen) {
    await page.keyboard.press("Escape");
  }
  await page.waitForSelector("dialog.ngl-settings-dialog", { state: "visible", timeout: 5000 });
}

async function setOrtho(page, enabled) {
  await page.locator('dialog.ngl-settings-dialog button[role="tab"]', { hasText: "Display" }).click();
  await page.waitForTimeout(80);
  const label = enabled ? "Top-Down" : "Tilted";
  await page.locator('[aria-label="Board view"] button', { hasText: label }).click();
  await page.waitForTimeout(120);
}

async function setupTabletopMatch(page) {
  await page.locator('dialog.ngl-settings-dialog button[role="tab"]', { hasText: "Game" }).click();
  await page.waitForTimeout(100);
  await page.locator('[aria-label="Game mode"] button', { hasText: "2P" }).click();
  await page.waitForTimeout(80);
  const sBtn = page.locator('[aria-label="Players"] button').nth(0);
  const nBtn = page.locator('[aria-label="Players"] button').nth(1);
  if ((await sBtn.textContent())?.includes("AI")) {
    await sBtn.click();
    await page.waitForTimeout(80);
  }
  if ((await nBtn.textContent())?.includes("AI")) {
    await nBtn.click();
    await page.waitForTimeout(80);
  }
  await page.locator('[aria-label="Turn camera"] button', { hasText: "Tabletop" }).click();
  await page.waitForTimeout(80);
}

function checkBounds(errors, label, b) {
  const dw = Math.abs(b.topWidth - b.bottomWidth);
  const cyErr = Math.abs(b.centerY - b.screenH / 2);
  if (dw > 1.0) errors.push(`${label}: |topWidth - bottomWidth| = ${dw.toFixed(2)} > 1.0 (${JSON.stringify(b)})`);
  if (cyErr > 1.5) errors.push(`${label}: |centerY - screenH/2| = ${cyErr.toFixed(2)} > 1.5 (${JSON.stringify(b)})`);
}

(async () => {
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  let server = null;
  let baseUrl = LIVE_URL;
  if (!baseUrl) {
    const s = await startServer();
    server = s.server;
    baseUrl = `http://127.0.0.1:${s.port}/index.html`;
  }
  const sep = baseUrl.includes("?") ? "&" : "?";
  const url = `${baseUrl}${sep}debug=1`;

  const browser = await chromium.launch({
    headless: true,
    args: ["--use-gl=angle", "--use-angle=swiftshader", "--enable-unsafe-swiftshader"],
  });

  const errors = [];
  const report = { checks: 0, settings: {}, bounds: [], shots: {} };

  try {
    // 1. Tablet 820x1180 Dark: Settings → Display toggle, layout check, persistence across reload, Tabletop North shot
    {
      const ctx = await browser.newContext({ viewport: { width: 820, height: 1180 }, colorScheme: "dark" });
      const page = await ctx.newPage();
      page.on("pageerror", (e) => errors.push("tablet-dark pageerror: " + e.message));
      page.on("console", (m) => { if (m.type() === "error") errors.push("tablet-dark console: " + m.text()); });

      await page.goto(url, { waitUntil: "domcontentloaded" });
      await waitForReady(page);
      const badge = await page.locator(".badge").textContent().catch(() => "");
      if (!badge || !badge.includes("v0.1.17")) errors.push("Bad version badge: " + badge);
      await page.evaluate(() => { try { localStorage.setItem("korona-tips-done", "1"); } catch {} });

      await openSettings(page);
      await setOrtho(page, true);
      report.checks++;

      // Check Settings constant height & zero vertical scroll across all 5 tabs
      const tabHeights = [];
      for (const tabName of ["Game", "Controls", "Audio", "Display", "Rules"]) {
        await page.locator('dialog.ngl-settings-dialog button[role="tab"]', { hasText: tabName }).click();
        await page.waitForTimeout(80);
        const m = await page.evaluate(() => {
          const panel = document.querySelector("dialog.ngl-settings-dialog");
          const body = document.querySelector("dialog.ngl-settings-dialog .ngl-settings-body");
          return {
            panelH: Math.round(panel.getBoundingClientRect().height),
            scrollDiff: Math.round(body.scrollHeight - body.clientHeight),
            dialogScrollDiff: Math.round(panel.scrollHeight - panel.clientHeight),
          };
        });
        tabHeights.push({ tab: tabName, ...m });
        if (m.scrollDiff > 2 || m.dialogScrollDiff > 2) {
          errors.push(`Tablet Settings ${tabName} scrolled: ${JSON.stringify(m)}`);
        }
      }
      const dH = Math.max(...tabHeights.map((x) => x.panelH)) - Math.min(...tabHeights.map((x) => x.panelH));
      report.settings.tablet = { tabHeights, dH };
      if (dH !== 0) errors.push(`Tablet Settings height jumped: dH=${dH}`);
      report.checks++;

      // Screenshot Settings → Display tab
      await page.locator('dialog.ngl-settings-dialog button[role="tab"]', { hasText: "Display" }).click();
      await page.waitForTimeout(100);
      await page.screenshot({ path: path.join(SHOTS_DIR, "settings-display-tablet-dark.png") });

      // Check localStorage persistence across reload
      const prefsBefore = await page.evaluate(() => localStorage.getItem("korona-prefs-v1") || "");
      if (!prefsBefore.includes("ortho=1")) errors.push("prefs missing ortho=1: " + prefsBefore);
      await page.reload({ waitUntil: "domcontentloaded" });
      await waitForReady(page);
      const stReload = await getState(page);
      if (!stReload.orthoView) errors.push("orthoView did not persist across reload");
      report.checks++;

      // Tabletop 2P + Ortho on Tablet Dark: verify South flat, real pointer shot, North flat + North pointer shot
      await openSettings(page);
      await setupTabletopMatch(page);
      await page.locator(".k-actions-row .ngl-btn-primary").click();
      await page.waitForTimeout(250);
      await page.evaluate(() => window.__korona_debug.skipTeikkaus());
      await waitForIdle(page);
      await page.waitForTimeout(300);

      const stSouth = await getState(page);
      if (!stSouth.orthoView) errors.push("orthoView false in Tabletop South");
      if (!stSouth.tabletopActive) errors.push("tabletopActive false in ortho Tabletop");
      if (Math.abs(stSouth.cameraTilt) > 0.01) errors.push("cameraTilt non-zero in ortho South: " + stSouth.cameraTilt);
      checkBounds(errors, "tablet-dark 2p-tabletop-south", stSouth.boardBounds);
      report.bounds.push({ vp: "820x1180", theme: "dark", mode: "2p-tabletop-south", ...stSouth.boardBounds });
      report.checks++;

      // Real pointer shot as South (miss into empty side to pass turn to North)
      const shotsBeforeSouth = stSouth.shotCount;
      await page.evaluate(() => window.__korona_debug.moveMolo(-0.9));
      await page.waitForTimeout(120);
      const stSouthAim = await getState(page);
      const [smx, smy] = stSouthAim.moloScreen;
      await page.mouse.move(smx, smy + 42);
      await page.mouse.down();
      await page.mouse.move(smx + 12, smy + 150, { steps: 10 });
      await page.waitForTimeout(80);
      const stSouthPull = await getState(page);
      if (!stSouthPull.aiming || stSouthPull.aimPower < 0.25) {
        errors.push("South ortho pull failed: " + JSON.stringify({ aiming: stSouthPull.aiming, aimPower: stSouthPull.aimPower }));
      }
      await page.mouse.up();
      await page.waitForFunction((prev) => {
        try { return JSON.parse(window.__korona_debug.getState() || "{}").shotCount > prev; } catch { return false; }
      }, shotsBeforeSouth, { timeout: 10000 });
      report.shots.southOrthoShot = true;

      // Wait for North's turn; board must remain completely flat (cameraTilt == 0)
      await page.waitForFunction(() => {
        try {
          const s = JSON.parse(window.__korona_debug.getState() || "{}");
          return s.phase === "aim" && s.activeSeatName === "North" && !s.postShotBlocking;
        } catch { return false; }
      }, { timeout: 15000 });
      await page.waitForTimeout(250);

      const stNorth = await getState(page);
      if (Math.abs(stNorth.cameraTilt) > 0.01) errors.push("cameraTilt non-zero in ortho North: " + stNorth.cameraTilt);
      if (stNorth.moloScreen[1] >= stNorth.boardBounds.screenH * 0.5) {
        errors.push("North molo should be in top half in ortho Tabletop: " + JSON.stringify(stNorth.moloScreen));
      }
      checkBounds(errors, "tablet-dark 2p-tabletop-north", stNorth.boardBounds);
      report.bounds.push({ vp: "820x1180", theme: "dark", mode: "2p-tabletop-north", ...stNorth.boardBounds });
      await page.screenshot({ path: path.join(SHOTS_DIR, "ortho-tabletop-north-tablet-dark.png") });
      report.checks++;

      // Real pointer shot as North (pull UPWARD from top edge!)
      const shotsBeforeNorth = stNorth.shotCount;
      const [nmx, nmy] = stNorth.moloScreen;
      await page.mouse.move(nmx, nmy - 42);
      await page.mouse.down();
      await page.mouse.move(nmx, nmy - 150, { steps: 10 });
      await page.waitForTimeout(100);
      const stNorthPull = await getState(page);
      if (!stNorthPull.aiming || stNorthPull.aimPower < 0.25) {
        errors.push("North ortho upward pull failed: " + JSON.stringify({ aiming: stNorthPull.aiming, aimPower: stNorthPull.aimPower }));
      }
      await page.mouse.up();
      await page.waitForFunction((prev) => {
        try { return JSON.parse(window.__korona_debug.getState() || "{}").shotCount > prev; } catch { return false; }
      }, shotsBeforeNorth, { timeout: 10000 });
      report.shots.northOrthoTabletopShot = true;
      report.checks++;

      await ctx.close();
    }

    // 2. Desktop 1440x900 Dark & Light: 2P, 4P Partners, and Settings layout check
    for (const theme of ["dark", "light"]) {
      const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: theme });
      const page = await ctx.newPage();
      page.on("pageerror", (e) => errors.push(`desktop-${theme} pageerror: ` + e.message));
      await page.goto(url, { waitUntil: "domcontentloaded" });
      await waitForReady(page);
      await page.evaluate(() => { try { localStorage.setItem("korona-tips-done", "1"); } catch {} });

      await openSettings(page);
      await setOrtho(page, true);
      if (theme === "dark") {
        const tabHeights = [];
        for (const tabName of ["Game", "Controls", "Audio", "Display", "Rules"]) {
          await page.locator('dialog.ngl-settings-dialog button[role="tab"]', { hasText: tabName }).click();
          await page.waitForTimeout(60);
          const m = await page.evaluate(() => {
            const panel = document.querySelector("dialog.ngl-settings-dialog");
            const body = document.querySelector("dialog.ngl-settings-dialog .ngl-settings-body");
            return {
              panelH: Math.round(panel.getBoundingClientRect().height),
              scrollDiff: Math.round(body.scrollHeight - body.clientHeight),
            };
          });
          tabHeights.push({ tab: tabName, ...m });
          if (m.scrollDiff > 2) errors.push(`Desktop Settings ${tabName} scrolled: ${m.scrollDiff}`);
        }
        const dH = Math.max(...tabHeights.map((x) => x.panelH)) - Math.min(...tabHeights.map((x) => x.panelH));
        report.settings.desktop = { tabHeights, dH };
        if (dH !== 0) errors.push(`Desktop Settings height jumped: dH=${dH}`);
      }
      await page.locator('dialog.ngl-settings-dialog button[role="tab"]', { hasText: "Game" }).click();
      await page.waitForTimeout(80);
      await page.locator(".k-actions-row .ngl-btn-primary").click();
      await page.waitForTimeout(200);
      await page.evaluate(() => window.__korona_debug.skipTeikkaus());
      await waitForIdle(page);
      await page.waitForTimeout(200);

      const st2p = await getState(page);
      checkBounds(errors, `desktop-${theme} 2p`, st2p.boardBounds);
      report.bounds.push({ vp: "1440x900", theme, mode: "2p", ...st2p.boardBounds });
      if (theme === "dark") {
        await page.screenshot({ path: path.join(SHOTS_DIR, "ortho-2p-desktop-dark.png") });
      }
      report.checks++;

      // 4P Partners
      await openSettings(page);
      await page.locator('dialog.ngl-settings-dialog button[role="tab"]', { hasText: "Game" }).click();
      await page.waitForTimeout(80);
      await page.locator('[aria-label="Game mode"] button', { hasText: "4P Partners" }).click();
      await page.waitForTimeout(80);
      await page.locator(".k-actions-row .ngl-btn-primary").click();
      await page.waitForTimeout(200);
      await page.evaluate(() => window.__korona_debug.skipTeikkaus());
      await waitForIdle(page);
      await page.waitForTimeout(200);

      const st4p = await getState(page);
      checkBounds(errors, `desktop-${theme} 4p-partners`, st4p.boardBounds);
      report.bounds.push({ vp: "1440x900", theme, mode: "4p-partners", ...st4p.boardBounds });
      if (theme === "dark") {
        await page.screenshot({ path: path.join(SHOTS_DIR, "ortho-4p-desktop-dark.png") });
      }
      report.checks++;

      await ctx.close();
    }

    // 3. Tablet 820x1180 Light: ortho-2p-tablet-light.png + bounds
    {
      const ctx = await browser.newContext({ viewport: { width: 820, height: 1180 }, colorScheme: "light" });
      const page = await ctx.newPage();
      await page.goto(url, { waitUntil: "domcontentloaded" });
      await waitForReady(page);
      await page.evaluate(() => { try { localStorage.setItem("korona-tips-done", "1"); } catch {} });
      await openSettings(page);
      await setOrtho(page, true);
      await page.locator('dialog.ngl-settings-dialog button[role="tab"]', { hasText: "Game" }).click();
      await page.waitForTimeout(80);
      await page.locator(".k-actions-row .ngl-btn-primary").click();
      await page.waitForTimeout(200);
      await page.evaluate(() => window.__korona_debug.skipTeikkaus());
      await waitForIdle(page);
      await page.waitForTimeout(200);
      const st = await getState(page);
      checkBounds(errors, "tablet-light 2p", st.boardBounds);
      report.bounds.push({ vp: "820x1180", theme: "light", mode: "2p", ...st.boardBounds });
      await page.screenshot({ path: path.join(SHOTS_DIR, "ortho-2p-tablet-light.png") });
      report.checks++;
      await ctx.close();
    }

    // 4. Phone 412x915 Dark & Light: ortho bounds + ortho-2p-phone-dark.png
    for (const theme of ["dark", "light"]) {
      const ctx = await browser.newContext({ viewport: { width: 412, height: 915 }, colorScheme: theme });
      const page = await ctx.newPage();
      await page.goto(url, { waitUntil: "domcontentloaded" });
      await waitForReady(page);
      await page.evaluate(() => { try { localStorage.setItem("korona-tips-done", "1"); } catch {} });
      await openSettings(page);
      await setOrtho(page, true);
      await page.locator('dialog.ngl-settings-dialog button[role="tab"]', { hasText: "Game" }).click();
      await page.waitForTimeout(80);
      await page.locator(".k-actions-row .ngl-btn-primary").click();
      await page.waitForTimeout(200);
      await page.evaluate(() => window.__korona_debug.skipTeikkaus());
      await waitForIdle(page);
      await page.waitForTimeout(200);
      const st = await getState(page);
      checkBounds(errors, `phone412-${theme} 2p`, st.boardBounds);
      report.bounds.push({ vp: "412x915", theme, mode: "2p", ...st.boardBounds });
      if (theme === "dark") {
        await page.screenshot({ path: path.join(SHOTS_DIR, "ortho-2p-phone-dark.png") });
      }
      report.checks++;
      await ctx.close();
    }

    // 5. Phone 360x800 Dark: Display tab horizontal overflow & single-line check
    {
      const ctx = await browser.newContext({ viewport: { width: 360, height: 800 }, colorScheme: "dark" });
      const page = await ctx.newPage();
      await page.goto(url, { waitUntil: "domcontentloaded" });
      await waitForReady(page);
      await openSettings(page);
      await setOrtho(page, true);
      const ov = await page.evaluate(() => {
        const panel = document.querySelector("dialog.ngl-settings-dialog");
        const body = document.querySelector("dialog.ngl-settings-dialog .ngl-settings-body");
        const btns = Array.from(document.querySelectorAll('[aria-label="Board view"] button'));
        const rects = btns.map((b) => {
          const r = b.getBoundingClientRect();
          return { text: b.textContent, top: Math.round(r.top), h: Math.round(r.height), w: Math.round(r.width) };
        });
        return {
          panelOverflowX: Math.round(panel.scrollWidth - panel.clientWidth),
          bodyOverflowX: Math.round(body.scrollWidth - body.clientWidth),
          sameRow: rects.length === 2 && Math.abs(rects[0].top - rects[1].top) <= 2,
          btns: rects,
        };
      });
      report.settings.phone360 = ov;
      if (ov.panelOverflowX > 1 || ov.bodyOverflowX > 1) {
        errors.push("360px Settings Display overflow: " + JSON.stringify(ov));
      }
      if (!ov.sameRow) errors.push("360px Board View buttons wrapped: " + JSON.stringify(ov.btns));
      report.checks++;
      await ctx.close();
    }
  } finally {
    await browser.close();
    if (server) server.close();
  }

  console.log(JSON.stringify({ ok: errors.length === 0, errors, report }, null, 2));
  if (errors.length > 0) process.exit(1);
})();
