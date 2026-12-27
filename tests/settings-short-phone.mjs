import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const SITE = process.env.SITE_DIR || path.join(ROOT, "site");
const OUT = process.env.OUT_DIR || path.join(ROOT, "qa-screenshots-v021");
const WORKER = "https://korona-edge.knybbe.workers.dev";
const secret = (process.env.CITY_BAKE_ACCESS_CODE || "").trim();
if (!secret) throw new Error("CITY_BAKE_ACCESS_CODE is required");
fs.mkdirSync(OUT, { recursive: true });

function loadPlaywright() {
  for (const c of [process.env.PW_PACKAGE, "/workspace/saaristo/tests/e2e/package.json", path.join(ROOT, "package.json")].filter(Boolean)) {
    try { return createRequire(c)("playwright"); } catch (_) {}
  }
  return createRequire(import.meta.url)("playwright");
}
const { chromium } = loadPlaywright();
const mime = { ".html": "text/html", ".js": "application/javascript", ".wasm": "application/wasm", ".css": "text/css" };
const server = http.createServer((req, res) => {
  const u = decodeURIComponent(req.url.split("?")[0]);
  const f = path.join(SITE, u === "/" ? "index.html" : u);
  if (!f.startsWith(SITE + path.sep) || !fs.existsSync(f) || !fs.statSync(f).isFile()) {
    res.writeHead(404); res.end(); return;
  }
  res.writeHead(200, { "Content-Type": mime[path.extname(f)] || "application/octet-stream" });
  fs.createReadStream(f).pipe(res);
});
await new Promise(r => server.listen(0, "127.0.0.1", r));
const base = (process.env.LIVE_URL || ("http://127.0.0.1:" + server.address().port + "/")).replace(/\/?$/, "/");

const errors = [];
const results = [];
const D = "dialog.ngl-settings-dialog";
const shots = {
  "360x580-light-game-2p": "phone360x580-light-game-2p.png",
  "360x580-dark-game-4p-ffa": "phone360x580-dark-game-4p.png",
  "360x580-light-online-home": "phone360x580-light-online-home.png",
  "360x580-dark-online-lobby": "phone360x580-dark-online-lobby.png",
  "390x600-light-online-home": "phone390x600-light-online-home.png",
  "390x600-dark-online-login": "phone390x600-dark-online-login.png",
  "360x580-light-controls": "phone360x580-light-controls.png",
  "360x580-light-display": "phone360x580-light-display.png",
};

const viewports = [
  { name: "360x580", width: 360, height: 580, mobile: true },
  { name: "390x600", width: 390, height: 600, mobile: true },
  { name: "412x660", width: 412, height: 660, mobile: true },
];
if (process.env.FULL_MATRIX === "1") {
  viewports.push(
    { name: "844x390", width: 844, height: 390, mobile: true },
    { name: "820x1180", width: 820, height: 1180, mobile: true },
    { name: "1440x900", width: 1440, height: 900, mobile: false },
  );
}

let browser;
let auth = null;
const pages = [];

async function openTab(page, name) {
  if (!(await page.locator(D + "[open]").count())) {
    await page.keyboard.press("Escape");
    await page.waitForSelector(D + "[open]");
  }
  await page.locator(D + ' button[role="tab"]').filter({ hasText: new RegExp("^" + name + "$") }).click();
  await page.waitForTimeout(120);
}

async function measure(page, vp, scheme, state, extra = false) {
  await page.waitForTimeout(100);
  const key = vp.name + "-" + scheme + "-" + state;
  const m = await page.evaluate(() => {
    const d = document.querySelector("dialog.ngl-settings-dialog");
    const body = d.querySelector(".ngl-settings-body");
    const panel = d.querySelector(".ngl-tabpanel:not([hidden])");
    const br = body.getBoundingClientRect();
    const issues = [];
    const vw = document.documentElement.clientWidth;
    const vh = window.innerHeight;
    for (const e of [d, body, panel, ...panel.querySelectorAll("*")]) {
      if (!e.checkVisibility()) continue;
      if (e.scrollHeight > e.clientHeight + (e === body || e === d ? 0 : 1) &&
          (e === body || e === d || ["auto", "scroll"].includes(getComputedStyle(e).overflowY))) {
        issues.push("vertical scroll " + e.className + " " + e.scrollHeight + "/" + e.clientHeight);
      }
      if (e.scrollWidth > e.clientWidth + 1 && e.clientWidth > 1 &&
          !e.classList.contains("k-ol-create-title")) {
        const cs = getComputedStyle(e);
        if (["auto", "scroll", "hidden", "clip"].includes(cs.overflowX) || e.matches("button")) {
          issues.push("horizontal overflow " + e.className + " " + e.scrollWidth + "/" + e.clientWidth + " " + e.textContent.trim().slice(0, 50));
        }
      }
    }
    const controls = [...panel.querySelectorAll("button,input")].filter(e => e.checkVisibility());
    const rects = [];
    for (const e of controls) {
      const r = e.getBoundingClientRect();
      const label = (e.textContent || e.getAttribute("aria-label") || e.id || e.tagName).trim();
      if (r.width < 1 || r.height < 1) issues.push("invisible control " + label);
      if (r.top < br.top - 0.5 || r.bottom > br.bottom + 0.5 || r.bottom > vh + 0.5 || r.left < -0.5 || r.right > vw + 0.5)
        issues.push("control clipped " + label + " [" + Math.round(r.top) + ".." + Math.round(r.bottom) + "]");
      const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
      if (!e.disabled && (!hit || (hit !== e && !e.contains(hit)))) issues.push("control covered " + label);
      rects.push({ r, label });
    }
    for (let i = 0; i < rects.length; i++) {
      for (let j = i + 1; j < rects.length; j++) {
        const a = rects[i].r, b = rects[j].r;
        const w = Math.min(a.right, b.right) - Math.max(a.left, b.left);
        const h = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
        if (w > 1 && h > 1) issues.push("overlap " + rects[i].label + " / " + rects[j].label);
      }
    }
    const walker = document.createTreeWalker(panel, NodeFilter.SHOW_TEXT);
    const texts = [];
    while (walker.nextNode()) {
      const n = walker.currentNode;
      if (!n.textContent.trim()) continue;
      const parent = n.parentElement;
      if (!parent.checkVisibility() || parent.closest(".k-ol-create-title,.sr-only")) continue;
      const range = document.createRange();
      range.selectNodeContents(n);
      for (const r of range.getClientRects()) {
        if (!r.width || !r.height) continue;
        const label = n.textContent.trim();
        if (r.top < br.top - 1 || r.bottom > br.bottom + 1 || r.left < -1 || r.right > vw + 1)
          issues.push("text clipped " + label);
        const button = parent.closest("button");
        if (button) {
          const b = button.getBoundingClientRect();
          if (r.left < b.left - 1 || r.right > b.right + 1 || r.top < b.top - 1 || r.bottom > b.bottom + 1)
            issues.push("button text clipped " + label);
        }
        texts.push({ r, label, parent });
      }
    }
    for (let i = 0; i < texts.length; i++) {
      for (let j = i + 1; j < texts.length; j++) {
        if (texts[i].parent === texts[j].parent) continue;
        const a = texts[i].r, b = texts[j].r;
        const w = Math.min(a.right, b.right) - Math.max(a.left, b.left);
        const h = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
        if (w > 2 && h > 3) issues.push("text overlap " + texts[i].label + " / " + texts[j].label);
      }
    }
    if (document.documentElement.scrollWidth > vw + 1) issues.push("page horizontal overflow");
    return { scrollHeight: body.scrollHeight, clientHeight: body.clientHeight, issues: [...new Set(issues)] };
  });
  const strict = vp.width <= 640 && vp.height <= 700;
  results.push({ key, ...m, strict });
  console.log(key + " " + m.scrollHeight + "/" + m.clientHeight + (m.issues.length ? " ISSUES: " + m.issues.join("; ") : ""));
  if (strict) for (const issue of m.issues) errors.push(key + ": " + issue);
  if (shots[key] && !extra) await page.screenshot({ path: path.join(OUT, shots[key]) });
  else if (!strict) await page.screenshot({ path: path.join(OUT, key + ".png") });
}

async function leave(page) {
  if (await page.locator("#k-ol-leave").count()) {
    await openTab(page, "Online");
    await page.locator("#k-ol-leave").click();
    await page.waitForSelector(".k-ol-who");
    await page.waitForTimeout(200);
  }
}

try {
  browser = await chromium.launch({ args: ["--use-gl=swiftshader", "--enable-webgl", "--ignore-gpu-blocklist"] });

  async function makePage(mobile, storedAuth = null) {
    const ctx = await browser.newContext({
      viewport: { width: 360, height: 580 }, deviceScaleFactor: 1,
      hasTouch: mobile, isMobile: mobile, colorScheme: "light",
    });
    if (storedAuth) await ctx.addInitScript(a => localStorage.setItem("korona:online:auth", a), storedAuth);
    const page = await ctx.newPage();
    page.on("pageerror", e => errors.push("pageerror: " + e.message));
    page.on("console", m => { if (m.type() === "error") errors.push("console: " + m.text()); });
    await page.goto(base + "?debug=1&worker=" + encodeURIComponent(WORKER));
    await page.waitForFunction(() => document.getElementById("load")?.classList.contains("done"), null, { timeout: 30000 });
    await page.waitForTimeout(300);
    return page;
  }

  async function setView(page, vp, scheme) {
    await page.setViewportSize({ width: vp.width, height: vp.height });
    await page.emulateMedia({ colorScheme: scheme });
    await page.waitForTimeout(150);
  }

  for (const mobile of [true, false]) {
    const group = viewports.filter(v => v.mobile === mobile);
    if (!group.length) continue;
    const guest = await makePage(mobile);
    const page = await makePage(mobile);
    pages.push(page);
    await openTab(page, "Online");

    if (!auth) {
      await page.fill("#k-ol-email", process.env.KORONA_EMAIL || "kim.nyberg@gmail.com");
      await page.fill("#k-ol-code", secret);
      await page.locator(".k-online-slot button[type=submit]", { hasText: "Sign In" }).click();
      await page.waitForSelector(".k-ol-who", { timeout: 15000 });
      auth = await page.evaluate(() => localStorage.getItem("korona:online:auth"));
    } else {
      await page.evaluate(a => localStorage.setItem("korona:online:auth", a), auth);
      await page.reload();
      await page.waitForFunction(() => document.getElementById("load")?.classList.contains("done"), null, { timeout: 30000 });
      await page.waitForTimeout(300);
      await openTab(page, "Online");
      await page.waitForSelector(".k-ol-who", { timeout: 15000 });
    }
    await page.waitForFunction(() => window.__korona_online?._state.roomsLoaded, null, { timeout: 15000 });

    const host = await makePage(mobile, auth);
    pages.push(host);
    await openTab(host, "Online");
    await host.locator(".k-online-slot button", { hasText: /^4P Partners$/ }).click();
    await host.locator(".k-online-slot button", { hasText: /^Create Room$/ }).click();
    await host.waitForFunction(() => document.querySelectorAll(".k-ol-seat").length === 4, null, { timeout: 15000 });
    const hostCode = (await host.locator("#k-ol-room-code").textContent()).trim();

    for (const vp of group) {
      for (const scheme of ["light", "dark"]) {
        await Promise.all([guest, page, host].map(p => setView(p, vp, scheme)));
        const check = state => measure(page, vp, scheme, state);

        await openTab(page, "Game");
        await page.locator(".k-game-slot button", { hasText: /^2P$/ }).click();
        await page.waitForTimeout(150);
        await check("game-2p");

        if (!(await page.locator(".k-apply-note").isVisible())) {
          await page.locator(".k-actions-row .ngl-btn-primary").click();
          await page.waitForTimeout(250);
          await openTab(page, "Game");
        }
        await check("game-2p-started");
        await page.locator(".k-game-slot button", { hasText: /^4P FFA$/ }).click();
        await page.waitForTimeout(150);
        await check("game-4p-ffa");
        await page.locator(".k-game-slot button", { hasText: /^4P Partners$/ }).click();
        await page.waitForTimeout(150);
        await check("game-4p-partners");
        if (vp.width <= 640 && vp.height <= 700) {
          const cols = await page.locator(".k-seats").evaluate(e => getComputedStyle(e).gridTemplateColumns.split(" ").length);
          if (cols !== 2) errors.push(vp.name + ": 4P seats are not a 2x2 grid");
        }
        for (const tab of ["Controls", "Audio", "Display"]) {
          await openTab(page, tab);
          await check(tab.toLowerCase());
        }

        await openTab(guest, "Online");
        await guest.waitForSelector("#k-ol-email");
        await measure(guest, vp, scheme, "online-login");

        await openTab(page, "Online");
        await page.locator(".k-ol-list-head button", { hasText: "Refresh" }).click();
        await page.waitForFunction(code => [...document.querySelectorAll(".k-ol-room-info strong")].some(e => e.textContent === code), hostCode, { timeout: 15000 });
        await check("online-home");

        if (vp.width <= 640 && vp.height <= 700) {
          const many = Array.from({ length: 8 }, (_, i) => ({
            code: ["ABCD","EFGH","JKLM","NPQR","STUV","WXYZ","2345","6789"][i],
            hostName: i === 1 ? "Alexandra" : "Kim",
            mode: i % 2 ? "4p_partners" : "2p",
            humanCount: 1, maxSeats: i % 2 ? 4 : 2,
          }));
          await page.route(WORKER + "/rooms", route => route.request().method() === "GET"
            ? route.fulfill({ status: 200, contentType: "application/json", headers: { "Access-Control-Allow-Origin": "*" }, body: JSON.stringify({ ok: true, rooms: many }) })
            : route.continue());
          await page.locator(".k-ol-list-head button", { hasText: "Refresh" }).click();
          await page.waitForSelector(".k-ol-pager:not([hidden])");
          await check("online-home-many");
          if (vp.name === "360x580" && scheme === "light") await page.screenshot({ path: path.join(OUT, "phone360x580-light-online-many.png") });
          const seen = new Set();
          for (;;) {
            for (const c of await page.locator(".k-ol-room-info strong").allTextContents()) seen.add(c);
            const next = page.getByRole("button", { name: "Next rooms" });
            if (await next.isDisabled()) break;
            await next.click();
          }
          if (seen.size !== many.length) errors.push(vp.name + ": pagination did not expose all rooms");
          await page.fill("#k-ol-join-code", "!");
          await page.locator(".k-ol-join-row button").click();
          await check("online-home-error");
          await page.unroute(WORKER + "/rooms");
          await page.locator(".k-ol-list-head button", { hasText: "Refresh" }).click();
          await page.waitForFunction(() => !document.querySelector(".k-ol-pager") || document.querySelector(".k-ol-pager").hidden || document.querySelector(".k-ol-room-info strong")?.textContent !== "ABCD");
        }

        await page.locator(".k-online-slot button", { hasText: /^4P FFA$/ }).click();
        await page.locator(".k-online-slot button", { hasText: /^Create Room$/ }).click();
        await page.waitForFunction(() => document.querySelectorAll(".k-ol-seat").length === 4, null, { timeout: 15000 });
        await check("online-lobby");
        await leave(page);
      }
    }
    await leave(host);
    await leave(page);
    await Promise.all([guest.context().close(), page.context().close(), host.context().close()]);
    pages.length = 0;
  }
} catch (e) {
  errors.push(String(e && e.message || e).split(secret).join("[redacted]"));
} finally {
  for (const p of pages) { try { await leave(p); } catch (_) {} }
  if (browser) await browser.close();
  server.close();
}

fs.writeFileSync(path.join(OUT, "results.json"), JSON.stringify({ results, errors }, null, 2));
if (errors.length) {
  console.error("FAIL\n" + errors.join("\n"));
  process.exitCode = 1;
} else console.log("PASS " + results.length + " settings checks");
