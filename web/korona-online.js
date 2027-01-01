// Korona online multiplayer client (v0.2.0).
// All WebSocket, fetch, auth, room lobby, and JSON handling lives here; the Rust/WASM side
// only receives tiny shot payloads + compact settled snapshots through a C-ABI bridge.
// Local offline play never touches this module beyond mounting the Online tab.

const AUTH_KEY = "korona:online:auth";
const PID_KEY = "korona:online:pid";
const DEFAULT_WORKER = "https://korona-edge.knybbe.workers.dev";
const CODE_RE = /^[ABCDEFGHJKLMNPQRSTUVWXYZ23456789]{4}$/;
const MODE_INDEX = { "2p": 0, "4p_partners": 1, "4p_ffa": 2 };
const MODE_LABEL = { "2p": "2P", "4p_partners": "4P Partners", "4p_ffa": "4P FFA" };
const AI_LABELS = ["Easy", "Casual", "Normal", "Hard", "Expert"];
const EMIT_AIM = 1, EMIT_SHOT = 2, EMIT_SETTLED = 3;
const NO_RECONNECT_CODES = new Set([1000, 4001, 4004, 4009]);
const PASTE_ICON =
  '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false">' +
  '<rect x="8" y="2" width="8" height="4" rx="1"/><path d="M16 4h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2"/></svg>';

function el(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

function btn(label, cls, onClick) {
  const b = el("button", cls || "ngl-btn ngl-btn-secondary", label);
  b.type = "button";
  if (onClick) b.addEventListener("click", onClick);
  return b;
}

function normalizeCode(raw) {
  const s = String(raw || "").toUpperCase().replace(/[^A-Z0-9]/g, "").slice(0, 4);
  return s;
}

function readJson(key) {
  try {
    const raw = localStorage.getItem(key);
    return raw ? JSON.parse(raw) : null;
  } catch {
    return null;
  }
}

function resolveWorkerUrl(params) {
  const q = params.get("worker");
  let url = "";
  if (q && /^https?:\/\//.test(q)) url = q;
  else if (typeof window.__KORONA_WORKER_URL === "string" && window.__KORONA_WORKER_URL) url = window.__KORONA_WORKER_URL;
  else url = DEFAULT_WORKER;
  return url.replace(/\/+$/, "");
}

function playerId() {
  let pid = "";
  try {
    pid = localStorage.getItem(PID_KEY) || "";
  } catch {}
  if (!/^[A-Za-z0-9_-]{8,64}$/.test(pid)) {
    const bytes = crypto.getRandomValues(new Uint8Array(12));
    pid = Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
    try {
      localStorage.setItem(PID_KEY, pid);
    } catch {}
  }
  return pid;
}

export function createKoronaOnline(opts) {
  const params = new URLSearchParams(location.search);
  const workerUrl = resolveWorkerUrl(params);
  const wsBase = workerUrl.replace(/^http/, "ws");
  const settings = opts.settings;
  const pid = playerId();

  const st = {
    auth: loadAuth(),
    room: null, // last room_state / welcome / match_start payload
    ws: null,
    wsState: "idle", // idle | connecting | open | reconnecting
    wantCode: "",
    intentionalClose: false,
    reconnectDelay: 1000,
    reconnectTimer: 0,
    pingTimer: 0,
    matchActive: false,
    matchSeed: null,
    lastAiMask: -1,
    lastHost: null,
    lastNames: "",
    outbox: [],
    busy: false,
    signInError: "",
    roomError: "",
    rooms: [],
    roomsLoaded: false,
    copied: false,
    create: { mode: "2p", physics: "realistic", ai: 2 },
    pendingJoin: CODE_RE.test(normalizeCode(params.get("room"))) ? normalizeCode(params.get("room")) : "",
    wasmReady: false,
    stats: { aimSent: 0, aimRecv: 0, shotSent: 0, shotRecv: 0, settledSent: 0, settledRecv: 0, bytesSent: 0 },
  };

  let refs = null;
  const pill = el("div", "k-online-pill");
  pill.id = "k-online-pill";
  pill.setAttribute("role", "status");
  pill.setAttribute("aria-live", "polite");
  pill.hidden = true;
  const pillDot = el("span", "k-online-dot");
  pillDot.setAttribute("aria-hidden", "true");
  const pillText = el("span", "k-online-pill-text");
  pill.append(pillDot, pillText);
  document.body.appendChild(pill);

  // ------------------------------------------------------------------ auth

  function loadAuth() {
    const a = readJson(AUTH_KEY);
    if (!a || typeof a.token !== "string" || typeof a.label !== "string") return null;
    if (typeof a.expiresAt !== "number" || a.expiresAt <= Date.now() + 60_000) {
      try {
        localStorage.removeItem(AUTH_KEY);
      } catch {}
      return null;
    }
    return { token: a.token, label: a.label, expiresAt: a.expiresAt };
  }

  function saveAuth(a) {
    st.auth = a;
    try {
      if (a) localStorage.setItem(AUTH_KEY, JSON.stringify({ token: a.token, label: a.label, expiresAt: a.expiresAt }));
      else localStorage.removeItem(AUTH_KEY);
    } catch {}
  }

  async function api(path, init) {
    const headers = { "Content-Type": "application/json" };
    if (st.auth) headers.Authorization = "Bearer " + st.auth.token;
    const res = await fetch(workerUrl + path, { ...init, headers: { ...headers, ...((init && init.headers) || {}) } });
    let data = null;
    try {
      data = await res.json();
    } catch {}
    return { status: res.status, data: data || {} };
  }

  async function signIn(email, code) {
    if (st.busy) return;
    email = String(email || "").trim();
    code = String(code || "").trim();
    if (!email || !email.includes("@") || !code) {
      st.signInError = "Enter your email and access code.";
      render();
      return;
    }
    st.busy = true;
    st.signInError = "";
    render();
    try {
      const { status, data } = await api("/auth/login", { method: "POST", body: JSON.stringify({ email, code }) });
      if (status === 200 && data.ok && data.token) {
        saveAuth({ token: data.token, label: data.label || "Player", expiresAt: Number(data.expiresAt) || Date.now() + 6 * 864e5 });
        st.signInError = "";
        if (refs && refs.codeInput) refs.codeInput.value = "";
        st.busy = false;
        render();
        if (st.pendingJoin) joinRoom(st.pendingJoin);
        else refreshRooms();
        return;
      }
      st.signInError = data.error || (status === 429 ? "Too many failed attempts. Try again later." : "Sign-in failed. Try again.");
    } catch {
      st.signInError = "Could not reach the Korona server. Check your connection.";
    }
    st.busy = false;
    render();
  }

  function signOut() {
    leaveRoom();
    saveAuth(null);
    st.rooms = [];
    st.roomsLoaded = false;
    render();
  }

  async function verifySession() {
    if (!st.auth) return;
    try {
      const { status } = await api("/auth/me", { method: "GET" });
      if (status === 401) {
        saveAuth(null);
        render();
      }
    } catch {}
  }

  // ------------------------------------------------------------------ rooms

  async function refreshRooms() {
    if (!st.auth) return;
    try {
      const { status, data } = await api("/rooms", { method: "GET" });
      if (status === 401) {
        saveAuth(null);
      } else if (data.ok) {
        st.rooms = Array.isArray(data.rooms) ? data.rooms : [];
      }
    } catch {}
    st.roomsLoaded = true;
    render();
  }

  async function createRoom() {
    if (st.busy || !st.auth) return;
    st.busy = true;
    st.roomError = "";
    render();
    try {
      const body = {
        mode: st.create.mode,
        physics: st.create.physics,
        ai_level: st.create.ai,
        is_public: true,
        player_id: pid,
      };
      const { status, data } = await api("/rooms", { method: "POST", body: JSON.stringify(body) });
      st.busy = false;
      if (status === 401) {
        saveAuth(null);
        render();
        return;
      }
      if (data.ok && data.code) {
        joinRoom(data.code);
        return;
      }
      st.roomError = data.error || "Could not create a room.";
    } catch {
      st.busy = false;
      st.roomError = "Could not reach the Korona server.";
    }
    render();
  }

  function setUrlRoom(code) {
    try {
      const u = new URL(location.href);
      if (code) u.searchParams.set("room", code);
      else u.searchParams.delete("room");
      history.replaceState(history.state, "", u.toString());
    } catch {}
  }

  function inviteLink(code) {
    const u = new URL(location.origin + location.pathname);
    u.searchParams.set("room", code);
    // Keep local-testing overrides so invite links work against `wrangler dev`.
    for (const k of ["worker", "debug"]) {
      const v = params.get(k);
      if (v) u.searchParams.set(k, v);
    }
    return u.toString();
  }

  function joinRoom(rawCode) {
    const code = normalizeCode(rawCode);
    if (!CODE_RE.test(code)) {
      st.roomError = "Room codes are 4 letters or numbers.";
      render();
      return;
    }
    if (!st.auth) {
      st.pendingJoin = code;
      render();
      return;
    }
    if (st.room && st.room.code === code && st.wsState !== "idle") return;
    if (st.ws) closeSocket(true);
    st.pendingJoin = "";
    st.roomError = "";
    st.wantCode = code;
    st.room = { code, status: "connecting", seats: [], hostSeat: -1, you: -1, config: null };
    setUrlRoom(code);
    connect();
    render();
  }

  function leaveRoom() {
    if (st.ws && st.ws.readyState === 1) {
      try {
        st.ws.send(JSON.stringify({ t: "leave" }));
      } catch {}
    }
    closeSocket(true);
    st.wantCode = "";
    st.room = null;
    st.outbox = [];
    setUrlRoom("");
    stopWasmMatch();
    updatePill();
    render();
  }

  // ------------------------------------------------------------------ socket

  function connect() {
    if (!st.auth || !st.wantCode) return;
    clearTimeout(st.reconnectTimer);
    st.intentionalClose = false;
    st.wsState = st.wsState === "reconnecting" ? "reconnecting" : "connecting";
    const url = `${wsBase}/ws?room=${encodeURIComponent(st.wantCode)}&token=${encodeURIComponent(st.auth.token)}&pid=${encodeURIComponent(pid)}`;
    let ws;
    try {
      ws = new WebSocket(url);
    } catch {
      scheduleReconnect();
      return;
    }
    st.ws = ws;
    ws.onopen = () => {
      if (st.ws !== ws) return;
      st.wsState = "open";
      st.reconnectDelay = 1000;
      clearInterval(st.pingTimer);
      st.pingTimer = setInterval(() => {
        if (ws.readyState === 1) ws.send("ping");
      }, 25_000);
      updatePill();
    };
    ws.onmessage = (ev) => {
      if (st.ws !== ws) return;
      if (typeof ev.data !== "string" || ev.data === "pong") return;
      let msg;
      try {
        msg = JSON.parse(ev.data);
      } catch {
        return;
      }
      onMessage(msg);
    };
    ws.onclose = (ev) => {
      if (st.ws !== ws) return;
      clearInterval(st.pingTimer);
      st.ws = null;
      if (st.intentionalClose || NO_RECONNECT_CODES.has(ev.code)) {
        st.wsState = "idle";
        if (ev.code === 4001) st.roomError = "This room was opened in another tab.";
        updatePill();
        render();
        return;
      }
      scheduleReconnect();
    };
    ws.onerror = () => {};
    updatePill();
  }

  function scheduleReconnect() {
    if (!st.wantCode) return;
    st.wsState = "reconnecting";
    clearTimeout(st.reconnectTimer);
    st.reconnectTimer = setTimeout(connect, st.reconnectDelay);
    st.reconnectDelay = Math.min(10_000, st.reconnectDelay * 2);
    updatePill();
    render();
  }

  function closeSocket(intentional) {
    st.intentionalClose = intentional;
    clearTimeout(st.reconnectTimer);
    clearInterval(st.pingTimer);
    const ws = st.ws;
    st.ws = null;
    st.wsState = "idle";
    if (ws) {
      try {
        ws.close(1000, "bye");
      } catch {}
    }
  }

  function send(msg, queueIfOffline) {
    if (st.ws && st.ws.readyState === 1) {
      const data = JSON.stringify(msg);
      st.ws.send(data);
      st.stats.bytesSent += data.length;
      if (msg.t === "aim") st.stats.aimSent++;
      else if (msg.t === "shot") st.stats.shotSent++;
      else if (msg.t === "settled") st.stats.settledSent++;
      return true;
    }
    if (queueIfOffline && st.outbox.length < 8) st.outbox.push(msg);
    return false;
  }

  function flushOutbox() {
    const q = st.outbox;
    st.outbox = [];
    for (const m of q) send(m, true);
  }

  function onMessage(msg) {
    switch (msg.t) {
      case "welcome": {
        st.room = msg;
        st.roomError = "";
        if (msg.status === "playing" || msg.status === "finished") {
          if (st.matchActive && st.matchSeed === msg.seed) {
            syncWasmRoster(msg);
            if (msg.lastSnapshot) applySnapshot(msg.lastSnapshot);
          } else {
            startWasmMatch(msg);
          }
        } else if (st.matchActive) {
          stopWasmMatch();
        }
        flushOutbox();
        break;
      }
      case "room_state":
        st.room = { ...msg, lastSnapshot: undefined };
        if (st.matchActive) syncWasmRoster(msg);
        break;
      case "match_start":
        st.room = msg;
        startWasmMatch(msg);
        break;
      case "aim":
        st.stats.aimRecv++;
        if (st.matchActive) call("korona_online_remote_aim", msg.seat | 0, +msg.x, +msg.a, +msg.p);
        break;
      case "shot":
        st.stats.shotRecv++;
        if (st.room) st.room.activeSeat = msg.seat;
        if (st.matchActive) call("korona_online_remote_shot", msg.seat | 0, +msg.x, +msg.a, +msg.p);
        break;
      case "settled":
        st.stats.settledRecv++;
        if (st.room && typeof msg.activeSeat === "number") st.room.activeSeat = msg.activeSeat;
        if (st.matchActive && typeof msg.snap === "string") applySnapshot(msg.snap);
        break;
      case "error":
        st.roomError = msg.error || "Room error";
        if (msg.code === "not_found" || msg.code === "full" || msg.code === "in_progress") {
          st.wantCode = "";
          st.room = null;
          setUrlRoom("");
        }
        break;
      default:
        return;
    }
    updatePill();
    render();
  }

  // ------------------------------------------------------------------ wasm bridge

  function wasm() {
    return window.wasm_exports || null;
  }

  function call(name, ...args) {
    const w = wasm();
    if (w && typeof w[name] === "function") {
      w[name](...args);
      return true;
    }
    return false;
  }

  function passString(fnName, text) {
    const w = wasm();
    if (!w || typeof w[fnName] !== "function" || typeof w.korona_alloc !== "function") return;
    const bytes = new TextEncoder().encode(text);
    if (bytes.length === 0) {
      w[fnName](0, 0);
      return;
    }
    if (bytes.length > 65536) return;
    const ptr = w.korona_alloc(bytes.length);
    if (!ptr) return;
    // Re-read the buffer after alloc: memory may have grown.
    new Uint8Array(window.wasm_memory.buffer, ptr, bytes.length).set(bytes);
    w[fnName](ptr, bytes.length);
  }

  function aiMask(room) {
    let m = 0;
    (room.seats || []).forEach((s, i) => {
      if (s.kind === "ai") m |= 1 << i;
    });
    return m;
  }

  function seatNames(room) {
    return (room.seats || []).map((s) => (s.kind === "ai" ? "AI" : s.name || "Player")).join("\n");
  }

  function startWasmMatch(room) {
    const cfg = room.config || {};
    const isHost = room.hostSeat === room.you;
    const ok = call(
      "korona_online_start",
      room.you | 0,
      MODE_INDEX[cfg.mode] || 0,
      cfg.physics === "forgiving" ? 1 : 0,
      Number.isInteger(cfg.ai_level) ? cfg.ai_level : 2,
      isHost ? 1 : 0,
      aiMask(room) >>> 0,
      (room.seed >>> 0) || 1
    );
    if (!ok) return;
    st.matchActive = true;
    st.matchSeed = room.seed;
    st.lastAiMask = aiMask(room);
    st.lastHost = isHost;
    st.lastNames = seatNames(room);
    passString("korona_online_set_names", st.lastNames);
    if (room.lastSnapshot) applySnapshot(room.lastSnapshot);
    if (typeof opts.onMatchStarted === "function") opts.onMatchStarted();
  }

  function syncWasmRoster(room) {
    const mask = aiMask(room);
    const isHost = room.hostSeat === room.you;
    if (mask !== st.lastAiMask || isHost !== st.lastHost) {
      st.lastAiMask = mask;
      st.lastHost = isHost;
      call("korona_online_set_ai_mask", mask >>> 0, isHost ? 1 : 0);
    }
    const names = seatNames(room);
    if (names !== st.lastNames) {
      st.lastNames = names;
      passString("korona_online_set_names", names);
    }
  }

  function applySnapshot(snap) {
    passString("korona_online_apply_snapshot", snap);
  }

  function stopWasmMatch() {
    if (!st.matchActive) return;
    st.matchActive = false;
    st.matchSeed = null;
    call("korona_online_stop");
    if (typeof opts.onMatchStopped === "function") opts.onMatchStopped();
  }

  // Called from the `korona_online_emit` WASM import.
  function handleEmit(kind, a, b, c, text) {
    if (!st.matchActive || !st.room) return;
    if (kind === EMIT_AIM) {
      send({ t: "aim", x: a, a: b, p: c }, false);
    } else if (kind === EMIT_SHOT) {
      send({ t: "shot", x: a, a: b, p: c, seat: st.room.activeSeat }, true);
    } else if (kind === EMIT_SETTLED && text) {
      send({ t: "settled", snap: text }, true);
    }
  }

  // ------------------------------------------------------------------ HUD pill

  function updatePill() {
    const room = st.room;
    const show = !!room && st.wsState !== "idle";
    pill.hidden = !show;
    if (!show) return;
    const humans = (room.seats || []).filter((s) => s.kind === "human");
    const online = humans.filter((s) => s.connected).length;
    let text;
    if (st.wsState === "reconnecting") text = `${room.code} · Reconnecting…`;
    else if (st.wsState === "connecting") text = `${room.code} · Connecting…`;
    else text = `${room.code} · ${online} online`;
    pill.dataset.state = st.wsState;
    pillText.textContent = text;
  }

  // ------------------------------------------------------------------ UI

  function seg(items, activeId, onPick, cls, label) {
    const wrap = el("div", cls || "ngl-segmented");
    wrap.setAttribute("role", "group");
    if (label) wrap.setAttribute("aria-label", label);
    for (const it of items) {
      const b = btn(it.label, "ngl-segment-btn", () => onPick(it.id));
      const on = it.id === activeId;
      b.classList.toggle("is-active", on);
      b.setAttribute("aria-pressed", on ? "true" : "false");
      wrap.appendChild(b);
    }
    return wrap;
  }

  function field(labelText, input, id, onPaste) {
    const wrap = el("div", "k-ol-field");
    const lab = el("label", "ngl-setting-name", labelText);
    lab.htmlFor = id;
    input.id = id;
    input.className = "k-ol-input";
    if (!onPaste) {
      wrap.append(lab, input);
      return wrap;
    }
    const row = el("div", "k-ol-input-row");
    const paste = btn("", "ngl-btn ngl-btn-secondary k-ol-paste", () => pasteInto(input, onPaste));
    paste.setAttribute("aria-label", "Paste " + labelText.toLowerCase());
    paste.title = "Paste";
    paste.innerHTML = PASTE_ICON;
    row.append(input, paste);
    wrap.append(lab, row);
    return wrap;
  }

  function pasteInto(input, onHint) {
    const clip = navigator.clipboard;
    let read;
    try {
      read = clip && typeof clip.readText === "function" ? clip.readText() : Promise.reject(new Error("unsupported"));
    } catch (e) {
      read = Promise.reject(e);
    }
    read.then((raw) => {
      const text = String(raw || "").trim();
      if (!text) {
        onHint("Clipboard is empty.");
        return;
      }
      input.value = text;
      input.dispatchEvent(new Event("input", { bubbles: true }));
      onHint("");
    }, () => {
      onHint(coarsePointer.matches
        ? "Clipboard access was blocked. Long-press the field and choose Paste."
        : "Clipboard access was blocked. Click the field and press Ctrl+V (\u2318V on Mac).");
    });
  }

  function buildSignedOut(root) {
    const g = el("div", "ngl-group k-ol-group");
    const h = el("h2", "k-ol-title", "Sign in with your City Bake account");
    const d = el("p", "ngl-setting-desc", "Use the same email and access code as City Bake.");
    const form = el("form", "k-ol-form");
    form.noValidate = true;
    const email = document.createElement("input");
    email.type = "email";
    email.autocomplete = "email";
    email.inputMode = "email";
    email.spellcheck = false;
    email.autocapitalize = "off";
    email.placeholder = "you@example.com";
    const code = document.createElement("input");
    code.type = "password";
    code.autocomplete = "current-password";
    code.placeholder = "Access code";
    const err = el("p", "k-ol-error");
    err.setAttribute("role", "alert");
    err.id = "k-ol-signin-error";
    email.setAttribute("aria-describedby", err.id);
    code.setAttribute("aria-describedby", err.id);
    const hint = el("p", "ngl-setting-desc k-ol-paste-hint");
    hint.setAttribute("aria-live", "polite");
    hint.hidden = true;
    const setHint = (t) => {
      hint.textContent = t;
      hint.hidden = !t;
    };
    const submit = btn("Sign In", "ngl-btn ngl-btn-primary k-ol-wide");
    submit.type = "submit";
    form.append(field("Email", email, "k-ol-email", setHint), field("Access code", code, "k-ol-code", setHint), hint, err, submit);
    form.addEventListener("submit", (e) => {
      e.preventDefault();
      signIn(email.value, code.value);
    });
    const note = el("p", "ngl-setting-desc k-ol-note", "Local games on this device never need an account.");
    if (st.pendingJoin) {
      const inv = el("p", "k-ol-invite", `Invited to room ${st.pendingJoin}. Sign in to join.`);
      g.append(h, d, inv, form, note);
    } else {
      g.append(h, d, form, note);
    }
    root.appendChild(g);
    refs = { view: "signedout", err, submit, email, code };
  }

  function buildPicker(root) {
    const badge = el("div", "ngl-group k-ol-badge-row");
    const who = el("div", "k-ol-who");
    const dot = el("span", "k-online-dot");
    dot.setAttribute("aria-hidden", "true");
    const whoText = el("span", "", "Signed in as ");
    const whoName = el("strong", "", st.auth.label);
    whoText.appendChild(whoName);
    who.append(dot, whoText);
    badge.append(who, btn("Sign Out", "ngl-btn ngl-btn-secondary k-ol-small", signOut));

    const create = el("div", "ngl-group k-ol-group k-ol-create");
    create.append(el("div", "ngl-setting-name k-ol-create-title", "Create Room"));
    const modeSeg = seg(
      [
        { id: "2p", label: "2P" },
        { id: "4p_partners", label: "4P Partners" },
        { id: "4p_ffa", label: "4P FFA" },
      ],
      st.create.mode,
      (id) => {
        st.create.mode = id;
        rebuild();
      },
      "k-seg-3",
      "Online mode"
    );
    const physSeg = seg(
      [
        { id: "realistic", label: "Realistic" },
        { id: "forgiving", label: "Forgiving" },
      ],
      st.create.physics,
      (id) => {
        st.create.physics = id;
        rebuild();
      },
      "k-seg-2",
      "Online physics"
    );
    const aiSeg = seg(
      AI_LABELS.map((l, i) => ({ id: i, label: l })),
      st.create.ai,
      (id) => {
        st.create.ai = id;
        rebuild();
      },
      "k-seg-5",
      "AI for empty seats"
    );
    const aiTitle = el("div", "k-ol-sub", "AI for empty seats");
    const createBtn = btn("Create Room", "ngl-btn ngl-btn-primary k-ol-wide", createRoom);
    create.append(modeSeg, physSeg, aiTitle, aiSeg, createBtn);

    const join = el("div", "ngl-group k-ol-group k-ol-join");
    join.append(el("div", "ngl-setting-name", "Join by Code"));
    const jrow = el("form", "k-ol-join-row");
    jrow.noValidate = true;
    const codeInput = document.createElement("input");
    codeInput.className = "k-ol-input k-ol-code-input";
    codeInput.id = "k-ol-join-code";
    codeInput.maxLength = 4;
    codeInput.autocomplete = "off";
    codeInput.autocapitalize = "characters";
    codeInput.spellcheck = false;
    codeInput.placeholder = "ABCD";
    codeInput.setAttribute("aria-label", "Room code");
    codeInput.value = st.pendingJoin || "";
    codeInput.addEventListener("input", () => {
      const v = normalizeCode(codeInput.value);
      if (v !== codeInput.value) codeInput.value = v;
    });
    const joinBtn = btn("Join", "ngl-btn ngl-btn-primary");
    joinBtn.type = "submit";
    jrow.append(codeInput, joinBtn);
    jrow.addEventListener("submit", (e) => {
      e.preventDefault();
      joinRoom(codeInput.value);
    });
    const err = el("p", "k-ol-error");
    err.setAttribute("role", "alert");
    join.append(jrow, err);

    const list = el("div", "ngl-group k-ol-group");
    const head = el("div", "k-ol-list-head");
    const pager = el("div", "k-ol-pager");
    const pageLabel = el("span", "k-ol-page-label");
    pageLabel.setAttribute("aria-live", "polite");
    const prev = btn("‹", "ngl-btn ngl-btn-secondary", () => { roomPage--; render(); });
    const next = btn("›", "ngl-btn ngl-btn-secondary", () => { roomPage++; render(); });
    prev.setAttribute("aria-label", "Previous rooms");
    next.setAttribute("aria-label", "Next rooms");
    pager.append(prev, pageLabel, next);
    pager.hidden = true;
    head.append(el("div", "ngl-setting-name", "Open Rooms"), pager, btn("Refresh", "ngl-btn ngl-btn-secondary k-ol-small", refreshRooms));
    const ul = el("ul", "k-ol-rooms");
    ul.setAttribute("aria-label", "Open rooms");
    list.append(head, ul);

    root.append(badge, create, join, list);
    refs = { view: "picker", err, ul, codeInput, createBtn, pager, pageLabel, prev, next };
  }

  function seatRow(room, s) {
    const li = el("li", "k-ol-seat");
    const dot = el("span", "k-online-dot");
    dot.dataset.on = s.kind === "empty" ? "empty" : s.connected ? "1" : "0";
    dot.setAttribute("aria-hidden", "true");
    const name = el("span", "k-ol-seat-name");
    let label;
    if (s.kind === "empty") label = room.status === "lobby" ? "Open seat · AI fills on start" : "Open";
    else if (s.kind === "ai") label = `AI (${AI_LABELS[(room.config && room.config.ai_level) | 0] || "Normal"})`;
    else label = s.name;
    name.textContent = label;
    li.append(dot, name);
    const tags = el("span", "k-ol-tags");
    if (s.host) tags.appendChild(el("span", "k-ol-tag k-ol-tag-host", "Host"));
    if (s.index === room.you) tags.appendChild(el("span", "k-ol-tag", "You"));
    if (s.kind === "human" && !s.connected) tags.appendChild(el("span", "k-ol-tag k-ol-tag-off", "Offline"));
    li.appendChild(tags);
    const isHost = room.hostSeat === room.you;
    if (isHost && s.kind === "human" && !s.connected && room.status !== "lobby") {
      li.appendChild(
        btn("Let AI Take Over", "ngl-btn ngl-btn-secondary k-ol-small", () => send({ t: "takeover_ai", seat: s.index }, false))
      );
    }
    const seatName = s.kind === "human" ? s.name : s.kind === "ai" ? "AI" : "Open seat";
    li.setAttribute("aria-label", `Seat ${s.index + 1}: ${seatName}${s.host ? ", host" : ""}${s.kind === "human" && !s.connected ? ", offline" : ""}`);
    return li;
  }

  function buildLobby(root) {
    const room = st.room;
    const head = el("div", "ngl-group k-ol-group");
    const codeRow = el("div", "k-ol-code-row");
    const codeBox = el("div", "k-ol-room-code");
    const codeLabel = el("span", "ngl-setting-desc", "Room code");
    const codeVal = el("strong", "k-ol-room-code-val", room.code);
    codeVal.id = "k-ol-room-code";
    codeBox.append(codeLabel, codeVal);
    const copyBtn = btn(st.copied ? "Link Copied" : "Copy Invite Link", "ngl-btn ngl-btn-secondary", copyInvite);
    copyBtn.id = "k-ol-copy";
    codeRow.append(codeBox, copyBtn);
    const cfg = room.config;
    const summary = el(
      "p",
      "ngl-setting-desc",
      cfg
        ? `${MODE_LABEL[cfg.mode] || cfg.mode} · ${cfg.physics === "forgiving" ? "Forgiving" : "Realistic"} · AI ${AI_LABELS[cfg.ai_level | 0] || "Normal"}`
        : st.wsState === "reconnecting"
          ? "Reconnecting…"
          : "Connecting…"
    );
    head.append(codeRow, summary);

    const seatsG = el("div", "ngl-group k-ol-group");
    seatsG.append(el("div", "ngl-setting-name", "Players"));
    const ul = el("ul", "k-ol-seats");
    ul.setAttribute("aria-label", "Seats");
    for (const s of room.seats || []) ul.appendChild(seatRow(room, s));
    seatsG.appendChild(ul);

    const actions = el("div", "k-ol-actions");
    const isHost = room.hostSeat === room.you && room.you >= 0;
    let status = "";
    if (room.status === "lobby") {
      if (isHost) {
        const startBtn = btn("Start Match", "ngl-btn ngl-btn-primary", () => send({ t: "start_match" }, false));
        startBtn.id = "k-ol-start";
        actions.appendChild(startBtn);
      } else {
        status = "Waiting for host to start…";
      }
    } else if (room.status === "playing") {
      const back = btn("Back to Board", "ngl-btn ngl-btn-primary", () => settings.close());
      back.id = "k-ol-back";
      actions.appendChild(back);
      status = "Match in progress.";
    } else if (room.status === "finished") {
      if (isHost) {
        const re = btn("Rematch", "ngl-btn ngl-btn-primary", () => send({ t: "rematch" }, false));
        re.id = "k-ol-rematch";
        actions.appendChild(re);
      } else {
        status = "Match finished. Waiting for host to rematch…";
      }
    }
    const leave = btn("Leave Room", "ngl-btn ngl-btn-secondary", leaveRoom);
    leave.id = "k-ol-leave";
    actions.appendChild(leave);
    const statusEl = el("p", "ngl-setting-desc k-ol-status", status);
    statusEl.setAttribute("aria-live", "polite");
    statusEl.hidden = !status;
    const err = el("p", "k-ol-error");
    err.setAttribute("role", "alert");
    root.append(head, seatsG, statusEl, err, actions);
    refs = { view: "lobby", err };
  }

  async function copyInvite() {
    const link = st.room ? inviteLink(st.room.code) : "";
    if (!link) return;
    let ok = false;
    try {
      await navigator.clipboard.writeText(link);
      ok = true;
    } catch {
      try {
        const ta = document.createElement("textarea");
        ta.value = link;
        ta.setAttribute("readonly", "");
        ta.style.position = "fixed";
        ta.style.opacity = "0";
        document.body.appendChild(ta);
        ta.select();
        ok = document.execCommand("copy");
        ta.remove();
      } catch {}
    }
    window.__korona_last_invite = link;
    st.copied = ok;
    rebuild();
    setTimeout(() => {
      st.copied = false;
      rebuild();
    }, 2200);
  }

  function currentView() {
    if (!st.auth) return "signedout";
    if (st.room) return "lobby";
    return "picker";
  }

  let slotRoot = null;
  let lastViewKey = "";
  let roomPage = 0;
  const coarsePointer = window.matchMedia("(pointer: coarse)");
  const compactRooms = window.matchMedia("(max-width: 640px) and (max-height: 700px), (min-height: 701px)");
  window.addEventListener("resize", () => {
    if (refs && refs.view === "picker") render();
  });

  function viewKey() {
    const v = currentView();
    if (v !== "lobby") return v;
    const r = st.room;
    return JSON.stringify([v, r.code, r.status, r.seats, r.hostSeat, r.you, r.config, st.copied, st.wsState]);
  }

  function rebuild() {
    lastViewKey = "";
    render();
  }

  function render() {
    if (!slotRoot) return;
    const key = viewKey() + (currentView() === "picker" ? JSON.stringify(st.create) : "");
    if (key !== lastViewKey) {
      lastViewKey = key;
      const keepEmail = refs && refs.email ? refs.email.value : "";
      const keepCode = refs && refs.codeInput ? refs.codeInput.value : "";
      slotRoot.textContent = "";
      const v = currentView();
      if (v === "signedout") buildSignedOut(slotRoot);
      else if (v === "picker") buildPicker(slotRoot);
      else buildLobby(slotRoot);
      if (refs.email && keepEmail) refs.email.value = keepEmail;
      if (refs.codeInput && keepCode) refs.codeInput.value = keepCode;
    }
    if (refs.view === "signedout") {
      refs.err.textContent = st.signInError;
      refs.err.hidden = !st.signInError;
      refs.submit.disabled = st.busy;
      refs.submit.textContent = st.busy ? "Signing In…" : "Sign In";
    } else if (refs.view === "picker") {
      refs.err.textContent = st.roomError;
      refs.err.hidden = !st.roomError;
      refs.createBtn.disabled = st.busy;
      refs.ul.textContent = "";
      if (!st.rooms.length) {
        refs.ul.appendChild(el("li", "k-ol-empty", st.roomsLoaded ? "No open rooms right now." : "Loading…"));
      }
      let visibleRooms = st.rooms;
      let pages = 1;
      if (compactRooms.matches) {
        let size = window.innerHeight <= 620 ? 3 : window.innerHeight <= 700 ? 4 : 3;
        if (st.roomError) size--;
        pages = Math.max(1, Math.ceil(st.rooms.length / size));
        roomPage = Math.max(0, Math.min(roomPage, pages - 1));
        visibleRooms = st.rooms.slice(roomPage * size, (roomPage + 1) * size);
      } else {
        roomPage = 0;
      }
      refs.pager.hidden = pages <= 1;
      refs.pageLabel.textContent = (roomPage + 1) + "/" + pages;
      refs.prev.disabled = roomPage === 0;
      refs.next.disabled = roomPage >= pages - 1;
      for (const r of visibleRooms) {
        const li = el("li", "k-ol-room");
        const info = el("span", "k-ol-room-info");
        info.append(el("strong", "", r.code), el("span", "", ` ${r.hostName} · ${MODE_LABEL[r.mode] || r.mode} · ${r.humanCount}/${r.maxSeats}`));
        li.append(info, btn("Join", "ngl-btn ngl-btn-secondary k-ol-small", () => joinRoom(r.code)));
        refs.ul.appendChild(li);
      }
    } else if (refs.view === "lobby") {
      refs.err.textContent = st.roomError;
      refs.err.hidden = !st.roomError;
    }
  }

  let verified = false;

  function mountSlot(container) {
    slotRoot = el("div", "k-online-slot");
    container.appendChild(slotRoot);
    render();
    // Zero network traffic until the Online tab is actually opened (offline play untouched).
    const attach = () => {
      const panel = container.closest(".ngl-tabpanel");
      if (panel && typeof MutationObserver === "function") {
        const mo = new MutationObserver(() => {
          if (!panel.hidden) onTabShown();
        });
        mo.observe(panel, { attributes: true, attributeFilter: ["hidden"] });
        if (!panel.hidden) onTabShown();
      }
    };
    if (container.closest(".ngl-tabpanel")) attach();
    else queueMicrotask(attach);
  }

  function onWasmReady() {
    st.wasmReady = true;
    if (st.pendingJoin && st.auth) joinRoom(st.pendingJoin);
  }

  function onTabShown() {
    if (!st.auth) return;
    if (!verified) {
      verified = true;
      verifySession();
    }
    if (!st.room) refreshRooms();
  }

  window.addEventListener("pagehide", () => {
    // Abrupt close: the server keeps an in-match seat reserved for reconnect.
    closeSocket(true);
  });

  return {
    mountSlot,
    handleEmit,
    onWasmReady,
    onTabShown,
    initialTab: () => (st.pendingJoin ? "online" : ""),
    isInMatch: () => st.matchActive,
    isInRoom: () => !!st.room,
    leave: leaveRoom,
    workerUrl,
    _state: st,
  };
}
