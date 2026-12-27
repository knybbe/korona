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
      try { return createRequire(cand)("playwright"); } catch (_) {}
    }
  }
  return createRequire(import.meta.url)("playwright");
}
const { chromium } = loadPlaywright();

const SITE_DIR = process.env.SITE_DIR || path.resolve(__dirname, "../site");
const OUT = process.env.OUT_DIR || "/workspace/korona/qa-screenshots-v0118";
fs.mkdirSync(OUT, { recursive: true });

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
        res.writeHead(200, { "Content-Type": MIME[path.extname(fp)] || "application/octet-stream" });
        fs.createReadStream(fp).pipe(res);
      } else {
        res.writeHead(404);
        res.end("Not found");
      }
    });
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      resolve({ server, url: `http://127.0.0.1:${port}/` });
    });
  });
}

async function waitReady(page) {
  await page.waitForFunction(() => {
    const l = document.getElementById("load");
    return l && l.classList.contains("done");
  }, { timeout: 25000 });
  await page.waitForTimeout(350);
}

async function getState(page) {
  const s = await page.evaluate(() => window.__korona_debug && window.__korona_debug.getState());
  try { return JSON.parse(s || "{}"); } catch { return {}; }
}

async function startMatch(page) {
  const dlg = page.locator("dialog.ngl-settings-dialog");
  await dlg.waitFor({ state: "visible", timeout: 5000 });
  await dlg.locator(".k-actions-row .ngl-btn-primary").click();
  await page.waitForTimeout(250);
  await page.evaluate(() => window.__korona_debug?.skipTeikkaus());
  await page.waitForTimeout(350);
}

async function beginHumanAim(page) {
  const st = await getState(page);
  const [mx, my] = st.moloScreen || [720, 680];
  // Grab below the molo (behind the shooter's side) and pull straight down for ~65% power.
  const gx = mx;
  const gy = Math.min(st.boardBounds ? st.boardBounds.screenH - 60 : my + 70, my + 48);
  await page.mouse.move(gx, gy);
  await page.mouse.down();
  await page.mouse.move(gx + 14, gy + 190, { steps: 10 });
  await page.waitForTimeout(220);
  return await getState(page);
}

async function endHumanAim(page) {
  await page.keyboard.press("Escape");
  await page.mouse.up();
  await page.waitForTimeout(120);
}

async function checkPockets(page, label, errors, report, cropName) {
  const st = await getState(page);
  const pockets = st.pocketScreen || [];
  if (pockets.length !== 4) { errors.push(`${label}: pocketScreen missing`); return; }
  const png = await page.screenshot();
  const samples = await page.evaluate(async ({ b64, pockets }) => {
    const img = new Image();
    img.src = "data:image/png;base64," + b64;
    await img.decode();
    const c = document.createElement("canvas");
    c.width = img.width; c.height = img.height;
    const g = c.getContext("2d");
    g.drawImage(img, 0, 0);
    const px = (x, y) => Array.from(g.getImageData(Math.round(x), Math.round(y), 1, 1).data.slice(0, 3));
    return pockets.map(([cx, cy, ox, oy]) => ({
      hole: px(cx, cy),
      rail: px(cx + (ox - cx) * 0.92, cy + (oy - cy) * 0.92),
    }));
  }, { b64: png.toString("base64"), pockets });
  const lum = ([r, g, b]) => 0.299 * r + 0.587 * g + 0.114 * b;
  samples.forEach((sm, i) => {
    const [r, g, b] = sm.hole;
    if (!(r >= g && g >= b && r - b > 30 && lum(sm.hole) > 50)) errors.push(`${label}: pocket ${i} not warm birch ${JSON.stringify(sm.hole)}`);
    const [rr, , rb] = sm.rail;
    if (!(rr - rb > 50 && lum(sm.rail) > 70)) errors.push(`${label}: rail at corner ${i} not birch ${JSON.stringify(sm.rail)}`);
  });
  if (!(st.pocketRailClearMm >= 3.0)) errors.push(`${label}: rail hides pocket rim (birch strip ${st.pocketRailClearMm} mm)`);
  report.pockets = report.pockets || {};
  report.pockets[label] = { clearMm: st.pocketRailClearMm, samples };
  report.checks++;
  if (cropName) {
    const [cx, cy, ox, oy] = pockets[0];
    const half = Math.max(60, Math.hypot(ox - cx, oy - cy) * 2.2);
    const x = Math.max(0, Math.min(cx, ox) - half * 0.5), y = Math.max(0, Math.min(cy, oy) - half * 0.5);
    await page.screenshot({ path: path.join(OUT, cropName), clip: { x, y, width: half * 1.6, height: half * 1.6 } });
    report.shots.push(cropName);
  }
}

const LEVELS = [
  { id: 1, label: "Rookie" },
  { id: 2, label: "Casual" },
  { id: 3, label: "Club" },
  { id: 4, label: "Pro" },
  { id: 5, label: "Expert" },
];

const MATRIX = [
  { name: "phone-360", w: 360, h: 780, isMobile: true, hasTouch: true },
  { name: "phone-390", w: 390, h: 844, isMobile: true, hasTouch: true },
  { name: "phone-412", w: 412, h: 915, isMobile: true, hasTouch: true },
  { name: "phone-land-844x390", w: 844, h: 390, isMobile: true, hasTouch: true },
  { name: "tablet-820", w: 820, h: 1180, isMobile: false, hasTouch: true },
  { name: "desktop-1440", w: 1440, h: 900, isMobile: false, hasTouch: false },
];

(async () => {
  const { server, url } = await startServer();
  const browser = await chromium.launch({
    headless: true,
    args: ["--use-gl=angle", "--use-angle=swiftshader", "--enable-webgl", "--ignore-gpu-blocklist"],
  });
  const errors = [];
  const report = { checks: 0, settingsHeights: {}, playerLevels: {}, shots: [] };

  try {
    // 1. Version badge, 5 player levels UI/row-fit/persistence/invalid fallback, zero '%' check
    {
      const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: "dark", reducedMotion: "reduce" });
      const page = await ctx.newPage();
      page.on("console", (m) => { if (m.type() === "error") errors.push("desktop console: " + m.text()); });
      page.on("pageerror", (e) => errors.push("desktop pageerror: " + e.message));

      await page.goto(url + "?debug=1", { waitUntil: "domcontentloaded" });
      const badge = await page.locator(".badge").textContent().catch(() => "");
      if (!badge.includes("v0.2.0")) errors.push("bad badge: " + badge);
      if (/Preview|__VERSION__/.test(badge)) errors.push("badge must not contain Preview/__VERSION__: " + badge);
      report.checks++;
      await waitReady(page);
      await page.evaluate(() => localStorage.setItem("korona-tips-done", "1"));

      const dlg = page.locator("dialog.ngl-settings-dialog");
      await dlg.waitFor({ state: "visible", timeout: 5000 });

      // Constant height across all 5 tabs (expect 694px on desktop)
      const tabHeights = [];
      for (const tabName of ["Game", "Controls", "Audio", "Display", "Rules"]) {
        await dlg.locator('button[role="tab"]', { hasText: tabName }).click();
        await page.waitForTimeout(80);
        const m = await page.evaluate(() => {
          const panel = document.querySelector("dialog.ngl-settings-dialog");
          const body = document.querySelector("dialog.ngl-settings-dialog .ngl-settings-body");
          return {
            panelH: Math.round(panel.getBoundingClientRect().height),
            bodyScroll: Math.round(body.scrollHeight - body.clientHeight),
            pctInText: (panel.innerText || "").includes("%"),
          };
        });
        tabHeights.push({ tab: tabName, ...m });
        if (m.bodyScroll > 2) errors.push(`Desktop ${tabName} body scroll: ${JSON.stringify(m)}`);
        if (m.pctInText) errors.push(`Desktop ${tabName} contains '%' text`);
      }
      const dH = Math.max(...tabHeights.map((x) => x.panelH)) - Math.min(...tabHeights.map((x) => x.panelH));
      report.settingsHeights.desktop = { tabHeights, dH };
      if (dH !== 0) errors.push(`Desktop dialog height jumped: dH=${dH} ${JSON.stringify(tabHeights)}`);
      if (tabHeights[0].panelH !== 694) errors.push(`Desktop dialog height ${tabHeights[0].panelH} != 694`);
      report.checks++;

      // Back to Game tab: check all 5 player levels
      await dlg.locator('button[role="tab"]', { hasText: "Game" }).click();
      await page.waitForTimeout(100);
      await page.screenshot({ path: path.join(OUT, "settings-game-desktop.png") });
      report.shots.push("settings-game-desktop.png");

      const lvlRow = dlg.locator('[aria-label="Player level"]');
      const singleRow = await lvlRow.evaluate((el) => {
        const bs = Array.from(el.querySelectorAll("button"));
        const tops = bs.map((b) => Math.round(b.getBoundingClientRect().top));
        const clipped = bs.filter((b) => b.scrollWidth > b.clientWidth + 1).map((b) => b.textContent);
        return { count: bs.length, sameTop: new Set(tops).size === 1, tops, clipped };
      });
      if (singleRow.count !== 5 || !singleRow.sameTop || singleRow.clipped.length > 0) {
        errors.push(`Desktop player level row issue: ${JSON.stringify(singleRow)}`);
      }
      for (const lvl of LEVELS) {
        await lvlRow.locator("button", { hasText: new RegExp(`^${lvl.label}$`) }).click();
        await page.waitForFunction((id) => {
          try { return JSON.parse(window.__korona_debug.getState()).playerLevel === id; } catch { return false; }
        }, lvl.id, { timeout: 3000 }).catch(() => {});
        await page.waitForTimeout(80);
        const st = await getState(page);
        const desc = await dlg.locator(".k-level-desc").textContent();
        if (st.playerLevel !== lvl.id || st.draft?.playerLevel !== lvl.id) {
          errors.push(`Select ${lvl.label} failed: playerLevel=${st.playerLevel}, draft=${st.draft?.playerLevel}`);
        }
        if (!desc || desc.includes("%")) {
          errors.push(`Bad description for ${lvl.label}: ${JSON.stringify(desc)}`);
        }
        report.playerLevels[lvl.label] = { id: st.playerLevel, desc };
      }
      report.checks++;

      // Check persistence of level 4 (Pro) across reload
      await lvlRow.locator("button", { hasText: /^Pro$/ }).click();
      await page.waitForFunction(() => (localStorage.getItem("korona-prefs-v1") || "").includes("playerLevel=4"), null, { timeout: 3000 }).catch(() => {});
      const savedPro = await page.evaluate(() => localStorage.getItem("korona-prefs-v1") || "");
      if (!savedPro.includes("playerLevel=4")) errors.push("prefs missing playerLevel=4: " + savedPro);
      await page.reload({ waitUntil: "domcontentloaded" });
      await waitReady(page);
      const stPro = await getState(page);
      if (stPro.playerLevel !== 4) errors.push("Pro did not persist across reload: " + stPro.playerLevel);
      report.checks++;

      // Check invalid values fall back to Rookie (1)
      for (const bad of ["playerLevel=0\n", "playerLevel=6\n", "playerLevel=bogus\n", "mode=2p\n"]) {
        await page.evaluate((raw) => {
          localStorage.setItem("korona-prefs-v1", raw);
        }, bad);
        await page.reload({ waitUntil: "domcontentloaded" });
        await waitReady(page);
        const stBad = await getState(page);
        if (stBad.playerLevel !== 1) errors.push(`Fallback failed for ${JSON.stringify(bad)}: got ${stBad.playerLevel}`);
      }
      report.checks++;

      // Capture tilted-desktop-dark.png & close-up corner pocket crop
      await page.evaluate(() => { localStorage.setItem("korona-prefs-v1", "mode=2p\nseats=1000\nplayerLevel=1\northo=0\n"); localStorage.setItem("korona-tips-done", "1"); });
      await page.reload({ waitUntil: "domcontentloaded" });
      await waitReady(page);
      await startMatch(page);
      await page.screenshot({ path: path.join(OUT, "tilted-desktop-dark.png") });
      report.shots.push("tilted-desktop-dark.png");
      await checkPockets(page, "tilted-dark", errors, report, "pocket-crop-tilted-dark.png");

      // Active aiming shots: Rookie, Club, Expert
      for (const lvl of [
        { id: 1, name: "rookie", frac: 1.0 },
        { id: 2, name: "casual", frac: 0.6 },
        { id: 3, name: "club", frac: 0.35 },
        { id: 4, name: "pro", frac: 0.15 },
        { id: 5, name: "expert", frac: 0.0 },
      ]) {
        await page.evaluate((n) => {
          localStorage.setItem("korona-prefs-v1", `mode=2p\nseats=1000\nplayerLevel=${n}\northo=0\n`);
          localStorage.setItem("korona-tips-done", "1");
        }, lvl.id);
        await page.reload({ waitUntil: "domcontentloaded" });
        await waitReady(page);
        await startMatch(page);
        const stAim = await beginHumanAim(page);
        if (!stAim.aiming || stAim.playerLevel !== lvl.id) {
          errors.push(`Aim failed for ${lvl.name}: aiming=${stAim.aiming}, playerLevel=${stAim.playerLevel}`);
        }
        const frac = stAim.aimMaxTrace > 0 ? stAim.aimGuideEnd / stAim.aimMaxTrace : -1;
        if (Math.abs(frac - lvl.frac) > 0.01 || stAim.aimTargetRing !== (lvl.id === 1)) {
          errors.push(`Guide mismatch for ${lvl.name}: frac=${frac.toFixed(3)} ring=${stAim.aimTargetRing}`);
        }
        report.playerLevels["aim-" + lvl.name] = { frac: +frac.toFixed(3), ring: stAim.aimTargetRing, power: stAim.aimPower };
        report.checks++;
        const uiPct = await page.evaluate(() => (document.getElementById("help-text")?.textContent || "").includes("%") || (document.getElementById("live")?.textContent || "").includes("%"));
        if (uiPct) errors.push(`'%' found in DOM text while aiming ${lvl.name}`);
        await page.screenshot({ path: path.join(OUT, `aim-${lvl.name}.png`) });
        report.shots.push(`aim-${lvl.name}.png`);
        await endHumanAim(page);
      }

      // Top-down ortho-desktop-dark.png + pocket crop
      await page.evaluate(() => { localStorage.setItem("korona-prefs-v1", "mode=2p\nseats=1000\nplayerLevel=1\northo=1\n"); localStorage.setItem("korona-tips-done", "1"); });
      await page.reload({ waitUntil: "domcontentloaded" });
      await waitReady(page);
      await startMatch(page);
      await page.screenshot({ path: path.join(OUT, "ortho-desktop-dark.png") });
      report.shots.push("ortho-desktop-dark.png");
      await checkPockets(page, "ortho-dark", errors, report, "pocket-crop-ortho-dark.png");
      await ctx.close();
    }

    // 2. Desktop Light: ortho-desktop-light.png & tilted-desktop-light.png
    {
      const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: "light", reducedMotion: "reduce" });
      const page = await ctx.newPage();
      await page.goto(url + "?debug=1", { waitUntil: "domcontentloaded" });
      await waitReady(page);
      await page.evaluate(() => { localStorage.setItem("korona-prefs-v1", "mode=2p\nseats=1000\nplayerLevel=1\northo=0\n"); localStorage.setItem("korona-tips-done", "1"); });
      await page.reload({ waitUntil: "domcontentloaded" });
      await waitReady(page);
      await startMatch(page);
      await page.screenshot({ path: path.join(OUT, "tilted-desktop-light.png") });
      report.shots.push("tilted-desktop-light.png");
      await checkPockets(page, "tilted-light", errors, report, "pocket-crop-tilted-light.png");

      await page.evaluate(() => { localStorage.setItem("korona-prefs-v1", "mode=2p\nseats=1000\nplayerLevel=1\northo=1\n"); });
      await page.reload({ waitUntil: "domcontentloaded" });
      await waitReady(page);
      await startMatch(page);
      await page.screenshot({ path: path.join(OUT, "ortho-desktop-light.png") });
      report.shots.push("ortho-desktop-light.png");
      await checkPockets(page, "ortho-light", errors, report, "pocket-crop-ortho-light.png");
      await ctx.close();
    }

    // 3. Settings Game tab on Phone 412 + 360 single-row overflow check + Tablet 820 height check
    for (const vp of [
      { name: "phone-412", w: 412, h: 915, scheme: "dark", small: true, save: "settings-game-phone-412.png" },
      { name: "phone-360", w: 360, h: 780, scheme: "light", small: true, save: null },
      { name: "tablet-820", w: 820, h: 1180, scheme: "dark", small: false, save: null },
    ]) {
      const ctx = await browser.newContext({ viewport: { width: vp.w, height: vp.h }, isMobile: vp.small, hasTouch: true, colorScheme: vp.scheme, reducedMotion: "reduce" });
      const page = await ctx.newPage();
      await page.goto(url + "?debug=1", { waitUntil: "domcontentloaded" });
      await waitReady(page);
      const dlg = page.locator("dialog.ngl-settings-dialog");
      await dlg.waitFor({ state: "visible", timeout: 5000 });
      const rowCheck = await dlg.locator('[aria-label="Player level"]').evaluate((el) => {
        const bs = Array.from(el.querySelectorAll("button"));
        const tops = bs.map((b) => Math.round(b.getBoundingClientRect().top));
        const clipped = bs.filter((b) => b.scrollWidth > b.clientWidth + 1).map((b) => b.textContent);
        const body = document.querySelector("dialog.ngl-settings-dialog .ngl-settings-body");
        return { sameTop: new Set(tops).size === 1, clipped, bodyOverflowX: Math.round(body.scrollWidth - body.clientWidth) };
      });
      if (!rowCheck.sameTop || rowCheck.clipped.length > 0 || rowCheck.bodyOverflowX > 1) {
        errors.push(`${vp.name} Player level fit issue: ${JSON.stringify(rowCheck)}`);
      }
      const segMin = async () => dlg.evaluate((el) => Math.min(...Array.from(el.querySelectorAll(".ngl-segment-btn")).filter((b) => b.offsetParent).map((b) => b.getBoundingClientRect().height)));
      const gameSeg = await segMin();
      if (gameSeg < 44) errors.push(`${vp.name} Game segment touch target ${gameSeg}px < 44px`);
      report.checks++;
      if (!vp.small) {
        const hs = [];
        for (const tabName of ["Game", "Controls", "Audio", "Display", "Rules"]) {
          await dlg.locator('button[role="tab"]', { hasText: tabName }).click();
          await page.waitForTimeout(70);
          hs.push(await dlg.evaluate((el) => Math.round(el.getBoundingClientRect().height)));
          if (tabName === "Display") {
            const dispSeg = await segMin();
            if (dispSeg < 44) errors.push(`${vp.name} Display segment touch target ${dispSeg}px < 44px`);
          }
        }
        report.settingsHeights[vp.name] = hs;
        if (Math.max(...hs) - Math.min(...hs) !== 0) errors.push(`${vp.name} height jumped: ${JSON.stringify(hs)}`);
        if (vp.name === "tablet-820" && hs[0] !== 702) errors.push(`tablet-820 dialog height ${hs[0]} != 702`);
        await dlg.locator('button[role="tab"]', { hasText: "Game" }).click();
        await page.waitForTimeout(70);
      }
      if (vp.save) {
        await page.screenshot({ path: path.join(OUT, vp.save) });
        report.shots.push(vp.save);
      }
      await ctx.close();
    }

    // 4. Named primary shots + full viewport x theme matrix
    for (const vp of MATRIX) {
      for (const theme of ["light", "dark"]) {
        const ctx = await browser.newContext({
          viewport: { width: vp.w, height: vp.h },
          isMobile: vp.isMobile,
          hasTouch: vp.hasTouch,
          colorScheme: theme,
          reducedMotion: "reduce",
        });
        await ctx.addInitScript(() => { try { localStorage.setItem("korona-tips-done", "1"); } catch {} });
        const page = await ctx.newPage();
        page.on("pageerror", (e) => errors.push(`${vp.name}-${theme} pageerror: ${e.message}`));
        await page.goto(url + "?debug=1", { waitUntil: "domcontentloaded" });
        await waitReady(page);
        await page.evaluate(() => localStorage.setItem("korona-tips-done", "1"));
        await startMatch(page);
        await checkPockets(page, `matrix-${vp.name}-${theme}`, errors, report, null);
        const outName = `matrix-${vp.name}-${theme}.png`;
        await page.screenshot({ path: path.join(OUT, outName) });
        report.shots.push(outName);
        if (vp.name === "phone-412" && theme === "dark") {
          await page.screenshot({ path: path.join(OUT, "phone-412-dark.png") });
          report.shots.push("phone-412-dark.png");
        }
        if (vp.name === "phone-360" && theme === "light") {
          await page.screenshot({ path: path.join(OUT, "phone-360-light.png") });
          report.shots.push("phone-360-light.png");
        }
        if (vp.name === "tablet-820" && theme === "dark") {
          await page.screenshot({ path: path.join(OUT, "tablet-820-dark.png") });
          report.shots.push("tablet-820-dark.png");
        }
        await ctx.close();
      }
    }
  } finally {
    await browser.close();
    server.close();
  }

  console.log(JSON.stringify({ ok: errors.length === 0, errors, report }, null, 2));
  if (errors.length > 0) process.exit(1);
})();
