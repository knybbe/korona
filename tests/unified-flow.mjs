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
const SHOTS_DIR = process.env.SHOTS_DIR || path.resolve(__dirname, "../qa-screenshots-v0117");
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

async function waitReady(page) {
  await page.waitForFunction(() => {
    const l = document.getElementById("load");
    return l && l.classList.contains("done") && Boolean(window.__korona_debug);
  }, { timeout: 25000 });
  await page.waitForTimeout(300);
}

async function getState(page) {
  return page.evaluate(() => {
    try { return JSON.parse(window.__korona_debug.getState() || "{}"); } catch { return {}; }
  });
}

const VIEWPORTS = [
  { name: "phone360", width: 360, height: 800, isMobile: true, hasTouch: true, small: true },
  { name: "phone412", width: 412, height: 915, isMobile: true, hasTouch: true, small: true },
  { name: "phone_land", width: 844, height: 390, isMobile: true, hasTouch: true, small: true },
  { name: "tablet", width: 820, height: 1180, isMobile: false, hasTouch: true, small: false },
  { name: "desktop", width: 1440, height: 900, isMobile: false, hasTouch: false, small: false },
];

const THEMES = ["light", "dark"];

async function checkDialogLayout(page, vp, label, errors) {
  const dlg = page.locator("dialog.ngl-settings-dialog");
  const open = await dlg.evaluate((el) => Boolean(el && el.open)).catch(() => false);
  if (!open) {
    errors.push(`${label}: dialog not open`);
    return;
  }

  // Verify Turn Camera (No Flip / Rotate / Tabletop) is visibly rendered on Game tab
  await dlg.locator('button[role="tab"]', { hasText: "Game" }).click();
  await page.waitForTimeout(80);
  const camCheck = await page.evaluate(() => {
    const grp = document.querySelector('[aria-label="Turn camera"]');
    if (!grp) return { ok: false, reason: "missing group" };
    const btns = Array.from(grp.querySelectorAll("button")).map((b) => {
      const r = b.getBoundingClientRect();
      return {
        text: (b.textContent || "").trim(),
        w: Math.round(r.width),
        h: Math.round(r.height),
        top: Math.round(r.top),
        clipped: b.scrollWidth > b.clientWidth + 1,
        visible: r.width > 0 && r.height > 0,
      };
    });
    const sameRow = btns.length === 3 && Math.abs(btns[0].top - btns[1].top) <= 2 && Math.abs(btns[1].top - btns[2].top) <= 2;
    const hasNoFlip = btns.some((b) => b.text === "No Flip" && b.visible);
    const hasRotate = btns.some((b) => b.text === "Rotate" && b.visible);
    const hasTabletop = btns.some((b) => b.text === "Tabletop" && b.visible);
    const anyClip = btns.some((b) => b.clipped);
    return { ok: sameRow && hasNoFlip && hasRotate && hasTabletop && !anyClip, sameRow, anyClip, btns };
  });
  if (!camCheck.ok) {
    errors.push(`${label}: Turn Camera check failed: ${JSON.stringify(camCheck)}`);
  }

  // Verify tab bar fits without horizontal overflow (all 6 tabs visible; v0.2.0 adds Online)
  const tabCheck = await page.evaluate(() => {
    const tl = document.querySelector("dialog.ngl-settings-dialog .ngl-tablist");
    const tabs = Array.from(tl.querySelectorAll('button[role="tab"]')).map((b) => ({
      text: (b.textContent || "").trim(),
      clipped: b.scrollWidth > b.clientWidth + 1,
    }));
    return {
      overflowX: Math.round(tl.scrollWidth - tl.clientWidth),
      count: tabs.length,
      tabs,
    };
  });
  if (tabCheck.count !== 6) errors.push(`${label}: expected 6 tabs, got ${tabCheck.count}`);
  if (tabCheck.overflowX > 2 || tabCheck.tabs.some((t) => t.clipped)) {
    errors.push(`${label}: tablist overflow/clip: ${JSON.stringify(tabCheck)}`);
  }

  // Verify viewport-specific sheet rules
  const box = await dlg.evaluate((el) => {
    const r = el.getBoundingClientRect();
    return { w: Math.round(r.width), h: Math.round(r.height) };
  });
  if (vp.small) {
    if (Math.abs(box.w - vp.width) > 2 || Math.abs(box.h - vp.height) > 2) {
      errors.push(`${label}: expected full-screen sheet ${vp.width}x${vp.height}, got ${box.w}x${box.h}`);
    }
  } else {
    const tabHeights = [];
    for (const tabName of ["Game", "Controls", "Audio", "Display", "Rules"]) {
      await dlg.locator('button[role="tab"]', { hasText: tabName }).click();
      await page.waitForTimeout(70);
      const m = await page.evaluate(() => {
        const panel = document.querySelector("dialog.ngl-settings-dialog");
        const body = document.querySelector("dialog.ngl-settings-dialog .ngl-settings-body");
        return {
          panelH: Math.round(panel.getBoundingClientRect().height),
          bodyScrollDiff: Math.round(body.scrollHeight - body.clientHeight),
          panelOverflowX: Math.round(panel.scrollWidth - panel.clientWidth),
        };
      });
      tabHeights.push({ tab: tabName, ...m });
      if (m.bodyScrollDiff > 2 || m.panelOverflowX > 1) {
        errors.push(`${label}: ${tabName} overflow/scroll: ${JSON.stringify(m)}`);
      }
    }
    const dH = Math.max(...tabHeights.map((x) => x.panelH)) - Math.min(...tabHeights.map((x) => x.panelH));
    if (dH !== 0) errors.push(`${label}: tab height jumped dH=${dH} (${JSON.stringify(tabHeights)})`);
    await dlg.locator('button[role="tab"]', { hasText: "Game" }).click();
    await page.waitForTimeout(60);
  }

  // Horizontal overflow check on Game tab
  const ov = await page.evaluate(() => {
    const panel = document.querySelector("dialog.ngl-settings-dialog");
    const body = document.querySelector("dialog.ngl-settings-dialog .ngl-settings-body");
    return {
      panelX: Math.round(panel.scrollWidth - panel.clientWidth),
      bodyX: Math.round(body.scrollWidth - body.clientWidth),
    };
  });
  if (ov.panelX > 1 || ov.bodyX > 1) {
    errors.push(`${label}: horizontal overflow ${JSON.stringify(ov)}`);
  }
}

(async () => {
  fs.mkdirSync(SHOTS_DIR, { recursive: true });
  let srv = null;
  let baseUrl = LIVE_URL;
  if (!baseUrl) {
    srv = await startServer();
    baseUrl = `http://127.0.0.1:${srv.port}/index.html`;
  }
  const sep = baseUrl.includes("?") ? "&" : "?";
  const url = `${baseUrl}${sep}debug=1`;

  const browser = await chromium.launch({
    headless: true,
    args: ["--use-gl=angle", "--use-angle=swiftshader", "--enable-webgl", "--ignore-gpu-blocklist"],
  });

  const errors = [];
  const report = { matrix: [], persistence: {}, noFlipCheck: {}, hudCheck: {} };

  try {
    // 1. Full viewport × theme screenshot & layout matrix
    for (const vp of VIEWPORTS) {
      for (const theme of THEMES) {
        const label = `${vp.name}-${theme}`;
        const ctx = await browser.newContext({
          viewport: { width: vp.width, height: vp.height },
          isMobile: vp.isMobile,
          hasTouch: vp.hasTouch,
          colorScheme: theme,
          reducedMotion: "reduce",
        });
        const page = await ctx.newPage();
        page.on("pageerror", (e) => errors.push(`${label} pageerror: ${e.message}`));
        page.on("console", (m) => { if (m.type() === "error") errors.push(`${label} console: ${m.text()}`); });

        await page.goto(url, { waitUntil: "domcontentloaded" });
        await waitReady(page);
        const badge = (await page.locator(".badge").textContent().catch(() => "")) || "";
        if (!badge.includes("v0.2.0")) errors.push(`${label}: bad badge ${badge}`);
        if (/Preview|__VERSION__/.test(badge)) errors.push(`${label}: badge must not contain Preview/__VERSION__: ${badge}`);

        // Initial Start / Settings screen check (Game tab open automatically, No Flip visible in default 2P vs AI!)
        await checkDialogLayout(page, vp, label, errors);
        const stInit = await getState(page);
        if (stInit.matchStarted !== false) errors.push(`${label}: expected matchStarted=false on load`);
        const playText = (await page.locator(".k-actions-row .ngl-btn-primary").textContent().catch(() => "")) || "";
        if (playText.trim() !== "Play") errors.push(`${label}: expected primary CTA 'Play', got '${playText}'`);

        await page.screenshot({ path: path.join(SHOTS_DIR, `${label}-start-game.png`) });

        // Switch to 4P Partners to verify "Human" labels fit cleanly on 360px (never "You", zero wrap/clip)
        const dlg = page.locator("dialog.ngl-settings-dialog");
        await dlg.locator('[aria-label="Game mode"] button', { hasText: "4P Partners" }).click();
        // Wait for WASM to process the mode change (one frame can lag under SwiftShader)
        await page.waitForFunction(
          () => Array.from(document.querySelectorAll('[aria-label="Players"] button')).filter((b) => !b.hidden).length === 4,
          null, { timeout: 2000 }
        ).catch(() => {});
        await page.waitForTimeout(80);
        const seats4p = await page.evaluate(() => {
          const btns = Array.from(document.querySelectorAll('[aria-label="Players"] button')).filter((b) => !b.hidden);
          return btns.map((b) => {
            const r = b.getBoundingClientRect();
            return {
              text: (b.textContent || "").trim(),
              top: Math.round(r.top),
              h: Math.round(r.height),
              clipped: b.scrollWidth > b.clientWidth + 1,
            };
          });
        });
        if (seats4p.length !== 4) errors.push(`${label}: expected 4 seat buttons in 4P, got ${seats4p.length}`);
        if (seats4p.some((b) => /You/i.test(b.text))) errors.push(`${label}: seat label uses 'You': ${JSON.stringify(seats4p)}`);
        if (!seats4p.some((b) => /Human/.test(b.text))) errors.push(`${label}: seat label missing 'Human': ${JSON.stringify(seats4p)}`);
        if (seats4p.some((b) => b.clipped)) errors.push(`${label}: 4P seat label clipped: ${JSON.stringify(seats4p)}`);
        const firstTop = seats4p[0]?.top ?? 0;
        if (seats4p.some((b) => Math.abs(b.top - firstTop) > 2)) {
          errors.push(`${label}: 4P seats wrapped: ${JSON.stringify(seats4p)}`);
        }
        await page.screenshot({ path: path.join(SHOTS_DIR, `${label}-settings-game-4p.png`) });

        // Display tab: check Board View, Turn Camera summary, and Show tips switch
        await dlg.locator('button[role="tab"]', { hasText: "Display" }).click();
        await page.waitForTimeout(80);
        const dispOk = await page.evaluate(() => {
          const viewBtns = Array.from(document.querySelectorAll('[aria-label="Board view"] button')).map((b) => (b.textContent || "").trim());
          const summary = document.querySelector(".k-summary-value")?.textContent?.trim() || "";
          const tips = Boolean(document.getElementById("korona-show-tips-switch"));
          return { viewBtns, summary, tips };
        });
        if (!dispOk.viewBtns.includes("Tilted") || !dispOk.viewBtns.includes("Top-Down") || !dispOk.tips || !dispOk.summary) {
          errors.push(`${label}: Display tab missing controls: ${JSON.stringify(dispOk)}`);
        }
        await page.screenshot({ path: path.join(SHOTS_DIR, `${label}-settings-display.png`) });

        // Rules tab screenshot on phone360-light, tablet-dark, desktop-light
        if ((vp.name === "phone360" && theme === "light") || (vp.name === "tablet" && theme === "dark") || (vp.name === "desktop" && theme === "light")) {
          await dlg.locator('button[role="tab"]', { hasText: "Rules" }).click();
          await page.waitForTimeout(80);
          await page.screenshot({ path: path.join(SHOTS_DIR, `${label}-settings-rules.png`) });
        }

        // Start game back on 2P and capture in-game HUD showing Settings gear button
        await dlg.locator('button[role="tab"]', { hasText: "Game" }).click();
        await page.waitForTimeout(60);
        await dlg.locator('[aria-label="Game mode"] button', { hasText: "2P" }).click();
        await page.waitForTimeout(60);
        await dlg.locator(".k-actions-row .ngl-btn-primary").click();
        await page.waitForTimeout(250);
        await page.evaluate(() => window.__korona_debug.skipTeikkaus());
        await page.waitForTimeout(300);

        const stGame = await getState(page);
        if (stGame.matchStarted !== true || stGame.phase !== "aim") {
          errors.push(`${label}: game did not enter aim phase after Play: ${JSON.stringify({ matchStarted: stGame.matchStarted, phase: stGame.phase })}`);
        }
        const hudInfo = await page.evaluate(() => {
          const btns = Array.from(document.querySelectorAll("#a11y-controls button"));
          return btns.map((b) => ({ id: b.dataset.id || "", label: b.textContent || "" }));
        });
        const hasGear = hudInfo.some((b) => b.id === "hud-settings" && /Settings/i.test(b.label));
        const hasReload = hudInfo.some((b) => b.id === "hud-new");
        if (!hasGear || hasReload) errors.push(`${label}: HUD button check failed: ${JSON.stringify(hudInfo)}`);
        await page.screenshot({ path: path.join(SHOTS_DIR, `${label}-hud-playing.png`) });

        report.matrix.push({ label, seats4p: seats4p.map((b) => b.text), tabCount: 5, ok: true });
        await ctx.close();
      }
    }

    // 2. Real pointer click on top-right Gear icon opens Settings on Game tab; `?` icon opens Rules tab
    {
      const ctx = await browser.newContext({ viewport: { width: 412, height: 915 }, isMobile: true, hasTouch: true, colorScheme: "light", reducedMotion: "reduce" });
      const page = await ctx.newPage();
      await page.goto(url, { waitUntil: "domcontentloaded" });
      await waitReady(page);
      await page.locator(".k-actions-row .ngl-btn-primary").click();
      await page.waitForTimeout(200);
      await page.evaluate(() => window.__korona_debug.skipTeikkaus());
      await page.waitForTimeout(250);

      // Top-right 44x44 gear button center: (412 - 6 - 22, 6 + 22) = (384, 28)
      await page.mouse.click(384, 28);
      await page.waitForSelector("dialog.ngl-settings-dialog", { state: "visible", timeout: 4000 });
      const activeAfterGear = await page.locator('dialog.ngl-settings-dialog button[role="tab"][aria-selected="true"]').textContent();
      if (activeAfterGear?.trim() !== "Game") errors.push(`Gear click opened tab '${activeAfterGear}', expected 'Game'`);
      const midCta = (await page.locator(".k-actions-row .ngl-btn-primary").textContent())?.trim();
      if (midCta !== "New Game") errors.push(`Mid-game CTA expected 'New Game', got '${midCta}'`);
      await page.keyboard.press("Escape");
      await page.waitForTimeout(150);

      // `?` button center: (412 - 6 - 44*3 - 4*2 + 22, 28) = (288, 28)
      await page.mouse.click(288, 28);
      await page.waitForSelector("dialog.ngl-settings-dialog", { state: "visible", timeout: 4000 });
      const activeAfterRules = await page.locator('dialog.ngl-settings-dialog button[role="tab"][aria-selected="true"]').textContent();
      if (activeAfterRules?.trim() !== "Rules") errors.push(`Rules icon click opened tab '${activeAfterRules}', expected 'Rules'`);
      await page.keyboard.press("Escape");
      report.hudCheck = { activeAfterGear: activeAfterGear?.trim(), midCta, activeAfterRules: activeAfterRules?.trim() };
      await ctx.close();
    }

    // 3. No Flip (fixed) stays fixed across turns in 2P (S: Human, N: Human)
    {
      const ctx = await browser.newContext({ viewport: { width: 412, height: 915 }, isMobile: true, hasTouch: true, colorScheme: "dark", reducedMotion: "reduce" });
      const page = await ctx.newPage();
      await page.goto(url, { waitUntil: "domcontentloaded" });
      await waitReady(page);
      const dlg = page.locator("dialog.ngl-settings-dialog");
      // Make N: Human
      await dlg.locator('[aria-label="Players"] button').nth(1).click();
      await page.waitForTimeout(80);
      // Select No Flip
      await dlg.locator('[aria-label="Turn camera"] button', { hasText: "No Flip" }).click();
      await page.waitForTimeout(80);
      await dlg.locator(".k-actions-row .ngl-btn-primary").click();
      await page.waitForTimeout(200);
      await page.evaluate(() => window.__korona_debug.skipTeikkaus());
      await page.waitForTimeout(250);
      // Shoot wide to pass turn to North
      await page.evaluate(() => { window.__korona_debug.moveMolo(-0.9); window.__korona_debug.shoot(0, 0.35); });
      await page.waitForFunction(() => {
        try {
          const s = JSON.parse(window.__korona_debug.getState() || "{}");
          return s.phase === "aim" && s.activeSeatName === "North" && !s.postShotBlocking;
        } catch { return false; }
      }, { timeout: 15000 });
      const stN = await getState(page);
      report.noFlipCheck = {
        activeSeatName: stN.activeSeatName,
        cameraMode: stN.cameraMode,
        cameraAngle: stN.cameraAngle,
        cameraTilt: stN.cameraTilt,
        tabletopActive: stN.tabletopActive,
      };
      if (stN.cameraMode !== "fixed" || Math.abs(stN.cameraAngle) > 0.1 || Math.abs(stN.cameraTilt - 1.0) > 0.01 || stN.tabletopActive) {
        errors.push(`No Flip failed on North turn: ${JSON.stringify(report.noFlipCheck)}`);
      }
      await ctx.close();
    }

    // 4. Full korona-prefs-v1 persistence across reload + legacy backward compatibility
    {
      const ctx = await browser.newContext({ viewport: { width: 360, height: 800 }, isMobile: true, hasTouch: true, colorScheme: "light", reducedMotion: "reduce" });
      const page = await ctx.newPage();
      await page.goto(url, { waitUntil: "domcontentloaded" });
      await waitReady(page);

      const dlg = page.locator("dialog.ngl-settings-dialog");
      await dlg.locator('[aria-label="Game mode"] button', { hasText: "4P Partners" }).click();
      await page.waitForTimeout(80);
      // Default seats in 4P: S=H, N=AI, W=AI, E=AI -> toggle W (nth 2) and E (nth 3) to Human -> seats = 1101
      await dlg.locator('[aria-label="Players"] button').nth(2).click();
      await page.waitForTimeout(60);
      await dlg.locator('[aria-label="Players"] button').nth(3).click();
      await page.waitForTimeout(60);
      await dlg.locator('[aria-label="Turn camera"] button', { hasText: "No Flip" }).click();
      await page.waitForTimeout(60);
      await dlg.locator('[aria-label="Physics preset"] button', { hasText: "Forgiving" }).click();
      await page.waitForTimeout(60);
      await dlg.locator('[aria-label="AI difficulty"] button', { hasText: "Expert" }).click();
      await page.waitForTimeout(60);
      await dlg.locator('[aria-label="Player level"] button', { hasText: "Club" }).click();
      await page.waitForTimeout(60);

      // Audio: mute + volume 35
      await dlg.locator('button[role="tab"]', { hasText: "Audio" }).click();
      await page.waitForTimeout(60);
      await dlg.locator('input.ngl-slider').fill("35");
      await dlg.locator('input.ngl-slider').dispatchEvent("input");
      await dlg.locator('#ngl-s1-sfx').uncheck();
      await page.waitForTimeout(80);

      // Display: Dark theme + Top-Down + tips off
      await dlg.locator('button[role="tab"]', { hasText: "Display" }).click();
      await page.waitForTimeout(60);
      await dlg.locator('[aria-label="Theme selection"] button', { hasText: "Dark" }).click();
      await dlg.locator('[aria-label="Board view"] button', { hasText: "Top-Down" }).click();
      await page.waitForTimeout(100);

      // Start match (persists everything)
      await dlg.locator('button[role="tab"]', { hasText: "Game" }).click();
      await page.waitForTimeout(60);
      await dlg.locator(".k-actions-row .ngl-btn-primary").click();
      await page.waitForTimeout(250);

      const savedRaw = await page.evaluate(() => localStorage.getItem("korona-prefs-v1") || "");
      for (const kv of ["mode=4p_partners", "seats=1101", "ai=Expert", "playerLevel=3", "physics=forgiving", "rotate=0", "tabletop=0", "ortho=1", "muted=1", "volume=35", "theme=dark"]) {
        if (!savedRaw.includes(kv)) errors.push(`korona-prefs-v1 missing '${kv}': ${JSON.stringify(savedRaw)}`);
      }

      // Reload and assert EVERY preference restored in UI and WASM state!
      await page.reload({ waitUntil: "domcontentloaded" });
      await waitReady(page);
      const stR = await getState(page);
      const uiR = await page.evaluate(() => {
        const activeText = (sel) => document.querySelector(`${sel} button[aria-pressed="true"]`)?.textContent?.trim() || "";
        const seats = Array.from(document.querySelectorAll('[aria-label="Players"] button'))
          .filter((b) => !b.hidden)
          .map((b) => b.textContent.trim());
        const vol = document.querySelector("input.ngl-slider")?.value || "";
        const sfxOn = document.querySelector('dialog.ngl-settings-dialog [role="tabpanel"][aria-labelledby$="-tab-audio"] input.ngl-switch')?.checked;
        return {
          mode: activeText('[aria-label="Game mode"]'),
          cam: activeText('[aria-label="Turn camera"]'),
          phys: activeText('[aria-label="Physics preset"]'),
          ai: activeText('[aria-label="AI difficulty"]'),
          playerLevel: activeText('[aria-label="Player level"]'),
          theme: activeText('[aria-label="Theme selection"]'),
          view: activeText('[aria-label="Board view"]'),
          seats,
          vol,
          sfxOn,
          docTheme: document.documentElement.getAttribute("data-theme"),
        };
      });
      report.persistence.roundtrip = { st: { mode: stR.mode, seats: stR.seats, ai: stR.aiDifficulty, playerLevel: stR.playerLevel, phys: stR.physics, cam: stR.cameraMode, ortho: stR.orthoView, muted: stR.muted, volume: stR.volume, theme: stR.themeMode }, ui: uiR };
      if (stR.mode !== "4p_partners" || JSON.stringify(stR.seats) !== "[true,true,false,true]" || stR.aiDifficulty !== "Expert" || stR.playerLevel !== 3 || stR.physics !== "forgiving" || stR.cameraMode !== "fixed" || !stR.orthoView || !stR.muted || Math.abs(stR.volume - 0.35) > 0.02 || stR.themeMode !== "dark") {
        errors.push(`Reload WASM state mismatch: ${JSON.stringify(report.persistence.roundtrip.st)}`);
      }
      if (uiR.mode !== "4P Partners" || uiR.cam !== "No Flip" || uiR.phys !== "Forgiving" || uiR.ai !== "Expert" || uiR.playerLevel !== "Club" || uiR.theme !== "Dark" || uiR.view !== "Top-Down" || uiR.vol !== "35" || uiR.sfxOn !== false || uiR.docTheme !== "dark") {
        errors.push(`Reload UI state mismatch: ${JSON.stringify(uiR)}`);
      }
      if (JSON.stringify(uiR.seats) !== JSON.stringify(["S: Human", "N: AI", "W: Human", "E: Human"])) {
        errors.push(`Reload UI seats mismatch: ${JSON.stringify(uiR.seats)}`);
      }

      // Backward compatibility check: legacy v0.1.16 korona-prefs-v1 (no seats/volume/theme, no ngl_settings_korona)
      await page.evaluate(() => {
        localStorage.clear();
        localStorage.setItem("korona-prefs-v1", "mode=4p_ffa\nai=Hard\nphysics=forgiving\nrotate=0\ntabletop=0\northo=1\nmuted=1\n");
      });
      await page.reload({ waitUntil: "domcontentloaded" });
      await waitReady(page);
      const stLegacy = await getState(page);
      report.persistence.legacy = { mode: stLegacy.mode, seats: stLegacy.seats, ai: stLegacy.aiDifficulty, playerLevel: stLegacy.playerLevel, phys: stLegacy.physics, cam: stLegacy.cameraMode, ortho: stLegacy.orthoView, muted: stLegacy.muted, volume: stLegacy.volume, theme: stLegacy.themeMode };
      if (stLegacy.mode !== "4p_ffa" || JSON.stringify(stLegacy.seats) !== "[true,false,false,false]" || stLegacy.aiDifficulty !== "Hard" || stLegacy.playerLevel !== 1 || stLegacy.physics !== "forgiving" || stLegacy.cameraMode !== "fixed" || !stLegacy.orthoView || !stLegacy.muted) {
        errors.push(`Legacy prefs load failed: ${JSON.stringify(report.persistence.legacy)}`);
      }
      await ctx.close();
    }
  } finally {
    await browser.close();
    if (srv) srv.server.close();
  }

  console.log(JSON.stringify({ ok: errors.length === 0, errors, report }, null, 2));
  if (errors.length > 0) process.exit(1);
})();
