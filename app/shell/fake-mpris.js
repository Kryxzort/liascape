#!/usr/bin/env node
// A fake MPRIS media player for the UI matrix's "Only mute for media players" cells (probe-matrix.js autoMute:mpris:*):
// owns org.mpris.MediaPlayer2.<name> on a private session bus and answers what the player's reader asks
// (src/player/src/signal/mpris.rs): ListNames, then `Properties.GetAll` of org.mpris.MediaPlayer2 (Identity,
// DesktopEntry) and org.mpris.MediaPlayer2.Player (PlaybackStatus, Metadata), and the pid owning the name. A line on
// stdin flips PlaybackStatus (`Playing` | `Paused` | `Stopped`) and emits PropertiesChanged, as a real player does; the
// stdout lines are `ready` (the name is owned) and `status <value>` (the change is sent). Ends with its stdin.
// Plain Node (no D-Bus library: the dev shell has none): the wire protocol is little-endian, EXTERNAL auth.
//   node fake-mpris.js <unix:path=/…[,guid=…]> <name> <Identity> [<status, default Paused>]
"use strict";
const net = require("net");

const [addr, NAME, IDENTITY, START] = process.argv.slice(2);
const SOCK = /(?:^|[:,])path=([^,]+)/.exec(addr || "")?.[1];
if (!SOCK || !NAME || !IDENTITY) { console.error("usage: fake-mpris.js <unix:path=…> <name> <Identity> [status]"); process.exit(2); }
const OBJ = "/org/mpris/MediaPlayer2", IF_ROOT = "org.mpris.MediaPlayer2", IF_PLAYER = "org.mpris.MediaPlayer2.Player";
const IF_PROPS = "org.freedesktop.DBus.Properties";
let status = START || "Paused";

// ---- marshalling: `W` writes at its own offset (a body from 0, a message from 0), arrays of 8-aligned elements
class W {
  constructor() { this.b = []; }
  get n() { return this.b.length; }
  pad(a) { while (this.b.length % a) this.b.push(0); }
  u8(v) { this.b.push(v); }
  u32(v) { this.pad(4); this.b.push(v & 255, (v >>> 8) & 255, (v >>> 16) & 255, (v >>> 24) & 255); }
  patch32(at, v) { this.b[at] = v & 255; this.b[at + 1] = (v >>> 8) & 255; this.b[at + 2] = (v >>> 16) & 255; this.b[at + 3] = (v >>> 24) & 255; }
  str(s) { const x = Buffer.from(s); this.u32(x.length); this.b.push(...x, 0); }
  sig(s) { const x = Buffer.from(s); this.u8(x.length); this.b.push(...x, 0); }
  bytes(buf) { this.b.push(...buf); }
  array(align, fill) { // the length excludes the padding before the first element, empty or not
    this.u32(0); const at = this.n - 4; this.pad(align); const start = this.n; fill(); this.patch32(at, this.n - start);
  }
  buf() { return Buffer.from(this.b); }
}
const variantStr = (w, s) => { w.sig("s"); w.str(s); };
const entry = (w, key, writeVariant) => { w.pad(8); w.str(key); writeVariant(w); };

const props = {
  [IF_ROOT]: { Identity: (w) => variantStr(w, IDENTITY) },
  [IF_PLAYER]: {
    PlaybackStatus: (w) => variantStr(w, status),
    Metadata: (w) => { w.sig("a{sv}"); w.array(8, () => {}); },
  },
};

const TYPES = { METHOD_CALL: 1, METHOD_RETURN: 2, ERROR: 3, SIGNAL: 4 };
function message(type, flags, serial, fields, bodySig, body) {
  const w = new W();
  w.u8(0x6c); w.u8(type); w.u8(flags); w.u8(1); w.u32(body.length); w.u32(serial);
  w.array(8, () => {
    const all = bodySig ? [...fields, [8, "g", bodySig]] : fields;
    for (const [code, t, v] of all) { w.pad(8); w.u8(code); w.sig(t); if (t === "g") w.sig(v); else if (t === "u") w.u32(v); else w.str(v); }
  });
  w.pad(8); w.bytes(body);
  return w.buf();
}

// ---- parsing: header fields of the four types the daemon and the player use (o s g u), and strings in a body
function parse(buf) {
  if (buf.length < 16) return null;
  if (buf[0] !== 0x6c) throw new Error("big-endian peer");
  const bodyLen = buf.readUInt32LE(4), fieldsLen = buf.readUInt32LE(12);
  const headerEnd = (16 + fieldsLen + 7) & ~7, total = headerEnd + bodyLen;
  if (buf.length < total) return null;
  const f = {}; let p = 16;
  while (p < 16 + fieldsLen) {
    p = (p + 7) & ~7; const code = buf[p++]; const sl = buf[p++]; const t = buf.toString("latin1", p, p + sl); p += sl + 1;
    if (t === "g") { const l = buf[p++]; f[code] = buf.toString("latin1", p, p + l); p += l + 1; }
    else if (t === "u") { p = (p + 3) & ~3; f[code] = buf.readUInt32LE(p); p += 4; }
    else { p = (p + 3) & ~3; const l = buf.readUInt32LE(p); p += 4; f[code] = buf.toString("utf8", p, p + l); p += l + 1; }
  }
  return { type: buf[1], serial: buf.readUInt32LE(8), f, body: buf.subarray(headerEnd, total), total };
}
function strings(body, count) { // `count` consecutive strings from a body's start
  const out = []; let p = 0;
  for (let i = 0; i < count; i++) { p = (p + 3) & ~3; const l = body.readUInt32LE(p); p += 4; out.push(body.toString("utf8", p, p + l)); p += l + 1; }
  return out;
}

// ---- the connection
const sock = net.createConnection(SOCK);
let serial = 0, acc = Buffer.alloc(0), authed = false;
const send = (type, flags, fields, bodySig, body) => sock.write(message(type, flags, ++serial, fields, bodySig, body));
const call = (dest, path, iface, member, bodySig, body) => send(TYPES.METHOD_CALL, 0,
  [[1, "o", path], [6, "s", dest], [2, "s", iface], [3, "s", member]], bodySig, body);
const reply = (m, bodySig, body) => send(TYPES.METHOD_RETURN, 1, [[5, "u", m.serial], ...(m.f[7] ? [[6, "s", m.f[7]]] : [])], bodySig, body);
const fail = (m, name, text) => {
  const w = new W(); w.str(text);
  send(TYPES.ERROR, 1, [[4, "s", name], [5, "u", m.serial], ...(m.f[7] ? [[6, "s", m.f[7]]] : [])], "s", w.buf());
};

sock.on("connect", () => sock.write(`\0AUTH EXTERNAL ${Buffer.from(String(process.getuid())).toString("hex")}\r\n`));
sock.on("error", (e) => { console.error(`fake-mpris: ${e.message}`); process.exit(1); });
sock.on("close", () => process.exit(0));
sock.on("data", (d) => {
  acc = Buffer.concat([acc, d]);
  if (!authed) {
    const i = acc.indexOf("\r\n"); if (i < 0) return;
    const line = acc.toString("latin1", 0, i); acc = acc.subarray(i + 2);
    if (!line.startsWith("OK")) { console.error(`fake-mpris: auth refused: ${line}`); process.exit(1); }
    authed = true; sock.write("BEGIN\r\n");
    call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "Hello", "", Buffer.alloc(0));
    const w = new W(); w.str(`org.mpris.MediaPlayer2.${NAME}`); w.u32(4); // DO_NOT_QUEUE
    call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "RequestName", "su", w.buf());
    nameSerial = serial;
  }
  for (let m; (m = parse(acc)); acc = acc.subarray(m.total)) handle(m);
});
let nameSerial = 0;

function handle(m) {
  if (m.type === TYPES.METHOD_RETURN && m.f[5] === nameSerial) {
    if (m.body.length >= 4 && m.body.readUInt32LE(0) === 1) console.log("ready");
    else { console.error("fake-mpris: the name is taken"); process.exit(1); }
    return;
  }
  if (m.type !== TYPES.METHOD_CALL) return;
  const iface = m.f[2], member = m.f[3];
  if (iface === "org.freedesktop.DBus.Peer") { if (member === "Ping") return reply(m, "", Buffer.alloc(0)); }
  if (iface !== IF_PROPS || m.f[1] !== OBJ) return fail(m, "org.freedesktop.DBus.Error.UnknownMethod", `${iface}.${member}`);
  if (member === "GetAll") {
    const [which] = strings(m.body, 1), w = new W(), set = props[which] || {};
    w.array(8, () => { for (const [k, v] of Object.entries(set)) entry(w, k, v); });
    return reply(m, "a{sv}", w.buf());
  }
  if (member === "Get") {
    const [which, name] = strings(m.body, 2), v = (props[which] || {})[name];
    if (!v) return fail(m, "org.freedesktop.DBus.Error.InvalidArgs", `${which}.${name}`);
    const w = new W(); v(w); return reply(m, "v", w.buf());
  }
  return fail(m, "org.freedesktop.DBus.Error.UnknownMethod", `${iface}.${member}`);
}

function setStatus(next) {
  status = next;
  const w = new W();
  w.str(IF_PLAYER);
  w.array(8, () => entry(w, "PlaybackStatus", (x) => variantStr(x, status)));
  w.array(4, () => {});
  send(TYPES.SIGNAL, 1, [[1, "o", OBJ], [2, "s", IF_PROPS], [3, "s", "PropertiesChanged"]], "sa{sv}as", w.buf());
  console.log(`status ${status}`);
}

let line = "";
process.stdin.setEncoding("utf8");
process.stdin.on("data", (d) => {
  line += d; let i;
  while ((i = line.indexOf("\n")) >= 0) {
    const s = line.slice(0, i).trim(); line = line.slice(i + 1);
    if (s === "Playing" || s === "Paused" || s === "Stopped") setStatus(s);
  }
});
process.stdin.on("end", () => process.exit(0));
