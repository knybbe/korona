// korona-edge — Korona online multiplayer Worker (v0.2.0). Zero npm dependencies.
//
// - Sign-in reuses the City Bake email + access code (validated server-side via
//   CITY_BAKE_UNLOCK_URL). GDPR: tokens carry only the display label, never the email,
//   and City Bake's bundleKey is never forwarded.
// - KoronaRoom Durable Objects relay tiny shot payloads + settled snapshots over
//   hibernatable WebSockets. Every client simulates physics locally.
import { DurableObject } from "cloudflare:workers";

const VERSION = "0.2.0";
const SERVICE = "korona-edge";
const TOKEN_TTL_SEC = 7 * 24 * 3600;
const MAX_AUTH_FAILURES = 10;
const AUTH_WINDOW_MS = 15 * 60 * 1000;
const CODE_ALPHABET = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const MODES = { "2p": 2, "4p_partners": 4, "4p_ffa": 4 };
const PHYSICS = new Set(["realistic", "forgiving"]);
const AI_LEVELS = ["Easy", "Casual", "Normal", "Hard", "Expert"];
const MAX_SNAPSHOT_BYTES = 16 * 1024;
const AIM_MIN_INTERVAL_MS = 150;
const SETTLE_STALL_MS = 20 * 1000;
const ROOM_IDLE_MS = 30 * 60 * 1000;
const DIRECTORY_TTL_MS = 3 * 3600 * 1000;
const DEV_TOKEN_SECRET = "korona-dev-only-secret";

// ---------------------------------------------------------------------------------------------
// HTTP helpers
// ---------------------------------------------------------------------------------------------

export function isAllowedOrigin(origin) {
  return (
    origin === "https://knybbe.github.io" ||
    /^http:\/\/(localhost|127\.0\.0\.1)(:\d+)?$/.test(origin || "")
  );
}

function corsHeaders(request) {
  const origin = request.headers.get("Origin") || "";
  const h = new Headers({
    "Access-Control-Allow-Methods": "GET, POST, OPTIONS",
    "Access-Control-Allow-Headers": "Content-Type, Authorization",
    "Access-Control-Max-Age": "86400",
    Vary: "Origin",
  });
  if (isAllowedOrigin(origin)) h.set("Access-Control-Allow-Origin", origin);
  return h;
}

function json(request, data, status = 200) {
  const h = corsHeaders(request);
  h.set("Content-Type", "application/json; charset=utf-8");
  h.set("Cache-Control", "no-store");
  return new Response(JSON.stringify(data), { status, headers: h });
}

function b64urlEncode(bytes) {
  let bin = "";
  for (let i = 0; i < bytes.length; i++) bin += String.fromCharCode(bytes[i]);
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
}

function b64urlDecode(str) {
  const pad = str.length % 4 === 0 ? "" : "=".repeat(4 - (str.length % 4));
  const bin = atob(str.replace(/-/g, "+").replace(/_/g, "/") + pad);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

async function sha256Hex(str) {
  const buf = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(str));
  return Array.from(new Uint8Array(buf), (b) => b.toString(16).padStart(2, "0")).join("");
}

function tokenSecret(env) {
  if (env.TOKEN_SECRET) return String(env.TOKEN_SECRET);
  if (env.DEV_BYPASS_AUTH === "true") return DEV_TOKEN_SECRET;
  return "";
}

async function hmacKey(secret) {
  return crypto.subtle.importKey(
    "raw",
    new TextEncoder().encode(secret),
    { name: "HMAC", hash: "SHA-256" },
    false,
    ["sign", "verify"]
  );
}

// GDPR: the token payload carries only the display label (never the email).
export async function mintToken(secret, label, nowSec = Math.floor(Date.now() / 1000)) {
  const payload = b64urlEncode(
    new TextEncoder().encode(JSON.stringify({ sub: label, iat: nowSec, exp: nowSec + TOKEN_TTL_SEC }))
  );
  const key = await hmacKey(secret);
  const sig = new Uint8Array(await crypto.subtle.sign("HMAC", key, new TextEncoder().encode(payload)));
  return { token: `${payload}.${b64urlEncode(sig)}`, exp: nowSec + TOKEN_TTL_SEC };
}

export async function verifyToken(secret, token) {
  if (!secret || !token || typeof token !== "string" || token.length > 2048) return null;
  const parts = token.split(".");
  if (parts.length !== 2) return null;
  try {
    const key = await hmacKey(secret);
    const ok = await crypto.subtle.verify(
      "HMAC",
      key,
      b64urlDecode(parts[1]),
      new TextEncoder().encode(parts[0])
    );
    if (!ok) return null;
    const payload = JSON.parse(new TextDecoder().decode(b64urlDecode(parts[0])));
    const now = Math.floor(Date.now() / 1000);
    if (!payload || typeof payload.exp !== "number" || payload.exp <= now) return null;
    if (typeof payload.sub !== "string") return null;
    return payload;
  } catch {
    return null;
  }
}

function cleanStr(v, maxLen, fallback = "") {
  if (typeof v !== "string") return fallback;
  return v.replace(/[\u0000-\u001f\u007f]/g, "").trim().slice(0, maxLen) || fallback;
}

export function sanitizeName(v, fallback = "Player") {
  const s = cleanStr(v, 24, fallback);
  // Never expose an email address as a public name.
  return s.includes("@") ? fallback : s;
}

function devLabelFromEmail(email) {
  const prefix = email.split("@")[0] || "";
  const clean = prefix.replace(/[^A-Za-z0-9 ._-]/g, "").slice(0, 20);
  if (!clean) return "Player";
  return clean.charAt(0).toUpperCase() + clean.slice(1);
}

export function generateRoomCode(rand = crypto.getRandomValues(new Uint8Array(4))) {
  let out = "";
  for (let i = 0; i < 4; i++) out += CODE_ALPHABET[rand[i] % CODE_ALPHABET.length];
  return out;
}

export function normalizeRoomCode(raw) {
  const s = String(raw || "").toUpperCase().replace(/[^A-Z0-9]/g, "");
  if (s.length !== 4) return "";
  for (const ch of s) if (!CODE_ALPHABET.includes(ch)) return "";
  return s;
}

function bearer(request) {
  const h = request.headers.get("Authorization") || "";
  const m = /^Bearer\s+(.+)$/i.exec(h);
  return m ? m[1].trim() : "";
}

async function requireAuth(request, env) {
  return verifyToken(tokenSecret(env), bearer(request));
}

function normalizeConfig(body, prev) {
  const base = prev || { mode: "2p", physics: "realistic", aiLevel: 2, isPublic: true };
  const out = { ...base };
  if (body && typeof body.mode === "string" && MODES[body.mode]) out.mode = body.mode;
  if (body && typeof body.physics === "string" && PHYSICS.has(body.physics)) out.physics = body.physics;
  if (body && body.ai_level !== undefined) {
    let lvl = body.ai_level;
    if (typeof lvl === "string") lvl = AI_LEVELS.indexOf(lvl);
    if (Number.isInteger(lvl) && lvl >= 0 && lvl <= 4) out.aiLevel = lvl;
  }
  if (body && typeof body.is_public === "boolean") out.isPublic = body.is_public;
  return out;
}

// Map a K1 snapshot's game seat (field 2) to a room seat; phase is field 1.
export function snapshotInfo(snap, mode) {
  const f = snap.split(";", 4);
  if (f.length < 4 || f[0] !== "K1") return null;
  const phase = Number(f[1]);
  const gameSeat = Number(f[2]);
  if (!Number.isInteger(phase) || !Number.isInteger(gameSeat) || gameSeat < 0 || gameSeat > 3) return null;
  let roomSeat = gameSeat;
  if (mode === "2p") {
    if (gameSeat === 0) roomSeat = 0;
    else if (gameSeat === 2) roomSeat = 1;
    else return null;
  }
  return { phase, roomSeat, gameOver: phase === 3 };
}

function finiteNum(v, min, max) {
  return typeof v === "number" && Number.isFinite(v) ? Math.max(min, Math.min(max, v)) : null;
}

// ---------------------------------------------------------------------------------------------
// AuthLimiter: per-IP-hash failure window, in memory only (GDPR: no disk writes).
// ---------------------------------------------------------------------------------------------

export class AuthLimiter extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.failures = [];
  }

  _prune(now) {
    const cutoff = now - AUTH_WINDOW_MS;
    this.failures = this.failures.filter((ts) => ts >= cutoff);
  }

  async check() {
    const now = Date.now();
    this._prune(now);
    if (this.failures.length >= MAX_AUTH_FAILURES) {
      const retryAfterSec = Math.max(1, Math.ceil((this.failures[0] + AUTH_WINDOW_MS - now) / 1000));
      return { blocked: true, retryAfterSec };
    }
    return { blocked: false, retryAfterSec: 0 };
  }

  async recordFailure() {
    const now = Date.now();
    this._prune(now);
    this.failures.push(now);
  }

  async reset() {
    this.failures = [];
  }
}

// ---------------------------------------------------------------------------------------------
// RoomDirectory: public open-room list (single global instance).
// ---------------------------------------------------------------------------------------------

export class RoomDirectory extends DurableObject {
  async upsert(entry) {
    if (!entry || !entry.code) return;
    const prev = (await this.ctx.storage.get("r:" + entry.code)) || {};
    await this.ctx.storage.put("r:" + entry.code, { ...prev, ...entry, updatedAt: Date.now() });
  }

  async remove(code) {
    await this.ctx.storage.delete("r:" + code);
  }

  async list() {
    const now = Date.now();
    const all = await this.ctx.storage.list({ prefix: "r:" });
    const out = [];
    const stale = [];
    for (const [key, r] of all) {
      if (!r || now - (r.updatedAt || 0) > DIRECTORY_TTL_MS) {
        stale.push(key);
        continue;
      }
      if (r.status !== "lobby" || r.humanCount <= 0 || r.humanCount >= r.maxSeats) continue;
      out.push({
        code: r.code,
        hostName: r.hostName,
        mode: r.mode,
        humanCount: r.humanCount,
        maxSeats: r.maxSeats,
        status: r.status,
        createdAt: r.createdAt,
      });
    }
    if (stale.length) await this.ctx.storage.delete(stale);
    out.sort((a, b) => b.createdAt - a.createdAt);
    return out.slice(0, 30);
  }
}

// ---------------------------------------------------------------------------------------------
// KoronaRoom: lobby + match relay with seat reservation and reconnect.
// ---------------------------------------------------------------------------------------------

function emptySeat(index) {
  return { index, kind: "empty", name: "", label: "", connected: false, playerId: "" };
}

export class KoronaRoom extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.room = null;
    this.ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair("ping", "pong"));
  }

  async _load() {
    if (!this.room) this.room = (await this.ctx.storage.get("room")) || null;
    return this.room;
  }

  async _save() {
    if (this.room) await this.ctx.storage.put("room", this.room);
  }

  // RPC from the Worker: create the room. Fails if the code is already in use.
  async init({ code, config, creatorName, creatorId }) {
    const existing = await this._load();
    if (existing && existing.status !== "closed") return { ok: false, error: "exists" };
    const n = MODES[config.mode] || 2;
    this.room = {
      code,
      status: "lobby",
      config,
      seats: Array.from({ length: n }, (_, i) => emptySeat(i)),
      hostSeat: -1,
      creatorName,
      creatorId,
      seed: 0,
      turnSeq: 0,
      lastSnapshot: null,
      activeSeat: 0,
      awaitingSettle: null,
      createdAt: Date.now(),
    };
    await this._save();
    await this._syncDirectory();
    await this.ctx.storage.setAlarm(Date.now() + ROOM_IDLE_MS);
    return { ok: true };
  }

  async fetch(request) {
    if ((request.headers.get("Upgrade") || "").toLowerCase() !== "websocket") {
      return new Response("Expected WebSocket", { status: 426 });
    }
    const label = sanitizeName(request.headers.get("X-Player-Label") || "Player");
    const playerId = cleanStr(request.headers.get("X-Player-Id") || "", 64, "");
    const pair = new WebSocketPair();
    const [client, server] = Object.values(pair);
    this.ctx.acceptWebSocket(server);

    const room = await this._load();
    if (!room || room.status === "closed") {
      this._send(server, { t: "error", code: "not_found", error: "Room not found" });
      server.close(4004, "Room not found");
      return new Response(null, { status: 101, webSocket: client });
    }

    const seatIdx = this._claimSeat(room, label, playerId);
    if (seatIdx < 0) {
      const msg = room.status === "lobby" ? "Room is full" : "Match already in progress";
      this._send(server, { t: "error", code: room.status === "lobby" ? "full" : "in_progress", error: msg });
      server.close(4009, msg);
      return new Response(null, { status: 101, webSocket: client });
    }
    // Replace any older socket still bound to this seat (e.g. a reload before close fired).
    for (const ws of this.ctx.getWebSockets()) {
      if (ws === server) continue;
      const att = this._att(ws);
      if (att && att.seat === seatIdx) {
        ws.serializeAttachment({ ...att, seat: -1 });
        try {
          ws.close(4001, "Replaced by a new connection");
        } catch {}
      }
    }
    server.serializeAttachment({ seat: seatIdx, playerId, label, lastAim: 0 });
    await this._save();
    await this._syncDirectory();
    await this.ctx.storage.setAlarm(Date.now() + ROOM_IDLE_MS);

    this._send(server, { t: "welcome", ...this._publicState(room, seatIdx, true) });
    this._broadcastState(server);
    return new Response(null, { status: 101, webSocket: client });
  }

  _claimSeat(room, label, playerId) {
    const seats = room.seats;
    let idx = -1;
    if (playerId) idx = seats.findIndex((s) => s.kind === "human" && s.playerId === playerId);
    if (idx < 0 && room.status !== "lobby") {
      idx = seats.findIndex((s) => s.kind === "human" && !s.connected && s.label === label);
    }
    if (idx < 0 && room.status === "lobby") {
      // Creator gets seat 0 when it is still free.
      if (playerId && playerId === room.creatorId && seats[0].kind === "empty") idx = 0;
      else idx = seats.findIndex((s) => s.kind === "empty");
    }
    if (idx < 0) return -1;
    const seat = seats[idx];
    seat.kind = "human";
    seat.label = label;
    seat.name = this._uniqueName(room, label, idx);
    seat.connected = true;
    if (playerId) seat.playerId = playerId;
    if (room.hostSeat < 0 || seats[room.hostSeat].kind !== "human") room.hostSeat = idx;
    return idx;
  }

  _uniqueName(room, label, selfIdx) {
    const taken = new Set(room.seats.filter((s, i) => i !== selfIdx && s.kind === "human").map((s) => s.name));
    if (!taken.has(label)) return label;
    for (let n = 2; n < 9; n++) {
      const cand = `${label} ${n}`;
      if (!taken.has(cand)) return cand;
    }
    return label;
  }

  _att(ws) {
    try {
      return ws.deserializeAttachment() || null;
    } catch {
      return null;
    }
  }

  _send(ws, msg) {
    try {
      ws.send(JSON.stringify(msg));
    } catch {}
  }

  _broadcast(msg, except) {
    const data = JSON.stringify(msg);
    for (const ws of this.ctx.getWebSockets()) {
      if (ws === except) continue;
      const att = this._att(ws);
      if (!att || att.seat < 0) continue;
      try {
        ws.send(data);
      } catch {}
    }
  }

  _publicState(room, you, withSnapshot) {
    return {
      code: room.code,
      status: room.status,
      config: {
        mode: room.config.mode,
        physics: room.config.physics,
        ai_level: room.config.aiLevel,
        is_public: room.config.isPublic,
      },
      seats: room.seats.map((s) => ({
        index: s.index,
        kind: s.kind,
        name: s.kind === "ai" ? "AI" : s.name,
        connected: s.kind === "ai" ? true : s.connected,
        host: s.index === room.hostSeat,
      })),
      hostSeat: room.hostSeat,
      you,
      seed: room.seed,
      turnSeq: room.turnSeq,
      activeSeat: room.activeSeat,
      lastSnapshot: withSnapshot && room.status !== "lobby" ? room.lastSnapshot : undefined,
    };
  }

  _broadcastState(except) {
    const room = this.room;
    if (!room) return;
    for (const ws of this.ctx.getWebSockets()) {
      if (ws === except) continue;
      const att = this._att(ws);
      if (!att || att.seat < 0) continue;
      this._send(ws, { t: "room_state", ...this._publicState(room, att.seat, false) });
    }
  }

  async _syncDirectory() {
    const room = this.room;
    if (!room || !this.env.LOBBY) return;
    const dir = this.env.LOBBY.get(this.env.LOBBY.idFromName("global"));
    try {
      if (!room.config.isPublic || room.status === "closed") {
        await dir.remove(room.code);
        return;
      }
      const host = room.seats[room.hostSeat];
      await dir.upsert({
        code: room.code,
        hostName: host && host.kind === "human" ? host.name : room.creatorName,
        mode: room.config.mode,
        humanCount: room.seats.filter((s) => s.kind === "human" && s.connected).length,
        maxSeats: room.seats.length,
        status: room.status,
        createdAt: room.createdAt,
      });
    } catch {}
  }

  _isHost(room, att) {
    return att && att.seat >= 0 && att.seat === room.hostSeat;
  }

  // Seat allowed to shoot / aim: the active human seat, or the host for an AI seat.
  _mayDrive(room, att) {
    const active = room.seats[room.activeSeat];
    if (!active) return false;
    if (active.kind === "ai") return this._isHost(room, att);
    return att.seat === room.activeSeat;
  }

  async webSocketMessage(ws, message) {
    const room = await this._load();
    const att = this._att(ws);
    if (!room || !att || att.seat < 0) return;
    if (typeof message !== "string" || message.length > MAX_SNAPSHOT_BYTES + 512) return;
    let msg;
    try {
      msg = JSON.parse(message);
    } catch {
      return;
    }
    if (!msg || typeof msg.t !== "string") return;
    const isHost = this._isHost(room, att);

    switch (msg.t) {
      case "ping":
        this._send(ws, { t: "pong", ts: Date.now() });
        return;

      case "update_config": {
        if (!isHost || room.status !== "lobby") return;
        const next = normalizeConfig(msg, room.config);
        const n = MODES[next.mode];
        if (n !== room.seats.length) {
          const humans = room.seats.filter((s) => s.kind === "human");
          if (humans.length > n) {
            this._send(ws, { t: "error", code: "too_many_players", error: "Too many players for that mode" });
            return;
          }
          const hostHuman = room.seats[room.hostSeat];
          const seats = Array.from({ length: n }, (_, i) => emptySeat(i));
          humans.forEach((h, i) => {
            seats[i] = { ...h, index: i };
          });
          room.seats = seats;
          room.hostSeat = Math.max(0, humans.indexOf(hostHuman));
          for (const sock of this.ctx.getWebSockets()) {
            const a = this._att(sock);
            if (!a || a.seat < 0) continue;
            const ni = seats.findIndex((s) => s.kind === "human" && s.playerId && s.playerId === a.playerId);
            sock.serializeAttachment({ ...a, seat: ni >= 0 ? ni : a.seat });
          }
        }
        room.config = next;
        await this._save();
        await this._syncDirectory();
        this._broadcastState(null);
        return;
      }

      case "start_match":
      case "rematch": {
        if (!isHost) return;
        if (msg.t === "start_match" && room.status !== "lobby") return;
        if (msg.t === "rematch" && room.status === "lobby") return;
        for (const s of room.seats) {
          if (s.kind === "empty") {
            s.kind = "ai";
            s.name = "AI";
            s.connected = true;
          }
        }
        room.status = "playing";
        room.seed = crypto.getRandomValues(new Uint32Array(1))[0];
        room.turnSeq = 0;
        room.lastSnapshot = null;
        room.activeSeat = 0;
        room.awaitingSettle = null;
        await this._save();
        await this._syncDirectory();
        for (const sock of this.ctx.getWebSockets()) {
          const a = this._att(sock);
          if (!a || a.seat < 0) continue;
          this._send(sock, { t: "match_start", ...this._publicState(room, a.seat, false) });
        }
        return;
      }

      case "aim": {
        if (room.status !== "playing" || room.awaitingSettle || !this._mayDrive(room, att)) return;
        const now = Date.now();
        if (now - (att.lastAim || 0) < AIM_MIN_INTERVAL_MS) return;
        const x = finiteNum(msg.x, -1, 1);
        const a = finiteNum(msg.a, -80, 80);
        const p = finiteNum(msg.p, 0, 1);
        if (x === null || a === null || p === null) return;
        ws.serializeAttachment({ ...att, lastAim: now });
        this._broadcast({ t: "aim", seat: room.activeSeat, x, a, p }, ws);
        return;
      }

      case "shot": {
        if (room.status !== "playing") return;
        if (room.awaitingSettle && Date.now() - room.awaitingSettle.at < SETTLE_STALL_MS) return;
        // After a stalled settle (lost authority), trust the next shooter to resync.
        const stalled = !!room.awaitingSettle;
        if (!stalled && !this._mayDrive(room, att)) return;
        const x = finiteNum(msg.x, -1, 1);
        const a = finiteNum(msg.a, -80, 80);
        const p = finiteNum(msg.p, 0.05, 1);
        if (x === null || a === null || p === null) return;
        const seat = stalled && typeof msg.seat === "number" && room.seats[msg.seat] ? msg.seat : room.activeSeat;
        room.turnSeq += 1;
        room.activeSeat = seat;
        room.awaitingSettle = { by: att.seat, at: Date.now(), seq: room.turnSeq };
        await this._save();
        this._broadcast({ t: "shot", seat, x, a, p, seq: room.turnSeq }, ws);
        return;
      }

      case "settled": {
        if (room.status !== "playing") return;
        const snap = msg.snap;
        if (typeof snap !== "string" || snap.length >= MAX_SNAPSHOT_BYTES || !snap.startsWith("K1;")) return;
        const pending = room.awaitingSettle;
        if (!pending || (pending.by !== att.seat && !isHost)) return;
        const info = snapshotInfo(snap, room.config.mode);
        if (!info || !room.seats[info.roomSeat]) return;
        room.lastSnapshot = snap;
        room.activeSeat = info.roomSeat;
        room.awaitingSettle = null;
        if (info.gameOver) room.status = "finished";
        await this._save();
        this._broadcast({ t: "settled", snap, seq: room.turnSeq, activeSeat: room.activeSeat }, ws);
        if (info.gameOver) {
          await this._syncDirectory();
          this._broadcastState(null);
        }
        return;
      }

      case "takeover_ai": {
        if (!isHost || room.status === "lobby") return;
        const s = room.seats[msg.seat];
        if (!s || s.kind !== "human" || s.connected) return;
        s.kind = "ai";
        s.name = "AI";
        s.connected = true;
        s.playerId = "";
        await this._save();
        this._broadcastState(null);
        return;
      }

      case "leave": {
        await this._vacate(ws, att, true);
        try {
          ws.close(1000, "Left room");
        } catch {}
        return;
      }

      default:
        return;
    }
  }

  async _vacate(ws, att, intentional) {
    const room = await this._load();
    if (!room || !att || att.seat < 0) return;
    const seat = room.seats[att.seat];
    ws.serializeAttachment({ ...att, seat: -1 });
    // Ignore if another live socket already holds this seat.
    for (const other of this.ctx.getWebSockets()) {
      if (other === ws) continue;
      const a = this._att(other);
      if (a && a.seat === att.seat) return;
    }
    if (!seat || seat.kind !== "human") return;
    seat.connected = false;
    if (room.status === "lobby") {
      room.seats[att.seat] = emptySeat(att.seat);
    } else if (intentional) {
      // Keep the seat reserved but forget the player id so only a name match can reclaim it.
      seat.playerId = "";
    }
    if (room.hostSeat === att.seat || !room.seats[room.hostSeat] || room.seats[room.hostSeat].kind !== "human" || !room.seats[room.hostSeat].connected) {
      const next = room.seats.findIndex((s) => s.kind === "human" && s.connected);
      if (next >= 0) room.hostSeat = next;
      else if (room.status === "lobby") room.hostSeat = -1;
    }
    const anyConnected = room.seats.some((s) => s.kind === "human" && s.connected);
    await this._save();
    await this._syncDirectory();
    if (anyConnected) this._broadcastState(ws);
    await this.ctx.storage.setAlarm(Date.now() + (anyConnected ? ROOM_IDLE_MS : ROOM_IDLE_MS / 3));
  }

  async webSocketClose(ws, code) {
    await this._vacate(ws, this._att(ws), false);
    try {
      ws.close(code === 1005 || code === 1006 || !code ? 1000 : code, "closing");
    } catch {}
  }

  async webSocketError(ws) {
    await this._vacate(ws, this._att(ws), false);
  }

  async alarm() {
    const room = await this._load();
    if (!room) return;
    const live = this.ctx.getWebSockets().some((ws) => {
      const a = this._att(ws);
      return a && a.seat >= 0;
    });
    if (live) {
      await this.ctx.storage.setAlarm(Date.now() + ROOM_IDLE_MS);
      return;
    }
    room.status = "closed";
    await this._syncDirectory();
    await this.ctx.storage.deleteAll();
    this.room = null;
  }
}

// ---------------------------------------------------------------------------------------------
// Worker entry
// ---------------------------------------------------------------------------------------------

async function handleLogin(request, env) {
  let body;
  try {
    body = await request.json();
  } catch {
    return json(request, { ok: false, error: "Invalid JSON" }, 400);
  }
  const email = String((body && body.email) || "").trim().toLowerCase();
  const code = String((body && body.code) || "").trim();
  if (!email || email.length > 254 || !email.includes("@") || !code || code.length > 256) {
    return json(request, { ok: false, error: "Email and access code required" }, 400);
  }
  const secret = tokenSecret(env);
  if (!secret) return json(request, { ok: false, error: "Server not configured" }, 500);

  const ip = request.headers.get("CF-Connecting-IP") || "unknown";
  const limiter = env.AUTH.get(env.AUTH.idFromName(await sha256Hex("auth:" + ip)));
  const status = await limiter.check();
  if (status.blocked) {
    const res = json(
      request,
      { ok: false, error: "Too many failed attempts. Try again later.", retryAfterSec: status.retryAfterSec },
      429
    );
    res.headers.set("Retry-After", String(status.retryAfterSec));
    return res;
  }

  let label = "";
  if (env.DEV_BYPASS_AUTH === "true") {
    // Local wrangler dev / automated tests only. Never enabled in production.
    if (code === "wrong") {
      await limiter.recordFailure();
      return json(request, { ok: false, error: "Invalid email or access code" }, 401);
    }
    label = devLabelFromEmail(email);
  } else {
    let upstream;
    try {
      const unlockUrl = env.CITY_BAKE_UNLOCK_URL || "https://city-bake-edge.knybbe.workers.dev/unlock";
      const fetcher = env.CITY_BAKE && typeof env.CITY_BAKE.fetch === "function" ? env.CITY_BAKE : globalThis;
      upstream = await fetcher.fetch(unlockUrl, {
        method: "POST",
        headers: { "Content-Type": "application/json", Origin: "https://knybbe.github.io", ...(ip && ip !== "unknown" ? { "CF-Connecting-IP": ip } : {}) },
        body: JSON.stringify({ email, code }),
      });
    } catch {
      return json(request, { ok: false, error: "Sign-in service unavailable" }, 502);
    }
    if (upstream.status === 401 || upstream.status === 400) {
      await limiter.recordFailure();
      return json(request, { ok: false, error: "Invalid email or access code" }, 401);
    }
    if (upstream.status === 429) {
      return json(request, { ok: false, error: "Too many failed attempts. Try again later." }, 429);
    }
    let data = null;
    try {
      data = await upstream.json();
    } catch {}
    if (!upstream.ok || !data || data.ok !== true) {
      return json(request, { ok: false, error: "Sign-in service unavailable" }, 502);
    }
    // GDPR: keep only the display label; City Bake's bundleKey / mpToken are dropped.
    label = sanitizeName(data.label, "Player");
  }

  await limiter.reset();
  const { token, exp } = await mintToken(secret, label);
  return json(request, { ok: true, token, label, expiresAt: exp * 1000 });
}

async function handleCreateRoom(request, env, claims) {
  let body = {};
  try {
    body = await request.json();
  } catch {}
  const config = normalizeConfig(body, null);
  config.isPublic = body && body.is_public === false ? false : true;
  const creatorName = sanitizeName(claims.sub);
  const creatorId = cleanStr((body && body.player_id) || "", 64, "");
  for (let attempt = 0; attempt < 8; attempt++) {
    const code = generateRoomCode();
    const stub = env.ROOMS.get(env.ROOMS.idFromName(code));
    const res = await stub.init({ code, config, creatorName, creatorId });
    if (res && res.ok) return json(request, { ok: true, code });
  }
  return json(request, { ok: false, error: "Could not allocate a room code" }, 503);
}

export default {
  async fetch(request, env) {
    if (request.method === "OPTIONS") {
      return new Response(null, { status: 204, headers: corsHeaders(request) });
    }
    const url = new URL(request.url);
    const path = url.pathname;

    if (request.method === "GET" && path === "/health") {
      return json(request, { ok: true, version: VERSION, service: SERVICE });
    }

    if (request.method === "POST" && path === "/auth/login") {
      return handleLogin(request, env);
    }

    if (request.method === "GET" && path === "/auth/me") {
      const claims = await requireAuth(request, env);
      if (!claims) return json(request, { ok: false, error: "Unauthorized" }, 401);
      return json(request, { ok: true, label: claims.sub, expiresAt: claims.exp * 1000 });
    }

    if (path === "/rooms" && (request.method === "POST" || request.method === "GET")) {
      const claims = await requireAuth(request, env);
      if (!claims) return json(request, { ok: false, error: "Unauthorized" }, 401);
      if (request.method === "POST") return handleCreateRoom(request, env, claims);
      const dir = env.LOBBY.get(env.LOBBY.idFromName("global"));
      const rooms = await dir.list();
      return json(request, { ok: true, rooms });
    }

    if (request.method === "GET" && path === "/ws") {
      const claims = await verifyToken(tokenSecret(env), url.searchParams.get("token") || "");
      if (!claims) return json(request, { ok: false, error: "Unauthorized" }, 401);
      const code = normalizeRoomCode(url.searchParams.get("room"));
      if (!code) return json(request, { ok: false, error: "Invalid room code" }, 400);
      if ((request.headers.get("Upgrade") || "").toLowerCase() !== "websocket") {
        return json(request, { ok: false, error: "Expected WebSocket" }, 426);
      }
      const pid = cleanStr(url.searchParams.get("pid") || "", 64, "").replace(/[^A-Za-z0-9_-]/g, "");
      const stub = env.ROOMS.get(env.ROOMS.idFromName(code));
      const headers = new Headers(request.headers);
      headers.set("X-Room-Id", code);
      headers.set("X-Player-Label", sanitizeName(claims.sub));
      headers.set("X-Player-Id", pid);
      return stub.fetch(new Request(request, { headers }));
    }

    return json(request, { ok: false, error: "Not found" }, 404);
  },
};
