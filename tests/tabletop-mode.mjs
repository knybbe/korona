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
const SHOTS_DIR = process.env.SHOTS_DIR || path.resolve(__dirname, "../qa-screenshots-v0115");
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

async function setupTabletopMatch(page) {
  await page.evaluate(() => {
    try { localStorage.setItem("korona-tips-done", "1"); } catch {}
  });
  const isOpen = await page.evaluate(() => {
    const d = document.querySelector("dialog.ngl-settings-dialog");
    return Boolean(d && d.open);
  });
  if (!isOpen) {
    await page.keyboard.press("Escape");
  }
  await page.waitForSelector("dialog.ngl-settings-dialog", { state: "visible", timeout: 5000 });
  // Ensure Game tab is active
  await page.locator('dialog.ngl-settings-dialog button[role="tab"]', { hasText: "Game" }).click();
  await page.waitForTimeout(120);

  // Select 2P
  await page.locator('[aria-label="Game mode"] button', { hasText: "2P" }).click();
  await page.waitForTimeout(80);
  // Make sure S: Human and N: Human
  const nBtn = page.locator('[aria-label="Players"] button').nth(1);
  const nTxt = await nBtn.textContent();
  if (nTxt && nTxt.includes("AI")) {
    await nBtn.click();
    await page.waitForTimeout(80);
  }
  const sBtn = page.locator('[aria-label="Players"] button').nth(0);
  const sTxt = await sBtn.textContent();
  if (sTxt && sTxt.includes("AI")) {
    await sBtn.click();
    await page.waitForTimeout(80);
  }
  // Enable Tabletop 2P Tilt
  await page.locator('[aria-label="Turn camera"] button', { hasText: "Tabletop" }).click();
  await page.waitForTimeout(80);

  return { nAfter: await nBtn.textContent(), sAfter: await sBtn.textContent() };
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
  const report = { centering: [], settings: {}, tabletop: {} };

  try {
    // 1. Tablet 820x1180 Dark: full Tabletop 2P playtest + Settings layout check
    {
      const ctx = await browser.newContext({ viewport: { width: 820, height: 1180 }, colorScheme: "dark" });
      const page = await ctx.newPage();
      page.on("pageerror", (e) => errors.push("tablet-dark pageerror: " + e.message));
      page.on("console", (m) => { if (m.type() === "error") errors.push("tablet-dark console: " + m.text()); });

      await page.goto(url, { waitUntil: "domcontentloaded" });
      await waitForReady(page);
      await page.evaluate(() => { try { localStorage.setItem("korona-tips-done", "1"); } catch {} });

      const seats = await setupTabletopMatch(page);
      if (!seats.sAfter.includes("Human") || !seats.nAfter.includes("Human")) {
        errors.push("Expected S: Human & N: Human, got " + JSON.stringify(seats));
      }

      // Check Settings constant height & zero vertical scroll on tablet across all 5 tabs
      const tabHeights = [];
      for (const tabName of ["Game", "Controls", "Audio", "Display", "Rules"]) {
        await page.locator('dialog.ngl-settings-dialog button[role="tab"]', { hasText: tabName }).click();
        await page.waitForTimeout(80);
        const m = await page.evaluate(() => {
          const panel = document.querySelector("dialog.ngl-settings-dialog");
          const body = document.querySelector("dialog.ngl-settings-dialog .ngl-settings-body, dialog.ngl-settings-dialog .ngl-panel, dialog.ngl-settings-dialog");
          return {
            panelH: Math.round(panel.getBoundingClientRect().height),
            scrollDiff: Math.round(body.scrollHeight - body.clientHeight),
          };
        });
        tabHeights.push({ tab: tabName, ...m });
        if (m.scrollDiff > 2) errors.push(`Tablet Settings ${tabName} scrolled: ${m.scrollDiff}px`);
      }
      const dH = Math.max(...tabHeights.map((x) => x.panelH)) - Math.min(...tabHeights.map((x) => x.panelH));
      report.settings.tablet = { tabHeights, dH };
      if (dH !== 0) errors.push(`Tablet Settings height jumped: dH=${dH}`);

      await page.locator('dialog.ngl-settings-dialog button[role="tab"]', { hasText: "Game" }).click();
      await page.waitForTimeout(100);
      await page.screenshot({ path: path.join(SHOTS_DIR, "settings-game-tablet-dark.png") });

      // Start New Game in Tabletop 2P
      await page.locator(".k-actions-row .ngl-btn-primary").click();
      await page.waitForTimeout(250);
      await page.evaluate(() => window.__korona_debug.skipTeikkaus());
      await waitForIdle(page);
      await page.waitForTimeout(450);

      const stSouth = await getState(page);
      report.tabletop.southTurn = {
        activeSeat: stSouth.activeSeat,
        tabletopActive: stSouth.tabletopActive,
        cameraTilt: stSouth.cameraTilt,
        boardBounds: stSouth.boardBounds,
        moloScreen: stSouth.moloScreen,
      };
      if (!stSouth.tabletopActive) errors.push("tabletopActive false on South turn");
      if (stSouth.cameraTilt < 0.9) errors.push("cameraTilt expected ~+1 on South turn: " + stSouth.cameraTilt);
      if (stSouth.boardBounds.bottomWidth <= stSouth.boardBounds.topWidth + 10) {
        errors.push("South turn should have bottom wider than top: " + JSON.stringify(stSouth.boardBounds));
      }
      if (Math.abs(stSouth.boardBounds.centerY - stSouth.boardBounds.screenH / 2) > 2.0) {
        errors.push("South turn board not centered: " + JSON.stringify(stSouth.boardBounds));
      }
      await page.screenshot({ path: path.join(SHOTS_DIR, "tabletop-south-tablet-dark.png") });

      // Take a real pointer shot as South (miss into empty side so turn passes to North)
      await page.evaluate(() => window.__korona_debug.moveMolo(-0.9));
      await page.waitForTimeout(120);
      const stBeforeSouthShot = await getState(page);
      const [mx, my] = stBeforeSouthShot.moloScreen;
      await page.mouse.move(mx, my + 42);
      await page.mouse.down();
      await page.mouse.move(mx + 12, my + 150, { steps: 10 });
      await page.waitForTimeout(80);
      await page.mouse.up();

      // Wait for turn to switch to North & tilt to flip
      await page.waitForFunction(() => {
        try {
          const s = JSON.parse(window.__korona_debug.getState() || "{}");
          return s.phase === "aim" && s.activeSeatName === "North" && s.cameraTilt < -0.95;
        } catch { return false; }
      }, { timeout: 15000 });
      await page.waitForTimeout(200);

      const stNorth = await getState(page);
      report.tabletop.northTurn = {
        activeSeat: stNorth.activeSeat,
        tabletopActive: stNorth.tabletopActive,
        cameraTilt: stNorth.cameraTilt,
        boardBounds: stNorth.boardBounds,
        moloScreen: stNorth.moloScreen,
      };
      if (stNorth.boardBounds.topWidth <= stNorth.boardBounds.bottomWidth + 10) {
        errors.push("North turn should have top wider than bottom: " + JSON.stringify(stNorth.boardBounds));
      }
      if (stNorth.moloScreen[1] >= stNorth.boardBounds.screenH * 0.5) {
        errors.push("North molo should be in top half of screen: " + JSON.stringify(stNorth.moloScreen));
      }
      if (Math.abs(stNorth.boardBounds.centerY - stNorth.boardBounds.screenH / 2) > 2.0) {
        errors.push("North turn board not centered: " + JSON.stringify(stNorth.boardBounds));
      }
      await page.screenshot({ path: path.join(SHOTS_DIR, "tabletop-north-tablet-dark.png") });

      // Take a real pointer shot as North from the TOP edge (pull UPWARD away from board!)
      const shotsBeforeNorth = stNorth.shotCount;
      const [nmx, nmy] = stNorth.moloScreen;
      await page.mouse.move(nmx, nmy - 42);
      await page.mouse.down();
      await page.mouse.move(nmx, nmy - 150, { steps: 10 });
      await page.waitForTimeout(100);
      const stNorthAiming = await getState(page);
      if (!stNorthAiming.aiming || stNorthAiming.aimPower < 0.25) {
        errors.push("North upward pull did not build aim power: " + JSON.stringify({ aiming: stNorthAiming.aiming, aimPower: stNorthAiming.aimPower }));
      }
      await page.mouse.up();
      await page.waitForFunction((prev) => {
        try {
          const s = JSON.parse(window.__korona_debug.getState() || "{}");
          return s.shotCount > prev;
        } catch { return false; }
      }, shotsBeforeNorth, { timeout: 10000 });
      report.tabletop.northShotFired = true;

      await ctx.close();
    }

    // 2. Tablet 820x1180 Light: South & North screenshots
    {
      const ctx = await browser.newContext({ viewport: { width: 820, height: 1180 }, colorScheme: "light" });
      const page = await ctx.newPage();
      await page.goto(url, { waitUntil: "domcontentloaded" });
      await waitForReady(page);
      await setupTabletopMatch(page);
      await page.locator(".k-actions-row .ngl-btn-primary").click();
      await page.waitForTimeout(200);
      await page.evaluate(() => window.__korona_debug.skipTeikkaus());
      await waitForIdle(page);
      await page.waitForTimeout(350);
      await page.screenshot({ path: path.join(SHOTS_DIR, "tabletop-south-tablet-light.png") });
      await page.evaluate(() => { window.__korona_debug.moveMolo(-0.9); window.__korona_debug.shoot(0, 0.35); });
      await page.waitForFunction(() => {
        try {
          const s = JSON.parse(window.__korona_debug.getState() || "{}");
          return s.phase === "aim" && s.activeSeatName === "North" && s.cameraTilt < -0.95;
        } catch { return false; }
      }, { timeout: 15000 });
      await page.waitForTimeout(200);
      await page.screenshot({ path: path.join(SHOTS_DIR, "tabletop-north-tablet-light.png") });
      await ctx.close();
    }

    // 3. Phone 412x915 Dark & Desktop 1440x900 Dark: Tabletop screenshots + centering checks
    for (const vp of [
      { label: "phone", width: 412, height: 915 },
      { label: "desktop", width: 1440, height: 900 },
    ]) {
      const ctx = await browser.newContext({ viewport: { width: vp.width, height: vp.height }, colorScheme: "dark" });
      const page = await ctx.newPage();
      await page.goto(url, { waitUntil: "domcontentloaded" });
      await waitForReady(page);
      await setupTabletopMatch(page);
      await page.locator(".k-actions-row .ngl-btn-primary").click();
      await page.waitForTimeout(200);
      await page.evaluate(() => window.__korona_debug.skipTeikkaus());
      await waitForIdle(page);
      await page.waitForTimeout(350);
      const s1 = await getState(page);
      report.centering.push({ vp: vp.label, mode: "2p-tabletop-south", ...s1.boardBounds });
      if (Math.abs(s1.boardBounds.centerY - vp.height / 2) > 2.0) {
        errors.push(`${vp.label} tabletop South not centered: ${JSON.stringify(s1.boardBounds)}`);
      }
      await page.screenshot({ path: path.join(SHOTS_DIR, `tabletop-south-${vp.label}-dark.png`) });

      await page.evaluate(() => { window.__korona_debug.moveMolo(-0.9); window.__korona_debug.shoot(0, 0.35); });
      await page.waitForFunction(() => {
        try {
          const s = JSON.parse(window.__korona_debug.getState() || "{}");
          return s.phase === "aim" && s.activeSeatName === "North" && s.cameraTilt < -0.95;
        } catch { return false; }
      }, { timeout: 15000 });
      await page.waitForTimeout(200);
      const s2 = await getState(page);
      report.centering.push({ vp: vp.label, mode: "2p-tabletop-north", ...s2.boardBounds });
      if (Math.abs(s2.boardBounds.centerY - vp.height / 2) > 2.0) {
        errors.push(`${vp.label} tabletop North not centered: ${JSON.stringify(s2.boardBounds)}`);
      }
      await page.screenshot({ path: path.join(SHOTS_DIR, `tabletop-north-${vp.label}-dark.png`) });
      await ctx.close();
    }

    // 4. Centering across 4P Partners, 4P FFA, and 360x800 Settings overflow check
    {
      const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: "dark" });
      const page = await ctx.newPage();
      await page.goto(url, { waitUntil: "domcontentloaded" });
      await waitForReady(page);
      for (const modeLabel of ["4P Partners", "4P FFA"]) {
        const dlgOpen = await page.evaluate(() => !!document.querySelector("dialog.ngl-settings-dialog")?.open);
        if (!dlgOpen) await page.keyboard.press("Escape");
        await page.waitForSelector("dialog.ngl-settings-dialog", { state: "visible", timeout: 5000 });
        await page.locator('[aria-label="Game mode"] button', { hasText: modeLabel }).click();
        await page.waitForTimeout(80);
        await page.locator(".k-actions-row .ngl-btn-primary", { hasText: /^(Play|New Game)$/ }).click();
        await page.waitForTimeout(200);
        await page.evaluate(() => window.__korona_debug.skipTeikkaus());
        await waitForIdle(page);
        await page.waitForTimeout(200);
        const st = await getState(page);
        report.centering.push({ vp: "desktop", mode: modeLabel, ...st.boardBounds });
        if (Math.abs(st.boardBounds.centerY - 450) > 2.0) {
          errors.push(`Desktop ${modeLabel} not centered: ${JSON.stringify(st.boardBounds)}`);
        }
        if (modeLabel === "4P Partners") {
          await page.screenshot({ path: path.join(SHOTS_DIR, "centered-4p-partners-desktop-dark.png") });
        }
      }
      await ctx.close();
    }

    // 5. 360x800 phone Settings horizontal overflow check
    {
      const ctx = await browser.newContext({ viewport: { width: 360, height: 800 }, colorScheme: "dark" });
      const page = await ctx.newPage();
      await page.goto(url, { waitUntil: "domcontentloaded" });
      await waitForReady(page);
      const isOpen = await page.evaluate(() => {
        const d = document.querySelector("dialog.ngl-settings-dialog");
        return Boolean(d && d.open);
      });
      if (!isOpen) await page.keyboard.press("Escape");
      await page.waitForSelector("dialog.ngl-settings-dialog", { state: "visible", timeout: 5000 });
      await page.locator('dialog.ngl-settings-dialog button[role="tab"]', { hasText: "Game" }).click();
      await page.waitForTimeout(100);
      const ov = await page.evaluate(() => {
        const panel = document.querySelector("dialog.ngl-settings-dialog");
        const body = document.querySelector("dialog.ngl-settings-dialog .ngl-settings-body, dialog.ngl-settings-dialog .ngl-panel, dialog.ngl-settings-dialog");
        return {
          panelOverflowX: Math.round(panel.scrollWidth - panel.clientWidth),
          bodyOverflowX: Math.round(body.scrollWidth - body.clientWidth),
        };
      });
      report.settings.phone360 = ov;
      if (ov.panelOverflowX > 1 || ov.bodyOverflowX > 1) {
        errors.push("360px Settings horizontal overflow: " + JSON.stringify(ov));
      }
      await ctx.close();
    }
  } finally {
    await browser.close();
    if (server) server.close();
  }

  console.log(JSON.stringify({ ok: errors.length === 0, errors, report }, null, 2));
  if (errors.length > 0) process.exit(1);
})();
