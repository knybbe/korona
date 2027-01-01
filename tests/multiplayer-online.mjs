// Korona v0.2.0 online multiplayer E2E: two independent browser contexts against a local
// `wrangler dev` korona-edge (DEV_BYPASS_AUTH=true) + a local static server for site/.
//
//   node tests/multiplayer-online.mjs
//
// Env: SITE_DIR, OUT_DIR, WORKER_URL (skip spawning wrangler), WRANGLER_BIN, PW_PACKAGE.
import http from "node:http";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawn } from "node:child_process";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, "..");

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

const SITE_DIR = process.env.SITE_DIR || path.join(ROOT, "site");
const OUT_DIR = process.env.OUT_DIR || path.join(ROOT, "qa-screenshots-v020");
fs.mkdirSync(OUT_DIR, { recursive: true });

const MIME = {
  ".html": "text/html; charset=utf-8",
  ".js": "application/javascript; charset=utf-8",
  ".wasm": "application/wasm",
  ".css": "text/css; charset=utf-8",
  ".png": "image/png",
};

const errors = [];
const notes = [];
const consoleErrors = [];
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function check(cond, msg) {
  if (!cond) errors.push(msg);
  return !!cond;
}

function startStatic() {
  return new Promise((resolve) => {
    const server = http.createServer((req, res) => {
      const urlPath = (req.url || "/").split("?")[0];
      const rel = urlPath === "/" ? "index.html" : urlPath.replace(/^\/+/, "");
      const fp = path.join(SITE_DIR, rel);
      if (fp.startsWith(SITE_DIR) && fs.existsSync(fp) && fs.statSync(fp).isFile()) {
        res.writeHead(200, { "Content-Type": MIME[path.extname(fp)] || "application/octet-stream" });
        fs.createReadStream(fp).pipe(res);
      } else {
        res.writeHead(404);
        res.end("Not found");
      }
    });
    server.listen(0, "127.0.0.1", () => resolve({ server, url: `http://127.0.0.1:${server.address().port}/` }));
  });
}

function findWrangler() {
  if (process.env.WRANGLER_BIN) return process.env.WRANGLER_BIN;
  const local = path.join(ROOT, "worker/node_modules/wrangler/bin/wrangler.js");
  if (fs.existsSync(local)) return local;
  const npx = path.join(os.homedir(), ".npm/_npx");
  if (fs.existsSync(npx)) {
    for (const d of fs.readdirSync(npx)) {
      const p = path.join(npx, d, "node_modules/wrangler/bin/wrangler.js");
      if (fs.existsSync(p)) {
        try {
          const pkg = JSON.parse(fs.readFileSync(path.join(npx, d, "node_modules/wrangler/package.json"), "utf8"));
          if (Number(String(pkg.version).split(".")[0]) >= 4) return p;
        } catch (_) {}
      }
    }
  }
  return "";
}

async function freePort() {
  return new Promise((resolve) => {
    const s = http.createServer();
    s.listen(0, "127.0.0.1", () => {
      const p = s.address().port;
      s.close(() => resolve(p));
    });
  });
}

async function startWorker() {
  if (process.env.WORKER_URL) return { url: process.env.WORKER_URL.replace(/\/+$/, ""), proc: null };
  const bin = findWrangler();
  if (!bin) throw new Error("wrangler not found (set WRANGLER_BIN or WORKER_URL)");
  const port = await freePort();
  const persist = fs.mkdtempSync(path.join(os.tmpdir(), "korona-wrangler-"));
  const proc = spawn(
    process.execPath,
    [
      bin, "dev", "--port", String(port), "--ip", "127.0.0.1",
      "--persist-to", persist,
      "--var", "DEV_BYPASS_AUTH:true",
      "--var", "TOKEN_SECRET:korona-e2e-secret",
    ],
    { cwd: path.join(ROOT, "worker"), env: { ...process.env, WRANGLER_HIDE_BANNER: "true", WRANGLER_SEND_METRICS: "false" }, stdio: ["ignore", "pipe", "pipe"] }
  );
  let log = "";
  proc.stdout.on("data", (d) => (log += d));
  proc.stderr.on("data", (d) => (log += d));
  const url = `http://127.0.0.1:${port}`;
  for (let i = 0; i < 90; i++) {
    try {
      const r = await fetch(url + "/health");
      if (r.ok) {
        const j = await r.json();
        if (j.version !== "0.2.0" || j.service !== "korona-edge") errors.push("health: " + JSON.stringify(j));
        return { url, proc, log: () => log };
      }
    } catch (_) {}
    await sleep(500);
  }
  proc.kill();
  throw new Error("wrangler dev did not start:\n" + log.slice(-2000));
}

// ------------------------------------------------------------------------------- page helpers

function watchConsole(page, label) {
  page.on("console", (m) => {
    if (m.type() === "error") consoleErrors.push(`${label}: ${m.text()}`);
  });
  page.on("pageerror", (e) => consoleErrors.push(`${label}: pageerror ${e.message}`));
}

async function waitReady(page) {
  await page.waitForFunction(() => {
    const l = document.getElementById("load");
    return l && l.classList.contains("done");
  }, { timeout: 30000 });
  await page.waitForTimeout(300);
}

async function getState(page) {
  const s = await page.evaluate(() => window.__korona_debug && window.__korona_debug.getState());
  try {
    return JSON.parse(s || "{}");
  } catch {
    return {};
  }
}

const dlgSel = "dialog.ngl-settings-dialog";

async function openOnlineTab(page) {
  const open = await page.evaluate(() => {
    const d = document.querySelector("dialog.ngl-settings-dialog");
    return !!(d && d.open);
  });
  if (!open) {
    await page.keyboard.press("Escape");
    await page.waitForSelector(dlgSel + "[open]", { timeout: 5000 });
  }
  await page.locator(dlgSel + ' button[role="tab"]', { hasText: "Online" }).click();
  await page.waitForTimeout(120);
}

async function closeDialog(page) {
  const open = await page.evaluate(() => !!document.querySelector("dialog.ngl-settings-dialog[open]"));
  if (open) {
    await page.locator(dlgSel + " .ngl-close-btn").click();
    await page.waitForTimeout(200);
  }
}

async function signIn(page, email, code) {
  await page.fill("#k-ol-email", email);
  await page.fill("#k-ol-code", code);
  await page.locator(dlgSel + " .k-online-slot button[type=submit]", { hasText: "Sign In" }).click();
}

async function onlineStats(page) {
  return page.evaluate(() => ({ ...window.__korona_online._state.stats }));
}

async function waitFor(page, fn, arg, timeout = 20000, label = "condition") {
  try {
    await page.waitForFunction(fn, arg, { timeout, polling: 100 });
    return true;
  } catch {
    errors.push(`timeout waiting for ${label}`);
    return false;
  }
}

// Wait until a page's online match is idle: aiming phase, nothing queued, not syncing.
async function waitIdle(page, timeout = 30000) {
  const t0 = Date.now();
  while (Date.now() - t0 < timeout) {
    const st = await getState(page);
    const o = st.online;
    if (o && (st.phase === "aim" || st.phase === "gameover") && !o.waiting && o.inbox === 0 && !st.postShotBlocking) {
      return st;
    }
    await sleep(150);
  }
  errors.push("timeout waiting for idle online state");
  return getState(page);
}

async function waitSameBoard(pages, timeout = 35000) {
  const t0 = Date.now();
  let last = [];
  while (Date.now() - t0 < timeout) {
    last = [];
    for (const p of pages) last.push(await getState(p));
    const idle = last.every(
      (s) => s.online && (s.phase === "aim" || s.phase === "gameover") && !s.online.waiting && s.online.inbox === 0
    );
    if (idle && last.every((s) => s.online.boardHash === last[0].online.boardHash && s.activeSeat === last[0].activeSeat && s.shotCount === last[0].shotCount)) {
      return last;
    }
    await sleep(200);
  }
  errors.push(
    "boards did not converge: " +
      JSON.stringify(last.map((s) => ({ hash: s.online && s.online.boardHash, seat: s.activeSeat, shots: s.shotCount, phase: s.phase, o: s.online })))
  );
  return last;
}

async function shoot(page, normX, deg, power) {
  await page.evaluate(([x, a, p]) => {
    window.__korona_debug.moveMolo(x);
    setTimeout(() => window.__korona_debug.shoot(a, p), 60);
  }, [normX, deg, power]);
  await page.waitForTimeout(200);
}

// Fire shots from `page` until the turn passes away from `seat` (own-piece pockets continue).
async function playTurn(page, others, seat, shotIdx) {
  for (let i = 0; i < 6; i++) {
    const st = await waitIdle(page);
    if (st.activeSeat !== seat || st.phase !== "aim") return st;
    check(st.online.localTurn === true, `seat ${seat}: expected local turn`);
    const x = [0.15, -0.35, 0.4, -0.1, 0.25, -0.45][(shotIdx + i) % 6];
    const a = [4, -9, 12, -3, 7, -14][(shotIdx + i) % 6];
    await shoot(page, x, a, 0.92);
    await waitSameBoard([page, ...others]);
  }
  return getState(page);
}

async function touchTargetsAndOverflow(page, label) {
  return page.evaluate((lbl) => {
    const out = [];
    const vw = document.documentElement.clientWidth;
    const d = document.querySelector("dialog.ngl-settings-dialog");
    if (d && d.open) {
      const r = d.getBoundingClientRect();
      if (r.right > vw + 1 || r.left < -1) out.push(`${lbl}: dialog overflows viewport (${Math.round(r.left)}..${Math.round(r.right)} of ${vw})`);
      const panel = d.querySelector('.ngl-tabpanel:not([hidden])');
      if (panel && panel.scrollWidth > panel.clientWidth + 1) out.push(`${lbl}: online panel horizontal overflow ${panel.scrollWidth}>${panel.clientWidth}`);
      const tl = d.querySelector(".ngl-tablist");
      if (tl && tl.scrollWidth > tl.clientWidth + 2) out.push(`${lbl}: tablist overflow ${tl.scrollWidth}>${tl.clientWidth}`);
      for (const t of d.querySelectorAll('button[role="tab"]')) {
        if (t.scrollWidth > t.clientWidth + 1) out.push(`${lbl}: tab clipped ${t.textContent}`);
      }
      const slot = d.querySelector(".k-online-slot");
      if (slot) {
        for (const elx of slot.querySelectorAll("button, input")) {
          const b = elx.getBoundingClientRect();
          if (b.width === 0 && b.height === 0) continue;
          if (b.height < 43.5) out.push(`${lbl}: touch target too small (${Math.round(b.width)}x${Math.round(b.height)}) "${(elx.textContent || elx.id || elx.placeholder || "").trim()}"`);
          if (b.right > vw + 1) out.push(`${lbl}: control off-screen "${(elx.textContent || elx.id).trim()}"`);
        }
      }
    }
    if (document.documentElement.scrollWidth > vw + 1) out.push(`${lbl}: page horizontal overflow`);
    return out;
  }, label);
}

const VIEWPORTS = [
  { name: "phone360", width: 360, height: 780, mobile: true },
  { name: "phone412", width: 412, height: 915, mobile: true },
  { name: "landscape844", width: 844, height: 390, mobile: true },
  { name: "tablet", width: 820, height: 1180, mobile: true },
  { name: "desktop", width: 1440, height: 900, mobile: false },
];

// Real-phone browser viewports (address + nav bars leave ~660-700px): Settings -> Game must fit
// with zero vertical scroll and every control visible and unclipped.
const SHORT_PHONES = [
  { name: "phone390x660", width: 390, height: 660, mobile: true, scheme: "light", shot: "phone390x660-light-settings-game.png" },
  { name: "phone412x700", width: 412, height: 700, mobile: true, scheme: "dark", shot: "phone412x700-dark-settings-game.png" },
  { name: "phone412x915", width: 412, height: 915, mobile: true, scheme: "light" },
];

async function versionTexts(page) {
  return page.evaluate(() => ({
    badge: (document.querySelector("#load .badge") || {}).textContent || "",
    pill: (document.querySelector("#load .pill") || {}).textContent || "",
    subtitle: (document.querySelector("dialog.ngl-settings-dialog .ngl-settings-subtitle") || {}).textContent || "",
    html: document.documentElement.outerHTML.includes("__VERSION__"),
    preview: /\bPreview\b/.test(document.body.innerText) ||
      /\bPreview\b/.test((document.querySelector("dialog.ngl-settings-dialog") || {}).textContent || ""),
  }));
}

async function openGameTab(page) {
  const open = await page.evaluate(() => !!document.querySelector("dialog.ngl-settings-dialog[open]"));
  if (!open) {
    await page.keyboard.press("Escape");
    await page.waitForSelector(dlgSel + "[open]", { timeout: 5000 });
  }
  await page.locator(dlgSel + ' button[role="tab"]', { hasText: "Game" }).click();
  await page.waitForTimeout(200);
}

async function gameTabFit(page, label) {
  return page.evaluate((lbl) => {
    const out = [];
    const d = document.querySelector("dialog.ngl-settings-dialog");
    if (!d || !d.open) return [`${lbl}: settings dialog not open`];
    const vw = document.documentElement.clientWidth;
    const vh = window.innerHeight;
    const body = d.querySelector(".ngl-settings-body");
    const panel = d.querySelector(".ngl-tabpanel:not([hidden])");
    const slot = panel && panel.querySelector(".k-game-slot");
    if (!slot) return [`${lbl}: Game tab panel not visible`];
    if (body.scrollHeight > body.clientHeight) {
      out.push(`${lbl}: Settings->Game body scrolls vertically (scrollHeight ${body.scrollHeight} > clientHeight ${body.clientHeight})`);
    }
    const br = body.getBoundingClientRect();
    const names = [...slot.querySelectorAll(".ngl-setting-name")].map((n) => n.textContent.trim());
    for (const want of ["Mode", "Players", "Turn Camera", "Physics Preset", "AI Difficulty", "Player Level"]) {
      if (!names.includes(want)) out.push(`${lbl}: missing "${want}" control`);
    }
    const btns = [...slot.querySelectorAll("button")];
    if (!btns.some((b) => b.textContent.trim() === "Play")) out.push(`${lbl}: Play button missing`);
    if (!btns.some((b) => b.textContent.trim() === "Rules")) out.push(`${lbl}: Rules button missing`);
    for (const b of btns) {
      if (b.hidden || b.hasAttribute("hidden")) continue;
      const t = b.textContent.trim();
      const r = b.getBoundingClientRect();
      const visible = b.checkVisibility ? b.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true }) : r.width > 0;
      if (!visible || r.width < 1 || r.height < 1) { out.push(`${lbl}: button not visible "${t}"`); continue; }
      if (r.top < br.top - 0.5 || r.bottom > br.bottom + 0.5 || r.bottom > vh + 0.5 || r.left < -0.5 || r.right > vw + 0.5) {
        out.push(`${lbl}: button clipped "${t}" (${Math.round(r.top)}..${Math.round(r.bottom)} in body ${Math.round(br.top)}..${Math.round(br.bottom)}, vh ${vh})`);
      }
      if (b.scrollWidth > b.clientWidth + 1) out.push(`${lbl}: button label clipped "${t}"`);
      if (r.height < 39.5) out.push(`${lbl}: button too short to tap (${Math.round(r.height)}px) "${t}"`);
      const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
      if (!hit || (hit !== b && !b.contains(hit))) out.push(`${lbl}: button covered "${t}"`);
    }
    return out;
  }, label);
}

async function shot(page, name) {
  await page.screenshot({ path: path.join(OUT_DIR, name) });
  notes.push("screenshot " + name);
}

// ------------------------------------------------------------------------------------- main

const { server, url: SITE_URL } = await startStatic();
let worker = null;
let browser = null;
const t0 = Date.now();
try {
  worker = await startWorker();
  const W = encodeURIComponent(worker.url);
  const base = `${SITE_URL}?debug=1&worker=${W}`;
  notes.push(`site ${SITE_URL} worker ${worker.url}`);

  browser = await chromium.launch({ args: ["--use-gl=swiftshader", "--enable-webgl", "--ignore-gpu-blocklist"] });
  const mkCtx = async (vp, scheme) =>
    browser.newContext({
      viewport: { width: vp.width, height: vp.height },
      deviceScaleFactor: 1,
      isMobile: false,
      hasTouch: !!vp.mobile,
      colorScheme: scheme || "light",
      permissions: ["clipboard-read", "clipboard-write"],
    });
  const desktop = VIEWPORTS[4];

  // ---------------------------------------------------------------- 0. version label + phone Settings->Game fit
  for (const vp of SHORT_PHONES) {
    const label = `${vp.name}-${vp.scheme}-settings-game`;
    const c = await mkCtx(vp, vp.scheme);
    const pg = await c.newPage();
    watchConsole(pg, label);
    await pg.goto(base);
    await waitReady(pg);
    await openGameTab(pg);
    const v = await versionTexts(pg);
    check(v.badge.includes("v0.2.2"), `${label}: version badge must contain v0.2.2 (got "${v.badge}")`);
    check(!/__VERSION__|Preview/.test(v.badge), `${label}: version badge must not contain __VERSION__/Preview ("${v.badge}")`);
    check(/^v0\.2\.2(?: · Newborg Game Labs)?$/.test(v.subtitle.trim()), `${label}: Settings header must be v0.2.2 (+ hub link) (got "${v.subtitle}")`);
    check(!/__VERSION__|Preview/.test(v.pill), `${label}: loading pill must not contain __VERSION__/Preview ("${v.pill}")`);
    check(!v.html, `${label}: page still contains a raw __VERSION__ placeholder`);
    check(!v.preview, `${label}: UI text still contains "Preview"`);
    for (const e of await gameTabFit(pg, label)) errors.push(e);
    if (vp.shot) await shot(pg, vp.shot);
    await c.close();
  }
  const ctx1 = await mkCtx(desktop);
  const ctx2 = await mkCtx(desktop);
  const p1 = await ctx1.newPage();
  const p2 = await ctx2.newPage();
  watchConsole(p1, "P1");
  watchConsole(p2, "P2");

  // ---------------------------------------------------------------- 1. auth
  await p1.goto(base);
  await waitReady(p1);
  check((await getState(p1)).online === null, "offline state must report online:null");
  check(await p1.locator("#k-online-pill").isHidden(), "online pill must be hidden when offline");
  await openOnlineTab(p1);
  const tabTexts = await p1.locator(dlgSel + ' button[role="tab"]').allTextContents();
  check(JSON.stringify(tabTexts) === JSON.stringify(["Game", "Online", "Controls", "Audio", "Display", "Rules"]), "tab order: " + tabTexts.join(","));
  check((await p1.locator(dlgSel + " .k-ol-title").textContent()) === "Sign in with your City Bake account", "signed-out title");
  check((await p1.locator(dlgSel).textContent()).includes("Use the same email and access code as City Bake."), "signed-out subtitle");
  await shot(p1, "desktop-light-login.png");

  const consoleBeforeInvalid = consoleErrors.length;
  await signIn(p1, "alice@korona.test", "wrong");
  await p1.waitForSelector(".k-ol-error:not([hidden])", { timeout: 8000 });
  await p1.waitForTimeout(200);
  // Chromium logs the expected 401 response of the invalid sign-in as a network error.
  const invalidLogs = consoleErrors.splice(consoleBeforeInvalid);
  check(invalidLogs.every((t) => /status of 401/.test(t)), "unexpected console output on invalid sign-in: " + invalidLogs.join(" | "));
  check((await p1.locator(".k-ol-error").textContent()).includes("Invalid email or access code"), "invalid sign-in error text");
  const leakedPw = await p1.evaluate(() => JSON.stringify(localStorage));
  check(!leakedPw.includes("wrong"), "password must never be stored");

  await signIn(p1, "alice@korona.test", "test-pass");
  await p1.waitForSelector(".k-ol-who", { timeout: 8000 });
  check((await p1.locator(".k-ol-who").textContent()).includes("Alice"), "signed-in badge shows Alice");
  const auth = await p1.evaluate(() => JSON.parse(localStorage.getItem("korona:online:auth") || "null"));
  check(auth && auth.token && auth.label === "Alice" && auth.expiresAt > Date.now(), "auth persisted in korona:online:auth");
  check(auth && !JSON.stringify(auth).includes("@") && !JSON.stringify(auth).includes("test-pass"), "auth record holds no email/password");
  const payload = JSON.parse(Buffer.from(auth.token.split(".")[0], "base64url").toString());
  check(!JSON.stringify(payload).includes("@"), "token payload has no email");

  await p1.reload();
  await waitReady(p1);
  await openOnlineTab(p1);
  check(await p1.locator(".k-ol-who").isVisible(), "session persists across reload");

  // ---------------------------------------------------------------- 2. lobby via invite link
  await p1.locator(".k-online-slot button", { hasText: "Create Room" }).click();
  await p1.waitForSelector("#k-ol-room-code", { timeout: 10000 });
  const code = (await p1.locator("#k-ol-room-code").textContent()).trim();
  check(/^[ABCDEFGHJKLMNPQRSTUVWXYZ23456789]{4}$/.test(code), "room code format " + code);
  await p1.locator("#k-ol-copy").click();
  await p1.waitForTimeout(250);
  const invite = await p1.evaluate(() => window.__korona_last_invite || "");
  check(invite.includes("room=" + code), "invite link has room code: " + invite);
  const clip = await p1.evaluate(() => navigator.clipboard.readText().catch(() => ""));
  check(clip === invite, "invite link copied to clipboard");
  check(await p1.locator("#k-online-pill").isVisible(), "online pill visible in room");

  await p2.goto(invite);
  await waitReady(p2);
  check((await p2.locator(dlgSel + ' button[role="tab"][aria-selected="true"]').textContent()) === "Online", "invite link auto-opens Online tab");
  check((await p2.locator(".k-ol-invite").textContent()).includes(code), "invite prefilled code shown");
  await signIn(p2, "bob@korona.test", "test-pass");
  await p2.waitForSelector("#k-ol-room-code", { timeout: 10000 });
  await waitFor(p1, () => document.querySelectorAll(".k-ol-seat").length === 2 && document.querySelector(".k-ol-seats").textContent.includes("Bob"), null, 10000, "P1 sees Bob");
  await waitFor(p2, () => document.querySelector(".k-ol-seats") && document.querySelector(".k-ol-seats").textContent.includes("Alice"), null, 10000, "P2 sees Alice");
  check((await p2.locator(".k-ol-status").textContent()).includes("Waiting for host"), "guest sees waiting for host");
  check(await p1.locator("#k-ol-start").isVisible(), "host sees Start Match");
  await shot(p1, "desktop-light-lobby.png");
  const roomsList = await (await fetch(worker.url + "/rooms", { headers: { Authorization: "Bearer " + auth.token } })).json();
  check(roomsList.ok && Array.isArray(roomsList.rooms), "GET /rooms ok");

  // ---------------------------------------------------------------- 3. 2P match
  await p1.locator("#k-ol-start").click();
  await waitFor(p1, () => { const s = JSON.parse(window.__korona_debug.getState()); return s.online && s.online.enabled && s.matchStarted; }, null, 10000, "P1 online match start");
  await waitFor(p2, () => { const s = JSON.parse(window.__korona_debug.getState()); return s.online && s.online.enabled && s.matchStarted; }, null, 10000, "P2 online match start");
  await p1.waitForTimeout(400);
  let s1 = await getState(p1);
  let s2 = await getState(p2);
  check(s1.phase === "aim" && s1.activeSeat === 0, "online match skips Teikkaus with South breaking");
  check(!(await p1.evaluate(() => !!document.querySelector("dialog.ngl-settings-dialog[open]"))), "dialog closes on match start");
  check(s1.online.localTurn && !s2.online.localTurn, "only P1 may shoot first");
  check(s2.status.startsWith("Waiting for Alice"), "P2 status: " + s2.status);
  check(s1.online.localSeat === 0 && s2.online.localSeat === 2, "seats S/N");
  check(s2.cameraAngle !== s1.cameraAngle, "perspective locked to each local seat");
  check(s1.online.boardHash === s2.online.boardHash, "initial boards identical");

  // Remote input is ignored: P2 cannot shoot on P1's turn.
  await p2.evaluate(() => window.__korona_debug.shoot(0, 0.9));
  await p2.waitForTimeout(300);
  check((await getState(p2)).shotCount === 0 && (await getState(p1)).shotCount === 0, "P2 cannot shoot on P1 turn");

  // Zero idle traffic, then throttled live aim preview (<= 5 Hz).
  const idle0 = await onlineStats(p1);
  await p1.waitForTimeout(2000);
  const idle1 = await onlineStats(p1);
  check(idle1.aimSent === idle0.aimSent, `idle aim traffic must be zero (sent ${idle1.aimSent - idle0.aimSent})`);
  {
    const st = await getState(p1);
    const [mx, my] = st.moloScreen;
    await p1.mouse.move(mx, my + 40);
    await p1.mouse.down();
    const tDrag = Date.now();
    let k = 0;
    while (Date.now() - tDrag < 2000) {
      k++;
      await p1.mouse.move(mx + Math.sin(k / 3) * 60, my + 80 + (k % 20) * 4);
      await p1.waitForTimeout(30);
    }
    const dragStats = await onlineStats(p1);
    const sent = dragStats.aimSent - idle1.aimSent;
    check(sent >= 3 && sent <= 11, `aim previews during 2 s drag: ${sent} (expect <=10 at 5 Hz)`);
    await p1.waitForTimeout(250);
    const s2aim = await getState(p2);
    check(s2aim.aimPower > 0.02, "P2 renders P1's live aim preview");
    await shot(p1, "desktop-light-p1-turn.png");
    await shot(p2, "desktop-light-p2-watch.png");
    await p1.keyboard.press("Escape");
    await p1.mouse.up();
    await p1.waitForTimeout(300);
    check((await getState(p1)).shotCount === 0, "cancelled drag did not shoot");
    notes.push(`aim previews in 2 s drag: ${sent}`);
  }

  s1 = await playTurn(p1, [p2], 0, 0);
  const after1 = await waitSameBoard([p1, p2]);
  check(after1[0].activeSeat === 2, "turn handed to North after P1");
  check(after1[1].online.localTurn === true, "P2 may now shoot");
  check(after1[1].online.drift === 0, `P2 local simulation drift-free (drift=${after1[1].online.drift}, syncs=${after1[1].online.syncs})`);
  check(after1[0].status.startsWith("Waiting for Bob"), "P1 waits for Bob: " + after1[0].status);

  await playTurn(p2, [p1], 2, 2);
  const after2 = await waitSameBoard([p1, p2]);
  check(after2[0].activeSeat === 0 && after2[0].online.localTurn, "turn back to P1");
  check(after2[0].online.drift === 0, `P1 local simulation drift-free (drift=${after2[0].online.drift})`);
  check(after2[0].online.rejected === 0 && after2[1].online.rejected === 0, "no rejected online events");
  const st1 = await onlineStats(p1);
  notes.push(`P1 traffic: ${JSON.stringify(st1)}`);

  // ---------------------------------------------------------------- 4. reconnect
  check(p2.url().includes("room=" + code), "P2 URL keeps ?room for reload");
  await p2.goto(`${base}&room=${code}`);
  await waitReady(p2);
  await waitFor(p2, () => { const s = JSON.parse(window.__korona_debug.getState()); return s.online && s.online.enabled && s.matchStarted; }, null, 12000, "P2 rejoin");
  const rec = await waitSameBoard([p1, p2]);
  check(rec[1].shotCount === after2[0].shotCount && rec[1].online.boardHash === after2[0].online.boardHash, "P2 resynced to identical state after reload");
  check(!(await p2.evaluate(() => !!document.querySelector("dialog.ngl-settings-dialog[open]"))), "rejoin goes straight to the board");
  // Match continues after reconnect.
  await playTurn(p1, [p2], 0, 4);
  const rec2 = await waitSameBoard([p1, p2]);
  check(rec2[0].shotCount > rec[0].shotCount, "match continues after reconnect");

  // Viewport/theme board screenshots from the live 2P match.
  await p2.setViewportSize({ width: 412, height: 915 });
  await p2.waitForTimeout(400);
  await shot(p2, "phone412-light-online-board.png");
  await p2.emulateMedia({ colorScheme: "dark" });
  await p2.waitForTimeout(400);
  await shot(p2, "phone412-dark-online-board.png");
  await p2.emulateMedia({ colorScheme: "light" });
  await p2.setViewportSize({ width: 820, height: 1180 });
  await p2.waitForTimeout(400);
  await shot(p2, "tablet-light-online-board.png");
  await p2.setViewportSize({ width: 1440, height: 900 });

  // ---------------------------------------------------------------- 5. viewport & theme sweep
  for (const vp of VIEWPORTS) {
    for (const scheme of ["light", "dark"]) {
      const label = `${vp.name}-${scheme}`;
      await p1.setViewportSize({ width: vp.width, height: vp.height });
      await p1.emulateMedia({ colorScheme: scheme });
      await p1.waitForTimeout(250);
      await shot(p1, `sweep-${label}-board.png`);
      const pillBox = await p1.locator("#k-online-pill").boundingBox();
      check(pillBox && pillBox.x >= 0 && pillBox.x + pillBox.width <= vp.width + 1, `${label}: online pill on-screen`);
      await openOnlineTab(p1);
      for (const e of await touchTargetsAndOverflow(p1, label + " lobby")) errors.push(e);
      await closeDialog(p1);
    }
  }
  await p1.setViewportSize({ width: 1440, height: 900 });
  await p1.emulateMedia({ colorScheme: "light" });

  // Signed-out sweep (fresh context) + login screenshots.
  for (const vp of VIEWPORTS) {
    for (const scheme of ["light", "dark"]) {
      const label = `${vp.name}-${scheme}-login`;
      const c = await mkCtx(vp, scheme);
      const pg = await c.newPage();
      watchConsole(pg, label);
      await pg.goto(base);
      await waitReady(pg);
      await openOnlineTab(pg);
      for (const e of await touchTargetsAndOverflow(pg, label)) errors.push(e);
      if (vp.name === "desktop" && scheme === "dark") await shot(pg, "desktop-dark-login.png");
      if (vp.name === "phone412") await shot(pg, `phone412-${scheme}-login.png`);
      await c.close();
    }
  }

  // Lobby screenshots at phone sizes (new room by Bob, viewed by Bob).
  await openOnlineTab(p2);
  await p2.locator("#k-ol-leave").click();
  await p2.waitForSelector(".k-ol-who", { timeout: 5000 });
  await waitFor(p2, () => JSON.parse(window.__korona_debug.getState()).online === null, null, 3000, "leaving restores local offline play");
  await waitFor(p1, () => document.querySelector("#k-online-pill") && !document.querySelector("#k-online-pill").hidden, null, 5000, "P1 still in room");

  // ---------------------------------------------------------------- 6. 4P + AI seat fill
  await openOnlineTab(p1);
  await p1.locator("#k-ol-leave").click();
  await p1.waitForSelector(".k-ol-who", { timeout: 5000 });
  await p1.locator(".k-online-slot button", { hasText: "4P FFA" }).click();
  await p1.locator(".k-online-slot button", { hasText: "Create Room" }).click();
  await p1.waitForSelector("#k-ol-room-code", { timeout: 10000 });
  const code4 = (await p1.locator("#k-ol-room-code").textContent()).trim();
  await p2.fill("#k-ol-join-code", code4.toLowerCase());
  await p2.locator(".k-ol-join-row button").click();
  await waitFor(p1, () => document.querySelector(".k-ol-seats") && document.querySelector(".k-ol-seats").textContent.includes("Bob"), null, 10000, "4P: P1 sees Bob");
  check((await p1.locator(".k-ol-seat").count()) === 4, "4P room has 4 seats");
  check((await p1.locator(".k-ol-seats").textContent()).includes("AI fills on start"), "empty seats labelled AI fill");
  await p2.setViewportSize({ width: 360, height: 780 });
  await p2.waitForTimeout(300);
  await shot(p2, "phone360-light-online-lobby.png");
  await p2.setViewportSize({ width: 412, height: 915 });
  await p2.emulateMedia({ colorScheme: "dark" });
  await p2.waitForTimeout(300);
  await shot(p2, "phone412-dark-lobby.png");
  await p2.emulateMedia({ colorScheme: "light" });
  await p2.setViewportSize({ width: 1440, height: 900 });

  await p1.locator("#k-ol-start").click();
  await waitFor(p2, () => { const s = JSON.parse(window.__korona_debug.getState()); return s.online && s.online.enabled && s.mode === "4p_ffa"; }, null, 10000, "4P start on P2");
  await p1.waitForTimeout(400);
  const q1 = await getState(p1);
  check(JSON.stringify(q1.online.aiSeats) === JSON.stringify([false, false, true, true]), "4P: N and E filled with AI: " + JSON.stringify(q1.online.aiSeats));
  check(q1.online.isHost && !(await getState(p2)).online.isHost, "P1 hosts AI");
  await playTurn(p1, [p2], 0, 1);
  await playTurn(p2, [p1], 1, 3);
  // AI seats (North, East) now play on the host; wait for the turn to come back to South.
  const tAi = Date.now();
  let aiShots = 0;
  let back = null;
  const startShots = (await getState(p1)).shotCount;
  while (Date.now() - tAi < 90000) {
    const a = await getState(p1);
    if (a.activeSeat === 0 && a.phase === "aim" && !a.online.waiting && a.shotCount > startShots) {
      back = await waitSameBoard([p1, p2]);
      break;
    }
    if (a.phase === "gameover") break;
    await sleep(300);
  }
  if (check(back, "AI turns completed and returned to South")) {
    aiShots = back[0].shotCount - startShots;
    check(aiShots >= 2, `AI fired at least 2 shots (got ${aiShots})`);
    check(back[1].online.drift === 0, `P2 drift-free across AI turns (drift=${back[1].online.drift})`);
    check(back[0].online.rejected === 0 && back[1].online.rejected === 0, "4P: no rejected events");
    notes.push(`4P AI shots: ${aiShots}`);
  }
  const p2stats = await onlineStats(p2);
  check(p2stats.aimRecv > 0, "P2 received AI/host aim previews");
  notes.push(`P2 traffic: ${JSON.stringify(p2stats)}`);

  await ctx1.close();
  await ctx2.close();
} catch (e) {
  errors.push("fatal: " + (e && e.stack ? e.stack : e));
} finally {
  if (browser) await browser.close();
  if (worker && worker.proc) {
    if (errors.length && worker.log) console.log("--- wrangler log tail ---\n" + worker.log().slice(-3000));
    worker.proc.kill();
  }
  server.close();
}

const realConsoleErrors = consoleErrors.filter((t) => !/favicon/i.test(t));
for (const e of realConsoleErrors) errors.push("console: " + e);
for (const n of notes) console.log("  · " + n);
console.log(`multiplayer-online: ${errors.length === 0 ? "PASS" : "FAIL"} in ${((Date.now() - t0) / 1000).toFixed(1)} s`);
for (const e of errors) console.log("  ✗ " + e);
process.exit(errors.length === 0 ? 0 : 1);
