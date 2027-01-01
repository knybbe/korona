// Menu readability: computed font weight, effective contrast (opacity + composited
// backgrounds) and font loading, in light and dark, Chromium and WebKit when available.
// SITE_DIR=site node tests/font-contrast.mjs   (or LIVE_URL=https://... to audit a deployment)
import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const ROOT = fs.existsSync(path.join(HERE, "..", "Cargo.toml")) ? path.resolve(HERE, "..") : path.resolve(HERE, "../..");
const SITE = process.env.SITE_DIR || path.join(ROOT, "site");
const OUT = process.env.OUT_DIR || "";
const LIVE = process.env.LIVE_URL || "";
const BROWSERS = (process.env.BROWSERS || "chromium,webkit").split(",");
const MIN_BODY_WEIGHT = 400, MIN_SMALL_WEIGHT = 500, SMALL_PX = 14;
const MIN_CONTRAST = 4.5, MIN_MUTED_CONTRAST = 7;
// Small paragraphs in full text colour are body copy (>= 400); heavier would rewrap them.
const BODY_COPY = new Set(["k-rule-body"]);

function loadPlaywright() {
  for (const c of [process.env.PW_PACKAGE, "/workspace/saaristo/tests/e2e/package.json", path.join(ROOT, "package.json")].filter(Boolean)) {
    try { return createRequire(c)("playwright"); } catch (_) {}
  }
  return createRequire(import.meta.url)("playwright");
}
const pw = loadPlaywright();

const mime = { ".html": "text/html", ".js": "application/javascript", ".wasm": "application/wasm", ".css": "text/css" };
function serve() {
  const server = http.createServer((req, res) => {
    const u = decodeURIComponent(req.url.split("?")[0]);
    const f = path.join(SITE, u === "/" ? "index.html" : u);
    if (!f.startsWith(SITE + path.sep) || !fs.existsSync(f) || !fs.statSync(f).isFile()) { res.writeHead(404); res.end(); return; }
    res.writeHead(200, { "Content-Type": mime[path.extname(f)] || "application/octet-stream" });
    fs.createReadStream(f).pipe(res);
  });
  return new Promise((r) => server.listen(0, "127.0.0.1", () => r(server)));
}

// Runs in the page: every visible text run in the open settings dialog.
function auditDom() {
  const parse = (s) => {
    const m = s.match(/rgba?\(([^)]+)\)/);
    if (!m) return null;
    const p = m[1].split(/[ ,/]+/).filter(Boolean).map(Number);
    return [p[0], p[1], p[2], p.length > 3 ? p[3] : 1];
  };
  const over = (top, bot) => [0, 1, 2].map((i) => top[i] * top[3] + bot[i] * (1 - top[3]));
  const lum = (c) => {
    const f = (v) => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; };
    return 0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2]);
  };
  const ratio = (a, b) => { const x = lum(a), y = lum(b); return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05); };
  const bgOf = (el) => {
    const layers = [];
    for (let n = el; n && n.nodeType === 1; n = n.parentElement) {
      const c = parse(getComputedStyle(n).backgroundColor);
      if (c && c[3] > 0) { layers.push(c); if (c[3] >= 1) break; }
    }
    let bg = [255, 255, 255];
    for (let i = layers.length - 1; i >= 0; i--) bg = over(layers[i], bg);
    return bg;
  };
  const dialog = document.querySelector("dialog[open]") || document.body;
  const probe = document.createElement("span");
  probe.style.color = "var(--ngl-text-muted)";
  dialog.appendChild(probe);
  const mutedColor = getComputedStyle(probe).color;
  probe.remove();
  const rows = [];
  const walker = document.createTreeWalker(dialog, NodeFilter.SHOW_TEXT);
  const seen = new Set();
  for (let t = walker.nextNode(); t; t = walker.nextNode()) {
    const el = t.parentElement;
    if (!t.textContent.trim() || seen.has(el)) continue;
    seen.add(el);
    const r = el.getBoundingClientRect();
    const cs = getComputedStyle(el);
    if (!r.width || !r.height || cs.visibility === "hidden" || el.closest("[hidden],.ngl-visually-hidden,.sr-only")) continue;
    if (el.closest(":disabled,[aria-disabled=true]")) continue;
    if (r.right < 0 || r.bottom < 0 || r.left > innerWidth || r.top > innerHeight) continue;
    let opacity = 1;
    for (let n = el; n && n.nodeType === 1; n = n.parentElement) opacity *= +getComputedStyle(n).opacity;
    const bg = bgOf(el);
    const fg = parse(cs.color);
    const shown = over([fg[0], fg[1], fg[2], fg[3] * opacity], bg);
    rows.push({
      text: t.textContent.trim().slice(0, 40),
      cls: el.className && typeof el.className === "string" ? el.className.split(" ")[0] : el.tagName.toLowerCase(),
      size: parseFloat(cs.fontSize),
      weight: +cs.fontWeight,
      family: cs.fontFamily,
      contrast: +ratio(shown, bg).toFixed(2),
      muted: cs.color === mutedColor,
      lines: Math.round(r.height / parseFloat(cs.lineHeight || cs.fontSize * 1.2) || 1),
      overflow: el.scrollWidth > el.clientWidth + 1 && cs.overflow !== "visible",
    });
  }
  return rows;
}

// Effective ink contrast of canvas text inside a CSS-px box: the strongest quartile of ink
// pixels (stroke cores, after antialiasing and opacity) against the box background; thin
// strokes never reach their nominal colour. Runs in the page.
async function inkContrast({ b64, box, dpr }) {
  const img = new Image();
  img.src = "data:image/png;base64," + b64;
  await img.decode();
  const [x, y, w, h] = box.map((v) => Math.round(v * dpr));
  const c = document.createElement("canvas");
  c.width = w; c.height = h;
  const g = c.getContext("2d");
  g.drawImage(img, x, y, w, h, 0, 0, w, h);
  const d = g.getImageData(0, 0, w, h).data;
  const f = (v) => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; };
  const ls = [];
  for (let i = 0; i < d.length; i += 4) ls.push(0.2126 * f(d[i]) + 0.7152 * f(d[i + 1]) + 0.0722 * f(d[i + 2]));
  ls.sort((a, b) => a - b);
  const bg = ls[Math.floor(ls.length * 0.5)];
  const cr = (a, b) => (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
  const ink = ls.map((l) => cr(l, bg)).filter((r) => r > 1.5).sort((a, b) => b - a);
  if (ink.length < 8) return 0;
  return +ink[Math.floor(ink.length / 4)].toFixed(2);
}

const profiles = {
  desktop: { viewport: { width: 1440, height: 900 }, deviceScaleFactor: 2 },
  phone: { viewport: { width: 412, height: 915 }, deviceScaleFactor: 2.625, isMobile: true, hasTouch: true },
};

// Canvas label boxes (CSS px) for the start menu at the profiles above.
const CANVAS_BOXES = {
  fortuna: {
    desktop: { "subtitle+version": [86, 266, 240, 18], "SELECT BOARD": [86, 289, 86, 15], "Square + Triangle": [96, 344, 92, 16], "Lusto Museum 150": [302, 344, 98, 16] },
    phone: { "subtitle+version": [24, 275, 240, 16], "SELECT BOARD": [24, 297, 86, 15], "Square + Triangle": [34, 352, 92, 15], "Lusto Museum 150": [218, 352, 98, 15] },
  },
  korona: { desktop: { "Teikkaus · 2P": [36, 29, 72, 15], "Your turn: place the molo": [417, 82, 140, 16] }, phone: {} },
};

const failures = [];
const report = [];
const server = LIVE ? null : await serve();
const base = LIVE || `http://127.0.0.1:${server.address().port}/`;

for (const bn of BROWSERS) {
  let browser;
  try { browser = await pw[bn].launch(); } catch (e) { console.log(`SKIP ${bn}: ${e.message.split("\n")[0]}`); continue; }
  for (const [pn, prof] of Object.entries(profiles)) {
    for (const scheme of ["light", "dark"]) {
      const tag = `${bn}/${pn}/${scheme}`;
      const ctx = await browser.newContext({ ...prof, colorScheme: scheme });
      const page = await ctx.newPage();
      const errors = [];
      page.on("pageerror", (e) => errors.push(e.message));
      page.on("console", (m) => { if (m.type() === "error" && /panic|font/i.test(m.text())) errors.push(m.text()); });
      await page.goto(base + (base.includes("?") ? "&" : "?") + "debug=1");
      await page.waitForFunction(() => !!window.wasm_exports, null, { timeout: 60000 });
      await page.waitForTimeout(2500);
      const game = await page.evaluate(() => (window.__korona_debug ? "korona" : "fortuna"));

      // Canvas text: Fortuna's start menu, Korona's HUD once its setup dialog is dismissed.
      const boxes = CANVAS_BOXES[game][pn];
      if (game === "korona" && Object.keys(boxes).length) { await page.keyboard.press("Escape"); await page.waitForTimeout(1500); }
      if (Object.keys(boxes).length && !(await page.evaluate(() => !!document.querySelector("dialog[open]")))) {
        const png = await page.screenshot();
        for (const [name, box] of Object.entries(boxes)) {
          const c = await page.evaluate(inkContrast, { b64: png.toString("base64"), box, dpr: prof.deviceScaleFactor });
          report.push({ tag, kind: "canvas", text: name, contrast: c });
          if (c < MIN_CONTRAST) failures.push(`${tag} canvas "${name}" effective contrast ${c} < ${MIN_CONTRAST}`);
        }
      }

      if (game === "fortuna") await page.evaluate(() => window.__fortuna_debug.openSettings());
      else await page.evaluate(() => { if (!document.querySelector("dialog[open]")) window.__korona_debug.openSetup(); });
      await page.waitForSelector("dialog[open] .ngl-tab");
      const fontsOk = await page.evaluate(async () => {
        await document.fonts.ready;
        const fam = getComputedStyle(document.querySelector("dialog[open]")).fontFamily;
        return { fam, check: document.fonts.check(`500 12px ${fam}`), failed: [...document.fonts].filter((f) => f.status === "error").map((f) => f.family) };
      });
      if (!fontsOk.check || fontsOk.failed.length) failures.push(`${tag} font not available: ${JSON.stringify(fontsOk)}`);
      if (errors.length) failures.push(`${tag} page errors: ${errors.join(" | ")}`);

      const tabs = await page.locator("dialog[open] .ngl-tab").count();
      for (let i = 0; i < tabs; i++) {
        const tab = page.locator("dialog[open] .ngl-tab").nth(i);
        const name = (await tab.textContent()).trim();
        await tab.click();
        await page.waitForTimeout(200);
        if (OUT) { fs.mkdirSync(OUT, { recursive: true }); await page.screenshot({ path: path.join(OUT, `${game}-${bn}-${pn}-${scheme}-${name}.png`) }); }
        for (const r of await page.evaluate(auditDom)) {
          report.push({ tag, tab: name, kind: "dom", ...r });
          const where = `${tag} [${name}] "${r.text}" (.${r.cls}, ${r.size}px)`;
          const minW = r.size < SMALL_PX && !BODY_COPY.has(r.cls) ? MIN_SMALL_WEIGHT : MIN_BODY_WEIGHT;
          if (r.weight < minW) failures.push(`${where} weight ${r.weight} < ${minW}`);
          if (r.contrast < MIN_CONTRAST) failures.push(`${where} contrast ${r.contrast} < ${MIN_CONTRAST}`);
          if (r.muted && r.size < SMALL_PX && r.contrast < MIN_MUTED_CONTRAST) failures.push(`${where} secondary contrast ${r.contrast} < ${MIN_MUTED_CONTRAST}`);
        }
      }
      await ctx.close();
    }
  }
  await browser.close();
}
server?.close();

if (process.env.REPORT) fs.writeFileSync(process.env.REPORT, JSON.stringify(report, null, 1));
const dom = report.filter((r) => r.kind === "dom");
for (const tag of [...new Set(report.map((r) => r.tag))]) {
  const rs = dom.filter((r) => r.tag === tag);
  const cv = report.filter((r) => r.tag === tag && r.kind === "canvas").map((r) => `${r.text}=${r.contrast}`).join(" ");
  if (!rs.length) continue;
  console.log(`${tag}: ${rs.length} runs, min weight ${Math.min(...rs.map((r) => r.weight))}, min contrast ${Math.min(...rs.map((r) => r.contrast))}, min small-secondary contrast ${Math.min(...rs.filter((r) => r.muted && r.size < SMALL_PX).map((r) => r.contrast))}${cv ? ", canvas " + cv : ""}`);
}
if (failures.length) {
  console.log(`FAIL ${failures.length} issue(s)`);
  for (const f of [...new Set(failures)].slice(0, 60)) console.log("  " + f);
  process.exit(1);
}
console.log("PASS font-contrast");
