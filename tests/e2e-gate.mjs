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
const OUT_DIR = process.env.OUT_DIR || path.resolve(__dirname, "../shots-019");
const SETTINGS_SHOTS_DIR = path.resolve(__dirname, "screenshots");
const LIVE_URL = process.env.LIVE_URL || "";

fs.mkdirSync(OUT_DIR, { recursive: true });
fs.mkdirSync(SETTINGS_SHOTS_DIR, { recursive: true });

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
        if (!badgeText || !badgeText.includes("v0.1.17")) {
          errors.push("Bad version badge: " + badgeText);
        }
        await waitReady(page);
        const overflow = await page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth);
        if (overflow) errors.push("Horizontal overflow detected on " + vp.name + "-" + theme);

        const prefix = `${vp.name}-${theme}`;
        const stSetup = await getState(page);
        await page.screenshot({ path: path.join(OUT_DIR, `${prefix}-setup.png`) });

        // Click Play inside the unified Start / Settings dialog
        const startDialog = page.locator("dialog.ngl-settings-dialog");
        const startOpen = await startDialog.evaluate((el) => Boolean(el && el.open)).catch(() => false);
        if (!startOpen) errors.push("Unified Start dialog did not open on load");
        const hudHasSettings = await page.evaluate(() => {
          const btns = Array.from(document.querySelectorAll("#a11y-controls button"));
          return btns.some(el => /Settings/i.test(el.textContent || "")) && !btns.some(el => el.dataset.id === "hud-new");
        });
        if (!hudHasSettings) errors.push("HUD missing Settings button or still has hud-new");
        const playBtn = startDialog.locator(".k-actions-row .ngl-btn-primary");
        const playClicked = await playBtn.textContent().catch(() => null);
        if (!playClicked || !/Play/i.test(playClicked)) errors.push("Play button not found: " + playClicked);
        else await playBtn.click();
        await page.waitForTimeout(350);

        const stTeik = await getState(page);
        if (!stTeik.hint) errors.push("No coach hint on first turn: " + JSON.stringify(stTeik));
        if ((vp.name === "phone360" || vp.name === "phone412")) await page.screenshot({ path: path.join(OUT_DIR, prefix + "-hint.png") });
        if (vp.name === "phone360" || vp.name === "phone412" || vp.name === "desktop") {
          await page.screenshot({ path: path.join(OUT_DIR, `${prefix}-teikkaus.png`) });
        }
        if (!stTeik.hint || !stTeik.hint.includes("Opening shot decides who starts") || stTeik.status !== "Your turn: place the molo") {
          errors.push("Teikkaus hint/status missing: " + JSON.stringify({ hint: stTeik.hint, status: stTeik.status }));
        }

        // Skip Teikkaus to enter regular play
        await page.evaluate(() => window.__korona_debug.skipTeikkaus());
        await page.waitForTimeout(450);
        const stAim = await getState(page);
        if (!stAim.hint || !stAim.hint.includes("Drag the molo along your line") || !stAim.hint.includes("firm shot")) {
          errors.push("First real turn hint missing break note: " + JSON.stringify(stAim.hint));
        }
        if (stAim.status !== "Your turn: place the molo") {
          errors.push("Expected 'Your turn: place the molo' status, got: " + stAim.status);
        }
        await page.screenshot({ path: path.join(OUT_DIR, `${prefix}-board.png`) });

        // Touch molo-drag + stick pull-back aiming + fixed camera vs AI on phone360 & phone412
        let shotWorked = true;
        if (vp.name === "phone360" || vp.name === "phone412") {
          await page.evaluate(() => window.__korona_debug.setSeed(42));
          await page.waitForTimeout(80);
          const beforeDrag = await getState(page);
          const msPos = (beforeDrag.moloScreen || [vp.width * 0.5, vp.height * 0.596]);
          const mx0 = Math.round(msPos[0]);
          const my0 = Math.round(msPos[1]);
          const mx1 = mx0 + 48;

          // 1. Drag molo sideways along baseline -> moloNormX changes
          await page.evaluate(({ x0, y0, x1 }) => {
            const c = document.getElementById("glcanvas");
            const mk = (x, y) => new Touch({ identifier: 1, target: c, clientX: x, clientY: y, pageX: x, pageY: y });
            c.dispatchEvent(new TouchEvent("touchstart", { touches: [mk(x0, y0)], changedTouches: [mk(x0, y0)], bubbles: true, cancelable: true }));
            c.dispatchEvent(new TouchEvent("touchmove", { touches: [mk(x1, y0)], changedTouches: [mk(x1, y0)], bubbles: true, cancelable: true }));
            c.dispatchEvent(new TouchEvent("touchend", { touches: [], changedTouches: [mk(x1, y0)], bubbles: true, cancelable: true }));
          }, { x0: mx0, y0: my0, x1: mx1 });
          await page.waitForTimeout(120);
          const afterDrag = await getState(page);
          if (!(Math.abs(afterDrag.moloNormX - beforeDrag.moloNormX) > 0.08)) {
            shotWorked = false;
            errors.push("Touch molo drag did not move moloNormX: " + JSON.stringify({ before: beforeDrag.moloNormX, after: afterDrag.moloNormX }));
          }
          if (afterDrag.hint !== "Grab the stick behind the molo" || afterDrag.status !== "Your turn: pull the stick back") {
            errors.push("Step 2 hint/status mismatch after molo drag: " + JSON.stringify({ hint: afterDrag.hint, status: afterDrag.status }));
          }
          if (vp.name === "phone360" && theme === "light") {
            await page.screenshot({ path: path.join(OUT_DIR, `${prefix}-hint2.png`) });
          }

          // 1b. v0.1.4 side-shot check (360 px): pulling toward each of the four sides reaches 100%.
          if (vp.name === "phone360") {
            const gx = mx1, gy = my0 + 52;
            const targets = { left: [3, gy + 6], right: [vp.width - 3, gy + 6], top: [gx - 6, 3], bottom: [gx + 6, vp.height - 3] };
            const sideRes = {};
            for (const [side, [tx, ty]] of Object.entries(targets)) {
              await page.evaluate(({ x0, y0, x1, y1 }) => {
                const c = document.getElementById("glcanvas");
                const mk = (x, y) => new Touch({ identifier: 7, target: c, clientX: x, clientY: y, pageX: x, pageY: y });
                c.dispatchEvent(new TouchEvent("touchstart", { touches: [mk(x0, y0)], changedTouches: [mk(x0, y0)], bubbles: true, cancelable: true }));
                for (let k = 1; k <= 6; k++) {
                  const x = x0 + (x1 - x0) * k / 6, y = y0 + (y1 - y0) * k / 6;
                  c.dispatchEvent(new TouchEvent("touchmove", { touches: [mk(x, y)], changedTouches: [mk(x, y)], bubbles: true, cancelable: true }));
                }
              }, { x0: gx, y0: gy, x1: tx, y1: ty });
              await page.waitForTimeout(120);
              const st = await getState(page);
              sideRes[side] = st.aimPower;
              await page.evaluate(({ x1, y1 }) => {
                const c = document.getElementById("glcanvas");
                const mk = (x, y) => new Touch({ identifier: 7, target: c, clientX: x, clientY: y, pageX: x, pageY: y });
                c.dispatchEvent(new TouchEvent("touchcancel", { touches: [], changedTouches: [mk(x1, y1)], bubbles: true, cancelable: true }));
              }, { x1: tx, y1: ty });
              await page.waitForTimeout(120);
              if (side === "top") {
                // v0.1.12: pushing toward the board past -100% resets to placing the molo.
                if (st.aiming || st.status !== "Your turn: place the molo") {
                  errors.push("Push-up past -100% did not reset to molo placement: " + JSON.stringify(st));
                }
                continue;
              }
              if (!(st.aiming && st.aimPower >= 0.99)) {
                shotWorked = false;
                errors.push("Side pull " + side + " did not reach 100%: " + JSON.stringify(st));
              }
            }
            const stNoShot = await getState(page);
            if (stNoShot.shotCount !== afterDrag.shotCount) errors.push("touchcancel fired a shot");
            console.log("SIDE_SHOT " + prefix + " " + JSON.stringify(sideRes));
          }

          // 2. Touch >= 44px behind molo, drag to pull back -> aiming === true, aimPower > 0
          const grabY = my0 + 52;
          const pullY = my0 + 124;
          const pullX = mx1 - 14;
          await page.evaluate(({ x0, y0, x1, y1 }) => {
            const c = document.getElementById("glcanvas");
            const mk = (x, y) => new Touch({ identifier: 2, target: c, clientX: x, clientY: y, pageX: x, pageY: y });
            c.dispatchEvent(new TouchEvent("touchstart", { touches: [mk(x0, y0)], changedTouches: [mk(x0, y0)], bubbles: true, cancelable: true }));
            c.dispatchEvent(new TouchEvent("touchmove", { touches: [mk(x1, y1)], changedTouches: [mk(x1, y1)], bubbles: true, cancelable: true }));
          }, { x0: mx1, y0: grabY, x1: pullX, y1: pullY });
          await page.waitForTimeout(120);
          const duringPull = await getState(page);
          if (!duringPull.aiming || !(duringPull.aimPower > 0.3) || typeof duringPull.aimAngleDeg !== "number") {
            shotWorked = false;
            errors.push("Stick pull-back did not report aiming state: " + JSON.stringify(duringPull));
          }
          if (duringPull.hint !== "Pull back to set power, release to shoot") {
            errors.push("Step 3 hint mismatch during pull: " + JSON.stringify(duringPull.hint));
          }
          await page.screenshot({ path: path.join(OUT_DIR, `${prefix}-pullback.png`) });

          // 3. Release -> shotCount increments, tips persist as done, banner shows before AI turn, cameraAngle stays 0
          await page.evaluate(({ x1, y1 }) => {
            const c = document.getElementById("glcanvas");
            const mk = (x, y) => new Touch({ identifier: 2, target: c, clientX: x, clientY: y, pageX: x, pageY: y });
            c.dispatchEvent(new TouchEvent("touchend", { touches: [], changedTouches: [mk(x1, y1)], bubbles: true, cancelable: true }));
          }, { x1: pullX, y1: pullY });

          await page.waitForTimeout(80);
          const stMoving = await getState(page);
          const tipsStored = await page.evaluate(() => localStorage.getItem("korona-tips-done"));
          if (stMoving.hint !== null || tipsStored !== "1") {
            errors.push("Tips did not hide/persist after first real shot: " + JSON.stringify({ hint: stMoving.hint, tipsStored }));
          }
          if (stMoving.status !== "Pieces moving…") {
            errors.push("Expected 'Pieces moving…' while moving, got: " + stMoving.status);
          }

          let sawBanner2 = null;
          let aiStartT = null, aiShotDelay = null, aiStatusEarly = false;
          for (let k = 0; k < 240 && !sawBanner2; k++) {
            await page.waitForTimeout(50);
            const sb = await getState(page);
            if (sb.phase !== "moving" && sb.banner) {
              sawBanner2 = sb.banner;
              aiStartT = Date.now();
              if (sb.popupBanner !== null || sb.postShotBlocking) errors.push("Blocking/popup banner after shot: " + JSON.stringify(sb));
              if (/tap/i.test(sb.status || "")) errors.push("Tap-to-continue still shown: " + sb.status);
              if (sb.aiDelayS !== 1) errors.push("AI delay not 1.0 s: " + sb.aiDelayS);
              await page.screenshot({ path: path.join(OUT_DIR, prefix + "-banner.png") });
              // wait for AI to fire: shotCount increments
              const sc0 = sb.shotCount;
              for (let j = 0; j < 60; j++) {
                await page.waitForTimeout(50);
                const s2 = await getState(page);
                if (s2.status === "AI is aiming…") aiStatusEarly = true;
                if (s2.shotCount > sc0) { aiShotDelay = (Date.now() - aiStartT) / 1000; break; }
              }
            }
          }
          if (!sawBanner2) { shotWorked = false; errors.push("No result text in static banner after shot: " + JSON.stringify(await getState(page)).slice(0,600)); }
          else console.log("BANNER " + prefix + " " + sawBanner2 + " aiDelay=" + aiShotDelay);
          if (aiShotDelay !== null && (aiShotDelay < 0.8 || aiShotDelay > 1.8)) errors.push("AI shot delay out of range: " + aiShotDelay);
          let sawAiTurn = false;
          let sawAiStatus = aiStatusEarly;
          for (let step = 0; step < 30; step++) {
            await page.waitForTimeout(220);
            const st = await getState(page);
            if (st.banner && !sawBanner2) {
              sawBanner2 = st.banner;
              if (vp.name === "phone360" && theme === "light") {
                await page.screenshot({ path: path.join(OUT_DIR, `${prefix}-banner.png`) });
              }
            }
            if (st.activeSeat === 2) sawAiTurn = true;
            if (st.status === "AI is aiming…") sawAiStatus = true;
            if (Math.abs(st.cameraAngle) > 0.1) {
              shotWorked = false;
              errors.push("Camera rotated during 2P vs AI: " + JSON.stringify(st));
              break;
            }
            if (sawAiTurn && st.activeSeat === 0 && st.phase === "aim") break;
          }
          if (!sawBanner2) {
            errors.push("Did not observe post-shot result banner on " + prefix);
          }
          const stAfter = await getState(page);
          if (!(stAfter.shotCount >= 1)) {
            shotWorked = false;
            errors.push("Touch release did not fire shot: " + JSON.stringify(stAfter));
          }
          if (sawAiTurn && !sawAiStatus) {
            errors.push("AI took turn without showing 'AI is aiming…' status");
          }
          await page.screenshot({ path: path.join(OUT_DIR, `${prefix}-aftershot.png`) });

          // 4. Verify resetTips() debug hook re-enables tips and clears localStorage
          if (vp.name === "phone360" && theme === "light") {
            await page.evaluate(() => window.__korona_debug.resetTips());
            await page.waitForTimeout(120);
            const tipsAfterReset = await page.evaluate(() => localStorage.getItem("korona-tips-done"));
            if (tipsAfterReset !== null) {
              errors.push("resetTips() did not clear korona-tips-done: " + tipsAfterReset);
            }
          }
        }

        // Desktop debug flow + Keyboard controls + Settings & Rules overlay checks on phone412 & desktop
        if (vp.name === "phone412" || vp.name === "desktop") {
          if (vp.name === "desktop") {
            await page.evaluate(() => {
              window.__korona_debug.setSeed(42);
              window.__korona_debug.moveMolo(0.18);
            });
            await page.waitForTimeout(200);

            // Keyboard aim/power/shoot check via configurable bindings
            const kbBefore = await getState(page);
            await page.locator("#glcanvas").focus();
            await page.keyboard.down("ArrowRight");
            await page.waitForTimeout(260);
            await page.keyboard.up("ArrowRight");
            await page.keyboard.down("ArrowUp");
            await page.waitForTimeout(220);
            await page.keyboard.up("ArrowUp");
            await page.waitForTimeout(120);
            const kbAim = await getState(page);
            if (!(kbAim.aiming && kbAim.aimAngleDeg > kbBefore.aimAngleDeg + 0.5)) {
              shotWorked = false;
              errors.push("Keyboard aimRight did not aim right: " + JSON.stringify({ before: kbBefore.aimAngleDeg, after: kbAim.aimAngleDeg, aiming: kbAim.aiming }));
            }
            if (!(kbAim.aimPower >= kbBefore.aimPower)) {
              shotWorked = false;
              errors.push("Keyboard powerUp decreased power: " + JSON.stringify({ before: kbBefore.aimPower, after: kbAim.aimPower }));
            }
            await page.keyboard.press("Space");
            await page.waitForTimeout(2400);
            const stAfter = await getState(page);
            if (!(stAfter.shotCount >= kbBefore.shotCount + 1)) {
              shotWorked = false;
              errors.push("Keyboard shoot did not advance shotCount: " + JSON.stringify({ before: kbBefore.shotCount, after: stAfter.shotCount }));
            }
            await page.screenshot({ path: path.join(OUT_DIR, `${prefix}-aftershot.png`) });
          }

          // Settings modal checks: Escape opens modal, Controls tab screenshots, rebind persists, Reset Defaults restores
          await page.keyboard.press("Escape");
          const dialog = page.locator("dialog.ngl-settings-dialog");
          await dialog.waitFor({ state: "visible", timeout: 5000 }).catch(() => {});
          const isDialogOpen = await dialog.evaluate((el) => Boolean(el && el.open)).catch(() => false);
          if (!isDialogOpen) {
            errors.push("Escape did not open Settings modal");
          } else {
            const controlsTab = dialog.locator('button[role="tab"]', { hasText: "Controls" });
            await controlsTab.click();
            await page.waitForTimeout(200);
            const dlgOverflow = await dialog.evaluate((el) => el.scrollWidth > el.clientWidth + 1);
            if (dlgOverflow) errors.push("Horizontal overflow inside Settings modal on " + prefix);

            const shotName = vp.name === "phone412"
              ? `settings-phone-${theme}.png`
              : `settings-desktop-${theme}.png`;
            await page.screenshot({ path: path.join(SETTINGS_SHOTS_DIR, shotName) });

            // Rebind Shoot Primary to KeyJ, confirm blocked from shooting, reload persistence, then Reset Defaults
            if (vp.name === "desktop" && theme === "light") {
              const stBeforeRebind = await getState(page);
              const shootPrimary = dialog.locator(".ngl-action-row", { hasText: "Shoot" }).locator("button.ngl-keycap").first();
              await shootPrimary.click();
              await page.waitForTimeout(80);
              await page.keyboard.press("KeyJ");
              await page.waitForTimeout(120);
              const boundText = (await shootPrimary.locator(".ngl-keycap-value").textContent() || "").trim();
              if (boundText !== "J") errors.push("Rebinding Shoot Primary to KeyJ failed, got: " + boundText);
              const stAfterRebind = await getState(page);
              if (stAfterRebind.shotCount !== stBeforeRebind.shotCount) {
                errors.push("Key pressed while capturing triggered a shot");
              }

              await page.reload({ waitUntil: "domcontentloaded" });
              await waitReady(page);
              if (!(await dialog.evaluate((el) => Boolean(el && el.open)).catch(() => false))) {
                await page.keyboard.press("Escape");
              }
              await dialog.waitFor({ state: "visible", timeout: 5000 }).catch(() => {});
              await dialog.locator('button[role="tab"]', { hasText: "Controls" }).click();
              await page.waitForTimeout(120);
              const persistedText = (await dialog.locator(".ngl-action-row", { hasText: "Shoot" }).locator("button.ngl-keycap .ngl-keycap-value").first().textContent() || "").trim();
              if (persistedText !== "J") {
                errors.push("Rebound key did not persist across reload, got: " + persistedText);
              }

              await dialog.getByRole("button", { name: "Reset Defaults" }).click();
              await page.waitForTimeout(120);
              const resetText = (await dialog.locator(".ngl-action-row", { hasText: "Shoot" }).locator("button.ngl-keycap .ngl-keycap-value").first().textContent() || "").trim();
              if (resetText !== "Space") {
                errors.push("Reset Defaults did not restore Shoot Primary to Space, got: " + resetText);
              }
            }

            await page.keyboard.press("Escape");
            await page.waitForTimeout(150);
            const stillOpen = await dialog.evaluate((el) => Boolean(el && el.open)).catch(() => false);
            if (stillOpen) errors.push("Second Escape did not close Settings modal");
          }

          // Open Rules tab inside unified dialog and verify Show tips + Got it button
          await page.evaluate(() => window.__korona_debug.openRules());
          await dialog.waitFor({ state: "visible", timeout: 5000 }).catch(() => {});
          await page.waitForTimeout(250);
          await page.screenshot({ path: path.join(OUT_DIR, `${prefix}-rules.png`) });

          const showTipsBtn = dialog.locator(".k-rules-footer button").first();
          if (!(await showTipsBtn.count())) errors.push("Rules 'Show tips' button not found");
          else await showTipsBtn.click();
          await page.waitForTimeout(100);

          // Close Rules
          const gotItBtn = dialog.locator(".k-rules-footer .ngl-btn-primary");
          if (!(await gotItBtn.count())) errors.push("Rules close button not found");
          else await gotItBtn.click();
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
