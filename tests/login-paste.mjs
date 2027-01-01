// Korona v0.2.2 login paste regression: native paste into the Online sign-in fields and the
// room-code field on touch phones and desktop, plus the Paste buttons (granted, denied,
// unsupported, empty clipboard) and the no-scroll layout on short phones.
//
//   node tests/login-paste.mjs
//
// Env: SITE_DIR, PW_PACKAGE. WebKit iPhone emulation runs only if Playwright's WebKit is installed.
import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const SITE = process.env.SITE_DIR || path.join(ROOT, "site");
const WORKER = "http://127.0.0.1:9";

function loadPlaywright() {
  for (const c of [process.env.PW_PACKAGE, "/workspace/saaristo/tests/e2e/package.json", path.join(ROOT, "package.json")].filter(Boolean)) {
    try { return createRequire(c)("playwright"); } catch (_) {}
  }
  return createRequire(import.meta.url)("playwright");
}
const { chromium, webkit, devices } = loadPlaywright();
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
const base = "http://127.0.0.1:" + server.address().port + "/";
const FAKE_AUTH = JSON.stringify({ token: "t", label: "Tester", expiresAt: Date.now() + 864e5 });

let passed = 0;
const failures = [];
function check(cond, msg) {
  if (cond) passed++;
  else { failures.push(msg); console.log("FAIL " + msg); }
}

async function openOnline(browser, ctxOpts, { grant = false, auth = null, init = null } = {}) {
  const ctx = await browser.newContext({ deviceScaleFactor: 1, ...ctxOpts });
  if (grant) await ctx.grantPermissions(["clipboard-read", "clipboard-write"], { origin: base });
  if (auth) await ctx.addInitScript(a => localStorage.setItem("korona:online:auth", a), auth);
  if (init) await ctx.addInitScript(init);
  const page = await ctx.newPage();
  const logins = [];
  page.on("pageerror", e => failures.push("pageerror: " + e.message));
  await page.route(WORKER + "/**", r => {
    if (r.request().url().includes("/auth/login")) logins.push(r.request().url());
    return r.abort();
  });
  await page.goto(base + "?debug=1&worker=" + encodeURIComponent(WORKER));
  await page.waitForFunction(() => document.getElementById("load")?.classList.contains("done"), null, { timeout: 30000 });
  await page.waitForTimeout(300);
  if (!(await page.locator("dialog.ngl-settings-dialog[open]").count())) {
    await page.keyboard.press("Escape");
    await page.waitForSelector("dialog.ngl-settings-dialog[open]");
  }
  await page.locator('dialog button[role="tab"]').filter({ hasText: /^Online$/ }).click();
  await page.waitForSelector(auth ? "#k-ol-join-code" : "#k-ol-email");
  return { ctx, page, logins };
}

// Dispatch cancelable paste/touch/contextmenu events on each field and report whether any
// page handler (including the game's window listeners) canceled them.
function probeDefaults(page, ids) {
  return page.evaluate((ids) => {
    const out = {};
    for (const id of ids) {
      const i = document.getElementById(id);
      const dt = new DataTransfer();
      dt.setData("text/plain", "x");
      const evs = [
        new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true }),
        new MouseEvent("contextmenu", { bubbles: true, cancelable: true }),
        new PointerEvent("pointerdown", { bubbles: true, cancelable: true, pointerType: "touch" }),
      ];
      if (typeof TouchEvent === "function") {
        try {
          const t = new Touch({ identifier: 1, target: i, clientX: 5, clientY: 5 });
          evs.push(new TouchEvent("touchstart", { bubbles: true, cancelable: true, touches: [t], changedTouches: [t] }));
          evs.push(new TouchEvent("touchend", { bubbles: true, cancelable: true, touches: [], changedTouches: [t] }));
        } catch (_) {}
      }
      const cs = getComputedStyle(i);
      out[id] = {
        prevented: evs.filter(e => (i.dispatchEvent(e), e.defaultPrevented)).map(e => e.type),
        userSelect: cs.userSelect || cs.webkitUserSelect,
        callout: cs.webkitTouchCallout || "",
        readOnly: i.readOnly,
      };
    }
    return out;
  }, ids);
}

async function checkDefaults(label, page, ids) {
  const res = await probeDefaults(page, ids);
  for (const id of ids) {
    const r = res[id];
    check(r.prevented.length === 0, `${label}: #${id} defaults canceled: ${r.prevented.join(",")}`);
    check(r.userSelect !== "none", `${label}: #${id} user-select is none`);
    check(r.callout !== "none", `${label}: #${id} -webkit-touch-callout is none`);
    check(!r.readOnly, `${label}: #${id} is readonly`);
  }
  const canvasTouch = await page.evaluate(() => {
    const c = document.getElementById("glcanvas");
    const t = new Touch({ identifier: 2, target: c, clientX: 50, clientY: 50 });
    const e = new TouchEvent("touchstart", { bubbles: true, cancelable: true, touches: [t], changedTouches: [t] });
    c.dispatchEvent(e);
    c.dispatchEvent(new TouchEvent("touchend", { bubbles: true, cancelable: true, touches: [], changedTouches: [t] }));
    return e.defaultPrevented;
  }).catch(() => null);
  if (canvasTouch !== null) check(canvasTouch === true, `${label}: canvas touchstart default should still be canceled for gestures`);
}

// Real keyboard paste from the system clipboard (Chromium).
async function nativePaste(label, page, id, text, expected = text) {
  await page.evaluate(t => navigator.clipboard.writeText(t), text);
  await page.locator("#" + id).fill("");
  await page.locator("#" + id).focus();
  await page.keyboard.press("ControlOrMeta+V");
  check((await page.inputValue("#" + id)) === expected, `${label}: native paste into #${id} gave ${JSON.stringify(await page.inputValue("#" + id))}`);
}

async function layoutCheck(label, page) {
  const m = await page.evaluate(() => {
    const body = document.querySelector("dialog.ngl-settings-dialog .ngl-settings-body");
    const issues = [];
    if (body.scrollHeight > body.clientHeight) issues.push("vertical scroll " + body.scrollHeight + "/" + body.clientHeight);
    if (document.documentElement.scrollWidth > document.documentElement.clientWidth + 1) issues.push("page horizontal overflow");
    for (const id of ["k-ol-email", "k-ol-code"]) {
      const input = document.getElementById(id);
      const b = input.parentElement.querySelector(".k-ol-paste");
      if (!b) { issues.push("no paste button for " + id); continue; }
      const ir = input.getBoundingClientRect(), br = b.getBoundingClientRect();
      const row = input.parentElement.getBoundingClientRect();
      if (br.left < ir.right) issues.push(id + " button overlaps input");
      if (Math.abs(br.top - ir.top) > 1 || Math.abs(br.bottom - ir.bottom) > 1) issues.push(id + " button not aligned");
      if (br.right > row.right + 0.5 || ir.left < row.left - 0.5) issues.push(id + " row overflow");
      if (br.width < 44) issues.push(id + " button width " + br.width);
      const cx = br.left + br.width / 2, cy = br.top + br.height / 2;
      for (const y of [cy - 21.5, cy + 21.5]) {
        const hit = document.elementFromPoint(cx, y);
        if (hit !== b && !b.contains(hit)) issues.push(id + " hit area < 44px tall at y=" + Math.round(y));
      }
      if (ir.width < 120) issues.push(id + " input too narrow " + ir.width);
    }
    return issues;
  });
  check(m.length === 0, `${label}: layout ${m.join("; ")}`);
}

async function phoneSuite(browser, name, ctxOpts, { clipboardApi = true } = {}) {
  const L = name;
  // Native paste and touch defaults on the sign-in fields.
  {
    const { ctx, page } = await openOnline(browser, ctxOpts, { grant: clipboardApi });
    await checkDefaults(L + " signed-out", page, ["k-ol-email", "k-ol-code"]);
    if (clipboardApi) {
      await nativePaste(L, page, "k-ol-email", "kim@example.com");
      await nativePaste(L, page, "k-ol-code", "s3cret-Code");
    }
    const box = await page.locator("#k-ol-email").boundingBox();
    await page.touchscreen.tap(box.x + 20, box.y + box.height / 2);
    check(await page.evaluate(() => document.activeElement?.id === "k-ol-email"), `${L}: tapping email does not focus it`);
    await layoutCheck(L + " 360x780", page);
    await ctx.close();
  }
  // Room-code field (signed-in picker) shares the same root cause.
  {
    const { ctx, page } = await openOnline(browser, ctxOpts, { grant: clipboardApi, auth: FAKE_AUTH });
    await checkDefaults(L + " picker", page, ["k-ol-join-code"]);
    if (clipboardApi) await nativePaste(L, page, "k-ol-join-code", "abcd", "ABCD");
    await ctx.close();
  }
  // Button path with a resolving readText (as after accepting iOS's Paste prompt).
  {
    const { ctx, page, logins } = await openOnline(browser, ctxOpts, {
      init: () => {
        Object.defineProperty(Navigator.prototype, "clipboard", { configurable: true, get: () => ({
          readText: () => { window.__reads = (window.__reads || 0) + 1; return Promise.resolve(" ios@example.com "); },
        }) });
      },
    });
    await page.getByRole("button", { name: "Paste email" }).tap();
    await page.waitForTimeout(150);
    check((await page.inputValue("#k-ol-email")) === "ios@example.com", `${L} stub: paste button email gave ${JSON.stringify(await page.inputValue("#k-ol-email"))}`);
    check((await page.evaluate(() => window.__reads)) === 1, `${L} stub: readText not called once`);
    check(logins.length === 0, `${L} stub: auto-submitted`);
    await ctx.close();
  }
  if (!clipboardApi) return;
  // Paste buttons with the clipboard granted.
  {
    const { ctx, page, logins } = await openOnline(browser, ctxOpts, { grant: true });
    const inputs = await page.evaluate(() => {
      window.__inputs = [];
      for (const id of ["k-ol-email", "k-ol-code"]) document.getElementById(id).addEventListener("input", () => window.__inputs.push(id));
      return true;
    });
    check(inputs, L + ": listeners");
    await page.evaluate(() => navigator.clipboard.writeText("  kim@example.com \n"));
    await page.getByRole("button", { name: "Paste email" }).tap();
    await page.waitForTimeout(150);
    check((await page.inputValue("#k-ol-email")) === "kim@example.com", `${L}: paste button email gave ${JSON.stringify(await page.inputValue("#k-ol-email"))}`);
    await page.evaluate(() => navigator.clipboard.writeText("\tCODE-42 "));
    await page.getByRole("button", { name: "Paste access code" }).tap();
    await page.waitForTimeout(150);
    check((await page.inputValue("#k-ol-code")) === "CODE-42", `${L}: paste button code gave ${JSON.stringify(await page.inputValue("#k-ol-code"))}`);
    check(JSON.stringify(await page.evaluate(() => window.__inputs)) === '["k-ol-email","k-ol-code"]', `${L}: paste button must fire input events`);
    check(await page.locator(".k-ol-paste-hint").isHidden(), `${L}: hint shown after successful paste`);
    check(logins.length === 0, `${L}: paste button auto-submitted`);
    check(await page.locator("#k-ol-email").evaluate(e => e.form && e.form.contains(document.querySelector(".k-ol-paste"))), `${L}: button outside form`);
    // Empty clipboard keeps existing content.
    await page.evaluate(() => navigator.clipboard.writeText("   "));
    await page.getByRole("button", { name: "Paste email" }).tap();
    await page.waitForTimeout(150);
    check((await page.inputValue("#k-ol-email")) === "kim@example.com", `${L}: empty clipboard overwrote email`);
    check(await page.locator(".k-ol-paste-hint").isVisible(), `${L}: no hint on empty clipboard`);
    for (const [w, h] of [[360, 580], [390, 600], [412, 660], [360, 640]]) {
      for (const scheme of ["light", "dark"]) {
        await page.setViewportSize({ width: w, height: h });
        await page.emulateMedia({ colorScheme: scheme });
        await page.waitForTimeout(120);
        await layoutCheck(`${L} ${w}x${h} ${scheme} with hint`, page);
      }
    }
    await ctx.close();
  }
  // Denied and unsupported clipboard: hint, field unchanged.
  const stubs = {
    denied: () => {
      Object.defineProperty(Navigator.prototype, "clipboard", { configurable: true, get: () => ({
        readText: () => Promise.reject(new DOMException("denied", "NotAllowedError")),
        writeText: () => Promise.reject(new DOMException("denied", "NotAllowedError")),
      }) });
    },
    unsupported: () => { Object.defineProperty(Navigator.prototype, "clipboard", { configurable: true, get: () => undefined }); },
    "no-permission": null,
  };
  for (const [kind, init] of Object.entries(stubs)) {
    if (kind === "no-permission" && browser.browserType().name() !== "chromium") continue;
    const { ctx, page, logins } = await openOnline(browser, ctxOpts, { init });
    await page.locator("#k-ol-code").fill("keepme");
    await page.getByRole("button", { name: "Paste access code" }).tap();
    await page.waitForTimeout(250);
    check((await page.inputValue("#k-ol-code")) === "keepme", `${L} ${kind}: field overwritten`);
    const hint = (await page.locator(".k-ol-paste-hint").isVisible()) ? await page.locator(".k-ol-paste-hint").textContent() : "";
    check(/Long-press/.test(hint), `${L} ${kind}: expected long-press hint, got ${JSON.stringify(hint)}`);
    check(logins.length === 0, `${L} ${kind}: auto-submitted`);
    await ctx.close();
  }
}

try {
  const cr = await chromium.launch({ args: ["--use-gl=swiftshader", "--enable-webgl", "--ignore-gpu-blocklist"] });
  await phoneSuite(cr, "android-chromium", {
    viewport: { width: 360, height: 780 }, hasTouch: true, isMobile: true,
    userAgent: devices["Pixel 5"].userAgent,
  });
  // Desktop keyboard paste.
  {
    const { ctx, page } = await openOnline(cr, { viewport: { width: 1440, height: 900 } }, { grant: true });
    await nativePaste("desktop", page, "k-ol-email", "kim@example.com");
    await nativePaste("desktop", page, "k-ol-code", "desk-Code");
    await checkDefaults("desktop", page, ["k-ol-email", "k-ol-code"]);
    await page.locator("#k-ol-code").fill("keep");
    await page.evaluate(() => navigator.clipboard.writeText(""));
    await page.getByRole("button", { name: "Paste access code" }).click();
    await page.waitForTimeout(150);
    check((await page.inputValue("#k-ol-code")) === "keep", "desktop: empty clipboard overwrote code");
    await ctx.close();
    const d = await openOnline(cr, { viewport: { width: 1440, height: 900 } }, {
      init: () => { Object.defineProperty(Navigator.prototype, "clipboard", { configurable: true, get: () => undefined }); },
    });
    await d.page.getByRole("button", { name: "Paste email" }).click();
    await d.page.waitForTimeout(150);
    check(/Ctrl\+V/.test(await d.page.locator(".k-ol-paste-hint").textContent()), "desktop: expected Ctrl+V hint");
    await d.ctx.close();
  }
  // Canvas keeps its own clipboard paste handling.
  {
    const { ctx, page } = await openOnline(cr, { viewport: { width: 800, height: 600 } });
    const prevented = await page.evaluate(() => {
      const c = document.getElementById("glcanvas");
      const dt = new DataTransfer();
      dt.setData("text/plain", "x");
      const e = new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true });
      c.dispatchEvent(e);
      return e.defaultPrevented;
    });
    check(prevented, "canvas: paste should still go to the game handler");
    await ctx.close();
  }
  await cr.close();

  let wk = null;
  try { wk = await webkit.launch(); } catch (e) { console.log("SKIP webkit iPhone emulation: " + e.message.split("\n")[0]); }
  if (wk) {
    const { viewport, userAgent, deviceScaleFactor, isMobile, hasTouch } = devices["iPhone 13"];
    await phoneSuite(wk, "webkit-iphone", { viewport, userAgent, deviceScaleFactor, isMobile, hasTouch }, { clipboardApi: false });
    await wk.close();
  }
} catch (e) {
  failures.push("exception: " + (e.stack || e.message));
} finally {
  server.close();
}

console.log(`login-paste: ${passed} passed, ${failures.length} failed`);
if (failures.length) {
  for (const f of failures) console.log("  - " + f);
  process.exit(1);
}
