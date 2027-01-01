// UI × player-state matrix driver (run by scripts/test-ui-matrix.sh, which builds the hermetic stack:
// a private backend + headless liascape-player + the UI bundle served by that backend). For every cell
// (state × control): reset everything to a baseline, reload the UI, bring the player into the state
// through the backend, operate the control through the real DOM (or a keybind command), then check
// with the ORACLE what every live source of the player runs:
//   gain.user / speed   = the source's OWN item's override ?? the global setting (whatever else is live)
//   no_audio, hwdec, fps_cap, cache, demuxer_* = the globals; gain.mute = the user mute (or an auto-mute)
//   af = none with normalization off; on (audio on) = the source's OWN item's loudnorm at the target once measured
//   every main layer's fit = VideoScale; player.paused = what the cell expects
//   the backend's /current, the screen (cur:*) and the UI's "playing" marker agree (when settled)
//   no transition.failed / source.error / source.rejected; no unexpected cancel; no HTTP error
// plus each control's own expectation. Output: <LIASCAPE_OUT>/cells.jsonl + a summary; exit 1 on any FAIL.
const { app, BrowserWindow, session } = require("electron");
const net = require("net");
const fs = require("fs");
const path = require("path");
const cp = require("child_process");

const E = process.env;
const U = E.LIASCAPE_URL;
const { withToken, authHeaders } = require("./api-auth"); // the backend's API token (.claude/rules/backend/api.md § Security)
const MO = require("./motion-off"); // motion off: only opacity changes, nothing moves, appear / leave fade
const BS = require("./browse-source"); // Browse's sources: the /browse/many shim over this probe's /browse stub, only(name)
// (a Refresh after each only(): a cell before may have left the source showing alone, its list kept, and the stub never asked)
const { thermalGate } = require("./thermal-gate"); // new cells wait while the system SSD is hot (test-ui-matrix.sh)
// a failed cell's last actions, console, failed requests, screenshot and DOM, saved to <LIASCAPE_OUT>/failures/<cell>/ (failure-recorder.js)
const { create: createRecorder, redact } = require("./failure-recorder");
require("./failure-recorder").redactConsole(); // the run log carries no API token (a failed request's address has one)
const rec = createRecorder({ out: E.LIASCAPE_OUT });
const K = JSON.parse(E.LIASCAPE_CLIPS); // library videoPaths of k1..k4 (k4 is the short one)
const OUT = E.LIASCAPE_OUT;
const ONLY = E.LIASCAPE_ONLY ? new RegExp(E.LIASCAPE_ONLY) : null;
// `i/N` (test-ui-matrix.sh --jobs N runs N hermetic stacks in parallel): this instance runs the cells whose
// index in the (--only filtered) cell list is ≡ i mod N — state-major order, so every shard gets a slice of
// every state
const SHARD = E.LIASCAPE_SHARD ? E.LIASCAPE_SHARD.split("/").map(Number) : null;
// synthetic WE scene items (test-ui-matrix.sh seeds them, titled s1..s3): s1 red + 440 Hz, s2 blue + 660 Hz, s3 crashes
const SC = JSON.parse(E.LIASCAPE_SCENES || "[]");
const TITLE = (p) => (K.indexOf(p) >= 0 ? `k${K.indexOf(p) + 1}` : SC.indexOf(p) >= 0 ? `s${SC.indexOf(p) + 1}` : String(p));
const sleep = rec.fn("sleep", (ms) => new Promise((r) => setTimeout(r, ms)), (ms) => `${ms} ms`);
// (test-ui-matrix.sh runs it on a private Xvfb: --ozone-platform=x11 --disable-gpu)
app.setPath("userData", path.join(OUT, "electron-user-data"));

// ---------------------------------------------------------------- player socket (requests + events)
const { ctlClient } = require("./player-ctl");
const ctl = ctlClient();
rec.wrap(ctl, "call", "ctl", (cmd, args) => `${cmd} ${args === undefined ? "" : JSON.stringify(args).slice(0, 120)}`);
const events = [];
function subscribe() {
  const s = net.createConnection(E.LIASCAPE_PLAYER_SOCKET);
  s.setEncoding("utf8"); let buf = "";
  s.on("connect", () => s.write(JSON.stringify({ id: 1, cmd: "subscribe", args: { topics: [
    "transition.", "program.", "source.error", "source.rejected", "anim.dropped", "output.", "supervisor.", "player.", "snapshot.invalid"] } }) + "\n"));
  s.on("data", (d) => {
    buf += d; let i;
    while ((i = buf.indexOf("\n")) >= 0) {
      const line = buf.slice(0, i); buf = buf.slice(i + 1);
      try { const m = JSON.parse(line); if (m.event) { m._t = Date.now(); events.push(m); } } catch { /* partial */ }
    }
  });
  s.on("close", () => setTimeout(subscribe, 300));
}

// ---------------------------------------------------------------- backend HTTP (never printed: /settings holds tokens)
const http = rec.fn("http", httpRaw, (method, p) => `${method} ${p}`);
async function httpRaw(method, p, body) {
  const r = await fetch(U + p, { method, headers: authHeaders({ "Content-Type": "application/json" }), body: body === undefined ? undefined : JSON.stringify(body) });
  let json = null; try { json = await r.json(); } catch { /* empty */ }
  return { status: r.status, json };
}
const post = (p, b = {}) => http("POST", p, b);
// the backend's /events as any page hears them, on the probe's own socket: `seen(ms)` is true once a message matching
// `pred` arrived (`t` = when), false after `ms`
async function backendEvents(pred) {
  const ws = new WebSocket(withToken(`${U.replace(/^http/, "ws")}/events`));
  await new Promise((res, rej) => { ws.addEventListener("open", res, { once: true }); ws.addEventListener("error", () => rej(new Error("no /events socket")), { once: true }); });
  let hit; const got = new Promise((r) => (hit = r));
  const o = { t: null, close: () => ws.close(), seen: (ms) => Promise.race([got.then(() => true), sleep(ms).then(() => false)]) };
  ws.addEventListener("message", (ev) => { let m; try { m = JSON.parse(ev.data); } catch { return; } if (o.t == null && pred(m)) { o.t = Date.now(); hit(); } });
  return o;
}
const getSettings = async () => (await http("GET", "/settings")).json;
function cli(action) { // one word, or the words of a command
  const t0 = Date.now();
  return new Promise((res) => cp.execFile(E.LIASCAPE_DOTNET, [E.LIASCAPE_DLL, ...[action].flat()], { timeout: 40000 }, (err, out, errOut) =>
    res({ code: err ? err.code ?? (err.killed ? `killed (${err.signal}) after ${Date.now() - t0} ms` : 1) : 0, out: String(out) + String(errOut), ms: Date.now() - t0 })));
}

// ---------------------------------------------------------------- loudness: what the backend measured (the library's own index)
// k1..k4 are imported items: <library>/imported/<key>/<key>.mp4, one index.json for the source
const INDEX = path.join(path.dirname(path.dirname(K[0])), "index.json");
function readIndex() { try { return JSON.parse(fs.readFileSync(INDEX, "utf8")); } catch { return {}; } }
const keyOf = (p) => path.basename(path.dirname(p));
const LOUD = ["loudnessI", "loudnessTP", "loudnessLRA", "loudnessThresh"];
const measured = (idx, p) => { const m = p && idx[keyOf(p)]; return m && LOUD.every((k) => typeof m[k] === "number") ? m : null; };
// LibraryService.LoudnormAf — ONE fixed gain, Spotify's rule (docs/decisions.md § "Normalize video loudness with one fixed
// gain capped by the true peak"; ffmpeg's loudnorm falls back to its dynamic rider): target − I, a boost only into −1 dBTP
// of headroom; Math.Round(…, 2) is half-to-even in C#; C#'s invariant double
// formatting is the shortest round-trip, like JS's
const roundEven2 = (x) => { const y = x * 100, f = Math.floor(y), d = y - f; const r = Math.abs(d - 0.5) < 1e-9 ? (f % 2 === 0 ? f : f + 1) : Math.round(y); return r / 100; };
const loudnormAf = (m, target) => {
  const t = Math.min(0, Math.max(-70, Number.isFinite(target) ? target : -14));
  let g = t - m.loudnessI; if (Number.isFinite(m.loudnessTP)) g = Math.min(g, -1 - m.loudnessTP);
  const r = roundEven2(g); return `lavfi=[volume=${Object.is(r, -0) ? "-0" : String(r)}dB]`;
};
// measure every clip once (the backend's own backfill: normalization on for a moment, nothing playing)
async function measureAll(ms = 30000) {
  if (K.every((p) => measured(readIndex(), p))) return true;
  const s = await getSettings(); const was = !!s.normalizeAudio;
  if (!was) await post("/settings", { ...s, normalizeAudio: true });
  const ok = await waitFor(async () => K.every((p) => measured(readIndex(), p)), ms, 200);
  if (!was) { const s2 = await getSettings(); s2.normalizeAudio = false; await post("/settings", s2); }
  return ok;
}
// forget every clip's measurement (written like the backend would read it: whole file, renamed over)
function unmeasureAll() {
  const idx = readIndex();
  for (const p of K) { const m = idx[keyOf(p)]; if (m) for (const k of [...LOUD, "loudnessSkip"]) delete m[k]; }
  fs.writeFileSync(INDEX + ".mx", JSON.stringify(idx, null, 2)); fs.renameSync(INDEX + ".mx", INDEX);
}

// ---------------------------------------------------------------- oracle
const VolumeDb = (p) => (p <= 0 ? -96 : Math.min(12, Math.max(-96, 60 * Math.log10(p / 100))));
const near = (a, b, eps = 0.02) => typeof a === "number" && typeof b === "number" && Math.abs(a - b) <= eps;
// the user's own mute as the backend saved it ("true" | "false", no file = never said)
const userMuted = () => { try { return fs.readFileSync(E.LIASCAPE_USER_MUTE, "utf8").trim() === "true"; } catch { return false; } };
async function snapshot() {
  const [st, s, lib, cur, ps] = [await ctl.call("state"), await getSettings(), (await http("GET", "/library")).json,
    (await http("GET", "/current")).json, (await http("GET", "/playlist/state")).json];
  return { st, s, lib, cur, ps, muted: userMuted(), idx: readIndex() };
}
const sourcesOf = (st) => Object.entries(st.graph).filter(([, n]) => n && n.gain_effective_db !== undefined && n.kind !== "snapshot" && n.kind !== "color");
// What's on screen per output: the main layer's content, through an effect to its `to`.
function screen(st) {
  const out = {};
  for (const [id, n] of Object.entries(st.graph)) {
    if (!id.startsWith("lay:") || !id.endsWith(":main")) continue;
    let c = n.content; const fx = c && st.graph[c];
    if (fx && fx.effect_id !== undefined) c = fx.to;
    out[id] = c && st.graph[c] ? st.graph[c].path : null;
  }
  return out;
}
function oracle(snap, exp) {
  const v = [];
  const { st, s, lib } = snap;
  const by = Object.fromEntries((lib || []).map((i) => [i.videoPath, i]));
  for (const [id, n] of sourcesOf(st)) {
    const it = by[n.path];
    const who = `${id}(${TITLE(n.path)})`;
    const gu = n.gain?.user ?? 0, gm = n.gain?.mute ?? 0;
    const wantG = VolumeDb(it?.volumeOverride ?? s.volume);
    const wantS = Math.min(4, Math.max(0.1, it?.speedOverride ?? s.speed));
    if (!near(gu, wantG)) v.push(`${who} gain.user ${gu.toFixed(2)} ≠ ${wantG.toFixed(2)} (override ${it?.volumeOverride ?? "–"} ?? global ${s.volume})`);
    if (!near(n.speed, wantS, 0.001)) v.push(`${who} speed ${n.speed} ≠ ${wantS} (override ${it?.speedOverride ?? "–"} ?? global ${s.speed})`);
    if (n.no_audio !== !!s.noAudio) v.push(`${who} no_audio ${n.no_audio} ≠ NoAudio ${s.noAudio}`);
    const hw = (s.hwDec ?? "").trim() || "no";
    if (n.hwdec !== hw) v.push(`${who} hwdec ${n.hwdec} ≠ ${hw}`);
    if (!near(n.fps_cap, Math.max(0, s.videoFpsCap ?? 0), 0.001)) v.push(`${who} fps_cap ${n.fps_cap} ≠ ${s.videoFpsCap}`);
    if (n.cache !== !s.disableCache) v.push(`${who} cache ${n.cache} ≠ !DisableCache(${s.disableCache})`);
    if (!near(n.demuxer_max_mib, Math.max(0, s.demuxerMaxMib ?? 0), 0.001)) v.push(`${who} demuxer_max_mib ${n.demuxer_max_mib} ≠ ${s.demuxerMaxMib}`);
    if (!near(n.demuxer_back_mib, Math.max(0, s.demuxerMaxBackMib ?? 0), 0.001)) v.push(`${who} demuxer_back_mib ${n.demuxer_back_mib} ≠ ${s.demuxerMaxBackMib}`);
    if (!s.normalizeAudio && (n.af ?? "") !== "") v.push(`${who} af "${n.af}" with normalization off`);
    // normalization on (audio on): a measured item's every source runs ITS OWN loudnorm at the target
    // (unmeasured: nothing to check — the backend measures it in the background)
    const lm = s.normalizeAudio && !s.noAudio && measured(snap.idx || {}, n.path);
    if (lm && (n.af ?? "") !== loudnormAf(lm, s.normalizeTargetLufs))
      v.push(`${who} af "${String(n.af ?? "").slice(0, 60)}" ≠ its own normalization gain at ${s.normalizeTargetLufs} LUFS (want "${loudnormAf(lm, s.normalizeTargetLufs)}") (normalization on, measured I=${lm.loudnessI})`);
    const wantMute = snap.muted || exp.autoMuted;
    if (!near(gm, wantMute ? -96 : 0, 0.5)) v.push(`${who} gain.mute ${gm} but user mute is ${snap.muted ? "on" : "off"}${exp.autoMuted ? " (auto-muted)" : ""}`);
  }
  const fit = s.videoScale === "fit" ? "fit" : "fill";
  for (const [id, n] of Object.entries(st.graph)) if (id.startsWith("lay:") && id.endsWith(":main") && n.fit !== fit) v.push(`${id} fit ${n.fit} ≠ VideoScale ${s.videoScale}`);
  if (exp.paused !== undefined && !!st.graph.player?.paused !== exp.paused) v.push(`player.paused ${!!st.graph.player?.paused}, expected ${exp.paused}`);
  if (exp.muted !== undefined && snap.muted !== exp.muted) v.push(`user mute ${snap.muted}, expected ${exp.muted}`);
  // agreement: backend /current vs the screen (only when nothing is mid-switch and outputs exist)
  const scr = Object.values(screen(st));
  if (exp.settled && scr.length && !(st.transitions || []).some((t) => t.phase === "running" || t.phase === "handoff")) {
    const shown = [...new Set(scr)];
    const cur = snap.cur?.path ?? null;
    if (shown.length !== 1 || shown[0] !== cur) v.push(`screen shows ${shown.map(TITLE)} but /current says ${TITLE(cur)}`);
  }
  return v;
}

// ---------------------------------------------------------------- the page
let win;
// every response the page got (url, method, status, when), for the whole run: the load:* cells time the page's reads by it,
// afterControl lists a cell's HTTP errors from it. Electron keeps ONE listener per webRequest event, so a cell that set its
// own onCompleted replaced this log, and its cleanup (null) emptied it for every later cell of the shard; a cell that wants
// completions adds a function to httpDone instead (the whenReady block makes onCompleted itself throw).
const httpLog = [], httpDone = new Set();
const js = (code) => win.webContents.executeJavaScript(code);
const PAGE = `window.__mx = {
  sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
  // the top bar's Stop: "Stop all" with more than one screen (this stack has two)
  stopBtn() { return document.querySelector(".topbar [aria-label^=Stop]"); },
  byText(sel, text) { return [...document.querySelectorAll(sel)].find((e) => e.textContent.trim() === text); },
  click(el, what) { if (!el) throw new Error("not found: " + what); el.click(); },
  tab(name) { this.click(this.byText(".tab", name), "tab " + name); },
  // what the page shows: the Library page and the playlist bar stay in the document, hidden, while another tab shows (App.tsx),
  // and a hidden page's marks wait for it to show again; a card or bar item that has left its list but still fades out where it
  // was (data-leaving: app/ui/src/hooks/usePresence.ts) is gone from it
  shown(e) { return e.getClientRects().length > 0 && !e.closest("[data-leaving]"); },
  // the Library's cards only: Browse's cards and their skeletons are \`.card.lib\` too (Card.tsx)
  cards() { return [...document.querySelectorAll(".lib-scroll .card.lib")].filter((c) => this.shown(c)); },
  // back on the Library tab with its cards up: a fuzz chain or a control can leave the page on another tab
  async toLibrary() { if (document.querySelector(".app")?.dataset.page !== "library") this.tab("Library");
    for (let i = 0; i < 40 && !this.cards().length; i++) await this.sleep(50); await this.sleep(150); },
  card(t) { return this.cards().find((c) => c.querySelector(".lib-title")?.dataset.title === t); },
  // Settings' card preview (components/CardPreview.tsx): the real LibraryCard outside the Library's grid, so card() never finds it
  previewCard(t) { return [...document.querySelectorAll("[data-card-preview] .card.lib")].find((c) => this.shown(c) && c.querySelector(".lib-title")?.dataset.title === t); },
  browseCard(t) { return [...document.querySelectorAll(".br-scroll .card.lib")].find((c) => this.shown(c) && c.querySelector(".lib-title")?.dataset.title === t); },
  barItems() { return [...document.querySelectorAll(".pl-item")].filter((e) => this.shown(e)); },
  playlistBar(t) { return this.barItems().find((e) => e.dataset.title === t); },
  ctx(el, what) { if (!el) throw new Error("not found: " + what); const r = el.getBoundingClientRect();
    el.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: r.x + 10, clientY: r.y + 10 })); },
  // a right-click on a card / a playlist bar item = the item's Library sidebar, nothing applied (no context menu)
  async openSideBar(t) { this.ctx(this.playlistBar(t), "playlistBar " + t); await this.sleep(250);
    if (this.side()?.querySelector(".side-head h2")?.textContent.trim() !== t) throw new Error("no sidebar for the bar's " + t); },
  // a real drag: many input events over time (the throttled preview + debounced persist interleave)
  async drag(el, from, to, steps, ms, what) { for (let i = 1; i <= steps; i++) { this.setValue(el, +(from + (to - from) * i / steps).toFixed(2), what); await this.sleep(ms); } },
  setValue(el, v, what) { if (!el) throw new Error("not found: " + what); const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
    set.call(el, String(v)); el.dispatchEvent(new Event("input", { bubbles: true })); },
  setCheck(el, b, what) { if (!el) throw new Error("not found: " + what); if (el.checked !== b) el.click(); },
  // Settings → Sound: the mute chip at the end of the Volume row (the sidebar's, pressed = sound on)
  setMute(b) { const el = this.row("Volume")?.querySelector("[data-wall-mute]"); if (!el) throw new Error("not found: the Volume row's mute button"); if ((el.getAttribute("aria-pressed") === "false") !== b) el.click(); },
  row(label) { return [...document.querySelectorAll(".settings .srow")].find((r) => r.querySelector(".slabel-row")?.firstChild?.textContent?.trim() === label); },
  input(label, sel = "input") { return this.row(label)?.querySelector(sel); },
  async select(label, opt) { this.click(this.row(label)?.querySelector(".sel"), "select " + label); await this.sleep(200); this.click(this.byText(".sel-pop .sel-opt", opt), opt); },
  // an ordered list's items, top first (components/OrderList.tsx), and putting it in an order with its move buttons
  ord(label) { return this.row(label)?.querySelector(".ord")?.dataset.ord?.split(",") ?? null; },
  async order(label, want) {
    for (let n = 0; n < 12; n++) {
      const cur = this.ord(label); if (!cur) throw new Error("not found: order " + label);
      if (cur.join() === want.join()) return;
      this.click(this.row(label).querySelector('[data-ord-id="' + want.find((k, j) => cur[j] !== k) + '"] [data-ord-move="up"]'), "move up in " + label);
      await this.sleep(60);
    }
  },
  // the item sidebar (WE-style): focus a card without applying it
  // (a right-click), its volume (0) / speed (1) sliders and resets, its close
  side() { return document.querySelector(".side-panel:not(.closing)"); },
  async openSide(t) { this.ctx(this.card(t)?.querySelector(".thumb-wrap"), "card " + t); await this.sleep(400);
    if (this.side()?.querySelector(".side-head h2")?.textContent.trim() !== t) throw new Error("no sidebar for " + t); },
  modalRange(i) { return this.side()?.querySelector('[data-side-row="' + (i ? "speed" : "volume") + '"] input[type=range]'); },
  modalReset(i) { return this.side()?.querySelector('[data-side-row="' + (i ? "speed" : "volume") + '"] button'); },
  closeModal() { this.click(this.side()?.querySelector("[data-side-close]"), "sidebar close"); },
  plCheck(text) { return [...document.querySelectorAll(".pl-modal label.ck")].find((l) => l.textContent.trim().startsWith(text))?.querySelector("input"); },
  playing() { return { playlistBar: this.barItems().filter((e) => e.classList.contains("playing")).map((e) => e.dataset.title), cards: this.cards().filter((c) => c.classList.contains("playing")).map((c) => c.querySelector(".lib-title")?.dataset.title) }; },
}; true`;
// what the page shows, for a failure's print: its tab, the Library's cards against every `.card.lib` (Browse's too), the bar
const PAGE_SEEN = `({ url: location.pathname, page: document.querySelector(".app")?.dataset.page ?? null, tab: document.querySelector(".tab.active")?.textContent.trim(),
  libCards: document.querySelectorAll(".lib-scroll .card.lib").length, cards: document.querySelectorAll(".card.lib").length,
  libraryEmpty: !!document.querySelector('[data-welcome="empty"]'),
  plItems: document.querySelectorAll(".pl-item").length, playing: document.querySelectorAll(".lib-scroll .card.lib.playing").length, mx: !!window.__mx,
  status: document.querySelector(".playlist-bar-head .status")?.textContent ?? null, ready: document.readyState, vis: document.visibilityState, focus: document.hasFocus() })`;
// The page's first read applies the library, the playlist and the rest in one go (store/index.ts readBackend): until it
// lands the Library has no cards and the bar no items, which every later check would read as no mark and an empty bar.
// Returns null once it landed (>= 4 Library cards and the backend playlist's items on the bar), else why: a cell reports
// that as SETUP (the run's timing), not as a FAIL of what it tests.
async function loadUi() {
  const bar = ((await http("GET", "/playlist/state")).json?.videoPaths || []).filter((p) => K.includes(p) || SC.includes(p)).map(TITLE);
  await win.loadURL(withToken(U + "/"));
  // record what the page POSTs to /preview (its bodies — the backend only sees what arrives), and count its requests
  // in flight (a fuzz step waits for them: under load a persist was still on its way when the step looked)
  await js(`(() => { window.__mxReq = []; window.__mxInflight = 0; const f = window.fetch; window.fetch = (u, o) => { if (String(u).includes("/preview")) window.__mxReq.push(o?.body ?? null);
    window.__mxInflight++; return f(u, o).finally(() => { window.__mxInflight--; }); }; })(); true`);
  const read = await waitFor(() => js(`(() => { const t = new Set([...document.querySelectorAll(".pl-item")].map((e) => e.dataset.title));
    return document.querySelectorAll(".lib-scroll .card.lib").length >= 4 && ${JSON.stringify(bar)}.every((x) => t.has(x)); })()`), 20000, 100);
  await js(PAGE);
  await sleep(300);
  return read ? null : `page never finished its first read (20 s): ${JSON.stringify(await js(PAGE_SEEN).catch((e) => String(e)))}, playlist ${JSON.stringify(bar)}`;
}
const ui = (code) => js(`(async () => { const m = window.__mx; ${code} })()`);

// per-cell log excerpts (backend + adapter), attached to a FAIL
const LOGS = [E.LIASCAPE_BACKEND_LOG, E.LIASCAPE_ADAPTER_LOG].filter(Boolean);
const logSizes = () => LOGS.map((f) => { try { return fs.statSync(f).size; } catch { return 0; } });
function logsSince(at) {
  return LOGS.map((f, i) => { try { const b = fs.readFileSync(f); return b.subarray(at[i]).toString().split("\n").filter((l) => l.trim() && !/SteamRefreshToken/.test(l)).slice(-25); } catch { return []; } }).flat();
}

// ---------------------------------------------------------------- waits
const waitFor = rec.group("waitFor", waitForRaw, (pred, ms) => `${String(pred).replace(/\s+/g, " ").slice(0, 160)} (≤ ${ms ?? 8000} ms)`);
async function waitForRaw(pred, ms = 8000, step = 100) {
  const end = Date.now() + ms;
  while (Date.now() < end) { try { if (await pred()) return true; } catch { /* retry */ } await sleep(step); }
  return false;
}
const live = async () => (await ctl.call("state")).transitions || [];
// settled = no switch requested/starting/running (an aligned one armed for A's end is fine) — twice, 150 ms
// apart (a request still in the backend's queue shows up in between) — and, with `want`, /current says it.
// ("scheduled" doesn't count as settled: /apply returns before its switch runs, so "single" cells would run
// mid-fade-in and "effect" would be a fade from NOTHING.)
// A scene whose worker is still loading (the player's `loading`: spawned, no first frame yet) keeps the wait going: a
// first start on a busy machine or a saturated disk takes far longer than `ms`, and the player bounds that load itself
// (worker heartbeat, LIASCAPE_SCENE_LOAD_TIMEOUT_MS), so `ms` runs from the load's end, not from the request.
// Guard: probe-matrix.js scene × load:sceneSlow
async function waitSettled(ms = 12000, want) {
  const quiet = async () => (await live()).every((t) => t.phase === "waiting_start" || t.phase === "done")
    && (want === undefined || (await http("GET", "/current")).json?.path === want);
  const sceneLoading = async () => SC.includes(want) && (await workersProbe()).some((w) => w.path === want && w.loading === true);
  let end = Date.now() + ms;
  for (;;) {
    try { if ((await quiet()) && (await sleep(150), await quiet())) return true; } catch { /* retry */ }
    if (await sceneLoading().catch(() => false)) end = Math.max(end, Date.now() + ms);
    if (Date.now() >= end) return false;
    await sleep(100);
  }
}
const waitPhase = (phase, ms = 8000) => waitFor(async () => (await live()).some((t) => t.phase === phase), ms, 50);

// ---------------------------------------------------------------- baseline + states
let BASE_SETTINGS;
// Fades: 1200 ms (global too — test-ui-matrix.sh's settings); the mid-effect states' playlist keeps EFFECT_MS so a
// control still lands inside the running effect. Was 2500 everywhere: every switch a cell made waited it out.
const EFFECT_MS = 2500;
// the rotation (player-adapter.md § Rotation): advance-on-end off → intervalSeconds is the timer; on → it is the minimum
// play time and maxPlaySeconds the maximum (0 = off)
// Every playlist setting, defaults included: POST /playlist/state merges field by field, so one left out here keeps the
// value an earlier cell set (one cell's "Resume" start would make every later cell's Play resume)
const PS = (o = {}) => ({ order: 0, overrideGlobalSettings: true, intervalSeconds: 600, switchWhenVideoEnds: false, maxPlaySeconds: 0,
  separateSceneTiming: true, switchScenesAfterSeconds: 1800, playlistStart: "start_over",
  transitionEnabled: true, transitionEffectIds: ["fade"], transitionDurationMs: 1200, transitionDurationMaxMs: 0, transitionShuffle: false, ...o });
// Getting INTO a state isn't what a cell tests: its entry switches run as ENTRY_MS fades BEFORE the UI loads (the
// app opened onto a playing wallpaper, as in real use), then the configured durations go back — so the UI reads
// those. The fade-in from nothing at 2500 ms was ~40 % of a run (phases: enter 2.76 s/cell).
const ENTRY_MS = 250;
async function withGlobalMs(ms, fn) {
  const s = await getSettings(), was = s.globalTransitionDurationMs; // full bodies: an older backend (LIASCAPE_MATRIX_DLL) replaced the whole settings
  await post("/settings", { ...s, globalTransitionDurationMs: ms });
  try { return await fn(); } finally { await post("/settings", { ...(await getSettings()), globalTransitionDurationMs: was }); }
}
async function playFast(c, paths, settings) {
  await post("/playlist/play", { paths, settings: { ...settings, transitionDurationMs: ENTRY_MS } });
  c.ok = await waitSettled(12000, paths[0]);
  await post("/playlist/state", { videoPaths: paths, settings, name: null }); // the real durations, live (a 600 s timer: no switch)
}
async function reset(pl) {
  previewHold(false);
  const st = await ctl.call("state");
  for (const [name, w, h] of [["VIRTUAL-1", 640, 360], ["VIRTUAL-2", 320, 180]])
    if (!st.outputs.some((o) => o.name === name)) await ctl.call("headless.add_output", { name, width: w, height: h, hz: 60 }).catch(() => {});
  await stopTones();
  await post("/stop"); // gone when nothing is hosted or switching any more (was a fixed 300 ms)
  await waitFor(async () => { const t = await ctl.call("state"); return !(t.transitions || []).length && !sourcesOf(t).length; }, 1500, 25);
  await post("/mute", { user: true, value: false });
  while (((await http("GET", "/library/undo-depth")).json?.depth ?? 0) > 0) await post("/library/undo");
  await post("/settings", BASE_SETTINGS);
  await cover("none").catch(() => {}); // the fake cover source outlives a cell
  resetScenes();
  for (const p of K) { await post("/library/volume", { path: p, intValue: null }); await post("/library/speed", { path: p, doubleValue: null }); }
  await post("/playlist/state", { videoPaths: pl?.paths ?? [K[0], K[1], K[2]], settings: pl?.settings ?? PS(), name: null });
  await waitSettled(4000);
}
// ---------------------------------------------------------------- scenes
// The scene items live in the library's `workshop` source (index.json there: their titles). Scene support is OFF in the
// baseline settings (library stepping / random would otherwise land on them — s3 crashes); every scene state and
// scene control turns it on before the UI loads. Each cell starts with the items as seeded: no crash mark, no
// whitelist, no overrides, and a healthy fake VRAM sample (test-ui-matrix.sh: LIASCAPE_PLAYER_VRAM_PROBE=fake:<file>).
const SC_INDEX = SC.length ? path.join(path.dirname(SC[0]), "index.json") : null;
const SC_KEY = (p) => path.basename(p);
function vramFake(procs = {}, free = 6000) {
  if (!E.LIASCAPE_VRAM_FAKE) return;
  fs.writeFileSync(E.LIASCAPE_VRAM_FAKE + ".mx", JSON.stringify({ total_mib: 8192, free_mib: free, procs }));
  fs.renameSync(E.LIASCAPE_VRAM_FAKE + ".mx", E.LIASCAPE_VRAM_FAKE);
}
// A cell may slow a scene's load (its liascape-synthetic.json); every cell starts with the specs as seeded.
const SYNTH_SPEC = (p) => path.join(p, "liascape-synthetic.json");
const SYNTH_SEED = new Map(SC.map((p) => [p, fs.readFileSync(SYNTH_SPEC(p), "utf8")]));
function resetSynthSpecs() {
  for (const [p, seed] of SYNTH_SEED) if (fs.readFileSync(SYNTH_SPEC(p), "utf8") !== seed) fs.writeFileSync(SYNTH_SPEC(p), seed);
}
function resetScenes() {
  vramFake();
  resetSynthSpecs();
  if (!SC_INDEX) return;
  const idx = Object.fromEntries(SC.map((p, i) => [SC_KEY(p), { title: `s${i + 1}`, isScene: true, workshopId: SC_KEY(p) }]));
  fs.writeFileSync(SC_INDEX + ".mx", JSON.stringify(idx, null, 2)); fs.renameSync(SC_INDEX + ".mx", SC_INDEX);
}
const readScIndex = () => { try { return JSON.parse(fs.readFileSync(SC_INDEX, "utf8")); } catch { return {}; } };
async function scenesOn(extra = {}) { const s = await getSettings(); await post("/settings", { ...s, allowScenes: true, ...extra }); }
const rot = (a, i) => [...a.slice(i), ...a.slice(0, i)];
// the scene playlist [k1, s1, s2, k2], entered at index i (the playlist bar in play order: next = the item after)
const SC_PL = () => [K[0], SC[0], SC[1], K[1]];
// the live source(s) / scene worker of a path, from a `state`
const srcIdsOf = (st, p) => sourcesOf(st).filter(([, n]) => n.path === p).map(([id]) => id);
const workerOf = (st, p) => (st.workers || []).find((w) => w.path === p || srcIdsOf(st, p).includes(w.id));
const workersProbe = async () => (await ctl.call("probe", { name: "workers" }).catch(() => ({ workers: [] }))).workers || [];
const pidAlive = (pid) => { try { process.kill(pid, 0); return true; } catch { return false; } };
const pget = async (p) => (await ctl.call("get", { path: p }).catch((e) => ({ value: `<${e.code ?? e.message}>` }))).value;
// a scene shown as itself: /current = it, cur:* kind scene + ready, one live worker for it
function sceneShown(c, p) {
  const v = [];
  if (c.after.cur?.path !== p) v.push(`expected scene ${TITLE(p)} on screen, /current says ${TITLE(c.after.cur?.path)}`);
  const ids = srcIdsOf(c.after.st, p);
  const n = ids.length ? c.after.st.graph[ids[0]] : null;
  if (!n) v.push(`no live source for ${TITLE(p)}`);
  else { if (n.kind !== "scene") v.push(`${TITLE(p)}'s source kind ${n.kind}, expected scene`); if (n.ready !== true) v.push(`${TITLE(p)}'s source not ready`); }
  const w = workerOf(c.after.st, p);
  if (!w?.pid) v.push(`no scene worker for ${TITLE(p)} (workers: ${JSON.stringify((c.after.st.workers || []).map((x) => [x.id, x.pid, x.state]))})`);
  else if (!pidAlive(w.pid)) v.push(`${TITLE(p)}'s worker ${w.pid} is not running`);
  return v;
}

// advance-on-end with no minimum (the interval field IS the minimum there): k4's switch is armed for its end at once
const PENDING_PL = () => ({ paths: [K[3], K[0], K[1]], settings: PS({ switchWhenVideoEnds: true, intervalSeconds: 0, transitionDurationMs: 600 }) });
// helpers: the player's rotation program (`prog:main`, state.programs[]) and the covered Signal's fake source
const progOf = (st) => (st.programs || []).find((p) => p.id === "prog:main") ?? (st.programs || [])[0] ?? null;
const cover = (state, out = "*") => ctl.call("headless.cover", { output: out, state });
const heldNow = async () => (await ctl.call("get", { path: "player.cover_hold_active" }).catch(() => ({}))).value === true;
// advance-on-end over all four clips, no minimum (k1, 30 s, is on screen: its switch to k2 waits for its end)
const PROG_ARMED = () => ({ paths: [K[0], K[1], K[2], K[3]], settings: PS({ switchWhenVideoEnds: true, intervalSeconds: 0, transitionDurationMs: 600 }) });
const STATES = {
  // roles: which item is on screen (`shown`) and which other item is live in the state (`other`: the
  // incoming B of an effect, the pending B of an end-wait) or, with nothing else live, an off-screen one
  idle: { exp: { paused: false }, roles: () => [null, null], async enter() {} },
  // `enter` runs before the UI loads (short entry fades), `late` after it (what must still be running when the cell acts)
  single: { exp: { paused: false }, roles: () => [K[0], K[2]], async enter(c) {
    await withGlobalMs(ENTRY_MS, async () => { await post("/apply", { path: K[0] }); c.ok = await waitSettled(12000, K[0]); }); } },
  playlist: { exp: { paused: false }, roles: () => [K[0], K[1]], async enter(c) { c.playlist = true; c.fresh = true;
    await playFast(c, [K[0], K[1], K[2]], PS()); } },
  // A → B with both live (from non-empty — never a fade in from nothing), an EFFECT_MS fade the control lands inside
  effect: { exp: { paused: false }, roles: () => [K[0], K[1]], playlist: () => ({ paths: [K[0], K[1], K[2]], settings: PS({ transitionDurationMs: EFFECT_MS }) }),
    async enter(c) { c.playlist = true; c.fresh = true; await playFast(c, [K[0], K[1], K[2]], PS({ transitionDurationMs: EFFECT_MS })); },
    async late(c) { c.fresh = false; await post("/next"); c.ok = await waitFor(async () => (await live()).some((t) => t.phase === "running" && (t.from || []).length > 0), 8000, 50); c.mid = true; } },
  pending: { exp: { paused: false }, roles: () => [K[3], K[0]], playlist: PENDING_PL, async enter(c) { c.playlist = true; c.fresh = true;
    await post("/playlist/play", PENDING_PL());
    c.ok = (await waitSettled(12000, K[3])) && (await waitFor(async () => (await live()).some((t) => t.phase === "waiting_start"), 8000, 50));
    c.pending = true; } },
  paused: { exp: { paused: true }, roles: () => [K[0], K[2]], async enter(c) { await STATES.single.enter(c); if (c.ok !== false) await post("/pause"); } },
  pausedEffect: { exp: { paused: true }, roles: () => [K[0], K[1]], playlist: () => STATES.effect.playlist(), async enter(c) { await STATES.effect.enter(c); },
    async late(c) { await STATES.effect.late(c); if (c.ok !== false) await post("/pause"); } },
  noOutput: { exp: { paused: false }, roles: () => [K[0], K[2]], async enter(c) {
    await STATES.single.enter(c); if (c.ok === false) return;
    await ctl.call("headless.remove_output", { name: "VIRTUAL-1" }); await ctl.call("headless.remove_output", { name: "VIRTUAL-2" }); c.noOutput = true; } },
  muted: { exp: { paused: false, muted: true }, roles: () => [K[0], K[2]], async enter(c) { await STATES.single.enter(c); if (c.ok !== false) await post("/mute", { user: true, value: true }); } },
  // like `playlist` (timed, 600 s), but FOLLOWING the global rotation (no override) — opt-in
  playlistGlobal: { optIn: true, exp: { paused: false }, roles: () => [K[0], K[1]], playlist: () => ({ paths: [K[0], K[1], K[2]], settings: PS({ overrideGlobalSettings: false }) }),
    async enter(c) { c.playlist = true; c.fresh = true;
      await post("/playlist/play", STATES.playlistGlobal.playlist()); c.ok = await waitSettled(12000, K[0]); } },
  // like `pending`, but the playlist FOLLOWS the global rotation + transitions (no override) — opt-in: only
  // the controls that list it run here. Its globals go in before the UI loads (the UI saves its whole copy).
  pendingGlobal: { optIn: true, exp: { paused: false }, roles: () => [K[3], K[0]], playlist: () => ({ ...PENDING_PL(), settings: PS({ overrideGlobalSettings: false, intervalSeconds: 0 }) }),
    async pre() { const s = await getSettings(); Object.assign(s, { globalSwitchWhenVideoEnds: true, globalIntervalSeconds: 0, globalMaxPlaySeconds: 0, globalTransitionDurationMs: 600 }); await post("/settings", s); },
    async enter(c) { c.playlist = true; c.fresh = true;
      await post("/playlist/play", STATES.pendingGlobal.playlist());
      c.ok = (await waitSettled(12000, K[3])) && (await waitFor(async () => (await live()).some((t) => t.phase === "waiting_start"), 8000, 50));
      c.pending = true; } },
  // like `playlist` with all four clips and 300 ms fades (timed, 600 s, its own rotation) — opt-in: the shuffle-order
  // cells step through many switches here
  playlist4: { optIn: true, exp: { paused: false }, roles: () => [K[0], K[1]], playlist: () => ({ paths: [K[0], K[1], K[2], K[3]], settings: PS({ transitionDurationMs: 300 }) }),
    async enter(c) { c.playlist = true; c.fresh = true;
      await post("/playlist/play", STATES.playlist4.playlist()); c.ok = await waitSettled(12000, K[0]); } },
  // scenes (opt-in: only the scene controls run here; scene support on before the UI loads)
  // a single scene (s1) on screen
  scene: { optIn: true, exp: { paused: false }, roles: () => [SC[0], SC[1]], async pre() { await scenesOn(); },
    async enter(c) { await withGlobalMs(ENTRY_MS, async () => { await post("/apply", { path: SC[0] }); c.ok = await waitSettled(12000, SC[0]); }); } },
  // the scene playlist [k1, s1, s2, k2] (timed, 600 s) at k1 / s1 / s2: next = V→S / S→S / S→V
  sceneV: { optIn: true, exp: { paused: false }, roles: () => [K[0], SC[0]], playlist: () => ({ paths: SC_PL(), settings: PS() }),
    async pre() { await scenesOn(); }, async enter(c) { c.playlist = true; c.fresh = true; await playFast(c, SC_PL(), PS()); } },
  sceneS: { optIn: true, exp: { paused: false }, roles: () => [SC[0], SC[1]], playlist: () => ({ paths: rot(SC_PL(), 1), settings: PS() }),
    async pre() { await scenesOn(); }, async enter(c) { c.playlist = true; c.fresh = true; await playFast(c, rot(SC_PL(), 1), PS()); } },
  sceneS2: { optIn: true, exp: { paused: false }, roles: () => [SC[1], K[1]], playlist: () => ({ paths: rot(SC_PL(), 2), settings: PS() }),
    async pre() { await scenesOn(); }, async enter(c) { c.playlist = true; c.fresh = true; await playFast(c, rot(SC_PL(), 2), PS()); } },
  // the scene playlist at s1 FOLLOWING the global rotation: advance-on-end, no minimum / maximum, "Separate timing for
  // scenes" off — nothing moves the scene (opt-in: the global scene-timing cell)
  sceneSGlobal: { optIn: true, exp: { paused: false }, roles: () => [SC[0], SC[1]], playlist: () => ({ paths: rot(SC_PL(), 1), settings: PS({ overrideGlobalSettings: false }) }),
    async pre() { await scenesOn({ globalSwitchWhenVideoEnds: true, globalIntervalSeconds: 0, globalMaxPlaySeconds: 0, globalSeparateSceneTiming: false, globalSwitchScenesAfterSeconds: 1800 }); },
    async enter(c) { c.playlist = true; c.fresh = true; await playFast(c, rot(SC_PL(), 1), PS({ overrideGlobalSettings: false })); } },
  // programs at the seams (opt-in; `prog`: afterControl also checks the player's program against /current
  // and the armed switch). All rotation runs inside the player's `prog:main`.
  // an advance-on-end program armed for the end of k1 (30 s: the cells have time, a backend restart too) over [k1..k4]
  programArmed: { optIn: true, prog: true, exp: { paused: false }, roles: () => [K[0], K[1]], playlist: () => PROG_ARMED(),
    async enter(c) { c.playlist = true; c.fresh = true; await post("/playlist/play", PROG_ARMED());
      c.ok = (await waitSettled(12000, K[0])) && (await waitFor(async () => (await live()).some((t) => t.phase === "waiting_start"), 8000, 50));
      c.pending = true; } },
  // the `pending` program (k4 10 s → k1 → k2), user-paused once it played 2.5 s: its clocks stand still
  programHeld: { optIn: true, prog: true, exp: { paused: true }, roles: () => [K[3], K[0]], playlist: PENDING_PL,
    async enter(c) { await STATES.pending.enter(c); if (c.ok === false) return;
      c.ok = await waitFor(async () => (progOf(await ctl.call("state"))?.played_ms ?? 0) >= 2500, 9000, 100);
      if (c.ok) await post("/pause"); } },
  // a running timed playlist, every output covered by a fullscreen window and the cover hold engaged
  coverHeld: { optIn: true, prog: true, exp: { paused: false }, roles: () => [K[0], K[1]],
    async enter(c) { await STATES.playlist.enter(c); if (c.ok === false) return;
      await cover("fullscreen"); c.ok = await waitFor(heldNow, 4000, 50); c.covered = true; } },
};

// ---------------------------------------------------------------- controls
// Each: { run(c), switch?: waits for the switch to settle, check?(c) → violations[], pre?(c) before the UI loads,
//         exp?: oracle expectations, noSwitch?: no switch may be requested, rearms?: may cancel + re-arm an aligned
//         switch, states?: only these states (else every state but the opt-in ones) }
const srcFor = (snap, p) => sourcesOf(snap.st).filter(([, n]) => n.path === p);
const itemTargets = ["shown", "other", "off"];
const pick = (c, t) => (t === "shown" ? c.shown : t === "other" ? c.other : K[3] === c.shown ? K[2] : K[3]);
const C = {};
for (const t of itemTargets) {
  C[`itemVol:${t}`] = { async run(c) {
    c.target = pick(c, t); if (!c.target) return c.skip = "no target";
    await ui(`await m.openSide(${JSON.stringify(TITLE(c.target))}); await m.sleep(500); m.setValue(m.modalRange(0), 37, "volume slider");`);
    await sleep(170); c.during = await snapshot();
    await sleep(500); await ui(`m.closeModal();`);
  }, check(c) {
    const v = []; const want = VolumeDb(37);
    for (const [id, n] of srcFor(c.during, c.target)) if (!near(n.gain?.user ?? 0, want)) v.push(`live drag didn't reach ${id}(${TITLE(c.target)}): ${n.gain?.user}`);
    const ov = (c.after.lib || []).find((i) => i.videoPath === c.target)?.volumeOverride;
    if (ov !== 37) v.push(`${TITLE(c.target)} volumeOverride ${ov}, expected 37`);
    return v;
  } };
  C[`itemSpd:${t}`] = { async run(c) {
    c.target = pick(c, t); if (!c.target) return c.skip = "no target";
    await ui(`await m.openSide(${JSON.stringify(TITLE(c.target))}); await m.sleep(500); m.setValue(m.modalRange(1), 1.7, "speed slider");`);
    await sleep(170); c.during = await snapshot();
    await sleep(500); await ui(`m.closeModal();`);
  }, check(c) {
    const v = [];
    for (const [id, n] of srcFor(c.during, c.target)) if (!near(n.speed, 1.7, 0.001)) v.push(`live drag didn't reach ${id}(${TITLE(c.target)}): ${n.speed}`);
    const ov = (c.after.lib || []).find((i) => i.videoPath === c.target)?.speedOverride;
    if (ov !== 1.7) v.push(`${TITLE(c.target)} speedOverride ${ov}, expected 1.7`);
    return v;
  } };
  C[`itemVolReset:${t}`] = { async pre(c) { c.target = pick(c, t); if (c.target) await post("/library/volume", { path: c.target, intValue: 30 }); },
    async run(c) {
      if (!c.target) return c.skip = "no target";
      await ui(`await m.openSide(${JSON.stringify(TITLE(c.target))}); await m.sleep(500); m.click(m.modalReset(0), "volume reset");`);
      await sleep(600); await ui(`m.closeModal();`);
    }, check(c) {
      const ov = (c.after.lib || []).find((i) => i.videoPath === c.target)?.volumeOverride;
      return ov == null ? [] : [`${TITLE(c.target)} volumeOverride ${ov} after reset`];
    } };
  C[`playlistBarVol:${t}`] = { async run(c) {
    c.target = pick(c, t);
    const inPlaylistBar = await ui(`return !!m.playlistBar(${JSON.stringify(TITLE(c.target))});`);
    if (!c.target || !inPlaylistBar) return c.skip = "target not in the playlist bar";
    await ui(`await m.openSideBar(${JSON.stringify(TITLE(c.target))}); await m.sleep(500); m.setValue(m.modalRange(0), 42, "volume slider");`);
    await sleep(700); await ui(`m.closeModal();`);
  }, check(c) {
    const ov = (c.after.lib || []).find((i) => i.videoPath === c.target)?.volumeOverride;
    return ov === 42 ? [] : [`${TITLE(c.target)} volumeOverride ${ov}, expected 42`];
  }, noSwitch: true };
}
// A REAL drag on an item's slider (40 steps over ~1.6 s), every source sampled every 40 ms meanwhile:
// no source of another item may move — even for a moment (A's speed must not leak into B during a
// transition; the single-step cells above only look at the target, and only once)
const effectiveOf = (c, p, field, global) => (c.before.lib || []).find((i) => i.videoPath === p)?.[field] ?? global;
for (const [kind, idx, field, from, to] of [["Spd", 1, "speedOverride", 1.0, 2.6], ["Vol", 0, "volumeOverride", 80, 20]]) for (const t of ["shown", "other"]) {
  C[`item${kind}Drag:${t}`] = { async run(c) {
    c.target = pick(c, t); if (!c.target) return c.skip = "no target";
    await ui(`await m.openSide(${JSON.stringify(TITLE(c.target))}); await m.sleep(500);`);
    c.samples = []; let on = true;
    const sampler = (async () => { while (on) { try { c.samples.push({ t: Date.now(), st: await ctl.call("state") }); } catch {} await sleep(40); } })();
    await ui(`await m.drag(m.modalRange(${idx}), ${from}, ${to}, 40, 40, "slider");`);
    await sleep(400); on = false; await sampler;
    c.previewBodies = await js(`window.__mxReq.slice(-20)`);
    await ui(`m.closeModal();`);
  }, check(c) {
    const v = [];
    for (const { st } of c.samples) for (const [id, n] of sourcesOf(st)) {
      if (n.path === c.target) continue;
      if (kind === "Spd") { const want = Math.min(4, Math.max(0.1, effectiveOf(c, n.path, field, c.before.s.speed)));
        if (!near(n.speed, want, 0.001)) v.push(`${id}(${TITLE(n.path)}) speed ${n.speed} while ${TITLE(c.target)}'s slider moved (its own: ${want})`); }
      else { const want = VolumeDb(effectiveOf(c, n.path, field, c.before.s.volume));
        if (!near(n.gain?.user ?? 0, want)) v.push(`${id}(${TITLE(n.path)}) gain.user ${n.gain?.user} while ${TITLE(c.target)}'s slider moved (its own: ${want})`); }
    }
    const ov = (c.after.lib || []).find((i) => i.videoPath === c.target)?.[field];
    if (ov !== to) v.push(`${TITLE(c.target)} ${field} ${ov}, expected ${to}`);
    if (v.length) v.push(`preview bodies: ${JSON.stringify((c.previewBodies || []).slice(0, 3).map((b) => String(b).replace(/\/tmp\/liascape-mx-[^/]+\/home\/.local\/share\/liascape\/library\/imported\/[^/]+\//g, "")))}`);
    return [...new Set(v)].slice(0, 4).concat(v.slice(-1));
  } };
}
// global settings (the "other" live item gets its own override first, so the override/global split shows)
const setting = (name, key, value, drive) => {
  C[`set:${name}`] = { async pre(c) { if (c.other) { await post("/library/volume", { path: c.other, intValue: 30 }); await post("/library/speed", { path: c.other, doubleValue: 0.8 }); } },
    async run() { await ui(`m.tab("Settings"); await m.sleep(500); ${drive}`); await sleep(900); },
    check(c) { const got = c.after.s[key]; return JSON.stringify(got) === JSON.stringify(value) ? [] : [`settings.${key} = ${JSON.stringify(got)}, expected ${JSON.stringify(value)}`]; } };
};
// A REAL drag on the Settings page's GLOBAL Volume/Speed slider (40 steps over ~1.6 s), every source sampled
// every 40 ms: a wallpaper that follows the global (no override of its own for that field) follows the drag
// LIVE — through the values in between, during the drag (RED before: the global sliders only saved 250 ms
// after the last tick; nothing moved while dragging) — and one with its own override never moves, not even
// for a moment (override ?? global). The persisted value afterwards is the drag's last one.
for (const [kind, label, field, key, from, to, own, eps] of [["Vol", "Volume", "volumeOverride", "volume", 90, 20, 30, 0.02], ["Spd", "Playback speed", "speedOverride", "speed", 1.0, 2.5, 0.8, 0.001]]) {
  C[`globalDrag${kind}`] = {
    async pre(c) { if (c.other) await post(kind === "Vol" ? "/library/volume" : "/library/speed", kind === "Vol" ? { path: c.other, intValue: own } : { path: c.other, doubleValue: own }); },
    async run(c) {
      await ui(`m.tab("Settings"); await m.sleep(500);`);
      c.samples = []; let on = true;
      const sampler = (async () => { while (on) { try { c.samples.push({ t: Date.now(), st: await ctl.call("state") }); } catch {} await sleep(40); } })();
      c.t0 = Date.now();
      await ui(`await m.drag(m.input(${JSON.stringify(label)}), ${from}, ${to}, 40, 40, "global ${label} slider");`);
      c.t1 = Date.now();
      await sleep(900); on = false; await sampler;
    },
    check(c) {
      const v = [], lib = c.before.lib || [];
      const ownOf = (p) => lib.find((i) => i.videoPath === p)?.[field];
      const val = (n) => (kind === "Vol" ? n.gain?.user ?? 0 : n.speed);
      const wantOwn = (o) => (kind === "Vol" ? VolumeDb(o) : o);
      const seen = new Map(); // following source id → distinct values seen during the drag
      for (const { t, st } of c.samples) for (const [id, n] of sourcesOf(st)) {
        const o = ownOf(n.path);
        if (o != null) { if (!near(val(n), wantOwn(o), eps)) v.push(`${id}(${TITLE(n.path)}) has its own ${field} ${o} but ${key} ${val(n)} while the global slider moved`); continue; }
        if (t < c.t0 + 300 || t > c.t1) continue;
        if (!seen.has(id)) seen.set(id, new Set());
        seen.get(id).add(Math.round(val(n) * 1000) / 1000);
      }
      for (const [id, vals] of seen) if (vals.size < 3) v.push(`${id} follows the global but took only ${vals.size} value(s) during the drag (${[...vals].join(", ")}) — no live preview`);
      if (JSON.stringify(c.after.s[key]) !== JSON.stringify(to)) v.push(`settings.${key} = ${JSON.stringify(c.after.s[key])} after the drag, expected ${to}`);
      return [...new Set(v)].slice(0, 5);
    } };
}
setting("volume", "volume", 55, `m.setValue(m.input("Volume"), 55, "Volume");`);
setting("speed", "speed", 1.5, `m.setValue(m.input("Playback speed"), 1.5, "Playback speed");`);
setting("noAudio", "noAudio", true, `m.setMute(true);`);
setting("scaleFit", "videoScale", "fit", `await m.select("Fit to screen", "Fit");`);
setting("fps24", "videoFpsCap", 24, `m.setValue(m.input("Video frame rate cap"), 24, "fps");`);
setting("hwdecNo", "hwDec", "no", `await m.select("Hardware decoding", "no");`);
// "When video memory runs low" offers Switch between Stop and Pause: picked, it saves vramLowMode "switch" and the player
// takes it live (player.vram_low_mode; what it does: tests/program.rs::low_vram_switch_goes_to_the_next_item_that_fits)
C["set:vramSwitch"] = {
  async run(c) {
    await ui(`m.tab("Settings"); await m.sleep(500); m.click(m.row("When video memory runs low")?.querySelector(".sel"), "open"); await m.sleep(300);`);
    c.opts = await js(`[...document.querySelectorAll(".sel-pop .sel-opt")].map((o) => o.textContent.trim())`);
    await ui(`m.click(m.byText(".sel-pop .sel-opt", "Switch to a lighter one"), "Switch");`);
    c.mode = null; await waitFor(async () => (c.mode = await pget("player.vram_low_mode")) === "switch", 5000, 100);
  },
  check(c) {
    const v = [];
    if (JSON.stringify(c.opts) !== JSON.stringify(["Stop (free memory)", "Switch to a lighter one", "Pause", "Off"])) v.push(`options ${JSON.stringify(c.opts)}`);
    if (c.after.s.vramLowMode !== "switch") v.push(`settings.vramLowMode = ${JSON.stringify(c.after.s.vramLowMode)}, expected "switch"`);
    if (c.mode !== "switch") v.push(`player.vram_low_mode ${JSON.stringify(c.mode)}, expected "switch" (live)`);
    return v;
  } };
setting("noCache", "disableCache", true, `m.setCheck(m.input("Disable video cache"), true, "Disable video cache");`);
setting("demux64", "demuxerMaxMib", 64, `m.setValue(m.input("Read-ahead buffer (MiB)"), 64, "demuxer");`);
// numeric settings fields type freely and snap on blur (docs/decisions.md § "Let numeric fields be emptied while
// focused" — components/NumInput.tsx): focused, the field keeps
// exactly what was typed (empty / past the max) and nothing is saved; blur → clamped to min / max, saved
for (const [name, label, key, start, typed, want, adv] of [["clearToMin", "Read-ahead buffer (MiB)", "demuxerMaxMib", 40, "", 1, true],
  ["overToMax", "Video frame rate cap", "videoFpsCap", 24, "999", 480, false]]) {
  C[`num:${name}`] = { states: ["idle", "single"], noSwitch: true,
    async pre() { await post("/settings", { [key]: start, ...(adv ? { settingsLevel: "expert" } : {}) }); },
    async run(c) {
      await ui(`m.tab("Settings"); for (let i = 0; i < 60 && !m.input(${JSON.stringify(label)}); i++) await m.sleep(100);
        const el = m.input(${JSON.stringify(label)}); el.focus(); m.setValue(el, ${JSON.stringify(typed)}, ${JSON.stringify(label)});`);
      await sleep(900); // past the store's 250 ms save debounce
      c.focused = { field: await ui(`return m.input(${JSON.stringify(label)}).value;`), saved: (await http("GET", "/settings")).json?.[key] };
      await ui(`m.input(${JSON.stringify(label)}).blur();`); await sleep(900);
      c.blurred = await ui(`return m.input(${JSON.stringify(label)}).value;`);
    }, check(c) {
      const v = [];
      if (c.focused.field !== typed) v.push(`while focused the field shows ${JSON.stringify(c.focused.field)}, typed ${JSON.stringify(typed)}`);
      if (c.focused.saved !== start) v.push(`while focused settings.${key} = ${c.focused.saved} (typed ${JSON.stringify(typed)}; nothing may be saved before the blur)`);
      if (c.after.s[key] !== want) v.push(`after the blur settings.${key} = ${c.after.s[key]}, expected ${want}`);
      if (c.blurred !== String(want)) v.push(`after the blur the field shows ${JSON.stringify(c.blurred)}, expected "${want}"`);
      return v;
    } };
}
// switches
// (neither side of a running effect: a fuzz chain's incoming B can be k3)
C["cardApply"] = { switch: true, async run(c) { c.target = [K[2], K[1], K[3]].find((p) => p !== c.shown && p !== c.before.cur?.path); await ui(`m.click(m.card(${JSON.stringify(TITLE(c.target))})?.querySelector(".thumb-wrap"), "card");`); },
  exp: { paused: false }, check: (c) => expectShown(c, c.target, { effect: !!c.before.cur?.path }) };
C["playlistBarClick"] = { switch: true, async run(c) {
    for (const k of [K[2], K[1], K[0]]) if (k !== c.shown && (await ui(`return !!m.playlistBar(${JSON.stringify(TITLE(k))});`))) { c.target = k; break; }
    if (!c.target) return c.skip = "no other item in the playlist bar";
    await ui(`m.click(m.playlistBar(${JSON.stringify(TITLE(c.target))}), "playlistBar item");`); },
  exp: { paused: false }, check: (c) => [...expectShown(c, c.target, { effect: !!c.before.cur?.path }), ...psKept(c)] };
// item 1 is where "Start over" (the baseline's start) begins; under "Resume" Play goes back to the playlist's last item
C["playlistBarPlay"] = { switch: true, async run(c) { await ui(`m.click(document.querySelector(".play-btn"), "Play");`); },
  exp: { paused: false }, check: (c) => [...(c.before.ps?.settings?.playlistStart === "start_over" ? []
    : [`the playlist starts with "${c.before.ps?.settings?.playlistStart}", not the baseline's start_over: item 1 proves nothing`]),
  ...expectShown(c, c.after.ps?.videoPaths?.[0], { effect: !!c.before.cur?.path }), ...psKept(c)] };
// a wallpaper starting from nothing just appears: a card, the Play button, a stop in between. No effect (no transition
// when no wallpaper played before); the switch after it, over a real A, has its effect
C["fromNothing:noEffect"] = { states: ["idle"], switch: true, exp: { paused: false }, async run(c) {
    c.steps = [];
    const step = async (label, drive, wantEffect) => {
      const t0 = Date.now(); if (typeof drive === "function") await drive(); else await ui(drive); await sleep(400); await waitSettled(10000);
      const evs = events.filter((e) => e._t >= t0);
      c.steps.push({ label, wantEffect, sched: evs.filter((e) => e.event === "transition.scheduled").map((e) => e.effect_id ?? null), started: evs.filter((e) => e.event === "transition.started").map((e) => e.effect_id ?? null) });
    };
    await step("card from nothing", `m.click(m.card("k1")?.querySelector(".thumb-wrap"), "card");`, false);
    await step("card over k1", `m.click(m.card("k2")?.querySelector(".thumb-wrap"), "card");`, true);
    await post("/stop"); await sleep(300);
    await step("Play after a stop", `m.click(document.querySelector(".play-btn"), "Play");`, false);
    await step("next over the playlist", () => cliStep(c, "next"), true);
  }, async pre() { await post("/playlist/state", { videoPaths: [K[2], K[3]], settings: PS(), name: null }); },
  check(c) {
    const v = [];
    for (const s of c.steps) {
      if (!s.sched.length || !s.started.length) { v.push(`${s.label}: no switch (scheduled ${JSON.stringify(s.sched)}, started ${JSON.stringify(s.started)})`); continue; }
      const eff = s.started[s.started.length - 1];
      if (s.wantEffect && eff == null) v.push(`${s.label}: a cut, expected its effect`);
      if (!s.wantEffect && eff != null) v.push(`${s.label}: ran effect ${eff} with nothing on screen before it`);
    }
    return v;
  } };
// the playlist bar's border is on what plays, not on item 1: Shuffle's first pick is the player's, known to the UI by the
// `wallpaper-changed` event, which can beat the POST's own reply (a slow reply here makes that the case every time) or come
// after it. Rounds from nothing and over a playing shuffled session; each Play over one must leave what played (first ≠ last).
// …under both "When the playlist starts again" choices (resume: a Play from nothing comes back on the item it was on)
for (const [cell, start] of [["playlistMark:shufflePlay", "start_over"], ["playlistMark:shufflePlay:resume", "resume"]])
C[cell] = { states: ["idle"], switch: true, exp: { paused: false },
  async pre() { await post("/playlist/state", { videoPaths: [K[0], K[1], K[2], K[3]], settings: PS({ transitionDurationMs: 300, order: 1, playlistStart: start }), name: null }); },
  async run(c) {
    c.rounds = [];
    const slow = (re) => `const f = window.__mxF = window.__mxF || window.fetch; window.fetch = ${re ? `async (u, o) => { const r = await f(u, o); if (${re}.test(String(u))) await new Promise((d) => setTimeout(d, 400)); return r; }` : "f"};`;
    for (const [how, re] of [["as it comes", null], ["reply after the event", "/playlist\\/play$/"], ["/current's reply late", "/\\/current$/"]]) {
      for (let i = 0; i < 4; i++) {
        if (i % 2 === 0 && (await http("GET", "/current")).json?.path) { await ui(`m.click(m.stopBtn(), "Stop");`); await sleep(400); }
        const prev = (await http("GET", "/current")).json?.path ?? null;
        // every mark the bar shows from the click on: the old item until the new one starts, never a guess in between
        await ui(`${slow(re)} window.__mxSeen = new Set(); clearInterval(window.__mxPoll); window.__mxPoll = setInterval(() => { for (const t of m.playing().playlistBar) window.__mxSeen.add(t); }, 10); m.click(document.querySelector(".play-btn"), "Play");`);
        await sleep(300); await waitSettled(10000); await sleep(re ? 800 : 400);
        const cur = (await http("GET", "/current")).json?.path, marks = await ui(`clearInterval(window.__mxPoll); return m.playing().playlistBar;`);
        c.rounds.push({ how, from: i % 2 === 0 ? "nothing" : "playing", cur: TITLE(cur), marks, prev: prev && TITLE(prev), seen: await ui(`return [...window.__mxSeen];`) });
      }
    }
    await ui(slow(null));
  }, check(c) {
    const v = [];
    for (const r of c.rounds) if (JSON.stringify(r.marks) !== JSON.stringify([r.cur])) v.push(`Play (${r.how}, from ${r.from}): ${r.cur} plays, the bar marks ${JSON.stringify(r.marks)}`);
    for (const r of c.rounds) { const odd = r.seen.filter((t) => t !== r.cur && t !== r.prev); if (odd.length) v.push(`Play (${r.how}, from ${r.prev ?? "nothing"}, to ${r.cur}): the bar marked ${JSON.stringify(odd)} on the way`); }
    // the shuffle must have moved somewhere for the start-over rounds to prove anything; under "resume" a Play coming back
    // on the item it was on is the correct result (the marks checks above still hold for every round)
    if (start === "start_over" && c.rounds.every((r) => r.cur === "k1")) v.push("every shuffled Play started on k1: the cell proved nothing");
    return v;
  } };
// "travel to running wallpaper on app open" (docs/decisions.md § "Travel to the playing wallpaper once per session, spotlit
// in the playing green"): a small window (the grid and the playlist bar overflow),
// the item LAST in both plays, the page reloads (= the app opens): the playing card sits inside the Library's scroll view
// and the playing bar item inside the bar's row, without a wheel or a click. RED on the old UI: both stayed at 0.
C["travel:appOpen"] = { states: ["idle"], switch: true, exp: { paused: false }, async run(c) {
    const lib = (await http("GET", "/library")).json || [];
    const s0 = await getSettings();
    try {
      // large cards in a small window: a column or two, so the last video card sits below the fold
      await post("/settings", { ...s0, cardSize: "Large" });
      // title Z→A: the scenes first, so the last video (k1) is the grid's last card
      c.sort0 = await js(`localStorage.getItem("liascape.libSort")`); await js(`localStorage.setItem("liascape.libSort", "1"); true`);
      win.setContentSize(480, 430); await sleep(300); await loadUi(); await sleep(400); // 430: one Large card fits the grid under the playlist bar (its head gap leaves room for the dock magnification)
      const order = await js(`[...document.querySelectorAll(".lib-scroll .card.lib .lib-title")].map((e) => e.dataset.title)`);
      const vids = order.map((t) => lib.find((i) => i.title === t)).filter((i) => i && !i.isScene); // the scenes are off here (s3 crashes)
      const last = vids[vids.length - 1]?.videoPath;
      // the scenes pad the bar (they're skipped while scene support is off) so its row overflows too
      const bar = [...lib.filter((i) => i.videoPath !== last).map((i) => i.videoPath), last];
      c.last = TITLE(last);
      await post("/playlist/state", { videoPaths: bar, settings: PS(), name: null });
      await post("/playlist/play-from", { paths: bar, startIndex: bar.length - 1, settings: PS() });
      await waitSettled(10000, last); await sleep(300);
      await loadUi();
      const look = `(() => { const at = (sc, el, ax) => { if (!sc || !el) return null; const s = sc.getBoundingClientRect(), r = el.getBoundingClientRect();
          const off = ax === "y" ? r.top - s.top + sc.scrollTop : r.left - s.left + sc.scrollLeft, len = ax === "y" ? s.height : s.width, size = ax === "y" ? r.height : r.width;
          const a = ax === "y" ? r.top - s.top : r.left - s.left;
          return { inView: a >= -1 && a + size <= len + 1, hiddenAtZero: off + size > len + 1, scroll: Math.round(ax === "y" ? sc.scrollTop : sc.scrollLeft) }; };
        return { grid: at(document.querySelector(".lib-scroll"), document.querySelector(".lib-scroll .card.playing"), "y"),
                 bar: at(document.querySelector(".playlist-bar-row"), document.querySelector(".pl-item.playing"), "x") }; })()`;
      await waitFor(async () => { const r = (c.r = await js(look)); return r.grid?.inView && r.bar?.inView; }, 2500, 100);
      c.r = await js(look);
    } finally {
      await js(c.sort0 == null ? `localStorage.removeItem("liascape.libSort"); true` : `localStorage.setItem("liascape.libSort", ${JSON.stringify(c.sort0)}); true`);
      await post("/settings", { ...(await getSettings()), cardSize: s0.cardSize }); win.setContentSize(1400, 900); await sleep(300); await loadUi(); }
  }, check(c) {
    const v = [];
    for (const k of ["grid", "bar"]) {
      const r = c.r?.[k];
      if (!r) { v.push(`${k}: no playing element (${c.last} should play)`); continue; }
      if (!r.hiddenAtZero) v.push(`${k}: ${c.last} fits at scroll 0 — the cell proved nothing (window too big?)`);
      if (!r.inView) v.push(`${k}: on app open the playing ${c.last} is out of view (scroll ${r.scroll})`);
    }
    return v;
  } };
// "Go to playing" buttons (the Library's and the playlist bar's):
// the same setup as travel:appOpen (the last card / bar item plays, out of view at scroll 0), the open-time travel let finish,
// then both lists scrolled back to 0 and each button clicked → the playing card / item glides into view (mid-view) and rings
// (`.locate-flash`). RED on the old UI: no buttons.
C["travel:button"] = { states: ["idle"], switch: true, exp: { paused: false }, async run(c) {
    const lib = (await http("GET", "/library")).json || [];
    const s0 = await getSettings();
    try {
      await post("/settings", { ...s0, cardSize: "Large" });
      c.sort0 = await js(`localStorage.getItem("liascape.libSort")`); await js(`localStorage.setItem("liascape.libSort", "1"); true`);
      win.setContentSize(480, 430); await sleep(300); await loadUi(); await sleep(400); // 430: one Large card fits the grid under the playlist bar (its head gap leaves room for the dock magnification)
      const order = await js(`[...document.querySelectorAll(".lib-scroll .card.lib .lib-title")].map((e) => e.dataset.title)`);
      const vids = order.map((t) => lib.find((i) => i.title === t)).filter((i) => i && !i.isScene);
      const last = vids[vids.length - 1]?.videoPath;
      const bar = [...lib.filter((i) => i.videoPath !== last).map((i) => i.videoPath), last];
      c.last = TITLE(last);
      await post("/playlist/state", { videoPaths: bar, settings: PS(), name: null });
      await post("/playlist/play-from", { paths: bar, startIndex: bar.length - 1, settings: PS() });
      await waitSettled(10000, last); await sleep(300);
      await loadUi(); await sleep(1500); // the app-open travel runs and finishes first
      await js(`document.querySelector(".lib-scroll").scrollTop = 0; document.querySelector(".playlist-bar-row").scrollLeft = 0; true`);
      await sleep(300);
      const look = `(() => { const at = (sc, el, ax) => { if (!sc || !el) return null; const s = sc.getBoundingClientRect(), r = el.getBoundingClientRect();
          const a = ax === "y" ? r.top - s.top : r.left - s.left, len = ax === "y" ? s.height : s.width, size = ax === "y" ? r.height : r.width;
          return { a: Math.round(a), size: Math.round(size), len: Math.round(len), inView: a >= -1 && a + size <= len + 1, mid: Math.abs(a + size / 2 - len / 2), flash: el.classList.contains("locate-flash"),
                   scroll: Math.round(ax === "y" ? sc.scrollTop : sc.scrollLeft) }; };
        return { grid: at(document.querySelector(".lib-scroll"), document.querySelector(".lib-scroll .card.playing"), "y"),
                 bar: at(document.querySelector(".playlist-bar-row"), document.querySelector(".pl-item.playing"), "x"),
                 btn: { library: !!document.querySelector('[data-go-playing="library"]:not(:disabled)'), bar: !!document.querySelector('[data-go-playing="bar"]:not(:disabled)') } }; })()`;
      c.before = await js(look);
      c.flashSeen = { grid: false, bar: false };
      for (const [k, sel] of [["grid", '[data-go-playing="library"]'], ["bar", '[data-go-playing="bar"]']]) {
        const ok = await js(`(() => { const b = document.querySelector('${sel}'); if (!b || b.disabled) return false; b.click(); return true; })()`);
        if (!ok) continue;
        await waitFor(async () => { const r = await js(look); if (r[k]?.flash) c.flashSeen[k] = true; return r[k]?.inView && r[k].flash; }, 2500, 50);
      }
      c.r = await js(look);
      console.log(`        travel:button before ${JSON.stringify(c.before)} after ${JSON.stringify(c.r)}`);
    } finally {
      await js(c.sort0 == null ? `localStorage.removeItem("liascape.libSort"); true` : `localStorage.setItem("liascape.libSort", ${JSON.stringify(c.sort0)}); true`);
      await post("/settings", { ...(await getSettings()), cardSize: s0.cardSize }); win.setContentSize(1400, 900); await sleep(300); await loadUi(); }
  }, check(c) {
    const v = [];
    for (const [k, b] of [["grid", "library"], ["bar", "bar"]]) {
      if (!c.before?.btn?.[b]) { v.push(`no enabled "go to playing" button in the ${b === "bar" ? "playlist bar" : "Library top bar"}`); continue; }
      const r0 = c.before?.[k], r = c.r?.[k];
      if (!r) { v.push(`${k}: no playing element (${c.last} should play)`); continue; }
      if (r0?.inView) v.push(`${k}: ${c.last} already in view at scroll 0 — the cell proved nothing`);
      if (!r.inView) v.push(`${k}: after the button the playing ${c.last} is out of view (scroll ${r.scroll})`);
      if (!c.flashSeen[k]) v.push(`${k}: the playing ${c.last} never got the locate ring`);
    }
    return v;
  } };
// "mark the wallpapers already downloaded in Browse": a local Wallpaper Engine folder with two video
// items — "900000001" (the Workshop id of the library's s1: the same item, whatever its type there) and "9002" (not in the
// library) — Browse → that source: the first card says "In library", the second doesn't. RED on the old UI: no badge.
C["browse:inLibrary"] = { states: ["idle"], noSwitch: true, async run(c) {
    const ws = path.join(path.dirname(path.dirname(path.dirname(path.dirname(K[0])))), "we-inlib");
    for (const [id, title] of [["900000001", "weIn"], ["9002", "weOut"]]) {
      const d = path.join(ws, id); fs.mkdirSync(d, { recursive: true });
      fs.copyFileSync(K[0], path.join(d, "v.mp4"));
      fs.writeFileSync(path.join(d, "project.json"), JSON.stringify({ title, type: "video", file: "v.mp4" }));
    }
    const s0 = await getSettings();
    c.libHasS1 = ((await http("GET", "/library")).json || []).some((i) => i.workshopId === "900000001");
    try {
      await post("/settings", { ...s0, workshopFolder: ws, autoAddWeWallpapersToLibrary: false });
      const srcs = (await http("GET", "/sources")).json || [];
      const weName = (srcs.find?.((x) => x.index === 3) ?? srcs[3])?.name;
      await ui(`m.tab("Browse"); await m.sleep(500); await ${BS.only(JSON.stringify(weName))}; document.querySelector(".tb-refresh").click();`);
      c.listed = await waitFor(() => ui(`return !!m.browseCard("weIn") && !!m.browseCard("weOut");`), 8000, 150);
      c.badges = await ui(`return Object.fromEntries(["weIn", "weOut"].map((t) => [t, m.browseCard(t)?.querySelector("[data-in-library]")?.textContent?.trim() ?? null]));`);
    } finally {
      await post("/settings", { ...(await getSettings()), workshopFolder: s0.workshopFolder, autoAddWeWallpapersToLibrary: s0.autoAddWeWallpapersToLibrary });
      await ui(`m.tab("Library"); await m.sleep(400);`);
    }
  }, check(c) {
    const v = [];
    if (!c.libHasS1) v.push("the library has no item with Workshop id 900000001 (s1) — the fixture is off");
    if (!c.listed || !c.badges) return [...v, "Browse never listed weIn and weOut within 8 s of a click on its source's name (browse:switchSource covers a slow switch)"];
    if (c.badges.weIn !== "In library") v.push(`weIn (in the library as s1): badge ${JSON.stringify(c.badges.weIn)}, expected "In library"`);
    if (c.badges.weOut != null) v.push(`weOut (not in the library): badge ${JSON.stringify(c.badges.weOut)}, expected none`);
    return v;
  } };
// a source switch while the old list's remote thumbnails still load: the new source's list shows at once. Staged: the first
// source's list is a stubbed page of 24 cards with remote thumbnails, and every /img response is held 8 s once its headers
// arrive (a slow connection behind the /img proxy) — the loads fill the browser's 6 connections to the backend. RED when the
// old cards' thumbnails keep loading: the Wallpaper Engine (Local) /browse queues behind them, the old list under the new pill.
C["browse:switchSource"] = { states: ["idle"], noSwitch: true, async run(c) {
    const ws = path.join(path.dirname(path.dirname(path.dirname(path.dirname(K[0])))), "we-switch"), d = path.join(ws, "9101");
    fs.mkdirSync(d, { recursive: true });
    fs.copyFileSync(K[0], path.join(d, "v.mp4"));
    fs.writeFileSync(path.join(d, "project.json"), JSON.stringify({ title: "weSw", type: "video", file: "v.mp4" }));
    const s0 = await getSettings();
    const wr = session.defaultSession.webRequest, filter = { urls: ["<all_urls>"] }, isImg = (u) => /\/img\?/.test(u);
    const held = new Set(), live = new Set(); // live: the /img requests sent and not finished
    wr.onBeforeRequest(filter, (q, cb) => { if (isImg(q.url)) live.add(q.id); cb({}); });
    wr.onErrorOccurred(filter, (q) => live.delete(q.id));
    wr.onHeadersReceived(filter, (q, cb) => {
      if (!isImg(q.url)) return cb({});
      const go = () => { held.delete(go); clearTimeout(t); live.delete(q.id); cb({}); }, t = setTimeout(go, 8000); held.add(go);
    });
    try {
      await post("/settings", { ...s0, workshopFolder: ws, autoAddWeWallpapersToLibrary: false });
      const srcs = (await http("GET", "/sources")).json || [];
      const name = (i) => (srcs.find?.((x) => x.index === i) ?? srcs[i])?.name;
      c.from = name(0); c.to = name(3);
      const items = Array.from({ length: 24 }, (_, i) => ({ title: `sw-${i + 1}`, thumbnailUrl: `https://thumb.invalid/sw-${i + 1}.jpg`, animatedThumbnailUrl: null,
        pageUrl: `https://thumb.invalid/page/${i + 1}`, isScene: false, workshopId: null, addedAt: null }));
      await js(`${BS.SHIM} (() => { const items = ${JSON.stringify(items)}, f = window.fetch; window.fetch = (u, o) => {
        if (String(u).split("?")[0].endsWith("/browse") && o?.method === "POST" && JSON.parse(o.body).source === 0)
          return Promise.resolve(new Response(JSON.stringify(JSON.parse(o.body).page > 1 ? [] : items), { status: 200, headers: { "Content-Type": "application/json" } }));
        return f(u, o); }; })(); true`);
      await ui(`m.tab("Browse"); await m.sleep(300); await ${BS.only(JSON.stringify(c.from))}; document.querySelector(".tb-refresh").click();`);
      await waitFor(() => live.size >= 6, 6000, 50);
      await sleep(300); // past the 6th: the rest queue
      c.pending = live.size;
      const t0 = Date.now();
      await ui(`await ${BS.only(JSON.stringify(c.to))};`);
      c.shown = await waitFor(() => ui(`return !!m.browseCard("weSw") && !m.browseCard("sw-1");`), 12000, 50);
      c.ms = Date.now() - t0;
      console.log(`        switchSource: ${c.pending} /img loads in flight at the switch, ${c.to}'s list after ${c.ms} ms`);
    } finally {
      wr.onBeforeRequest(filter, null); wr.onErrorOccurred(filter, null); wr.onHeadersReceived(filter, null);
      for (const go of [...held]) go();
      await post("/settings", { ...(await getSettings()), workshopFolder: s0.workshopFolder, autoAddWeWallpapersToLibrary: s0.autoAddWeWallpapersToLibrary });
      await ui(`m.tab("Library"); await m.sleep(400);`);
    }
  }, check(c) {
    if (!(c.pending >= 6)) return [`only ${c.pending} /img loads of ${c.from}'s stubbed list in flight at the switch (want ≥ 6, the browser's connections per host) — the cell proved nothing`];
    if (!c.shown) return [`${c.to}'s list never replaced ${c.from}'s within 12 s of its pill (${c.pending} thumbnail loads were in flight)`];
    return c.ms > 2500 ? [`${c.to}'s list showed ${c.ms} ms after its pill (≤ 2500): it waited for ${c.from}'s ${c.pending} thumbnail loads`] : [];
  } };
// a search while the list's remote thumbnails still load: the search's list shows at once. Unlike a source switch, a search
// keeps the old cards (and their loads) up until its reply lands, so nothing aborts them: only media on an origin of its own
// (its own 6 browser connections, `MEDIA` in api/client.ts) keeps the API call out of their queue. Staged: Wallpaper Engine
// (Local)'s unsearched list is a stubbed page of 24 cards with remote thumbnails, every /img response held 8 s once its headers
// arrive; the search itself is the real backend's (/browse with a query, over the network). RED when the search's /browse
// queues behind the held thumbnails.
C["browse:mediaPool"] = { states: ["idle"], noSwitch: true, async run(c) {
    const ws = path.join(path.dirname(path.dirname(path.dirname(path.dirname(K[0])))), "we-pool"), d = path.join(ws, "9102");
    fs.mkdirSync(d, { recursive: true });
    fs.copyFileSync(K[0], path.join(d, "v.mp4"));
    fs.writeFileSync(path.join(d, "project.json"), JSON.stringify({ title: "wePool", type: "video", file: "v.mp4" }));
    const s0 = await getSettings();
    const wr = session.defaultSession.webRequest, filter = { urls: ["<all_urls>"] }, isImg = (u) => /\/img\?/.test(u);
    const held = new Set(), live = new Set(), hosts = new Set(); // live: the /img requests sent and not finished
    wr.onBeforeRequest(filter, (q, cb) => { if (isImg(q.url)) { live.add(q.id); hosts.add(new URL(q.url).host); } cb({}); });
    wr.onErrorOccurred(filter, (q) => live.delete(q.id));
    wr.onHeadersReceived(filter, (q, cb) => {
      if (!isImg(q.url)) return cb({});
      const go = () => { held.delete(go); clearTimeout(t); live.delete(q.id); cb({}); }, t = setTimeout(go, 8000); held.add(go);
    });
    try {
      await post("/settings", { ...s0, workshopFolder: ws, autoAddWeWallpapersToLibrary: false });
      const srcs = (await http("GET", "/sources")).json || [];
      c.src = (srcs.find?.((x) => x.index === 3) ?? srcs[3])?.name;
      const items = Array.from({ length: 24 }, (_, i) => ({ title: `mp-${i + 1}`, thumbnailUrl: `https://thumb.invalid/mp-${i + 1}.jpg`, animatedThumbnailUrl: null,
        pageUrl: `https://thumb.invalid/page/${i + 1}`, isScene: false, workshopId: null, addedAt: null }));
      await js(`${BS.SHIM} (() => { const items = ${JSON.stringify(items)}, f = window.fetch; window.fetch = (u, o) => {
        if (String(u).split("?")[0].endsWith("/browse") && o?.method === "POST") { const b = JSON.parse(o.body);
          if (b.source === 3 && !b.query) return Promise.resolve(new Response(JSON.stringify(b.page > 1 ? [] : items), { status: 200, headers: { "Content-Type": "application/json" } })); }
        return f(u, o); }; })(); true`);
      await ui(`m.tab("Browse"); await m.sleep(300); await ${BS.only(JSON.stringify(c.src))}; document.querySelector(".tb-refresh").click();`);
      await waitFor(() => live.size >= 6, 6000, 50);
      await sleep(300); // past the 6th: the rest queue
      c.pending = live.size;
      const t0 = Date.now();
      await ui(`m.setValue(document.querySelector("input.search"), "wePool", "search box");`);
      c.shown = await waitFor(() => ui(`return !!m.browseCard("wePool") && !m.browseCard("mp-1");`), 12000, 50);
      c.ms = Date.now() - t0;
      c.hosts = [...hosts];
      console.log(`        mediaPool: ${c.pending} /img loads in flight (${c.hosts.join(", ")}) at the search, its list after ${c.ms} ms`);
    } finally {
      wr.onBeforeRequest(filter, null); wr.onErrorOccurred(filter, null); wr.onHeadersReceived(filter, null);
      for (const go of [...held]) go();
      await ui(`m.setValue(document.querySelector("input.search"), "", "search box");`).catch(() => {});
      await post("/settings", { ...(await getSettings()), workshopFolder: s0.workshopFolder, autoAddWeWallpapersToLibrary: s0.autoAddWeWallpapersToLibrary });
      await ui(`m.tab("Library"); await m.sleep(400);`);
    }
  }, check(c) {
    if (!(c.pending >= 6)) return [`only ${c.pending} /img loads of ${c.src}'s stubbed list in flight at the search (want ≥ 6, the browser's connections per host) — the cell proved nothing`];
    if (!c.shown) return [`the search's list never replaced ${c.src}'s stubbed one within 12 s (${c.pending} thumbnail loads were in flight)`];
    return c.ms > 2500 ? [`the search's list showed ${c.ms} ms after typing (≤ 2500): its /browse waited for ${c.pending} thumbnail loads on ${c.hosts.join(", ")}`] : [];
  } };
// a Browse card asks for its gif (/anim) only once its still (/still) is in: the still's request already downloads the gif
// both are made from, and the gifs of every card, mounted at once, queued ahead of the stills on screen for the media
// origin's 6 connections. Staged: Card previews → Always animate ("Not hovered": the gif); Wallpaper Engine (Local)'s list
// is a stubbed page of 24 cards with remote animated previews, every /still response held 4 s once its headers arrive (a
// slow download behind it). RED when a card's /anim is asked while its /still is still held (the gifs asked at mount).
C["browse:gifAfterStill"] = { states: ["idle"], noSwitch: true, async run(c) {
    const ws = path.join(path.dirname(path.dirname(path.dirname(path.dirname(K[0])))), "we-gifs"), d = path.join(ws, "9103");
    fs.mkdirSync(d, { recursive: true });
    fs.copyFileSync(K[0], path.join(d, "v.mp4"));
    fs.writeFileSync(path.join(d, "project.json"), JSON.stringify({ title: "weGifs", type: "video", file: "v.mp4" }));
    const s0 = await getSettings();
    const wr = session.defaultSession.webRequest, filter = { urls: ["<all_urls>"] };
    const cardOf = (u) => { const m = /[?&]u=([^&]+)/.exec(u); return m ? /ga-(\d+)\.gif/.exec(decodeURIComponent(m[1]))?.[1] ?? null : null; };
    const held = new Set(), stillAsked = new Set(), stillIn = new Set(), early = [], anims = new Set();
    wr.onBeforeRequest(filter, (q, cb) => {
      const n = cardOf(q.url);
      if (n && /\/still\?/.test(q.url)) stillAsked.add(n);
      if (n && /\/anim\?/.test(q.url)) { anims.add(n); if (!stillIn.has(n)) early.push(n); }
      cb({});
    });
    const done = (q) => { const n = cardOf(q.url); if (n && /\/still\?/.test(q.url)) stillIn.add(n); };
    httpDone.add(done);
    wr.onErrorOccurred(filter, (q) => { const n = cardOf(q.url); if (n && /\/still\?/.test(q.url)) stillIn.add(n); });
    wr.onHeadersReceived(filter, (q, cb) => {
      if (!(cardOf(q.url) && /\/still\?/.test(q.url))) return cb({});
      const go = () => { held.delete(go); clearTimeout(t); cb({}); }, t = setTimeout(go, 4000); held.add(go);
    });
    try {
      await post("/settings", { ...s0, workshopFolder: ws, autoAddWeWallpapersToLibrary: false });
      // through the page (a POST /settings reaches no open page): "Not hovered" plays the gif
      await ui(`m.tab("Settings"); await m.sleep(400); await m.select("Card previews", "Always animate"); await m.sleep(300);`);
      c.gifIdle = await waitFor(async () => (await getSettings()).previewNotHovered?.[0] === "gif", 4000, 100);
      const srcs = (await http("GET", "/sources")).json || [];
      c.src = (srcs.find?.((x) => x.index === 3) ?? srcs[3])?.name;
      const items = Array.from({ length: 24 }, (_, i) => ({ title: `ga-${i + 1}`, thumbnailUrl: `https://gif.invalid/ga-${i + 1}.gif`,
        animatedThumbnailUrl: `https://gif.invalid/ga-${i + 1}.gif`, pageUrl: `https://gif.invalid/page/${i + 1}`, isScene: false, workshopId: null, addedAt: null }));
      // the page's own fetch kept, put back after (later cells on this page get the real lists)
      await js(`${BS.SHIM} (() => { const items = ${JSON.stringify(items)}, f = window.__gaFetch = window.fetch; window.fetch = (u, o) => {
        if (String(u).split("?")[0].endsWith("/browse") && o?.method === "POST") { const b = JSON.parse(o.body);
          if (b.source === 3 && !b.query) return Promise.resolve(new Response(JSON.stringify(b.page > 1 ? [] : items), { status: 200, headers: { "Content-Type": "application/json" } })); }
        return f(u, o); }; })(); true`);
      await ui(`m.tab("Browse"); await m.sleep(300); await ${BS.only(JSON.stringify(c.src))}; document.querySelector(".tb-refresh").click();`);
      c.listed = await waitFor(() => ui(`return !!m.browseCard("ga-1");`), 8000, 100);
      await waitFor(() => held.size >= 6, 6000, 50);
      await sleep(1000); // the gifs a card mounts at once would be asked by now
      c.held = held.size; c.earlyHeld = early.length;
      for (const go of [...held]) go();
      // the held stills answer (the backend refuses gif.invalid: an error is "in" too), then their cards' gifs are asked
      await waitFor(() => anims.size >= 6 && [...stillAsked].every((n) => stillIn.has(n)), 8000, 100);
      await sleep(800);
      c.asked = stillAsked.size; c.anims = anims.size; c.early = [...new Set(early)];
      console.log(`        gifAfterStill: ${c.held} stills held, ${c.earlyHeld} gifs asked meanwhile; ${c.asked} stills asked, ${c.anims} gifs after`);
    } finally {
      wr.onBeforeRequest(filter, null); httpDone.delete(done); wr.onErrorOccurred(filter, null); wr.onHeadersReceived(filter, null);
      for (const go of [...held]) go();
      await js(`(() => { if (window.__gaFetch) { window.fetch = window.__gaFetch; delete window.__gaFetch; } })(); true`).catch(() => {});
      await ui(`m.tab("Settings"); await m.sleep(400); await m.select("Card previews", "Animate on hover"); await m.sleep(300);`).catch(() => {});
      await post("/settings", { ...(await getSettings()), workshopFolder: s0.workshopFolder, autoAddWeWallpapersToLibrary: s0.autoAddWeWallpapersToLibrary,
        previewOnHover: s0.previewOnHover, previewNotHovered: s0.previewNotHovered });
      await ui(`m.tab("Library"); await m.sleep(400);`);
    }
  }, check(c) {
    if (!c.gifIdle) return ["choosing Card previews → Always animate wasn't saved (\"Not hovered\" starts with the gif) — the cell proved nothing"];
    if (!c.listed) return [`${c.src}'s stubbed list never showed within 8 s`];
    if (!(c.held >= 6)) return [`only ${c.held} /still loads held (want ≥ 6, the browser's connections per host) — the cell proved nothing`];
    if (!(c.anims >= 6)) return [`only ${c.anims} cards asked for their gif after their still was in (want ≥ 6 of ${c.asked} stills asked) — the cell proved nothing`];
    const v = [];
    if (c.early.length) v.push(`${c.early.length} cards asked for their gif before their still was in (cards ${c.early.slice(0, 8).join(", ")}…): a card's still and gif hold two of the 6 connections for one download`);
    if (c.anims > c.asked) v.push(`${c.anims} gifs asked for ${c.asked} stills: cards whose still was never asked (off screen) asked for their gif`);
    return v;
  } };
// Browse's cards ask the media origin for nothing far from the screen: a still only for a card within half a screen of the
// view, a gif only for a card on screen. Chromium's own lazy loading reaches 1250-4000 px below the screen, and every gif
// of a card whose still came in was asked at once: those held the origin's 6 connections ahead of the cards on screen.
// Staged: Card previews → Always animate ("Not hovered": the gif); Wallpaper Engine (Local)'s list is a stubbed page of 200
// cards with remote animated previews (the backend refuses near.invalid at once: each still is in as an error, the gif
// asked after it); the cards' boxes against the grid's view at rest, then again two screens further down. RED when a still
// is asked for a card more than half a screen below or above the view, or a gif for a card off screen.
C["browse:nearStills"] = { states: ["idle"], noSwitch: true, async run(c) {
    const ws = path.join(path.dirname(path.dirname(path.dirname(path.dirname(K[0])))), "we-near"), d = path.join(ws, "9105");
    fs.mkdirSync(d, { recursive: true });
    fs.copyFileSync(K[0], path.join(d, "v.mp4"));
    fs.writeFileSync(path.join(d, "project.json"), JSON.stringify({ title: "weNear", type: "video", file: "v.mp4" }));
    const s0 = await getSettings();
    const wr = session.defaultSession.webRequest, filter = { urls: ["<all_urls>"] };
    const cardOf = (u) => { const m = /[?&]u=([^&]+)/.exec(u); return m ? /ns-(\d+)\.gif/.exec(decodeURIComponent(m[1]))?.[1] ?? null : null; };
    const stills = new Set(), anims = new Set();
    wr.onBeforeRequest(filter, (q, cb) => {
      const n = cardOf(q.url);
      if (n && /\/still\?/.test(q.url)) stills.add(n);
      if (n && /\/anim\?/.test(q.url)) anims.add(n);
      cb({});
    });
    // each card's box against the grid's view, in screens: `top` / `bottom` of the card below the view's bottom (> 0) or
    // above its top (< 0)
    const boxes = () => js(`(() => { const sc = document.querySelector(".br-scroll"), b = sc.getBoundingClientRect(), h = b.height;
      return [...sc.querySelectorAll(".card.lib")].map((x) => { const r = x.getBoundingClientRect(), n = /ns-(\\d+)/.exec(x.dataset.key ?? "")?.[1];
        return n && { n, below: (r.top - b.bottom) / h, above: (b.top - r.bottom) / h }; }).filter(Boolean); })()`);
    const judge = (bx, asked, gifs) => {
      const far = bx.filter((x) => asked.has(x.n) && (x.below > 0.5 || x.above > 0.5)).map((x) => x.n);
      const off = bx.filter((x) => gifs.has(x.n) && (x.below >= 0 || x.above >= 0)).map((x) => x.n);
      return { asked: asked.size, gifs: gifs.size, far, off, farCards: bx.filter((x) => x.below > 1).length };
    };
    try {
      await post("/settings", { ...s0, workshopFolder: ws, autoAddWeWallpapersToLibrary: false });
      await ui(`m.tab("Settings"); await m.sleep(400); await m.select("Card previews", "Always animate"); await m.sleep(300);`);
      c.gifIdle = await waitFor(async () => (await getSettings()).previewNotHovered?.[0] === "gif", 4000, 100);
      const srcs = (await http("GET", "/sources")).json || [];
      c.src = (srcs.find?.((x) => x.index === 3) ?? srcs[3])?.name;
      const items = Array.from({ length: 200 }, (_, i) => ({ title: `ns-${i + 1}`, thumbnailUrl: `https://near.invalid/ns-${i + 1}.gif`,
        animatedThumbnailUrl: `https://near.invalid/ns-${i + 1}.gif`, pageUrl: `https://near.invalid/page/ns-${i + 1}`, isScene: false, workshopId: null, addedAt: null }));
      await js(`${BS.SHIM} (() => { const items = ${JSON.stringify(items)}, f = window.__nsFetch = window.fetch; window.fetch = (u, o) => {
        if (String(u).split("?")[0].endsWith("/browse") && o?.method === "POST") { const b = JSON.parse(o.body);
          if (b.source === 3 && !b.query) return Promise.resolve(new Response(JSON.stringify(b.page > 1 ? [] : items), { status: 200, headers: { "Content-Type": "application/json" } })); }
        return f(u, o); }; })(); true`);
      await ui(`m.tab("Browse"); await m.sleep(300); await ${BS.only(JSON.stringify(c.src))}; document.querySelector(".tb-refresh").click();`);
      c.listed = await waitFor(() => ui(`return !!m.browseCard("ns-1");`), 8000, 100);
      await sleep(2000); // every still the cards ask for at rest, and the gifs after them
      c.rest = judge(await boxes(), stills, anims);
      const s1 = new Set(stills), a1 = new Set(anims);
      await js(`(() => { const sc = document.querySelector(".br-scroll"); sc.scrollTop += 2 * sc.clientHeight; })(); true`);
      await sleep(2000);
      c.scrolled = judge(await boxes(), new Set([...stills].filter((n) => !s1.has(n))), new Set([...anims].filter((n) => !a1.has(n))));
      console.log(`        nearStills: at rest ${c.rest.asked} stills / ${c.rest.gifs} gifs (${c.rest.far.length} far, ${c.rest.off.length} gifs off screen; ${c.rest.farCards} cards a screen below); scrolled ${c.scrolled.asked} / ${c.scrolled.gifs} more (${c.scrolled.far.length} far, ${c.scrolled.off.length} off)`);
    } finally {
      wr.onBeforeRequest(filter, null);
      await js(`(() => { const sc = document.querySelector(".br-scroll"); if (sc) sc.scrollTop = 0; if (window.__nsFetch) { window.fetch = window.__nsFetch; delete window.__nsFetch; } })(); true`).catch(() => {});
      await ui(`m.tab("Settings"); await m.sleep(400); await m.select("Card previews", "Animate on hover"); await m.sleep(300);`).catch(() => {});
      await post("/settings", { ...(await getSettings()), workshopFolder: s0.workshopFolder, autoAddWeWallpapersToLibrary: s0.autoAddWeWallpapersToLibrary,
        previewOnHover: s0.previewOnHover, previewNotHovered: s0.previewNotHovered });
      await ui(`m.tab("Library"); await m.sleep(400);`);
    }
  }, check(c) {
    if (!c.gifIdle) return ["choosing Card previews → Always animate wasn't saved (\"Not hovered\" starts with the gif) — the cell proved nothing"];
    if (!c.listed) return [`${c.src}'s stubbed list never showed within 8 s`];
    if (!(c.rest.farCards >= 20)) return [`only ${c.rest.farCards} cards more than a screen below the view (want ≥ 20) — the cell proved nothing`];
    if (!(c.rest.asked >= 6 && c.rest.gifs >= 6)) return [`at rest only ${c.rest.asked} stills and ${c.rest.gifs} gifs asked (want ≥ 6 each) — the cell proved nothing`];
    const v = [];
    for (const [k, r] of [["at rest", c.rest], ["two screens down", c.scrolled]]) {
      if (r.far.length) v.push(`${k}: ${r.far.length} of ${r.asked} stills asked for cards more than a screen from the view (cards ${r.far.slice(0, 8).join(", ")}…): they hold the media origin's 6 connections ahead of the cards on screen`);
      if (r.off.length) v.push(`${k}: ${r.off.length} of ${r.gifs} gifs asked for cards off screen (cards ${r.off.slice(0, 8).join(", ")}…)`);
    }
    // the cards already asked for at rest ask nothing new down there: only a clean rest makes the scroll's count a test
    if (!v.length && !(c.scrolled.asked >= 6 && c.scrolled.gifs >= 6)) return [`after the scroll only ${c.scrolled.asked} stills and ${c.scrolled.gifs} gifs asked (want ≥ 6 each) — the cell proved nothing`];
    return v;
  } };
// A Browse card whose picture couldn't be had (the network away for a moment) asks again when the PC is online again, or when
// it comes back into view, and only then: at rest nothing is asked, two asks are seconds apart, and the network's return asks
// for the cards in view alone, the others as they come into view (components/pictureRetry.ts).
// Staged as browse:nearStills, every card's still and gif refused until the network is "back"; from then on each is answered
// with a library video's own frame. Asks are counted by the gifs': Chromium asks for a still again by itself as the gif's
// failed backgroundImage is painted again. RED when a card on screen stays empty after the network's return.
C["browse:lostPicture"] = { states: ["idle"], noSwitch: true, async run(c) {
    const ws = path.join(path.dirname(path.dirname(path.dirname(path.dirname(K[0])))), "we-lost"), d = path.join(ws, "9106");
    fs.mkdirSync(d, { recursive: true });
    fs.copyFileSync(K[0], path.join(d, "v.mp4"));
    fs.writeFileSync(path.join(d, "project.json"), JSON.stringify({ title: "weLost", type: "video", file: "v.mp4" }));
    const s0 = await getSettings();
    const wr = session.defaultSession.webRequest, filter = { urls: ["<all_urls>"] };
    const cardOf = (u) => { const m = /[?&]u=([^&]+)/.exec(u); return m ? /lp-(\d+)\.gif/.exec(decodeURIComponent(m[1]))?.[1] ?? null : null; };
    let up = false, stills = {}, anims = {};
    wr.onBeforeRequest(filter, (q, cb) => {
      const n = cardOf(q.url);
      if (!n) return cb({});
      const t = /\/anim\?/.test(q.url) ? anims : stills;
      t[n] = (t[n] ?? 0) + 1;
      if (!up) return cb({ cancel: true });
      const u = new URL(q.url);
      u.pathname = "/still"; u.searchParams.set("u", K[0]);
      cb({ redirectURL: u.href });
    });
    const sum = (t) => Object.values(t).reduce((x, y) => x + y, 0);
    // the cards on screen, and whether each shows its still
    const onScreen = () => js(`(() => { const sc = document.querySelector(".br-scroll"), b = sc.getBoundingClientRect();
      return [...sc.querySelectorAll(".card.lib")].map((x) => { const r = x.getBoundingClientRect(), n = /lp-(\\d+)/.exec(x.dataset.key ?? "")?.[1];
        return n && r.bottom > b.top && r.top < b.bottom && { n, shown: x.querySelector("img.thumb").naturalWidth > 0 }; }).filter(Boolean); })()`);
    const scrollTo = (screens) => js(`(() => { const sc = document.querySelector(".br-scroll"); sc.scrollTop = ${screens} * sc.clientHeight; })(); true`);
    const quiet = async () => { let was = -1; await waitFor(() => { const now = sum(stills) + sum(anims), still = now === was; was = now; return still; }, 8000, 700); };
    try {
      await post("/settings", { ...s0, workshopFolder: ws, autoAddWeWallpapersToLibrary: false });
      await ui(`m.tab("Settings"); await m.sleep(400); await m.select("Card previews", "Always animate"); await m.sleep(300);`);
      c.gifIdle = await waitFor(async () => (await getSettings()).previewNotHovered?.[0] === "gif", 4000, 100);
      const srcs = (await http("GET", "/sources")).json || [];
      c.src = (srcs.find?.((x) => x.index === 3) ?? srcs[3])?.name;
      const items = Array.from({ length: 200 }, (_, i) => ({ title: `lp-${i + 1}`, thumbnailUrl: `https://lost.invalid/lp-${i + 1}.gif`,
        animatedThumbnailUrl: `https://lost.invalid/lp-${i + 1}.gif`, pageUrl: `https://lost.invalid/page/lp-${i + 1}`, isScene: false, workshopId: null, addedAt: null }));
      await js(`${BS.SHIM} (() => { const items = ${JSON.stringify(items)}, f = window.__lpFetch = window.fetch; window.fetch = (u, o) => {
        if (String(u).split("?")[0].endsWith("/browse") && o?.method === "POST") { const b = JSON.parse(o.body);
          if (b.source === 3 && !b.query) return Promise.resolve(new Response(JSON.stringify(b.page > 1 ? [] : items), { status: 200, headers: { "Content-Type": "application/json" } })); }
        return f(u, o); }; })(); true`);
      await ui(`m.tab("Browse"); await m.sleep(300); await ${BS.only(JSON.stringify(c.src))}; document.querySelector(".tb-refresh").click();`);
      c.listed = await waitFor(() => ui(`return !!m.browseCard("lp-1");`), 8000, 100);
      await waitFor(() => Object.keys(stills).length >= 6 && Object.keys(anims).length >= 6, 8000, 100);
      await quiet();
      const t0 = Date.now();
      const top = (await onScreen()).map((x) => x.n);
      c.cards = top.length; const s0c = { ...stills };
      c.first = { stills: top.filter((n) => stills[n] > 0).length, anims: top.filter((n) => anims[n] === 1).length, shown: (await onScreen()).filter((x) => x.shown).length };
      await sleep(Math.max(0, 10500 - (Date.now() - t0))); // past the gap between two asks; at rest meanwhile
      c.rest = top.filter((n) => stills[n] !== s0c[n] || anims[n] !== 1).length;
      // away and back, then once more at once
      const roundTrip = async () => { await scrollTo(4); await quiet(); await scrollTo(0); await quiet(); };
      await roundTrip();
      c.back = top.filter((n) => stills[n] > s0c[n] && anims[n] === 2).length;
      await roundTrip();
      c.again = top.filter((n) => anims[n] > 2).length;
      // the network is back
      up = true; const s1 = { ...stills }, a1 = { ...anims }, far = Object.keys(stills).filter((n) => !top.includes(n));
      await js(`dispatchEvent(new Event("online")); true`);
      c.shownAll = await waitFor(async () => (await onScreen()).every((x) => x.shown), 15000, 200);
      await quiet();
      c.shown = (await onScreen()).filter((x) => x.shown).length;
      c.extra = top.filter((n) => anims[n] !== (a1[n] ?? 0) + 1).length;
      c.farAsked = (await js(`(() => { const sc = document.querySelector(".br-scroll"), b = sc.getBoundingClientRect(), h = b.height;
        return [...sc.querySelectorAll(".card.lib")].filter((x) => { const r = x.getBoundingClientRect(); return r.top - b.bottom > h / 2; }).map((x) => /lp-(\\d+)/.exec(x.dataset.key)?.[1]); })()`))
        .filter((n) => stills[n] !== s1[n]).length;
      c.farLost = far.length;
      await scrollTo(4);
      c.belowShown = await waitFor(async () => { const o = await onScreen(); return o.length > 0 && o.every((x) => x.shown); }, 15000, 200);
      console.log(`        lostPicture: ${c.cards} cards on screen; asked again after coming back into view ${c.back}, at once again ${c.again}; online: ${c.shown} shown, ${c.farAsked} of ${c.farLost} far ones asked, below ${c.belowShown}`);
    } finally {
      wr.onBeforeRequest(filter, null);
      await js(`(() => { const sc = document.querySelector(".br-scroll"); if (sc) sc.scrollTop = 0; if (window.__lpFetch) { window.fetch = window.__lpFetch; delete window.__lpFetch; } })(); true`).catch(() => {});
      await ui(`m.tab("Settings"); await m.sleep(400); await m.select("Card previews", "Animate on hover"); await m.sleep(300);`).catch(() => {});
      await post("/settings", { ...(await getSettings()), workshopFolder: s0.workshopFolder, autoAddWeWallpapersToLibrary: s0.autoAddWeWallpapersToLibrary,
        previewOnHover: s0.previewOnHover, previewNotHovered: s0.previewNotHovered });
      await ui(`m.tab("Library"); await m.sleep(400);`);
    }
  }, check(c) {
    if (!c.gifIdle) return ["choosing Card previews → Always animate wasn't saved (\"Not hovered\" starts with the gif) — the cell proved nothing"];
    if (!c.listed) return [`${c.src}'s stubbed list never showed within 8 s`];
    if (!(c.cards >= 6 && c.first.stills === c.cards && c.first.anims === c.cards && c.first.shown === 0))
      return [`before: of ${c.cards} cards on screen ${c.first.stills} asked for their still, ${c.first.anims} once for their gif, ${c.first.shown} show one (want all, all, none) — the cell proved nothing`];
    const v = [];
    if (c.rest) v.push(`${c.rest} cards asked again while nothing happened: a source that refuses would be asked on a timer`);
    if (c.back !== c.cards) v.push(`${c.back} of ${c.cards} cards asked for their lost picture when they came back into view`);
    if (c.again) v.push(`${c.again} cards asked a third time within seconds of the second`);
    if (!c.shownAll) v.push(`the network back: ${c.shown} of ${c.cards} cards on screen show their picture`);
    else if (c.extra) v.push(`the network back: ${c.extra} of ${c.cards} cards asked for their picture more than once`);
    if (c.farAsked) v.push(`the network back: ${c.farAsked} cards more than half a screen below the view asked at once`);
    if (!c.belowShown) v.push("the network back: cards further down that had lost their picture stay empty when they come into view");
    return v;
  } };
// Wallpaper Engine (Local)'s list as a stubbed page of 24 cards, the pointer off them, for the cells that look at Browse's
// cards at rest (browse:cardLayers, browse:restPaint); `fn(d)` runs with the page's debugger attached, then everything goes back
const clStage = async (c, fn) => {
  const ws = path.join(path.dirname(path.dirname(path.dirname(path.dirname(K[0])))), "we-layers"), d0 = path.join(ws, "9104");
  fs.mkdirSync(d0, { recursive: true });
  fs.copyFileSync(K[0], path.join(d0, "v.mp4"));
  fs.writeFileSync(path.join(d0, "project.json"), JSON.stringify({ title: "weLayers", type: "video", file: "v.mp4" }));
  const s0 = await getSettings();
  const d = win.webContents.debugger;
  if (!d.isAttached()) d.attach("1.3");
  try {
    await post("/settings", { ...s0, workshopFolder: ws, autoAddWeWallpapersToLibrary: false });
    const srcs = (await http("GET", "/sources")).json || [];
    c.src = (srcs.find?.((x) => x.index === 3) ?? srcs[3])?.name;
    const items = Array.from({ length: 24 }, (_, i) => ({ title: `cl-${i + 1}`, thumbnailUrl: `https://thumb.invalid/cl-${i + 1}.jpg`, animatedThumbnailUrl: null,
      pageUrl: `https://thumb.invalid/page/cl-${i + 1}`, isScene: false, workshopId: null, addedAt: null }));
    await js(`${BS.SHIM} (() => { const items = ${JSON.stringify(items)}, f = window.__clFetch = window.fetch; window.fetch = (u, o) => {
      if (String(u).split("?")[0].endsWith("/browse") && o?.method === "POST") { const b = JSON.parse(o.body);
        if (b.source === 3 && !b.query) return Promise.resolve(new Response(JSON.stringify(b.page > 1 ? [] : items), { status: 200, headers: { "Content-Type": "application/json" } })); }
      return f(u, o); }; })(); true`);
    await ui(`m.tab("Browse"); await m.sleep(300); await ${BS.only(JSON.stringify(c.src))}; document.querySelector(".tb-refresh").click();`);
    c.listed = await waitFor(() => ui(`return !!m.browseCard("cl-1");`), 8000, 100);
    win.webContents.sendInputEvent({ type: "mouseMove", x: 2, y: 2 }); // off every card
    await sleep(1200); // the cards' entrance and their thumbnails' errors settled
    c.shown = await js(`(() => { const sc = document.querySelector(".br-scroll"), b = sc.getBoundingClientRect();
      return [...sc.querySelectorAll(".card")].filter((x) => { const r = x.getBoundingClientRect(); return r.bottom > b.top && r.top < b.bottom; }).length; })()`);
    await fn(d);
  } finally {
    if (d.isAttached()) d.detach();
    await js(`(() => { if (window.__clFetch) { window.fetch = window.__clFetch; delete window.__clFetch; } })(); true`).catch(() => {});
    await post("/settings", { ...(await getSettings()), workshopFolder: s0.workshopFolder, autoAddWeWallpapersToLibrary: s0.autoAddWeWallpapersToLibrary });
    await ui(`m.tab("Library"); await m.sleep(400);`);
  }
};
// Browse's cards at rest add no compositing layer of their own: every layer is one more paint chunk Chromium's Layerize
// sorts on each frame a picture lands or a gif steps, which was the largest part of Browse's frames over budget (the hover
// download button on its own layer per card). Only the hovered card's button may have one. Staged: Wallpaper Engine
// (Local)'s list is a stubbed page of 24 cards, the pointer off them; the layer tree of the next commit, each layer's element
// looked up. RED when a card that isn't hovered holds a layer.
C["browse:cardLayers"] = { states: ["idle"], noSwitch: true, async run(c) {
    await clStage(c, async (d) => {
      let tree = null;
      const onTree = (_e, m, p) => { if (m === "LayerTree.layerTreeDidChange" && p.layers) tree = p.layers; };
      d.on("message", onTree);
      await d.sendCommand("DOM.enable"); await d.sendCommand("DOM.getDocument", { depth: 0 });
      await d.sendCommand("LayerTree.enable");
      // a still page commits nothing: a change outside the grid makes the next commit (its tree comes with it)
      const nudge = () => js(`(() => { const s = document.body.style; s.outline = s.outline ? "" : "0px solid transparent"; })()`);
      for (let i = 0; i < 40 && !tree; i++) { if (i % 5 === 0) await nudge(); await sleep(100); }
      d.removeListener("message", onTree);
      c.layers = tree?.length ?? 0; c.inCards = [];
      const owned = (tree ?? []).filter((l) => l.backendNodeId);
      const { nodeIds = [] } = await d.sendCommand("DOM.pushNodesByBackendIdsToFrontend", { backendNodeIds: owned.map((l) => l.backendNodeId) })
        .catch((e) => { c.err = String(e?.message ?? e); return {}; });
      c.owned = owned.length;
      for (const nodeId of nodeIds) {
        if (!nodeId) continue;
        const o = await d.sendCommand("DOM.resolveNode", { nodeId }).catch((e) => { c.err ??= String(e?.message ?? e); return null; });
        if (!o?.object?.objectId) continue;
        const r = await d.sendCommand("Runtime.callFunctionOn", { objectId: o.object.objectId, returnByValue: true,
          functionDeclaration: `function () { const c = this.closest?.(".br-scroll .card"); return c ? (this.className?.baseVal ?? this.className ?? this.localName) + " in " + (c.querySelector("[data-title]")?.dataset.title ?? "?") : null; }` });
        if (r.result?.value) c.inCards.push(r.result.value);
      }
      await d.sendCommand("LayerTree.disable");
      console.log(`        cardLayers: ${c.shown} cards on screen, ${c.layers} layers (${c.owned} with an element), ${c.inCards.length} inside cards${c.inCards.length ? ` (${c.inCards.slice(0, 4).join(", ")}…)` : ""}${c.err ? ` [${c.err}]` : ""}`);
    });
  }, check(c) {
    if (!c.listed) return [`${c.src}'s stubbed list never showed within 8 s`];
    if (!(c.shown >= 6)) return [`only ${c.shown} cards on screen (want ≥ 6) — the cell proved nothing`];
    if (!c.layers) return ["no layer tree came from the page within 4 s — the cell proved nothing"];
    if (!c.owned || c.err) return [`no layer's element could be looked up (${c.owned} of ${c.layers} name one${c.err ? `: ${c.err}` : ""}) — the cell proved nothing`];
    return c.inCards.length ? [`${c.inCards.length} compositing layers inside cards no pointer is on (${c.inCards.slice(0, 6).join(", ")}): each is a paint chunk Layerize sorts on every frame a picture lands or a gif steps`] : [];
  } };
// every part of a Browse card no pointer is on that paints at opacity 0 while visible (browse:restPaint, browse:restPaintTab)
const REST_PAINT = `(() => { const out = [], SHAPES = new Set(["path", "circle", "rect", "line", "polyline", "polygon", "ellipse", "img", "video", "canvas"]);
        const paints = (el, s) => SHAPES.has(el.localName) || s.backgroundImage !== "none" || !/^(transparent|rgba\\(0, 0, 0, 0\\))$/.test(s.backgroundColor)
          || [...el.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim());
        for (const card of document.querySelectorAll(".br-scroll .card:not(.skel-card)")) {
          if (card.matches(":hover")) continue;
          const who = (el, p = "") => (el.getAttribute("class") || el.localName) + p + " in " + (card.querySelector("[data-title]")?.dataset.title ?? "?");
          const walk = (el, up) => { const s = getComputedStyle(el); if (s.display === "none") return; const op = up * +s.opacity;
            if (op === 0 && s.visibility === "visible" && paints(el, s)) out.push(who(el));
            for (const p of ["::before", "::after"]) { const ps = getComputedStyle(el, p);
              if (ps.content !== "none" && ps.display !== "none" && ps.visibility === "visible" && op * +ps.opacity === 0) out.push(who(el, p)); }
            for (const ch of el.children) walk(ch, op); };
          walk(card, 1);
        }
        return out; })()`;
// Browse's cards at rest paint nothing that can't be seen: a part a card hides until it's hovered (the download button's
// arrow and its bloom) is hidden by `visibility`, not only by opacity 0. Chromium still paints content under opacity 0 (as an
// invisible paint chunk) and Layerize sorts every chunk on each frame a picture lands or a gif steps: the hidden download
// button of every card was a third of that work (agent window, a scroll over 367 cards). Staged as browse:cardLayers; every
// card's parts walked with their opacity multiplied down from the card. RED when a part of a card no pointer is on paints
// (a shape, an image, text, a background, a pseudo-element) at opacity 0 while visible.
C["browse:restPaint"] = { states: ["idle"], noSwitch: true, async run(c) {
    await clStage(c, async () => {
      c.unseen = await js(REST_PAINT);
      console.log(`        restPaint: ${c.shown} cards on screen, ${c.unseen?.length} parts painted unseen${c.unseen?.length ? ` (${[...new Set(c.unseen.map((x) => x.replace(/ in .*/, "")))].join(", ")})` : ""}`);
    });
  }, check(c) {
    if (!c.listed) return [`${c.src}'s stubbed list never showed within 8 s`];
    if (!(c.shown >= 6)) return [`only ${c.shown} cards on screen (want ≥ 6) — the cell proved nothing`];
    if (!Array.isArray(c.unseen)) return ["the walk over the cards returned nothing — the cell proved nothing"];
    return c.unseen.length ? [`${c.unseen.length} parts of cards no pointer is on paint at opacity 0 (${c.unseen.slice(0, 6).join(", ")}…): each is an invisible paint chunk Layerize sorts on every frame a picture lands or a gif steps; hide them by visibility`] : [];
  } };
// Tab still reaches a Browse card's download button with its parts hidden at rest, and the focused button shows its
// arrow: from the first card's picture (focused by script, so the keyboard's tabbing starts there) one Tab lands on that
// card's button, the page tabs (`:root.kbd-nav`), and the arrow is visible with the button at opacity 1. A pointer press
// ends the tabbing and the cards paint nothing unseen again. Staged as browse:cardLayers.
C["browse:restPaintTab"] = { states: ["idle"], noSwitch: true, async run(c) {
    await clStage(c, async () => {
      c.start = await js(`(() => { const w = document.querySelector(".br-scroll .card:not(.skel-card) .thumb-wrap"); if (!w || !w.querySelector(".dl-btn")) return false;
        w.tabIndex = -1; w.focus(); window.__rpt = w; return document.activeElement === w; })()`);
      win.webContents.sendInputEvent({ type: "keyDown", keyCode: "Tab" }); win.webContents.sendInputEvent({ type: "keyUp", keyCode: "Tab" });
      await sleep(400); // the fade in done
      c.tab = await js(`(() => { const a = document.activeElement, b = window.__rpt.querySelector(".dl-btn"), g = b.querySelector(".dl-glyph");
        return { onBtn: a === b, at: a ? (a.getAttribute("class") || a.localName) : null, kbd: document.documentElement.classList.contains("kbd-nav"),
          opacity: +getComputedStyle(b).opacity, glyph: getComputedStyle(g).visibility }; })()`);
      win.webContents.sendInputEvent({ type: "mouseMove", x: 2, y: 2 });
      win.webContents.sendInputEvent({ type: "mouseDown", x: 2, y: 2, button: "left", clickCount: 1 }); win.webContents.sendInputEvent({ type: "mouseUp", x: 2, y: 2, button: "left", clickCount: 1 });
      await js(`(() => { window.__rpt.removeAttribute("tabindex"); document.activeElement?.blur(); })()`);
      await sleep(400); // the fade out done
      c.kbdAfter = await js(`document.documentElement.classList.contains("kbd-nav")`);
      c.unseen = await js(REST_PAINT);
      console.log(`        restPaintTab: Tab from the picture → ${c.tab?.at} (the card's button: ${c.tab?.onBtn}), kbd-nav ${c.tab?.kbd}, button opacity ${c.tab?.opacity}, arrow ${c.tab?.glyph}; after a press kbd-nav ${c.kbdAfter}, ${c.unseen?.length} parts painted unseen`);
    });
  }, check(c) {
    if (!c.listed) return [`${c.src}'s stubbed list never showed within 8 s`];
    if (!c.start) return ["the first card's picture took no focus (or the card has no download button) — the cell proved nothing"];
    const v = [];
    if (!c.tab?.onBtn) v.push(`Tab from a card's picture went to ${c.tab?.at}, not the card's download button`);
    else {
      if (!c.tab.kbd) v.push("Tab didn't mark the page as tabbing (:root.kbd-nav) — the cell proved nothing");
      if (c.tab.opacity < 0.99) v.push(`the focused download button shows at opacity ${c.tab.opacity}, want 1`);
      if (c.tab.glyph !== "visible") v.push(`the focused download button's arrow is ${c.tab.glyph}`);
    }
    if (c.kbdAfter) v.push("a pointer press left the page tabbing (:root.kbd-nav)");
    if (!Array.isArray(c.unseen)) v.push("the walk over the cards returned nothing after the press — the cell proved nothing");
    else if (c.unseen.length) v.push(`after the press ${c.unseen.length} parts of cards paint at opacity 0 (${c.unseen.slice(0, 4).join(", ")}…)`);
    return v;
  } };
// a right click on a card or bar item whose hover preview plays (a right-click opens the item's sidebar — no menu):
// the same <video> keeps playing while the pointer stays on the item, nothing applies; off the item it stops. The card's case
// right-clicks with the sidebar already open (no grid re-fit under the pointer — opening it from closed re-fits the columns and
// may move the card away, `lib:reflow` in probe-sidebar); the bar item's from closed (the bar's items stay where they are).
for (const [name, find] of [["card", `m.card("k3")?.querySelector(".thumb-wrap")`], ["bar", `m.playlistBar("k3")`]]) {
  C[`hoverPreview:rightClick:${name}`] = { states: ["idle"], noSwitch: true,
    async pre() { await post("/playlist/state", { videoPaths: [K[2], K[0]], settings: PS(), name: null }); },
    async run(c) {
      if (name === "card") await ui(`await m.openSide("k1"); await m.sleep(300);`);
      const r = await ui(`const e = ${find}; if (!e) throw new Error("no ${name}"); e.scrollIntoView({ block: "center" }); await m.sleep(200); const b = e.getBoundingClientRect(); window.__mxE = e; return { x: Math.round(b.x + b.width / 2), y: Math.round(b.y + b.height / 2) };`);
      const send = (e) => win.webContents.sendInputEvent(e);
      const move = async (x, y) => { send({ type: "mouseMove", x, y }); await sleep(400); };
      const right = async () => { send({ type: "mouseDown", x: r.x, y: r.y, button: "right", clickCount: 1 }); await sleep(40); send({ type: "mouseUp", x: r.x, y: r.y, button: "right", clickCount: 1 }); await sleep(500); };
      const look = () => ui(`const v = window.__mxE.querySelector("video.thumb.anim"), was = window.__mxV; const t0 = v?.currentTime; await m.sleep(350);
        return { video: !!v, same: !!v && v === was, paused: v?.paused ?? null, moved: v ? v.currentTime !== t0 : null, menu: !!document.querySelector(".ctx-menu, .lib-ctx, .pl-ctx"),
          side: m.side()?.querySelector(".side-head h2")?.textContent.trim() ?? null };`);
      await move(r.x, r.y);
      for (let i = 0; i < 30 && !(await ui(`return (window.__mxV = window.__mxE.querySelector("video.thumb.anim"))?.currentTime > 0;`)); i++) await sleep(100);
      c.hover = await look();
      c.cur0 = (await http("GET", "/current")).json?.path ?? null;
      await right();                 c.open = await look();   // the sidebar on it, the pointer hasn't moved
      c.cur1 = (await http("GET", "/current")).json?.path ?? null;
      await move(4, 4);              c.off = await look();    // the pointer gone: it stops
      await ui(`m.closeModal(); await m.sleep(300);`);
    }, check(c) {
      const v = [];
      if (!c.hover.video || c.hover.paused || !c.hover.moved) v.push(`hovering: no playing preview ${JSON.stringify(c.hover)} (the cell proves nothing)`);
      if (!c.open.same || c.open.paused || !c.open.moved) v.push(`right-clicked, the pointer on it: the preview stopped or restarted ${JSON.stringify(c.open)}`);
      if (c.open.menu) v.push("right-clicked: a context menu opened");
      if (c.open.side !== "k3") v.push(`right-clicked: the sidebar shows ${c.open.side}, not k3`);
      if (c.cur1 !== c.cur0) v.push(`the right-click applied something (${TITLE(c.cur0)} → ${TITLE(c.cur1)})`);
      if (c.off.video && !c.off.paused) v.push(`the pointer off the item: the preview still plays ${JSON.stringify(c.off)}`);
      return v;
    } };
}
C["stopButton"] = { switch: true, async run(c) { const has = await ui(`return !!m.stopBtn();`); if (!has) return c.skip = "no Stop button (nothing playing)"; await ui(`m.click(m.stopBtn(), "Stop");`); },
  exp: { paused: false }, check: (c) => (c.after.cur?.path ? [`still playing ${TITLE(c.after.cur.path)} after Stop`] : []) };
// playlist edits
C["playlistBarRemove:other"] = { async run(c) { c.target = c.other; if (!c.target || !(await ui(`return !!m.playlistBar(${JSON.stringify(TITLE(c.target))});`))) return c.skip = "not in playlist bar";
  await ui(`m.click(m.playlistBar(${JSON.stringify(TITLE(c.target))}).querySelector(".pl-remove"), "remove");`); await sleep(900); },
  check: afterRemove };
C["playlistBarRemove:shown"] = { async run(c) { c.target = c.shown; if (!c.target || !(await ui(`return !!m.playlistBar(${JSON.stringify(TITLE(c.target))});`))) return c.skip = "not in playlist bar";
  await ui(`m.click(m.playlistBar(${JSON.stringify(TITLE(c.target))}).querySelector(".pl-remove"), "remove");`); await sleep(900); },
  check: afterRemove };
// what plays after trashing `p`: on screen (or incoming — /current is the incoming side) → a playlist plays on
// from the next surviving playlistBar item after it, a single item stops; anything else → no switch at all
function afterTrash(c, p) {
  const v = [...notTargeted(c, p, { gone: true })];
  const was = c.before.cur?.path, now = c.after.cur?.path, playlistBar = c.before.ps?.videoPaths || [];
  if (now === p) v.push(`trashed ${TITLE(p)} still on screen`);
  if (c.noOutput) return v;
  let want = was;
  if (was === p) {
    const i = playlistBar.indexOf(p);
    want = c.playlist && i >= 0 ? [...playlistBar.slice(i + 1), ...playlistBar.slice(0, i)][0] ?? null : null;
  }
  if ((now ?? null) !== (want ?? null)) v.push(`after trashing ${TITLE(p)}: /current ${TITLE(now)}, expected ${TITLE(want)}`);
  return v;
}
// trashing what's on screen stops the session or plays on from the next item — a new session: a pause ends
const trashEndsPause = (c) => { if (c.before.cur?.path === c.target) c.exp.paused = false; };
C["trash:other"] = { switch: true, async run(c) { c.target = c.other; if (!c.target) return c.skip = "no other"; trashEndsPause(c);
  await ui(`m.click(m.card(${JSON.stringify(TITLE(c.target))})?.querySelector(".del"), "trash");`); await sleep(900); },
  check: (c) => [...afterTrash(c, c.target), ...armedCheck(c)] };
C["trash:shown"] = { switch: true, async run(c) { c.target = c.shown; if (!c.target) return c.skip = "nothing shown"; trashEndsPause(c);
  await ui(`m.click(m.card(${JSON.stringify(TITLE(c.target))})?.querySelector(".del"), "trash");`); await sleep(900); },
  check: (c) => afterTrash(c, c.target) };
// the playing item's folder can't be moved to the trash (read-only): it plays on, in the library and in its place on the
// playlist, no Undo step offered, and the error modal says why
C["trash:shown:stuck"] = { states: ["single", "playlist"], noSwitch: true, async run(c) { c.target = c.shown; if (!c.target) return c.skip = "nothing shown";
    const dir = path.extname(c.target) ? path.dirname(c.target) : c.target, was = fs.statSync(dir).mode;
    c.depth = [(await http("GET", "/library/undo-depth")).json.depth];
    fs.chmodSync(dir, 0o555);
    try {
      await ui(`m.click(m.card(${JSON.stringify(TITLE(c.target))})?.querySelector(".del"), "trash"); await m.sleep(900);
        window.__stuck = document.querySelector(".err-modal .err-text")?.textContent ?? null; document.querySelector(".err-modal .btn")?.click();`);
      c.said = await js(`window.__stuck`); await sleep(400);
    } finally { fs.chmodSync(dir, was); }
    c.depth.push((await http("GET", "/library/undo-depth")).json.depth); },
  check(c) {
    const v = [], bar = (x) => JSON.stringify(x.ps?.videoPaths ?? []);
    if (!c.said?.startsWith(`Couldn't delete ${TITLE(c.target)}: `)) v.push(`the error modal says ${JSON.stringify(c.said)}`);
    if (!(c.after.lib || []).some((i) => i.videoPath === c.target)) v.push(`${TITLE(c.target)} left the library`);
    if ((c.after.cur?.path ?? null) !== c.target) v.push(`/current ${TITLE(c.after.cur?.path)}, expected ${TITLE(c.target)} to play on`);
    if (bar(c.before) !== bar(c.after)) v.push(`the playlist changed: ${bar(c.before)} → ${bar(c.after)}`);
    if (c.depth[0] !== c.depth[1]) v.push(`Undo steps ${c.depth.join(" → ")}`);
    return v;
  } };
// trash then Undo: back in the library AND in the playlist where it was (the playlist bar shows it)
for (const t of ["shown", "other"]) C[`trashUndo:${t}`] = { switch: true, async run(c) {
    c.target = t === "shown" ? c.shown : c.other; if (!c.target) return c.skip = "no target"; trashEndsPause(c);
    c.idx = (c.before.ps?.videoPaths || []).indexOf(c.target);
    await ui(`m.click(m.card(${JSON.stringify(TITLE(c.target))})?.querySelector(".del"), "trash"); await m.sleep(900); m.click(m.byText(".topbar button", "Undo"), "Undo");`);
    await sleep(900); },
  check(c) {
    const v = [];
    if (!(c.after.lib || []).some((i) => i.videoPath === c.target)) v.push(`${TITLE(c.target)} not back in the library`);
    const at = (c.after.ps?.videoPaths || []).indexOf(c.target);
    if (c.idx >= 0 && at !== c.idx) v.push(`${TITLE(c.target)} back at playlist index ${at}, was ${c.idx}`);
    return [...v, ...armedCheck(c)]; // an armed switch goes to the playlist bar's next again — the undone item when it's that
  } };
// keybind volume-up, then any UI settings save: the keybind's volume must survive (the UI posts its whole copy)
C["cli:volume-up+uiSave"] = { async run(c) {
    c.cli = await cli("volume-up"); await sleep(400);
    await ui(`m.tab("Settings"); await m.sleep(500); m.setCheck(m.input("Disable video cache"), true, "Disable video cache");`); await sleep(900); },
  check: (c) => volKeyAuto(c, "volume-up", " + a UI save") };
C["plAdvanceOff"] = { async run(c) {
  await ui(`m.click(document.querySelector('button[title="Playlist settings"]'), "pl settings"); await m.sleep(500); m.setCheck(m.plCheck("Switch when video ends"), false, "advance"); await m.sleep(400); m.click(m.byText(".pl-modal button", "Close"), "close");`);
  await sleep(900); },
  check(c) { const v = []; if (c.after.ps?.settings?.switchWhenVideoEnds !== false) v.push(`playlist switchWhenVideoEnds ${c.after.ps?.settings?.switchWhenVideoEnds}`);
    if (c.pending && (c.after.st.transitions || []).some((t) => t.phase === "waiting_start")) v.push("advance-on-end turned off but the aligned switch is still armed");
    return v; } };
// keybinds (a separate one-shot CLI process each, like a real keybind)
const action = (a, check, extra = {}) => { C[`cli:${a}`] = { async run(c) { c.cli = await cli(a); }, check, ...extra }; };
action("toggle-pause", () => [], { flipPause: true }); // the oracle checks player.paused against the flipped expectation
action("toggle-mute", () => [], { flipMute: true });
// VolumeKeyTarget "auto" (the default): the playing wallpaper's own volume moves when it has one, else the global. A
// matrix cell's playing item never has one here (the `:overridden` cells below cover that); a fuzz chain's may (an
// earlier step dragged its slider) — `what` names what ran before the check (a UI save after the key)
function volKeyAuto(c, a, what = "") {
  const cur = c.before.cur?.path, own = cur ? ((c.before.lib || []).find((i) => i.videoPath === cur)?.volumeOverride ?? null) : null;
  const want = (b) => (a === "volume-up" ? Math.min(100, b + 5) : Math.max(0, b - 5));
  if (own == null) return c.after.s.volume === want(c.before.s.volume) ? [] : [`volume ${c.after.s.volume} after ${a}${what} from ${c.before.s.volume}`];
  const v = [], got = (c.after.lib || []).find((i) => i.videoPath === cur)?.volumeOverride ?? null;
  const exp = want(own) === c.before.s.volume ? null : want(own); // landing on the global = follows it again (SaveVolumeOverride)
  if (c.after.s.volume !== c.before.s.volume) v.push(`auto, ${TITLE(cur)} has its own volume ${own}: the global moved ${c.before.s.volume} → ${c.after.s.volume}${what}`);
  if (got !== exp) v.push(`auto: ${TITLE(cur)}'s own volume ${got} after ${a}${what} from ${own}, expected ${exp}`);
  return v;
}
action("volume-up", (c) => volKeyAuto(c, "volume-up"));
action("volume-down", (c) => volKeyAuto(c, "volume-down"));
// the same keybinds by VolumeKeyTarget (Advanced → "Volume keys change"): "auto" (default) moves the playing
// wallpaper's own volume when it has one, else the global; "item" always the playing wallpaper's own (giving it
// one); "global" always the global (an overridden one keeps its own). Every other item keeps its own, and every
// source runs override ?? global (the general oracle). `cur` = the playing item (mid-effect: the incoming).
const volKey = (a, base) => (a === "volume-up" ? Math.min(100, base + 5) : Math.max(0, base - 5));
const ovOf = (c, p) => (c.after.lib || []).find((i) => i.videoPath === p)?.volumeOverride ?? null;
const VKS = ["single", "playlist", "effect", "pending", "paused"];
for (const a of ["volume-up", "volume-down"]) {
  C[`cli:${a}:overridden`] = { states: VKS, // auto, both live items at their own 30
    async pre(c) { for (const p of [c.shown, c.other].filter(Boolean)) await post("/library/volume", { path: p, intValue: 30 }); },
    async run(c) { c.cli = await cli(a); await sleep(400); },
    check(c) {
      const cur = c.before.cur?.path, v = [];
      if (c.after.s.volume !== c.before.s.volume) v.push(`auto, ${TITLE(cur)} has its own volume: the global moved ${c.before.s.volume} → ${c.after.s.volume}`);
      if (ovOf(c, cur) !== volKey(a, 30)) v.push(`auto: ${TITLE(cur)}'s own volume ${ovOf(c, cur)} after ${a} from 30, expected ${volKey(a, 30)}`);
      for (const p of [c.shown, c.other].filter((p) => p && p !== cur)) if (ovOf(c, p) !== 30) v.push(`${TITLE(p)} (not playing) moved to ${ovOf(c, p)}`);
      return v;
    } };
  C[`cli:${a}:item`] = { states: VKS, // "item", no overrides: the playing item gets one
    async pre() { const s = await getSettings(); await post("/settings", { ...s, volumeKeyTarget: "item" }); },
    async run(c) { c.cli = await cli(a); await sleep(400); },
    check(c) {
      const cur = c.before.cur?.path, g = c.before.s.volume, want = volKey(a, g), v = [];
      if (c.after.s.volume !== g) v.push(`item mode: the global moved ${g} → ${c.after.s.volume}`);
      if (ovOf(c, cur) !== (want === g ? null : want)) v.push(`item mode: ${TITLE(cur)}'s own volume ${ovOf(c, cur)} after ${a} from the global ${g}, expected ${want}`);
      for (const p of [c.shown, c.other].filter((p) => p && p !== cur)) if (ovOf(c, p) != null) v.push(`${TITLE(p)} (not playing) got its own volume ${ovOf(c, p)}`);
      return v;
    } };
  C[`cli:${a}:global`] = { states: VKS, // "global", both live items at their own 30: only the global moves
    async pre(c) { const s = await getSettings(); await post("/settings", { ...s, volumeKeyTarget: "global" });
      for (const p of [c.shown, c.other].filter(Boolean)) await post("/library/volume", { path: p, intValue: 30 }); },
    async run(c) { c.cli = await cli(a); await sleep(400); },
    check(c) {
      const v = [];
      if (c.after.s.volume !== volKey(a, c.before.s.volume)) v.push(`global mode: volume ${c.after.s.volume} after ${a} from ${c.before.s.volume}`);
      for (const p of [c.shown, c.other].filter(Boolean)) if (ovOf(c, p) !== 30) v.push(`global mode: ${TITLE(p)}'s own volume moved to ${ovOf(c, p)}`);
      return v;
    } };
}
// the playing item's settings modal open while the keybind moves its own volume: the modal's slider follows (WS
// `library-item-changed`), and closing it saves nothing that undoes the keybind
C["cli:volume-up:modalOpen"] = { states: ["single", "playlist"],
  async pre(c) { await post("/library/volume", { path: c.shown, intValue: 30 }); },
  async run(c) {
    const open = `await m.openSide(${JSON.stringify(TITLE(c.shown))}); await m.sleep(600);`;
    await ui(`${open}`); c.cli = await cli("volume-up"); await sleep(600);
    c.shownValue = await ui(`return m.modalRange(0)?.value;`);
    await ui(`m.closeModal();`); await sleep(900);
  }, check(c) {
    const v = [];
    if (String(c.shownValue) !== "35") v.push(`the open modal's volume slider shows ${c.shownValue} after the keybind moved it 30 → 35`);
    if (ovOf(c, c.shown) !== 35) v.push(`${TITLE(c.shown)}'s own volume ${ovOf(c, c.shown)} after the keybind + closing the modal, expected 35`);
    return v;
  } };
// user switches — paused: StayPausedWhenSwitching off (default) resumes and switches with the transition; on
// (the `-keep` cells) stays paused and plays the same transition on the still frames, to B's first frame, paused
const stayed = (c, a) => (c.before.cur?.path && c.after.cur?.path === c.before.cur.path ? [`${a} stayed on ${TITLE(c.before.cur.path)}`] : []);
function pausedSwitch(c) {
  if (!c.wasPaused || !c.before.cur?.path || c.after.cur?.path === c.before.cur.path) return [];
  const sched = c.evs.filter((e) => e.event === "transition.scheduled");
  const last = sched[sched.length - 1];
  if (!last) return ["no switch was requested"];
  if (c.noOutput) return [];
  if (!c.cutsOk && last.effect_id == null) return [c.keep ? "a switch that keeps the pause was a cut (transitions are on: it plays on the still frames)" : "a switch that resumes from a pause was a cut (transitions are on)"];
  if (!c.keep) return [];
  // kept paused: the effect ran to its end without a resume, and B waits, paused, on its first frame
  const v = [];
  if (last.still !== true) v.push(`the switch while paused wasn't on the still frames (transition.scheduled still=${last.still})`);
  if (!c.evs.some((e) => e.event === "transition.handoff" && e.corr === last.corr)) v.push(`the switch while paused never reached its handoff (${last.corr}): the effect waited for a resume`);
  const b = c.after.st.graph[last.to];
  if (!b) v.push(`B ${last.to} is gone after the switch`);
  else if (!(Number(b.time_pos) < 0.1)) v.push(`B ${TITLE(b.path)} at ${b.time_pos} s after a switch while paused, expected its first frame`);
  return v;
}
// a fresh playlist session at its first item has nothing before it: previous leaves it — and an armed
// aligned switch — alone (never relaunches the playing item or cancels the armed switch)
function prevCheck(c) {
  if (!c.before.cur?.path) return [];
  if (!c.fresh) return [...stayed(c, "previous"), ...pausedSwitch(c)];
  const v = [];
  if (c.after.cur?.path !== c.before.cur.path) v.push(`previous at the first item switched to ${TITLE(c.after.cur?.path)}`);
  for (const e of c.evs) if (e.event === "transition.scheduled" || e.event === "transition.cancelled") v.push(`previous at the first item: ${e.event} ${e.corr} ${TITLE(e.path) ?? ""}`);
  return v;
}
const SWITCHES = {
  "next": (c) => [...stayed(c, "next"), ...pausedSwitch(c)],
  "previous": prevCheck,
  random: (c) => [...stayed(c, "random"), ...pausedSwitch(c)],
};
for (const [a, check] of Object.entries(SWITCHES)) {
  // a user switch from a pause resumes (default) or keeps it (-keep); in a fresh session's no-op previous it keeps it either way
  const userSwitch = (keep) => (c) => { c.wasPaused = !!c.exp.paused; c.keep = keep; if (c.wasPaused && !keep && !(a === "previous" && c.fresh)) c.exp.paused = false; };
  C[`cli:${a}`] = { switch: true, async run(c) { userSwitch(false)(c); c.cli = await cli(a); }, check };
  C[`cli:${a}-keep`] = { switch: true,
    async pre() { const s = await getSettings(); s.stayPausedWhenSwitching = true; await post("/settings", s); },
    async run(c) { userSwitch(true)(c); c.cli = await cli(a); },
    check: (c) => [...check(c), ...(c.after.s.stayPausedWhenSwitching ? [] : ["stayPausedWhenSwitching not set"])] };
}
action("stop", (c) => (c.after.cur?.path ? [`still playing ${TITLE(c.after.cur.path)} after stop`] : []), { switch: true, exp: { paused: false } });

// ---------------------------------------------------------------- the playlist bar + two controls in a row
// (each control lists its `states` — the ones where its two halves share state; not a full cross product)
const PL_STATES = ["playlist", "effect", "pending"];
const succ = (list, p) => { const i = (list || []).indexOf(p); return i < 0 ? list?.[0] : list[(i + 1) % list.length]; };
const armedTo = (st) => (st.transitions || []).filter((t) => t.phase === "waiting_start").map((t) => st.graph[t.to]?.path ?? t.to);
// an advance-on-end session (the `pending` state) keeps exactly one aligned switch armed, to the playlist bar's next
// item after what plays (`want`; null = none may stay armed)
function armedCheck(c, want = succ(c.after.ps?.videoPaths, c.after.cur?.path)) {
  if (!c.pending || c.noOutput) return [];
  if ((c.after.ps?.videoPaths || []).length < 2) want = null; // a one-item playlist has nothing to advance to
  const a = armedTo(c.after.st);
  if (want === null) return a.length ? [`an aligned switch is still armed (to ${a.map(TITLE)})`] : [];
  if (a.length !== 1) return [`${a.length} aligned switches armed (${a.map(TITLE)}), expected one to ${TITLE(want)}`];
  return a[0] === want ? [] : [`the armed switch goes to ${TITLE(a[0])}, expected ${TITLE(want)} (the playlist bar's next after ${TITLE(c.after.cur?.path)})`];
}
// a playlist edit never switches by itself (re-arming an aligned switch for A's end is fine)
const noSwitchNow = (c) => c.evs.filter((e) => e.event === "transition.scheduled" && e.align !== "end").map((e) => `a switch was requested (to ${TITLE(e.path)}, align ${e.align})`);
const keptShown = (c) => (c.noOutput || (c.after.cur?.path ?? null) === (c.before.cur?.path ?? null) ? [] : [`/current ${TITLE(c.before.cur?.path)} → ${TITLE(c.after.cur?.path)} after a playlist edit`]);
const playlistBarHas = (c, p) => ui(`return !!m.playlistBar(${JSON.stringify(TITLE(p))});`);
// every switch the cell requested, in order (B's path)
const switchesTo = (c) => c.evs.filter((e) => e.event === "transition.scheduled").map((e) => e.path);
async function cliStep(c, a) { const r = await cli(a); if (!c.cli || r.code !== 0) c.cli = r; return r; }
// the switch the cell made last ("now" — not the aligned one an advance-on-end session re-arms after it)
const lastSwitch = (c) => c.evs.filter((e) => e.event === "transition.scheduled" && e.align !== "end").pop();

// --- drag-reorder: REAL input events (Chromium makes the pointer events dnd-kit's PointerSensor listens to:
// pointerdown on the item, pointermove past its 6 px activation distance, pointerup over the drop target)
async function playlistBarDrag(fromTitle, toTitle) {
  const r = await ui(`const a = m.playlistBar(${JSON.stringify(fromTitle)}), b = m.playlistBar(${JSON.stringify(toTitle)});
    if (!a || !b) throw new Error("playlistBar item not found"); a.scrollIntoView({ block: "nearest", inline: "nearest" }); await m.sleep(150);
    const ra = a.getBoundingClientRect(), rb = b.getBoundingClientRect();
    return { ax: ra.x + ra.width / 2, ay: ra.y + ra.height / 2, bx: rb.x + rb.width / 2, by: rb.y + rb.height / 2 };`);
  const send = (e) => win.webContents.sendInputEvent(e);
  const at = (x, y) => ({ x: Math.round(x), y: Math.round(y) });
  send({ type: "mouseMove", ...at(r.ax, r.ay) }); await sleep(60);
  send({ type: "mouseDown", ...at(r.ax, r.ay), button: "left", clickCount: 1 }); await sleep(60);
  const steps = 14;
  for (let i = 1; i <= steps; i++) {
    send({ type: "mouseMove", ...at(r.ax + (r.bx - r.ax) * i / steps, r.ay + (r.by - r.ay) * i / steps), button: "left", modifiers: ["leftButtonDown"] });
    await sleep(35);
  }
  await sleep(250); // dnd-kit's sortable settles over the target
  send({ type: "mouseUp", ...at(r.bx, r.by), button: "left", clickCount: 1 });
  await sleep(900); // the playlist bar's debounced /playlist/state save (200 ms) + the backend's live reorder
}
const playlistBarTitles = () => ui(`return m.barItems().map((e) => e.dataset.title);`);
const moved = (list, from, to) => { const l = [...list]; const [x] = l.splice(from, 1); l.splice(to, 0, x); return l; };
for (const [name, fromIdx, toIdx] of [["lastToSecond", -1, 1], ["firstToEnd", 0, -1]]) {
  const plan = (c) => { const s = c.before.ps?.videoPaths || []; const f = fromIdx < 0 ? s.length + fromIdx : fromIdx, t = toIdx < 0 ? s.length + toIdx : toIdx; return { s, f, t, want: moved(s, f, t) }; };
  C[`playlistBarDrag:${name}`] = { states: PL_STATES, async run(c) {
      const { s, f, t, want } = plan(c); c.want = want;
      // one item to drag onto itself is a click (it plays that item), not a drag: the fuzz reaches this after removals leave 2 items
      if (f === t) return c.skip = `${name} needs the two items apart (${s.length} in the playlist: the drag is a click, which plays that item)`;
      await playlistBarDrag(TITLE(s[f]), TITLE(s[t]));
      c.uiPlaylistBar = await playlistBarTitles();
    }, check(c) {
      const v = [...noSwitchNow(c), ...keptShown(c), ...armedCheck(c)];
      const got = (c.after.ps?.videoPaths || []).map(TITLE), w = c.want.map(TITLE);
      if (JSON.stringify(got) !== JSON.stringify(w)) v.push(`playlist ${JSON.stringify(got)} after dragging, expected ${JSON.stringify(w)} (UI playlistBar right after the drop: ${JSON.stringify(c.uiPlaylistBar)})`);
      return v;
    } };
}
// drag, then next: the next item is the new order's (not the old one's)
C["seq:playlistBarDrag+next"] = { states: ["playlist", "effect"], switch: true, async run(c) {
    const s = c.before.ps?.videoPaths || []; if (s.length < 3) return c.skip = "last to second needs 3 items (on 2 the drag is a click: play that item)"; c.want = moved(s, s.length - 1, 1);
    await playlistBarDrag(TITLE(s[s.length - 1]), TITLE(s[1]));
    c.target = succ(c.want, c.before.cur?.path);
    await cliStep(c, "next");
  }, check: (c) => [...expectShown(c, c.target, { effect: true })] };

// --- remove from the playlist (the X, or the context menu) — the shown item, the incoming/armed one, another
const playlistBarOff = (c) => (c.before.ps?.videoPaths || []).find((p) => p !== c.shown && p !== c.other);
const removeTarget = (c, t) => (t === "shown" ? c.shown : t === "other" ? c.other : playlistBarOff(c));
function afterRemove(c) {
  const v = [...notTargeted(c, c.target), ...noSwitchNow(c), ...keptShown(c)];
  // what the rotation plays next: the playlist bar's next item after what plays — after the REMOVED one when that
  // was what played (its old successor that's still there), like trash does
  const old = c.before.ps?.videoPaths || [], now = c.after.ps?.videoPaths || [], cur = c.after.cur?.path;
  let want = succ(now, cur);
  if (cur === c.target) { const i = old.indexOf(cur); want = [...old.slice(i + 1), ...old.slice(0, i)].find((p) => now.includes(p)) ?? null; }
  return [...v, ...armedCheck(c, want)];
}
for (const t of ["shown", "other", "off"]) {
  if (t === "off") C["playlistBarRemove:off"] = { states: PL_STATES, async run(c) { c.target = playlistBarOff(c); if (!c.target || !(await playlistBarHas(c, c.target))) return c.skip = "not in playlist bar";
    await ui(`m.click(m.playlistBar(${JSON.stringify(TITLE(c.target))}).querySelector(".pl-remove"), "remove");`); await sleep(900); }, check: afterRemove };
  // the bar has no right-click menu ("Remove from playlist"), and the item sidebar's head no playlist toggle:
  // the twin is the Library card's own playlist checkbox
  C[`playlistBarRemoveCard:${t}`] = { states: PL_STATES, async run(c) { c.target = removeTarget(c, t); if (!c.target || !(await playlistBarHas(c, c.target))) return c.skip = "not in playlist bar";
    await ui(`if (!m.card(${JSON.stringify(TITLE(c.target))})) { m.tab("Library"); await m.sleep(600); } m.click(m.card(${JSON.stringify(TITLE(c.target))})?.querySelector(".pl-toggle"), "the card's playlist checkbox");`); await sleep(900); }, check: afterRemove };
}
// remove what plays (or is incoming), then next: the rotation goes on from the removed item's place in the playlist bar
for (const t of ["shown", "other"]) C[`seq:playlistBarRemove+next:${t}`] = { states: t === "shown" ? PL_STATES : ["effect"], switch: true, async run(c) {
    c.target = removeTarget(c, t); if (!c.target || !(await playlistBarHas(c, c.target))) return c.skip = "not in playlist bar";
    const old = c.before.ps?.videoPaths || [], cur = c.before.cur?.path, i = old.indexOf(cur);
    const now = old.filter((p) => p !== c.target);
    c.want = cur === c.target ? [...old.slice(i + 1), ...old.slice(0, i)].find((p) => now.includes(p)) : succ(now, cur);
    await ui(`m.click(m.playlistBar(${JSON.stringify(TITLE(c.target))}).querySelector(".pl-remove"), "remove");`); await sleep(900);
    await cliStep(c, "next");
  }, check: (c) => [...expectShown(c, c.want, { effect: true }), ...((c.after.ps?.videoPaths || []).includes(c.target) ? [`${TITLE(c.target)} still in the playlist`] : [])] };

// --- saved playlists (the playlist bar's Save / Load modals → /playlist/save, /playlist/load)
C["plSave"] = { states: ["idle", "playlist", "pending"], noSwitch: true, async run(c) {
    c.name = `mx-${c.state}`;
    await ui(`m.click(document.querySelector('button[title="Save playlist"]'), "save"); await m.sleep(500);
      m.setValue(document.querySelector(".pl-modal input.text"), ${JSON.stringify(c.name)}, "name"); await m.sleep(150);
      m.click(m.byText(".pl-modal button", "Save"), "Save");`);
    await sleep(900);
    c.names = (await http("GET", "/playlist/names")).json; c.saved = (await post("/playlist/load", { name: c.name })).json;
  }, check(c) {
    const v = [];
    if (!(c.names || []).includes(c.name)) v.push(`/playlist/names ${JSON.stringify(c.names)} has no ${c.name}`);
    const a = (c.saved?.videoPaths || []).map(TITLE), b = (c.before.ps?.videoPaths || []).map(TITLE);
    if (JSON.stringify(a) !== JSON.stringify(b)) v.push(`saved ${JSON.stringify(a)}, the playlist bar was ${JSON.stringify(b)}`);
    for (const k of ["order", "intervalSeconds", "switchWhenVideoEnds", "transitionEnabled", "transitionDurationMs"])
      if (JSON.stringify(c.saved?.settings?.[k]) !== JSON.stringify(c.before.ps?.settings?.[k])) v.push(`saved ${k} ${JSON.stringify(c.saved?.settings?.[k])}, the playlist's ${JSON.stringify(c.before.ps?.settings?.[k])}`);
    return [...v, ...keptShown(c), ...armedCheck(c)];
  } };
// a wallpaper deleted from the unnamed bar, then the bar saved under a name: the page's save says whose bar it is, so a restore from
// the trash's list puts the wallpaper back in its place there
C["plSaveTrashed"] = { states: ["idle"], async run(c) {
    const name = `mx-back-${Date.now().toString(36)}`;
    await post("/playlist/state", { videoPaths: [K[0], K[1], K[3]], settings: PS(), name: null }); await sleep(600);
    const item = ((await http("GET", "/library")).json || []).find((x) => x.videoPath === K[1]);
    await post("/library/trash", { items: [item] }); await sleep(600);
    await saveBarAs(name); c.name = name;
    c.saved = (await http("GET", "/playlist/state")).json;
    const row = ((await http("GET", "/library/trash")).json?.items || []).find((x) => x.title === item?.title);
    c.back = (await post("/library/trash/restore", { items: row ? [{ batch: row.batch, source: row.source, key: row.key }] : [] })).json;
    await sleep(600); c.now = (await http("GET", "/playlist/state")).json;
  }, check(c) {
    const bar = (b) => JSON.stringify([b?.name, (b?.videoPaths || []).map(TITLE)]), v = [];
    if (bar(c.saved) !== JSON.stringify([c.name, [K[0], K[3]].map(TITLE)])) v.push(`before the restore the bar is ${bar(c.saved)}: proved nothing`);
    if (c.back?.restored?.length !== 1) v.push(`the restore answered ${JSON.stringify(c.back)}: proved nothing`);
    if (bar(c.now) !== JSON.stringify([c.name, [K[0], K[1], K[3]].map(TITLE)])) v.push(`after the restore the bar is ${bar(c.now)}`);
    return v;
  } };
// a saved playlist with other items, another order and its own rotation (timed, 300 s: no advance-on-end)
const LOADED = () => ({ videoPaths: [K[2], K[1], K[3]], settings: PS({ intervalSeconds: 300, transitionDurationMs: 900 }), name: "mx-load" });
const loadIt = (c) => ui(`m.click(document.querySelector('button[title="Load playlist"]'), "load"); await m.sleep(500);
  m.click(m.byText(".pl-modal .pl-name", "mx-load"), "mx-load"); await m.sleep(150); m.click(m.byText(".pl-modal button", "Load"), "Load");`);
C["plLoad"] = { states: ["idle", "single", ...PL_STATES], async pre() { await post("/playlist/save", { name: "mx-load", playlist: LOADED() }); },
  async run(c) { await loadIt(c); await sleep(1200); c.uiPlaylistBar = await playlistBarTitles(); },
  check(c) {
    const v = [...noSwitchNow(c), ...keptShown(c)];
    const want = LOADED().videoPaths.map(TITLE), got = (c.after.ps?.videoPaths || []).map(TITLE);
    if (JSON.stringify(got) !== JSON.stringify(want)) v.push(`playlist ${JSON.stringify(got)} after loading, expected ${JSON.stringify(want)}`);
    if (JSON.stringify(c.uiPlaylistBar) !== JSON.stringify(want)) v.push(`UI playlistBar ${JSON.stringify(c.uiPlaylistBar)} after loading, expected ${JSON.stringify(want)}`);
    if (c.after.ps?.settings?.intervalSeconds !== 300) v.push(`playlist interval ${c.after.ps?.settings?.intervalSeconds} after loading, expected 300`);
    // the loaded rotation has no advance-on-end: nothing may stay armed (an armed switch to k1 played an item the playlist no longer holds)
    return [...v, ...armedCheck(c, null)];
  } };
// a saved playlist renamed and deleted in Load Playlist while the bar saved as it plays: the rotation goes on (same item, nothing
// switched, what is armed stays right), its key, the bar's name and the tray's follow; a delete leaves the bar unsaved, and the
// top bar's Undo brings the playlist and the bar's name back
const progKey = async () => (await ctl.call("get", { path: "prog:main.key" }).catch(() => ({}))).value;
const savedAs = async () => ({ names: (await http("GET", "/playlist/names")).json || [], bar: (await http("GET", "/playlist/state")).json?.name ?? null,
  tray: (await http("GET", "/tray")).json?.playlist?.name ?? null, key: await progKey() });
const saveBarAs = (name) => ui(`m.click(document.querySelector('button[title="Save playlist"]'), "save"); await m.sleep(500);
  m.setValue(document.querySelector(".pl-modal input.text"), ${JSON.stringify(name)}, "name"); await m.sleep(150);
  m.click(m.byText(".pl-modal button", "Save"), "Save"); await m.sleep(900);`);
const plRow = (name, act) => `document.querySelector('.pl-modal [aria-label="${act} ${name}"]')`;
const followed = (what, s, name, playing) => [
  ...(s.bar === name ? [] : [`${what}: the bar is saved as ${JSON.stringify(s.bar)}, expected ${JSON.stringify(name)}`]),
  ...(s.tray === name ? [] : [`${what}: the tray says ${JSON.stringify(s.tray)}, expected ${JSON.stringify(name)}`]),
  ...(!playing || s.key === (name ? `name:${name}` : "bar") ? [] : [`${what}: the rotation's key is ${JSON.stringify(s.key)}, expected the one of ${JSON.stringify(name)}`])];
const sameItems = (c) => (JSON.stringify(c.after.ps?.videoPaths) === JSON.stringify(c.before.ps?.videoPaths) ? [] : ["the bar's items changed"]);
C["plRename"] = { states: ["idle", ...PL_STATES], rearms: true, async run(c) {
    const id = Date.now().toString(36); c.from = `mx-ren-${id}`; c.to = `mx-new-${id}`;
    await saveBarAs(c.from); c.s0 = await savedAs();
    await ui(`m.click(document.querySelector('button[title="Load playlist"]'), "load"); await m.sleep(500);
      m.click(${plRow(c.from, "Rename")}, "rename"); await m.sleep(300); m.setValue(document.querySelector(".pl-rename input"), ${JSON.stringify(c.to)}, "new name"); await m.sleep(150);
      m.click(document.querySelector('.pl-modal [aria-label="Save the name"]'), "save the name"); await m.sleep(900); m.click(m.byText(".pl-modal button", "Cancel"), "Cancel");`);
    c.s1 = await savedAs();
    // an edit of the bar after it posts the bar with the page's name for it: the new one
    await ui(`m.click(document.querySelector('button[title="Playlist settings"]'), "pl settings"); await m.sleep(500);
      m.click(m.byText(".pl-modal .seg-opt", "Resume where it left off"), "start choice"); await m.sleep(500); m.click(m.byText(".pl-modal button", "Close"), "close"); await m.sleep(400);`);
    c.s2 = await savedAs();
  }, check(c) {
    const playing = c.state !== "idle", v = [...followed("saved", c.s0, c.from, playing), ...followed("renamed", c.s1, c.to, playing), ...followed("edited after", c.s2, c.to, playing)];
    if (c.s1.names.includes(c.from) || !c.s1.names.includes(c.to)) v.push(`/playlist/names ${JSON.stringify(c.s1.names)} after the rename`);
    return [...v, ...sameItems(c), ...noSwitchNow(c), ...keptShown(c), ...armedCheck(c)];
  } };
C["plDelete"] = { states: ["idle", ...PL_STATES], rearms: true, async run(c) {
    c.name = `mx-del-${Date.now().toString(36)}`;
    await saveBarAs(c.name); c.s0 = await savedAs();
    await ui(`m.click(document.querySelector('button[title="Load playlist"]'), "load"); await m.sleep(500);
      m.click(${plRow(c.name, "Delete")}, "delete"); await m.sleep(900); m.click(m.byText(".pl-modal button", "Cancel"), "Cancel"); await m.sleep(300);`);
    c.s1 = await savedAs();
    await ui(`m.click(document.querySelector('.topbar [aria-label="Undo"]'), "Undo"); await m.sleep(900);`);
    c.s2 = await savedAs(); c.undoLeft = await ui(`return !!document.querySelector('.topbar [aria-label="Undo"]');`);
  }, check(c) {
    const playing = c.state !== "idle", v = [...followed("saved", c.s0, c.name, playing), ...followed("deleted", c.s1, null, playing), ...followed("undone", c.s2, c.name, playing)];
    if (c.s1.names.includes(c.name)) v.push("still in /playlist/names after its delete");
    if (!c.s2.names.includes(c.name)) v.push("not back in /playlist/names after Undo");
    if (c.undoLeft) v.push("the top bar still offers Undo with nothing left to undo");
    return [...v, ...sameItems(c), ...noSwitchNow(c), ...keptShown(c), ...armedCheck(c)];
  } };
C["seq:plLoad+next"] = { states: ["playlist", "effect"], switch: true, async pre() { await post("/playlist/save", { name: "mx-load", playlist: LOADED() }); },
  async run(c) { await loadIt(c); await sleep(1200); c.want = succ(LOADED().videoPaths, c.before.cur?.path); await cliStep(c, "next"); },
  check(c) { const v = expectShown(c, c.want, { effect: true }); const d = lastSwitch(c)?.duration_ms;
    if (d !== undefined && d !== 900) v.push(`the switch after loading took ${d} ms, the loaded playlist says 900`); return v; } };

// --- the playlist-settings modal beyond advance-on-end, while playing
const plOpen = `m.click(document.querySelector('button[title="Playlist settings"]'), "pl settings"); await m.sleep(500);`;
const plClose = `await m.sleep(400); m.click(m.byText(".pl-modal button", "Close"), "close");`;
const hms = (i) => `document.querySelectorAll(".pl-modal .hms input")[${i}]`;
// interval → 8 s live: the running rotation switches within the new interval (its countdown keeps the elapsed part)
C["plInterval"] = { states: ["playlist", "pending"], async run(c) {
    await ui(`${plOpen} m.setValue(${hms(2)}, 8, "s"); await m.sleep(300); m.setValue(${hms(1)}, 0, "m"); ${plClose}`);
    c.tChange = Date.now();
    c.sw = await waitFor(async () => events.some((e) => e._t >= c.tChange - 500 && e.event === "transition.scheduled" && e.align !== "end"), 11000, 100);
    await sleep(300); await waitSettled(8000);
  }, check(c) {
    const v = [];
    if (c.after.ps?.settings?.intervalSeconds !== 8) v.push(`playlist interval ${c.after.ps?.settings?.intervalSeconds}, expected 8`);
    // pending: advance-on-end stays on — the field is its MINIMUM play time there (8 s ≤ k4's 10 s: it still advances at
    // k4's end, re-armed for it)
    if (!c.pending && !c.sw) v.push("no switch within 11 s of setting an 8 s interval");
    return [...v, ...armedCheck(c)];
  } };
// the minutes field emptied first (0 m 0 s for a moment): no switch storm, then the 8 s interval holds
C["plIntervalZero"] = { states: ["playlist"], async run(c) {
    await ui(`${plOpen} m.setValue(${hms(1)}, 0, "m"); await m.sleep(1500);`);
    c.during = events.filter((e) => e._t >= Date.now() - 1500 && e.event === "transition.scheduled").length;
    await ui(`m.setValue(${hms(2)}, 8, "s"); ${plClose}`);
    c.tChange = Date.now();
    c.sw = await waitFor(async () => events.some((e) => e._t >= c.tChange - 500 && e.event === "transition.scheduled"), 11000, 100);
    await sleep(300); await waitSettled(8000);
  }, check(c) {
    const v = [];
    if (c.during > 0) v.push(`${c.during} switches while the interval read 0 s`);
    if (c.after.ps?.settings?.intervalSeconds !== 8) v.push(`playlist interval ${c.after.ps?.settings?.intervalSeconds}, expected 8`);
    if (!c.sw) v.push("no switch within 11 s of setting an 8 s interval");
    const n = switchesTo(c).length; if (n > 2) v.push(`${n} switches requested in the cell (storm?)`);
    return v;
  } };
// "Switch when video ends" on (the timed playlist, 600 s): the one interval field is relabelled "Minimum play time"
// (same value), "Maximum play time" appears below it, there's no wait toggle any more; a 4 s minimum on k1 (30 s) →
// the switch is armed for k1's end (align:end), never made now
C["plAdvanceRelabel"] = { states: ["playlist"], async run(c) {
    await ui(`${plOpen} m.setCheck(m.plCheck("Switch when video ends"), true, "advance"); await m.sleep(400);`);
    c.ui = await js(`(() => { const lab = [...document.querySelectorAll(".pl-modal .field-label")].map((e) => e.textContent.trim());
      const g = document.querySelectorAll(".pl-modal .hms"); const v = (i) => [...g[i]?.querySelectorAll("input") ?? []].map((x) => x.value);
      return { lab, min: v(0), max: v(1), wait: [...document.querySelectorAll(".pl-modal label.ck")].some((l) => /wait for video/i.test(l.textContent)) }; })()`);
    await ui(`m.setValue(${hms(2)}, 4, "s"); await m.sleep(300); m.setValue(${hms(1)}, 0, "m"); ${plClose}`);
    c.tChange = Date.now();
    c.armed = await waitFor(async () => armedTo(await ctl.call("state")).length > 0, 9000, 100);
  }, check(c) {
    const v = [];
    const s = c.after.ps?.settings;
    if (!s?.switchWhenVideoEnds || s?.intervalSeconds !== 4) v.push(`playlist advance ${s?.switchWhenVideoEnds} interval (minimum) ${s?.intervalSeconds}, expected true / 4`);
    if (!c.ui?.lab?.includes("MINIMUM PLAY TIME") || c.ui?.lab?.includes("SWITCH EVERY")) v.push(`modal labels ${JSON.stringify(c.ui?.lab)}: expected "MINIMUM PLAY TIME" in place of "SWITCH EVERY"`);
    if (JSON.stringify(c.ui?.min) !== '["0","10","0"]') v.push(`the minimum shows ${JSON.stringify(c.ui?.min)} — expected the same field's 600 s (0 h 10 m 0 s)`);
    if (!c.ui?.lab?.includes("MAXIMUM PLAY TIME") || (c.ui?.max ?? []).length !== 3) v.push(`no "MAXIMUM PLAY TIME" h/m/s field under the minimum (${JSON.stringify(c.ui)})`);
    if (c.ui?.wait) v.push("the removed \"Wait for video to end\" toggle is still in the modal");
    if (!c.armed) v.push("a 4 s minimum on a 30 s clip: no switch armed for its end");
    const now = c.evs.filter((e) => e.event === "transition.scheduled" && e.align !== "end");
    if (now.length) v.push(`advance-on-end + a 4 s minimum switched at once (to ${now.map((e) => TITLE(e.path))})`);
    return v;
  } };
// order → Shuffle: no switch now; the session keeps what plays; an armed switch still goes to a playlist item
C["plShuffle"] = { states: ["playlist", "pending", "programArmed"], async run(c) {
    await ui(`${plOpen} m.click(m.byText(".pl-modal .seg-opt", "Shuffle"), "Shuffle"); ${plClose}`); await sleep(900);
  }, check(c) {
    const v = [...noSwitchNow(c), ...keptShown(c)];
    if (c.after.ps?.settings?.order !== 1) v.push(`playlist order ${c.after.ps?.settings?.order}, expected 1 (shuffle)`);
    const playlistBar = c.after.ps?.videoPaths || [];
    if (c.pending) { const a = armedTo(c.after.st); if (a.length !== 1 || !playlistBar.includes(a[0]) || a[0] === c.after.cur?.path) v.push(`armed after shuffling: ${JSON.stringify(a.map(TITLE))}`); }
    return v;
  } };
// the transition picker (playlist): off / a duration / another effect — then the next switch uses it; with an
// aligned switch already armed (pending) that switch must use it too (it fires later; it's still "the next switch")
const trOpen = `m.click(document.querySelector(".pl-modal .tr-open"), "transitions"); await m.sleep(600);
  for (let i = 0; i < 30 && !document.querySelector(".tr-modal .tr-chip"); i++) await m.sleep(100);`;
const trDone = `await m.sleep(300); m.click(document.querySelector(".tr-modal .tr-done"), "Done"); await m.sleep(500);`;
const TR = {
  Off: { drive: `m.setCheck(document.querySelector(".tr-modal .tr-head input[type=checkbox]"), false, "enable");`,
    saved: (s) => s?.transitionEnabled === false, want: (e) => e.effect_id == null, what: "a cut" },
  Duration: { drive: `m.setValue(document.querySelector(".tr-modal .tr-row input.num"), 1200, "duration");`,
    saved: (s) => s?.transitionDurationMs === 1200, want: (e) => e.duration_ms === 1200, what: "1200 ms" },
  // under 50 ms (no floor): a 20 ms effect runs as 20 ms; 0 ms is a plain cut (no effect requested)
  Short: { drive: `m.setValue(document.querySelector(".tr-modal .tr-row input.num"), 20, "duration");`,
    saved: (s) => s?.transitionDurationMs === 20, want: (e) => e.effect_id != null && e.duration_ms === 20, what: "a 20 ms effect" },
  Zero: { drive: `m.setValue(document.querySelector(".tr-modal .tr-row input.num"), 0, "duration");`,
    saved: (s) => s?.transitionDurationMs === 0, want: (e) => e.effect_id == null, what: "0 ms = a cut" },
  Effect: { drive: `m.click(m.byText(".tr-modal .tr-chip", "Crosswarp"), "Crosswarp"); await m.sleep(200); m.click(m.byText(".tr-modal .tr-chip", "Fade"), "Fade");`,
    saved: (s) => JSON.stringify(s?.transitionEffectIds) === JSON.stringify(["crosswarp"]), want: (e) => e.effect_id === "crosswarp", what: "crosswarp" },
};
const fmtSw = (e) => (e ? `${TITLE(e.path)} effect ${e.effect_id} ${e.duration_ms} ms align ${e.align}` : "none");
for (const [k, tr] of Object.entries(TR)) {
  const drive = `${plOpen} ${trOpen} ${tr.drive} ${trDone} ${plClose}`;
  C[`plTr${k}`] = { states: ["pending", "programArmed"], async run(c) { await ui(drive); await sleep(900); },
    check(c) {
      const v = [...armedCheck(c)];
      if (!tr.saved(c.after.ps?.settings)) v.push(`playlist settings didn't take the change (${JSON.stringify({ en: c.after.ps?.settings?.transitionEnabled, ms: c.after.ps?.settings?.transitionDurationMs, ids: c.after.ps?.settings?.transitionEffectIds })})`);
      // the armed switch's request (its latest scheduled event)
      const [armed] = (c.after.st.transitions || []).filter((t) => t.phase === "waiting_start");
      const req = armed && [...events].reverse().find((e) => e.event === "transition.scheduled" && e.corr === armed.corr);
      if (armed && !(req && tr.want(req))) v.push(`the armed switch still runs ${fmtSw(req)}, the playlist now says ${tr.what}`);
      return v;
    } };
  C[`seq:plTr${k}+next`] = { states: PL_STATES, switch: true, async run(c) { await ui(drive); await sleep(700); await cliStep(c, "next"); },
    check(c) {
      const v = [...stayed(c, "next")];
      const e = lastSwitch(c);
      if (!e || !tr.want(e)) v.push(`the next switch ran ${fmtSw(e)}, the playlist says ${tr.what}`);
      if (!tr.saved(c.after.ps?.settings)) v.push("playlist settings didn't take the change");
      return v;
    } };
}

// --- two controls in a row that share state
// an item's slider dragged (its override), then next: the override stays on its item, the next item plays at its own
for (const [kind, idx, field, from, to] of [["Spd", 1, "speedOverride", 1.0, 2.2], ["Vol", 0, "volumeOverride", 80, 25]]) for (const t of ["shown", "other"]) {
  if (kind === "Vol" && t === "shown") continue;
  C[`seq:item${kind}Drag+next:${t}`] = { states: t === "shown" ? ["single", ...PL_STATES] : PL_STATES, switch: true, async run(c) {
      c.target = pick(c, t); if (!c.target) return c.skip = "no target";
      await ui(`await m.openSide(${JSON.stringify(TITLE(c.target))}); await m.sleep(500); await m.drag(m.modalRange(${idx}), ${from}, ${to}, 20, 40, "slider"); await m.sleep(400); m.closeModal();`);
      await sleep(900);
      await cliStep(c, "next");
    }, check(c) {
      const ov = (c.after.lib || []).find((i) => i.videoPath === c.target)?.[field];
      return [...stayed(c, "next"), ...(ov === to ? [] : [`${TITLE(c.target)} ${field} ${ov}, expected ${to}`])];
    } };
}
// pause (keybind), then play from a playlist bar item: a new session — it resumes and switches with the transition
C["seq:pause+playlistBarClick"] = { states: PL_STATES, switch: true, async run(c) {
    await cliStep(c, "toggle-pause"); await sleep(300);
    for (const k of [K[2], K[1], K[0], K[3]]) if (k !== c.before.cur?.path && (await playlistBarHas(c, k))) { c.target = k; break; }
    await ui(`m.click(m.playlistBar(${JSON.stringify(TITLE(c.target))}), "playlistBar item");`);
  }, exp: { paused: false }, check: (c) => [...expectShown(c, c.target, { effect: true }), ...psKept(c)] };
// mute (keybind), then next: B comes up muted too
C["seq:mute+next"] = { states: ["single", ...PL_STATES], switch: true, async run(c) {
    await cliStep(c, "toggle-mute"); await sleep(300); await cliStep(c, "next");
  }, exp: { muted: true }, check: (c) => stayed(c, "next") };
// a global setting changed (Settings page), then next: B takes the new global (the other live item keeps its override)
for (const [name, key, value, drive] of [["volume", "volume", 55, `m.setValue(m.input("Volume"), 55, "Volume");`],
  ["speed", "speed", 1.5, `m.setValue(m.input("Playback speed"), 1.5, "Playback speed");`], ["noAudio", "noAudio", true, `m.setMute(true);`]]) {
  C[`seq:set:${name}+next`] = { states: name === "noAudio" ? ["playlist", "effect"] : ["single", ...PL_STATES], switch: true,
    async pre(c) { if (c.other) await post("/library/volume", { path: c.other, intValue: 30 }); },
    async run(c) { await ui(`m.tab("Settings"); await m.sleep(500); ${drive}`); await sleep(900); await cliStep(c, "next"); },
    check: (c) => [...stayed(c, "next"), ...(JSON.stringify(c.after.s[key]) === JSON.stringify(value) ? [] : [`settings.${key} = ${JSON.stringify(c.after.s[key])}, expected ${JSON.stringify(value)}`])] };
}
// next twice quickly (two keybinds back to back): both count — two steps along the playlist bar (a lost one = one step)
C["seq:next+next"] = { states: ["single", ...PL_STATES, "paused"], switch: true, async run(c) {
    c.wasPaused = !!c.exp.paused; if (c.wasPaused) c.exp.paused = false;
    await cliStep(c, "next"); await cliStep(c, "next");
  }, check(c) {
    const v = [];
    const cur = c.before.cur?.path;
    if (c.playlist || c.pending) { const s = c.before.ps?.videoPaths || []; const want = succ(s, succ(s, cur));
      if (!c.noOutput && c.after.cur?.path !== want) v.push(`two nexts from ${TITLE(cur)}: /current ${TITLE(c.after.cur?.path)}, expected ${TITLE(want)} (playlistBar ${JSON.stringify(s.map(TITLE))})`); }
    else if (c.after.cur?.path === cur) v.push(`two nexts stayed on ${TITLE(cur)}`);
    const n = switchesTo(c).length; if (n > 3) v.push(`${n} switches requested (storm?)`);
    return v;
  } };
// next then previous: back where it was
C["seq:next+prev"] = { states: PL_STATES, switch: true, async run(c) { await cliStep(c, "next"); await sleep(250); await cliStep(c, "previous"); },
  check: (c) => (c.after.cur?.path === c.before.cur?.path ? [] : [`next then previous from ${TITLE(c.before.cur?.path)} landed on ${TITLE(c.after.cur?.path)}`]) };
// the modal's speed slider dragged, the modal closed, reopened: it shows what was set, the source still runs it, and
// reopening/closing it again sends nothing stale
C["seq:previewDrag+reopen"] = { states: ["single", "playlist", "effect"], async run(c) {
    c.target = c.shown;
    const open = `await m.openSide(${JSON.stringify(TITLE(c.target))}); await m.sleep(600);`;
    await ui(`${open} await m.drag(m.modalRange(1), 1.0, 1.8, 20, 40, "slider"); await m.sleep(400); m.closeModal();`);
    await sleep(1000);
    c.reqAt = await js(`window.__mxReq.length`);
    c.shownValue = await ui(`${open} return m.modalRange(1)?.value;`);
    await sleep(300); await ui(`m.closeModal();`); await sleep(900);
    c.lateBodies = await js(`window.__mxReq.slice(${c.reqAt})`);
  }, check(c) {
    const v = [];
    if (String(c.shownValue) !== "1.8") v.push(`reopened, the speed slider shows ${c.shownValue}, expected 1.8`);
    const ov = (c.after.lib || []).find((i) => i.videoPath === c.target)?.speedOverride;
    if (ov !== 1.8) v.push(`${TITLE(c.target)} speedOverride ${ov}, expected 1.8`);
    for (const b of c.lateBodies || []) { let j = null; try { j = JSON.parse(b); } catch {} if (j && j.speed !== undefined && j.speed !== 1.8) v.push(`reopening sent a preview of speed ${j.speed}`); }
    return v;
  } };

// The UI saves its whole settings on every change while the backend reads them (every request, the tick, the
// adapter): a read that lands mid-save must still see the settings — never the C# defaults (
// volume 100, the Standard level; /settings itself then saved those over everything, Steam tokens included).
C["race:settingsSaveLoad"] = { states: ["idle"], async run(c) {
    const s = await getSettings(); c.want = { volume: s.volume, noAudio: s.noAudio, settingsLevel: s.settingsLevel };
    let bad = 0, n = 0, first = null;
    const writers = Array.from({ length: 3 }, async () => { for (let i = 0; i < 25; i++) await post("/settings", s); });
    const readers = Array.from({ length: 3 }, async () => { for (let i = 0; i < 80; i++) { const g = await getSettings(); n++;
      if (!g || g.volume !== s.volume || g.noAudio !== s.noAudio || g.settingsLevel !== s.settingsLevel) { bad++; first ??= g && { volume: g.volume, noAudio: g.noAudio, settingsLevel: g.settingsLevel }; } } });
    await Promise.all([...writers, ...readers]);
    c.race = { bad, n, first };
  }, check: (c) => [...(c.race.bad ? [`${c.race.bad}/${c.race.n} reads of /settings during saves were not the settings: ${JSON.stringify(c.race.first)}, saved ${JSON.stringify(c.want)}`] : []),
    ...(c.after.s.settingsLevel !== c.want.settingsLevel || c.after.s.volume !== c.want.volume ? [`after the saves: level ${c.after.s.settingsLevel} volume ${c.after.s.volume}`] : [])] };

// The same race for the other shared state files: the current playlist (playlist_state.json — the playlist bar saves it on
// every edit; the UI's init, the tick's transition config and /settings read it) and a library index (index.json —
// every override / loudness write rewrites it; every switch, /settings and /library read it). A read mid-save must
// still see the file: a null playlist gave the UI an empty playlist bar + the DEFAULT playlist settings (its next save
// wrote those over the real ones), an empty index made every override read "follows the global".
C["race:playlistSaveLoad"] = { states: ["idle"], async run(c) {
    const pl = { videoPaths: [K[0], K[1], K[2]], settings: PS({ switchWhenVideoEnds: true, intervalSeconds: 321 }), name: null };
    let bad = 0, n = 0, first = null;
    await post("/playlist/state", pl); // the saves below write what's already there: any other read is a torn one
    const writers = Array.from({ length: 3 }, async () => { for (let i = 0; i < 25; i++) await post("/playlist/state", pl); });
    const readers = Array.from({ length: 3 }, async () => { for (let i = 0; i < 80; i++) { const g = (await http("GET", "/playlist/state")).json; n++;
      if (!g || g.videoPaths?.length !== 3 || g.settings?.intervalSeconds !== 321 || g.settings?.switchWhenVideoEnds !== true) { bad++; first ??= g ? { n: g.videoPaths?.length, iv: g.settings?.intervalSeconds } : "null"; } } });
    await Promise.all([...writers, ...readers]);
    c.race = { bad, n, first };
  }, check: (c) => (c.race.bad ? [`${c.race.bad}/${c.race.n} reads of /playlist/state during saves were not the playlist: ${JSON.stringify(c.race.first)}`] : []) };
C["race:indexSaveLoad"] = { states: ["idle"],
  async pre() { await post("/library/volume", { path: K[0], intValue: 30 }); await post("/library/speed", { path: K[1], doubleValue: 0.8 }); },
  async run(c) {
    let bad = 0, n = 0, first = null;
    const writers = Array.from({ length: 3 }, async (_, w) => { for (let i = 0; i < 40; i++) await post("/library/volume", { path: K[2], intValue: 40 + ((i + w) % 2) }); });
    const readers = Array.from({ length: 3 }, async () => { for (let i = 0; i < 120; i++) { const lib = (await http("GET", "/library")).json || []; n++;
      const a = lib.find((x) => x.videoPath === K[0]), b = lib.find((x) => x.videoPath === K[1]);
      if (a?.volumeOverride !== 30 || b?.speedOverride !== 0.8) { bad++; first ??= { items: lib.length, k1: a?.volumeOverride ?? null, k2: b?.speedOverride ?? null }; } } });
    await Promise.all([...writers, ...readers]);
    c.race = { bad, n, first };
  }, check: (c) => (c.race.bad ? [`${c.race.bad}/${c.race.n} reads of /library during index saves lost the overrides: ${JSON.stringify(c.race.first)} (k1 volume 30, k2 speed 0.8)`] : []) };
// …and the lost update: every writer of an index must read-modify-write it under ONE lock. Trash / undo (and the WE
// sync, a direct-download reconcile) loaded the index, worked, and saved their stale copy back — over an override
// saved meanwhile (a slider released while another item is trashed: the release is gone, "follows the global").
C["race:indexLostUpdate"] = { states: ["idle"], async run(c) {
    const s = await getSettings();
    const vals = Array.from({ length: 60 }, (_, i) => 11 + i).filter((v) => v !== s.volume).slice(0, 40);
    const item = ((await http("GET", "/library")).json || []).find((x) => x.videoPath === K[3]);
    let lost = 0, first = null, cycles = 0;
    const writer = (async () => { for (const v of vals) {
      await post("/library/volume", { path: K[0], intValue: v });
      const got = ((await http("GET", "/library")).json || []).find((x) => x.videoPath === K[0])?.volumeOverride;
      if (got !== v) { lost++; first ??= { wrote: v, read: got ?? null }; } } })();
    const trasher = (async () => { for (let i = 0; i < 15 && item; i++) { await post("/library/trash", { items: [item] }); await post("/library/undo"); cycles++; } })();
    await Promise.all([writer, trasher]);
    await sleep(200);
    const fin = ((await http("GET", "/library")).json || []).find((x) => x.videoPath === K[0])?.volumeOverride;
    c.race = { lost, first, n: vals.length, cycles, last: vals.at(-1), fin: fin ?? null, item: !!item };
  }, check: (c) => [
    ...(!c.race.item ? ["k4 not in the library — nothing to trash"] : []),
    ...(c.race.lost ? [`${c.race.lost}/${c.race.n} k1 volume saves were gone right after (trash/undo of k4 ×${c.race.cycles} saved a stale index over them): first ${JSON.stringify(c.race.first)}`] : []),
    ...(c.race.fin !== c.race.last ? [`k1's override ends at ${c.race.fin}, the last save was ${c.race.last}`] : [])] };

// A volume save that lands AFTER its item was trashed (the modal's persist fires 250 ms after release; a volume key in
// "item" mode): it must not create an index entry for the gone item (a ghost a later download with that key
// inherits), and Undo brings the item back with what it had when it was trashed.
C["race:saveAfterTrash"] = { states: ["idle"],
  async pre() { await post("/library/volume", { path: K[3], intValue: 30 }); },
  async run(c) {
    const item = ((await http("GET", "/library")).json || []).find((x) => x.videoPath === K[3]);
    await post("/library/trash", { items: [item] });
    await post("/library/volume", { path: K[3], intValue: 55 }); // the late persist
    c.ghost = readIndex()[keyOf(K[3])] ?? null;
    await post("/library/undo"); await sleep(200);
    c.back = ((await http("GET", "/library")).json || []).find((x) => x.videoPath === K[3]) ?? null;
  }, check: (c) => [
    ...(c.ghost ? [`a save after the trash wrote an index entry for the trashed k4: ${JSON.stringify(c.ghost)}`] : []),
    ...(!c.back ? ["k4 not back after Undo"] : c.back.volumeOverride !== 30 ? [`k4 back with volume ${c.back.volumeOverride}, it was trashed at 30`] : [])] };

// POST /playlist/state with only some keys (a script, an agent): the rest of the saved playlist stays — like /settings
// (a body of just the paths reset its rotation + transitions to the C# defaults); a nested `settings` merges by key
C["plState:partial"] = { states: ["idle"], async run(c) {
    await post("/playlist/state", { videoPaths: [K[0], K[1], K[2]], settings: PS({ switchWhenVideoEnds: true, intervalSeconds: 321 }), name: null });
    await post("/playlist/state", { videoPaths: [K[1], K[0]] });
    c.a = (await http("GET", "/playlist/state")).json;
    await post("/playlist/state", { settings: { intervalSeconds: 77 } });
    c.b = (await http("GET", "/playlist/state")).json;
    await sleep(400); // the page follows another client's edit (WS playlist-changed → re-read); the shared playlistBar check sees it
  }, check(c) {
    const v = [], a = c.a?.settings, b = c.b?.settings;
    if (JSON.stringify(c.a?.videoPaths) !== JSON.stringify([K[1], K[0]])) v.push(`paths-only body: paths ${JSON.stringify(c.a?.videoPaths?.map(TITLE))}`);
    if (!(a?.intervalSeconds === 321 && a?.switchWhenVideoEnds === true && a?.transitionDurationMs === PS().transitionDurationMs)) v.push(`paths-only body reset the playlist settings: ${JSON.stringify({ iv: a?.intervalSeconds, adv: a?.switchWhenVideoEnds, ms: a?.transitionDurationMs })}`);
    if (!(b?.intervalSeconds === 77 && b?.switchWhenVideoEnds === true && JSON.stringify(c.b?.videoPaths) === JSON.stringify([K[1], K[0]]))) v.push(`a settings-only body lost the rest: ${JSON.stringify({ iv: b?.intervalSeconds, adv: b?.switchWhenVideoEnds, n: c.b?.videoPaths?.length })}`);
    return v;
  } };

// A switch that FAILS (a file mpv can't play): A stays on screen, but every client was told B when it was requested
// (wallpaper-changed) — the UI went on marking a wallpaper playing that never showed. The shared checks compare the
// UI's playing mark and the screen with /current.
C["apply:broken"] = { states: ["single", "paused"], expectFail: true, exp: { paused: false } /* an apply is a new session */, async run(c) {
    const dir = path.join(path.dirname(path.dirname(K[0])), "kbroken"), bad = path.join(dir, "kbroken.mp4");
    fs.mkdirSync(dir, { recursive: true }); fs.writeFileSync(bad, Buffer.alloc(256 * 1024, 0x5a)); // not a video
    const t0 = Date.now();
    await post("/apply", { path: bad });
    c.failed = await waitFor(() => events.some((e) => e._t >= t0 && e.event === "transition.failed"), 15000, 100);
    await sleep(400);
    try { fs.unlinkSync(bad); fs.rmdirSync(dir); } catch {}
  }, check: (c) => c.failed ? [] : ["the switch to the broken file never failed (the cell tests a FAILED switch)"] };

// A /settings change landing while an apply runs: /apply (and random, next, a playlist play) loaded the settings, ran the
// switch, then saved that whole copy back for its LastSession — reverting whatever /settings saved in between. Also 8
// switches in ~300 ms with every /settings's live sets landing on the opening B's: the last B's only (paused) frame went
// unrendered past mpv's 200 ms VO flip timeout and was dropped — "no first frame within 10 s" (sources/mpv.rs REFETCH_AFTER)
C["race:settingsDuringApply"] = { states: ["idle", "single"], switch: true, async run(c) {
    c.lost = [];
    for (let i = 0; i < 8; i++) {
      const want = i % 2 === 0;
      await Promise.all([post("/apply", { path: K[i % 3] }), (async () => { await sleep([10, 40, 80][i % 3]); await post("/settings", { replaceDirectWithWorkshop: want }); })()]);
      const got = (await getSettings()).replaceDirectWithWorkshop;
      if (got !== want) c.lost.push(`#${i} replaceDirectWithWorkshop ${got}, posted ${want}`);
    }
    c.target = K[7 % 3];
  }, check: (c) => c.lost.length ? [`${c.lost.length}/8 settings saves reverted by an apply: ${c.lost.join("; ")}`] : [] };

// --- the global Settings page's Rotation section + transition method, with an aligned switch armed: a playlist
// that follows the globals (pendingGlobal) takes the change in its armed switch; one with its own override
// (pending) keeps its own (a global change never clobbers an override)
const armedReq = (c) => { const [a] = (c.after.st.transitions || []).filter((t) => t.phase === "waiting_start");
  return a && [...events].reverse().find((e) => e.event === "transition.scheduled" && e.corr === a.corr); };
const gTrDrive = (k) => `m.tab("Settings"); await m.sleep(600); m.click(m.row("Transitions")?.querySelector(".sctl button"), "global transitions");
  await m.sleep(600); for (let i = 0; i < 30 && !document.querySelector(".tr-modal .tr-chip"); i++) await m.sleep(100);
  ${TR[k].drive} await m.sleep(300); m.click(document.querySelector(".tr-modal .tr-done"), "Done");`;
const G_SAVED = { Off: (s) => s.globalTransitionEnabled === false, Duration: (s) => s.globalTransitionDurationMs === 1200,
  Effect: (s) => JSON.stringify(s.globalTransitionEffectIds) === JSON.stringify(["crosswarp"]),
  Short: (s) => s.globalTransitionDurationMs === 20, Zero: (s) => s.globalTransitionDurationMs === 0 };
for (const k of Object.keys(TR)) C[`gTr${k}`] = { states: ["pending", "pendingGlobal"], rearms: true, async run(c) { await ui(gTrDrive(k)); await sleep(1200); },
  check(c) {
    const v = [...armedCheck(c)];
    if (!G_SAVED[k](c.after.s)) v.push(`the global transition setting didn't take the change`);
    const req = armedReq(c);
    if (c.state === "pendingGlobal" && !(req && TR[k].want(req))) v.push(`the armed switch still runs ${fmtSw(req)}, the globals now say ${TR[k].what}`);
    if (c.state === "pending" && !(req && req.effect_id === "fade" && req.duration_ms === 600)) v.push(`a global change reached the playlist's own transition: the armed switch runs ${fmtSw(req)} (its playlist: fade 600 ms)`);
    return v;
  } };
C["gMethodFrozen"] = { states: ["pending", "pendingGlobal"], rearms: true, async run(c) { await ui(`m.tab("Settings"); await m.sleep(600); await m.select("Transition style", "Frozen");`); await sleep(1200); },
  check(c) { const v = [...armedCheck(c)]; const req = armedReq(c);
    if (c.after.s.transitionMethod !== "frozen") v.push(`transitionMethod ${c.after.s.transitionMethod}`);
    if (!(req && req.method === "frozen")) v.push(`the armed switch still runs method ${req?.method}, the setting says frozen`); return v; } };
C["gAdvanceOff"] = { states: ["pending", "pendingGlobal"], rearms: true, async run(c) { await ui(`m.tab("Settings"); await m.sleep(600); m.setCheck(m.input("Switch when video ends"), false, "advance");`); await sleep(1200); },
  check(c) { const v = c.after.s.globalSwitchWhenVideoEnds === false ? [] : ["globalSwitchWhenVideoEnds not saved off"];
    // following the globals: nothing stays armed; with its own override: the playlist still advances at A's end
    return [...v, ...armedCheck(c, c.state === "pendingGlobal" ? null : undefined)]; } };

// --- the global interval (Settings → Rotation) → 8 s: a timed playlist that follows the globals switches within it;
// one with its own interval (playlist: 600 s) doesn't
C["gInterval8s"] = { states: ["playlist", "playlistGlobal"], rearms: true, async run(c) {
    await ui(`m.tab("Settings"); await m.sleep(600); const iv = m.row("Switch every").querySelectorAll(".hms input");
      m.setValue(iv[2], 8, "s"); await m.sleep(300); m.setValue(iv[1], 0, "m");`);
    c.tChange = Date.now();
    c.sw = await waitFor(async () => events.some((e) => e._t >= c.tChange && e.event === "transition.scheduled"), 11000, 100);
    await sleep(300); await waitSettled(8000);
  }, check(c) {
    const v = c.after.s.globalIntervalSeconds === 8 ? [] : [`globalIntervalSeconds ${c.after.s.globalIntervalSeconds}, expected 8`];
    if (c.state === "playlistGlobal" && !c.sw) v.push("following the globals, no switch within 11 s of an 8 s global interval");
    if (c.state === "playlist" && c.sw) v.push("a global interval change switched a playlist that has its own (600 s)");
    return v;
  } };

// --- multi-select (Ctrl+click cards): a card action on a selected card applies to the whole selection
const ctrlClick = (p) => `m.card(${JSON.stringify(TITLE(p))})?.querySelector(".thumb-wrap").dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, ctrlKey: true })); await m.sleep(150);`;
// what plays after trashing the set `ps`: what was on screen (or incoming) trashed → a playlist plays on from the
// next playlistBar item after it that survives, a single item stops; else nothing switches
function afterTrashMany(c, ps) {
  const del = new Set(ps), v = [];
  for (const p of ps) v.push(...notTargeted(c, p, { gone: true }));
  const was = c.before.cur?.path, now = c.after.cur?.path, playlistBar = c.before.ps?.videoPaths || [];
  if (del.has(now)) v.push(`trashed ${TITLE(now)} still on screen`);
  if (c.noOutput) return v;
  let want = was;
  if (del.has(was)) { const i = playlistBar.indexOf(was); want = c.playlist && i >= 0 ? [...playlistBar.slice(i + 1), ...playlistBar.slice(0, i)].find((p) => !del.has(p)) ?? null : null; }
  if ((now ?? null) !== (want ?? null)) v.push(`after trashing ${ps.map(TITLE)}: /current ${TITLE(now)}, expected ${TITLE(want)}`);
  return v;
}
const SEL_STATES = ["single", ...PL_STATES];
C["selTrash:shown+other"] = { states: SEL_STATES, switch: true, async run(c) {
    c.targets = [c.shown, c.other].filter(Boolean); if (c.before.cur?.path && c.targets.includes(c.before.cur.path)) c.exp.paused = false;
    await ui(`${c.targets.map(ctrlClick).join(" ")} m.click(m.card(${JSON.stringify(TITLE(c.targets[0]))})?.querySelector(".del"), "trash");`); await sleep(900);
  }, check: (c) => [...afterTrashMany(c, c.targets), ...armedCheck(c)] };
C["selTrashUndo:shown+other"] = { states: SEL_STATES, switch: true, async run(c) {
    c.targets = [c.shown, c.other].filter(Boolean); if (c.before.cur?.path && c.targets.includes(c.before.cur.path)) c.exp.paused = false;
    c.idx = c.targets.map((p) => (c.before.ps?.videoPaths || []).indexOf(p));
    await ui(`${c.targets.map(ctrlClick).join(" ")} m.click(m.card(${JSON.stringify(TITLE(c.targets[0]))})?.querySelector(".del"), "trash"); await m.sleep(900);
      m.click(m.byText(".topbar button", "Undo"), "Undo");`); await sleep(900);
  }, check(c) {
    const v = [];
    c.targets.forEach((p, k) => {
      if (!(c.after.lib || []).some((i) => i.videoPath === p)) v.push(`${TITLE(p)} not back in the library`);
      const at = (c.after.ps?.videoPaths || []).indexOf(p); if (c.idx[k] >= 0 && at !== c.idx[k]) v.push(`${TITLE(p)} back at playlist index ${at}, was ${c.idx[k]}`);
    });
    return [...v, ...armedCheck(c)];
  } };
// toggle on a selected card: adds the whole selection when that card isn't in the playlist, removes it when it is
C["selToggle:add"] = { states: PL_STATES, rearms: true, async run(c) {
    const playlistBar = c.before.ps?.videoPaths || []; c.add = K.find((p) => !playlistBar.includes(p)); c.also = c.shown;
    await ui(`${[c.add, c.also].map(ctrlClick).join(" ")} m.click(m.card(${JSON.stringify(TITLE(c.add))})?.querySelector(".pl-toggle"), "toggle");`); await sleep(900);
  }, check(c) {
    const want = [...(c.before.ps?.videoPaths || []), c.add].map(TITLE), got = (c.after.ps?.videoPaths || []).map(TITLE);
    return [...(JSON.stringify(got) === JSON.stringify(want) ? [] : [`playlist ${JSON.stringify(got)}, expected ${JSON.stringify(want)}`]), ...noSwitchNow(c), ...keptShown(c), ...armedCheck(c)];
  } };
C["selToggle:remove"] = { states: PL_STATES, rearms: true, async run(c) {
    const playlistBar = c.before.ps?.videoPaths || []; c.out = K.find((p) => !playlistBar.includes(p)); c.target = c.other;
    await ui(`${[c.out, c.target].map(ctrlClick).join(" ")} m.click(m.card(${JSON.stringify(TITLE(c.target))})?.querySelector(".pl-toggle"), "toggle");`); await sleep(900);
  }, check(c) {
    const want = (c.before.ps?.videoPaths || []).filter((p) => p !== c.target).map(TITLE), got = (c.after.ps?.videoPaths || []).map(TITLE);
    return [...(JSON.stringify(got) === JSON.stringify(want) ? [] : [`playlist ${JSON.stringify(got)}, expected ${JSON.stringify(want)}`]), ...afterRemove(c)];
  } };
// the settings modal opened from a selected card edits every selected item: both live sides (A and B / the pending B)
C["selVol:shown+other"] = { states: ["effect", "pending"], async run(c) {
    c.targets = [c.shown, c.other];
    await ui(`${c.targets.map(ctrlClick).join(" ")} await m.openSide(${JSON.stringify(TITLE(c.shown))}); await m.sleep(600); m.setValue(m.modalRange(0), 33, "volume");`);
    await sleep(170); c.during = await snapshot(); await sleep(600); await ui(`m.closeModal();`); await sleep(500);
  }, check(c) {
    const v = [];
    for (const p of c.targets) {
      const ov = (c.after.lib || []).find((i) => i.videoPath === p)?.volumeOverride; if (ov !== 33) v.push(`${TITLE(p)} volumeOverride ${ov}, expected 33`);
      for (const [id, n] of srcFor(c.during, p)) if (!near(n.gain?.user ?? 0, VolumeDb(33))) v.push(`the drag didn't reach ${id}(${TITLE(p)}): ${n.gain?.user}`);
    }
    return v;
  } };
// keys pressed while a slider is HELD (no focus ring, no app shortcut — hooks/rangeDrag.ts): a real mouse
// press on the card settings modal's volume slider (two library cards selected), then F, Delete, Escape and an arrow key
// while it's held. Nothing may react — no focus ring / outline on the held slider (Chromium flips a mouse-focused
// control to keyboard focus on any key: the system ring), the selection isn't trashed, the modal stays open, the
// value doesn't step — and after the release the slider shows no keyboard-focus ring either
C["keys:sliderHeld"] = { states: ["idle", "single"], noSwitch: true, async run(c) {
    c.targets = [K[2], K[3]];
    await ui(`${c.targets.map(ctrlClick).join(" ")} await m.openSide(${JSON.stringify(TITLE(K[2]))}); await m.sleep(1400);`); // landed (the open flies 900 ms): a real press hit-tests
    const r = await ui(`const s = m.modalRange(0); if (!s) throw new Error("no volume slider"); const b = s.getBoundingClientRect(); return { x: Math.round(b.x + b.width * 0.3), y: Math.round(b.y + b.height / 2), w: Math.round(b.width) };`);
    const send = (e) => win.webContents.sendInputEvent(e);
    send({ type: "mouseMove", x: r.x, y: r.y }); await sleep(60);
    send({ type: "mouseDown", x: r.x, y: r.y, button: "left", clickCount: 1 }); await sleep(80);
    send({ type: "mouseMove", x: r.x + 20, y: r.y, button: "left", modifiers: ["leftButtonDown"] }); await sleep(120);
    const look = `const s = m.modalRange(0); const cs = s ? getComputedStyle(s) : null;
      return { open: !!document.querySelector(".side-panel:not(.closing)"), value: s?.value, focusVisible: !!s?.matches(":focus-visible"),
        outline: cs ? cs.outlineStyle + " " + cs.outlineWidth : null, filter: cs?.filter ?? null };`;
    c.held0 = await ui(look);
    for (const k of ["f", "F", "Delete", "Escape", "Right"]) {
      send({ type: "keyDown", keyCode: k }); if (k.length === 1) send({ type: "char", keyCode: k }); await sleep(40); send({ type: "keyUp", keyCode: k }); await sleep(120);
    }
    c.held = await ui(look);
    send({ type: "mouseUp", x: r.x + 20, y: r.y, button: "left", clickCount: 1 }); await sleep(300);
    c.released = await ui(look);
    await ui(`if (m.side()) m.closeModal();`); await sleep(900);
  }, check(c) {
    const v = [];
    if (!c.held.open || !c.released.open) v.push("the modal closed while the slider was held (Escape went through)");
    if (c.held.outline && !/^none /.test(c.held.outline) && !/ 0px$/.test(c.held.outline)) v.push(`the held slider shows an outline after a key: ${c.held.outline}`);
    if (c.held.filter && c.held.filter !== "none") v.push(`the held slider glows after a key: ${c.held.filter}`);
    if (c.held.value !== c.held0.value) v.push(`a key stepped the held slider: ${c.held0.value} → ${c.held.value}`);
    if (c.released.focusVisible) v.push(`after the release the slider still has keyboard focus (${c.released.outline}, ${c.released.filter})`);
    for (const p of c.targets) if (!(c.after.lib || []).some((i) => i.videoPath === p)) v.push(`${TITLE(p)} was trashed by Delete while the slider was held`);
    return v;
  } };
// the card's own toggle (one item): take what plays out of the playlist / put another one in
C["cardToggle:shown"] = { states: PL_STATES, rearms: true, async run(c) { c.target = c.shown;
    await ui(`m.click(m.card(${JSON.stringify(TITLE(c.target))})?.querySelector(".pl-toggle"), "toggle");`); await sleep(900); }, check: afterRemove };
C["cardToggle:add"] = { states: PL_STATES, rearms: true, async run(c) { const playlistBar = c.before.ps?.videoPaths || []; c.add = K.find((p) => !playlistBar.includes(p));
    await ui(`m.click(m.card(${JSON.stringify(TITLE(c.add))})?.querySelector(".pl-toggle"), "toggle");`); await sleep(900); },
  check(c) { const got = (c.after.ps?.videoPaths || []).map(TITLE), want = [...(c.before.ps?.videoPaths || []), c.add].map(TITLE);
    return [...(JSON.stringify(got) === JSON.stringify(want) ? [] : [`playlist ${JSON.stringify(got)}, expected ${JSON.stringify(want)}`]), ...noSwitchNow(c), ...keptShown(c), ...armedCheck(c)]; } };
// a saved playlist overwritten (Save → click its name → Save): loading it gives the current playlist bar
C["plSaveOverwrite"] = { states: ["playlist"], noSwitch: true,
  async pre() { await post("/playlist/save", { name: "mx-over", playlist: { videoPaths: [K[1]], settings: PS(), name: "mx-over" } }); },
  async run(c) {
    await ui(`m.click(document.querySelector('button[title="Save playlist"]'), "save"); await m.sleep(500);
      m.click(m.byText(".pl-modal .pl-name", "mx-over"), "mx-over"); await m.sleep(150); m.click(m.byText(".pl-modal button", "Save"), "Save");`);
    await sleep(900); c.saved = (await post("/playlist/load", { name: "mx-over" })).json;
  }, check(c) { const a = (c.saved?.videoPaths || []).map(TITLE), b = (c.before.ps?.videoPaths || []).map(TITLE);
    return JSON.stringify(a) === JSON.stringify(b) ? [] : [`mx-over holds ${JSON.stringify(a)} after overwriting, the playlist bar was ${JSON.stringify(b)}`]; } };

// --- the same switch control twice quickly: the second one wins, no storm
C["seq:cardApply×2"] = { states: ["single", "playlist", "effect"], switch: true, async run(c) {
    const [a, b] = [K[2], K[3]].map((p) => (p === c.before.cur?.path ? K[1] : p)); c.target = b;
    await ui(`m.click(m.card(${JSON.stringify(TITLE(a))})?.querySelector(".thumb-wrap"), "card"); await m.sleep(120); m.click(m.card(${JSON.stringify(TITLE(b))})?.querySelector(".thumb-wrap"), "card");`);
  }, check: (c) => expectShown(c, c.target, { effect: true }) };
C["seq:playlistBarClick×2"] = { states: PL_STATES, switch: true, async run(c) {
    const playlistBar = c.before.ps?.videoPaths || []; const others = playlistBar.filter((p) => p !== c.before.cur?.path);
    if (others.length < 2) return c.skip = "needs two other playlistBar items"; c.target = others[1];
    await ui(`m.click(m.playlistBar(${JSON.stringify(TITLE(others[0]))}), "playlistBar"); await m.sleep(120); m.click(m.playlistBar(${JSON.stringify(TITLE(others[1]))}), "playlistBar");`);
  }, check: (c) => [...expectShown(c, c.target, { effect: true }), ...psKept(c)] };
// two trashes, two undos: both back where they were (the undo stack runs newest first)
C["seq:trash×2+undo×2"] = { states: ["playlist", "pending"], switch: true, async run(c) {
    c.targets = [c.other, c.shown]; c.exp.paused = false;
    c.idx = c.targets.map((p) => (c.before.ps?.videoPaths || []).indexOf(p));
    for (const p of c.targets) { await ui(`m.click(m.card(${JSON.stringify(TITLE(p))})?.querySelector(".del"), "trash");`); await sleep(900); }
    for (let i = 0; i < 2; i++) { await ui(`m.click(m.byText(".topbar button", "Undo"), "Undo");`); await sleep(900); }
  }, check(c) {
    const v = [];
    c.targets.forEach((p, k) => {
      if (!(c.after.lib || []).some((i) => i.videoPath === p)) v.push(`${TITLE(p)} not back in the library`);
      const at = (c.after.ps?.videoPaths || []).indexOf(p); if (c.idx[k] >= 0 && at !== c.idx[k]) v.push(`${TITLE(p)} back at playlist index ${at}, was ${c.idx[k]}`);
    });
    return [...v, ...armedCheck(c)];
  } };
// paused, then the playlist's interval → 8 s: the rotation holds while paused (the picture is frozen; a switch now
// would unfreeze it or cut on a paused clock) — and switches once resumed
C["seq:pause+plInterval"] = { states: ["playlist"], rearms: true, async run(c) {
    await cliStep(c, "toggle-pause"); await sleep(300);
    await ui(`${plOpen} m.setValue(${hms(2)}, 8, "s"); await m.sleep(300); m.setValue(${hms(1)}, 0, "m"); ${plClose}`);
    const t = Date.now(); await sleep(11000);
    c.whilePaused = events.filter((e) => e._t >= t - 1500 && e.event === "transition.scheduled").map((e) => TITLE(e.path));
    c.pausedAfter = !!(await ctl.call("state")).graph.player?.paused;
    await cliStep(c, "toggle-pause"); const t2 = Date.now();
    c.sw = await waitFor(async () => events.some((e) => e._t >= t2 && e.event === "transition.scheduled"), 11000, 100);
    await sleep(300); await waitSettled(8000);
  }, check(c) {
    const v = [];
    if (c.whilePaused.length) v.push(`the rotation switched while paused (to ${c.whilePaused})`);
    if (!c.pausedAfter) v.push("not paused any more 11 s after pausing");
    if (!c.sw) v.push("no switch within 11 s of resuming (the 8 s interval had passed)");
    return v;
  } };

// --- keyboard selection: Ctrl+click + Shift+click a range, then the Delete key; Ctrl+A, Delete, then Undo
const key = (k, mods = {}) => `window.dispatchEvent(new KeyboardEvent("keydown", { key: ${JSON.stringify(k)}, bubbles: true, cancelable: true, ...${JSON.stringify(mods)} })); await m.sleep(150);`;
C["selRange+Delete"] = { states: SEL_STATES, switch: true, async run(c) {
    const order = await ui(`return [...document.querySelectorAll(".card.lib")].map((e) => e.querySelector(".lib-title")?.dataset.title);`);
    const i = order.indexOf(TITLE(c.shown)); const j = i + 1 < order.length ? i + 1 : i - 1;
    c.targets = [c.shown, [...K, ...SC].find((p) => TITLE(p) === order[j])]; c.exp.paused = false; // the neighbour may be a scene card
    const shift = `m.card(${JSON.stringify(order[j])})?.querySelector(".thumb-wrap").dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, shiftKey: true })); await m.sleep(150);`;
    await ui(`${ctrlClick(c.shown)} ${shift} ${key("Delete")}`); await sleep(900);
  }, check: (c) => [...afterTrashMany(c, c.targets), ...armedCheck(c)] };
C["selAll+Delete+undo"] = { states: ["playlist", "pending"], switch: true, async run(c) {
    c.exp.paused = false; c.playlistBar = c.before.ps?.videoPaths || [];
    await ui(`${key("a", { ctrlKey: true })} ${key("Delete")}`); await sleep(1200);
    c.midState = { lib: ((await http("GET", "/library")).json || []).length, cur: (await http("GET", "/current")).json?.path ?? null };
    await ui(`m.click(m.byText(".topbar button", "Undo"), "Undo");`); await sleep(1200);
  }, check(c) {
    const v = [];
    if (c.midState.lib !== 0 || c.midState.cur) v.push(`after Ctrl+A, Delete: ${c.midState.lib} library items, /current ${TITLE(c.midState.cur)}`);
    if ((c.after.lib || []).length !== (c.before.lib || []).length) v.push(`${(c.after.lib || []).length} library items after the undo, expected ${(c.before.lib || []).length} (all of them back)`); // k1–k4 + the scene items
    const got = (c.after.ps?.videoPaths || []).map(TITLE), want = c.playlistBar.map(TITLE);
    if (JSON.stringify(got) !== JSON.stringify(want)) v.push(`playlist ${JSON.stringify(got)} after the undo, was ${JSON.stringify(want)}`);
    if (c.after.cur?.path) v.push(`${TITLE(c.after.cur.path)} plays after deleting everything + undo (the delete stopped playback)`);
    return v;
  } };

// --- the card settings modal closed with Escape the instant a drag ends (its persist is still pending): the last
// value is saved and stays live — closing must flush, never drop or revert it
for (const t of ["shown", "other"]) C[`itemVolDragEsc:${t}`] = { states: ["single", "effect", "pending"], async run(c) {
    c.target = pick(c, t); if (!c.target) return c.skip = "no target";
    await ui(`await m.openSide(${JSON.stringify(TITLE(c.target))}); await m.sleep(600);
      await m.drag(m.modalRange(0), 80, 30, 10, 30, "volume"); ${key("Escape")}`);
    await sleep(1200);
    c.open = await ui(`return !!document.querySelector(".side-panel:not(.closing)");`);
  }, check(c) {
    const v = [];
    const ov = (c.after.lib || []).find((i) => i.videoPath === c.target)?.volumeOverride;
    if (ov !== 30) v.push(`${TITLE(c.target)} volumeOverride ${ov} after a drag to 30 closed with Escape`);
    if (c.open) v.push("the settings modal is still open 1.2 s after Escape");
    return v;
  } };

// ================================================================ round 3: the rest of the global Settings page, the
// order a shuffle plays, three or more controls in a row

// sample every source's state while a control runs (`every` ms apart; 0 = back to back)
function sampler(c, every = 40) {
  c.samples = []; let on = true;
  const run = (async () => { while (on) { try { c.samples.push({ t: Date.now(), st: await ctl.call("state") }); } catch { /* retry */ } if (every) await sleep(every); } })();
  return async () => { on = false; await run; };
}
// a switch to `want` was requested (not a cut, transitions are on) and it's on screen; at most `maxNow` user
// switches (align:now) in the cell — aligned re-arms of an advance-on-end session don't count
function expectShownN(c, want, maxNow) {
  const v = [];
  if (!c.noOutput && c.after.cur?.path !== want) v.push(`expected ${TITLE(want)} on screen, /current says ${TITLE(c.after.cur?.path)}`);
  const now = c.evs.filter((e) => e.event === "transition.scheduled" && e.align !== "end");
  const mine = now.filter((e) => e.path === want);
  if (!mine.length) v.push(`no switch to ${TITLE(want)} was requested`);
  else if (!c.noOutput && !c.cutsOk && mine[mine.length - 1].effect_id == null) v.push(`switch to ${TITLE(want)} was a cut (transitions are on)`);
  if (now.length > maxNow) v.push(`${now.length} switches requested (${now.map((e) => TITLE(e.path))}), expected ≤ ${maxNow}`);
  return v;
}
const settingsTab = (drive) => `m.tab("Settings"); await m.sleep(600); ${drive}`;
const gIntervalTo = (secs, row = "Switch every") => `const iv = m.row(${JSON.stringify(row)}).querySelectorAll(".hms input"); m.setValue(iv[2], ${secs}, "s"); await m.sleep(300); m.setValue(iv[1], 0, "m");`;

// --- Settings → Rotation (global): advance-on-end and its minimum / maximum. A timed playlist that follows the globals
// (playlistGlobal: 600 s) takes them live; one with its own rotation (playlist: 600 s, no advance) never does
// "Switch when video ends" on: the "Switch every" row becomes "Minimum play time" (same value) with "Maximum play time"
// below it and no wait toggle; a 4 s minimum → the switch is armed for A's end (align:end), never made now
const rowLabels = `[...document.querySelectorAll(".settings .srow .slabel-row")].map((r) => r.firstChild?.textContent?.trim())`;
C["gAdvanceRelabel"] = { states: ["playlist", "playlistGlobal"], rearms: true, async run(c) {
    await ui(settingsTab(`m.setCheck(m.input("Switch when video ends"), true, "advance"); await m.sleep(400);`));
    c.ui = await js(`(() => { const rows = ${rowLabels}; const v = (l) => [...(document.querySelector(".settings") && [...document.querySelectorAll(".settings .srow")].find((r) => r.querySelector(".slabel-row")?.firstChild?.textContent?.trim() === l)?.querySelectorAll(".hms input") || [])].map((x) => x.value);
      return { rows: rows.filter((r) => /^(switch every|switch when|minimum play|maximum play|wait for video|interval)/i.test(r || "")), min: v("Minimum play time"), max: v("Maximum play time") }; })()`);
    await ui(`${gIntervalTo(4, "Minimum play time")}`);
    c.armed = await waitFor(async () => armedTo(await ctl.call("state")).length > 0, 9000, 100);
    c.armedSt = await ctl.call("state");
  }, check(c) {
    const v = [];
    if (c.after.s.globalSwitchWhenVideoEnds !== true || c.after.s.globalIntervalSeconds !== 4) v.push(`globalSwitchWhenVideoEnds ${c.after.s.globalSwitchWhenVideoEnds} / globalIntervalSeconds ${c.after.s.globalIntervalSeconds}, expected true / 4`);
    if ("globalWaitForVideoEnd" in c.after.s) v.push("GET /settings still has globalWaitForVideoEnd");
    const want = ["Switch when video ends", "Minimum play time", "Maximum play time"];
    if (JSON.stringify(c.ui?.rows) !== JSON.stringify(want)) v.push(`rotation rows ${JSON.stringify(c.ui?.rows)}, expected ${JSON.stringify(want)}`);
    if (JSON.stringify(c.ui?.min) !== '["0","10","0"]') v.push(`the minimum shows ${JSON.stringify(c.ui?.min)} — expected the "Switch every" field's 600 s (0 h 10 m 0 s)`);
    const now = c.evs.filter((e) => e.event === "transition.scheduled" && e.align !== "end");
    if (now.length) v.push(`advance-on-end + a 4 s minimum switched at once (to ${now.map((e) => TITLE(e.path))})`);
    if (c.state === "playlistGlobal") {
      const a = armedTo(c.armedSt), want2 = succ(c.before.ps?.videoPaths, c.before.cur?.path);
      if (!c.armed) v.push("following the globals: a 4 s minimum on a 30 s clip, but no switch armed for its end");
      else if (a.length !== 1 || a[0] !== want2) v.push(`armed ${JSON.stringify(a.map(TITLE))}, expected one to ${TITLE(want2)}`);
    } else if (c.armed) v.push(`a global advance-on-end + minimum change armed ${JSON.stringify(armedTo(c.armedSt).map(TITLE))} on a playlist with its own rotation (600 s, no advance)`);
    return [...v, ...keptShown(c)];
  } };
// advance-on-end on: following the globals → the old 600 s interval is now the minimum (k1, 30 s, loops: nothing
// requested yet), then the minimum → 0 → one aligned switch armed to the playlist bar's next; its own rotation → nothing
C["gAdvanceOn"] = { states: ["playlist", "playlistGlobal"], rearms: true, async run(c) {
    await ui(settingsTab(`m.setCheck(m.input("Switch when video ends"), true, "advance");`)); await sleep(1500);
    c.heldArmed = armedTo(await ctl.call("state"));
    await ui(`m.setValue(m.row("Minimum play time").querySelectorAll(".hms input")[1], 0, "m");`); await sleep(1200);
  }, check(c) {
    const v = c.after.s.globalSwitchWhenVideoEnds === true && c.after.s.globalIntervalSeconds === 0 ? [] : [`globalSwitchWhenVideoEnds ${c.after.s.globalSwitchWhenVideoEnds} / minimum ${c.after.s.globalIntervalSeconds}, expected true / 0`];
    const a = armedTo(c.after.st), want = succ(c.after.ps?.videoPaths, c.after.cur?.path);
    if (c.heldArmed.length) v.push(`a 600 s minimum on a 30 s clip: a switch was requested already (${JSON.stringify(c.heldArmed.map(TITLE))}) — it must hold until the loop that reaches it`);
    if (c.state === "playlistGlobal" && (a.length !== 1 || a[0] !== want)) v.push(`following the globals: armed ${JSON.stringify(a.map(TITLE))} after advance-on-end on + minimum 0, expected one to ${TITLE(want)}`);
    if (c.state === "playlist" && a.length) v.push(`a global advance-on-end change armed ${JSON.stringify(a.map(TITLE))} on a playlist with its own rotation`);
    return [...v, ...noSwitchNow(c), ...keptShown(c)];
  } };
// the playlist modal's "Override global rotation settings" off while armed (pending: its own advance-on-end) → it
// follows the globals (advance-on-end off): nothing stays armed
C["plOverrideOff"] = { states: ["pending"], rearms: true, async run() {
    await ui(`${plOpen} m.setCheck(m.plCheck("Override global rotation settings"), false, "override"); ${plClose}`); await sleep(1200);
  }, check(c) {
    const v = c.after.ps?.settings?.overrideGlobalSettings === false ? [] : [`overrideGlobalSettings ${c.after.ps?.settings?.overrideGlobalSettings}, expected false`];
    return [...v, ...noSwitchNow(c), ...keptShown(c), ...armedCheck(c, null)];
  } };
// following the globals (advance-on-end on, armed) → override on (its own rotation: a 0 s timer, advance off):
// disarmed → its own "Switch when video ends" on: armed again to the playlist bar's next, with ITS transition (fade, PS()'s duration)
C["seq:plOverrideOn+advanceOn"] = { states: ["pendingGlobal"], rearms: true, async run(c) {
    await ui(`${plOpen} m.setCheck(m.plCheck("Override global rotation settings"), true, "override"); await m.sleep(1200);`);
    c.midArmed = armedTo(await ctl.call("state"));
    await ui(`m.setCheck(m.plCheck("Switch when video ends"), true, "advance"); ${plClose}`); await sleep(1200);
  }, check(c) {
    const v = [];
    if (c.midArmed.length) v.push(`override on (its own rotation: no advance-on-end): still armed ${JSON.stringify(c.midArmed.map(TITLE))}`);
    const s = c.after.ps?.settings;
    if (s?.overrideGlobalSettings !== true || s?.switchWhenVideoEnds !== true) v.push(`playlist override ${s?.overrideGlobalSettings} advance ${s?.switchWhenVideoEnds}, expected true / true`);
    const req = armedReq(c);
    const own = PS().transitionDurationMs;
    if (req && !(req.effect_id === "fade" && req.duration_ms === own)) v.push(`the armed switch runs ${fmtSw(req)}, the playlist's own transition is fade ${own} ms`);
    return [...v, ...noSwitchNow(c), ...keptShown(c), ...armedCheck(c)];
  } };
// advance-on-end off → on → next, following the globals: disarmed, re-armed to the playlist bar's next, next plays it and arms the one after
C["seq3:gAdvanceOff+On+next"] = { states: ["pendingGlobal"], rearms: true, switch: true, async run(c) {
    await ui(settingsTab(`m.setCheck(m.input("Switch when video ends"), false, "advance");`)); await sleep(1200);
    c.offArmed = armedTo(await ctl.call("state"));
    await ui(`m.setCheck(m.input("Switch when video ends"), true, "advance");`); await sleep(1200);
    c.onArmed = armedTo(await ctl.call("state"));
    c.want = succ(c.before.ps?.videoPaths, c.before.cur?.path);
    await cliStep(c, "next");
  }, check(c) {
    const v = [];
    if (c.offArmed.length) v.push(`advance-on-end off (the playlist follows the globals): still armed ${JSON.stringify(c.offArmed.map(TITLE))}`);
    if (c.onArmed.length !== 1 || c.onArmed[0] !== c.want) v.push(`advance-on-end back on: armed ${JSON.stringify(c.onArmed.map(TITLE))}, expected one to ${TITLE(c.want)}`);
    return [...v, ...expectShownN(c, c.want, 1), ...armedCheck(c)];
  } };

// --- Settings → Normalize audio (EBU R128): every live source of a measured item runs ITS OWN loudnorm `af` at the
// target (the oracle checks it in every cell; off → none). The clips are measured before the UI loads.
const NORM_STATES = ["single", "playlist", "effect", "pending", "paused", "pausedEffect", "muted", "noOutput"];
const normOn = async (target) => { const s = await getSettings(); s.normalizeAudio = true; if (target !== undefined) s.normalizeTargetLufs = target; await post("/settings", s); };
const normMeasured = (c) => (c.measured ? [] : ["the clips were never measured (normalization's background backfill, 30 s)"]);
C["set:normalizeOn"] = { states: NORM_STATES, async pre(c) { c.measured = await measureAll(); },
  async run() { await ui(settingsTab(`m.setCheck(m.input("Audio normalization"), true, "Audio normalization");`)); await sleep(900); },
  check: (c) => [...normMeasured(c), ...(c.after.s.normalizeAudio === true ? [] : ["normalizeAudio not saved on"])] };
C["set:normalizeOff"] = { states: NORM_STATES, async pre(c) { c.measured = await measureAll(); await normOn(); },
  async run() { await ui(settingsTab(`m.setCheck(m.input("Audio normalization"), false, "Audio normalization");`)); await sleep(900); },
  check: (c) => [...normMeasured(c), ...(c.after.s.normalizeAudio === false ? [] : ["normalizeAudio not saved off"])] };
// the target's preset (−14 → −19): every live measured source re-targets
C["set:normalizeTarget"] = { states: ["single", "effect", "pending", "paused"], async pre(c) { c.measured = await measureAll(); await normOn(-14); },
  async run() { await ui(settingsTab(`m.click(m.row("Loudness target")?.querySelector(".combo-caret"), "presets"); await m.sleep(300); m.click(m.byText(".sel-pop .sel-opt", "Quiet (−19)"), "Quiet");`)); await sleep(900); },
  check: (c) => [...normMeasured(c), ...(c.after.s.normalizeTargetLufs === -19 ? [] : [`normalizeTargetLufs ${c.after.s.normalizeTargetLufs}, expected -19`])] };
// switched on with nothing measured yet: the background backfill measures every clip — and what plays takes its
// loudnorm once it's measured (not only at its next switch)
C["set:normalizeFresh"] = { states: ["single", "playlist", "effect"], async pre() { unmeasureAll(); },
  async run(c) {
    await ui(settingsTab(`m.setCheck(m.input("Audio normalization"), true, "Audio normalization");`));
    c.measured = await waitFor(() => K.every((p) => measured(readIndex(), p)), 30000, 200);
    await sleep(1500);
  }, check: (c) => normMeasured(c) };
// on, then next: B comes up normalized (its own measurement)
C["seq:set:normalizeOn+next"] = { states: ["single", "playlist", "effect", "pending"], switch: true, async pre(c) { c.measured = await measureAll(); },
  async run(c) { await ui(settingsTab(`m.setCheck(m.input("Audio normalization"), true, "Audio normalization");`)); await sleep(900); await cliStep(c, "next"); },
  check: (c) => [...normMeasured(c), ...stayed(c, "next")] };
// normalization on; Mute audio on → next (B starts with no audio: no filter) → Mute audio off: B's audio comes back
// normalized — not only at its next switch
C["seq3:normalize+noAudio+next+noAudioOff"] = { states: ["single", "playlist", "effect"], switch: true, async pre(c) { c.measured = await measureAll(); await normOn(); },
  async run(c) {
    await ui(settingsTab(`m.setMute(true);`)); await sleep(900);
    await cliStep(c, "next"); await sleep(400); await waitSettled(8000);
    await ui(`m.setMute(false);`); await sleep(900);
  }, check: (c) => [...normMeasured(c), ...stayed(c, "next"), ...(c.after.s.noAudio === false && c.after.s.normalizeAudio === true ? [] : [`noAudio ${c.after.s.noAudio} normalizeAudio ${c.after.s.normalizeAudio}`])] };

// --- Settings → Appearance (theme / thumbnail aspect / card size / gif autoplay): UI-only — it must not touch
// playback. Every source sampled back to back while the change saves (/settings posts the whole object): no
// switch, no re-created source, no source property moved — not even for a moment — and an armed switch stays the
// same one. (The other live item has its own volume/speed, so a re-applied global would show on it.)
const SRC_PROPS = (n) => ({ path: n.path, "gain.user": +(n.gain?.user ?? 0).toFixed(2), "gain.mute": Math.round(n.gain?.mute ?? 0), speed: n.speed,
  no_audio: n.no_audio, af: n.af ?? "", hwdec: n.hwdec, fps_cap: n.fps_cap, cache: n.cache, demuxer_max_mib: n.demuxer_max_mib, demuxer_back_mib: n.demuxer_back_mib });
const armedCorrs = (st) => (st.transitions || []).filter((t) => t.phase === "waiting_start").map((t) => t.corr).join(",");
function untouched(c) {
  const v = [], seen = new Set(), b0 = c.base ?? c.before.st; // the baseline: right before the control (a state's own mute ramp has landed)
  const base = Object.fromEntries(sourcesOf(b0).map(([id, n]) => [id, SRC_PROPS(n)]));
  const fit = (st) => JSON.stringify(Object.entries(st.graph).filter(([id]) => id.startsWith("lay:") && id.endsWith(":main")).map(([id, n]) => [id, n.fit]));
  const once = (k, msg) => { if (!seen.has(k)) { seen.add(k); v.push(msg); } };
  for (const { t, st } of c.samples) {
    for (const [id, n] of sourcesOf(st)) {
      const b = base[id];
      if (!b) { once(id, `a new source ${id}(${TITLE(n.path)}) appeared at +${t - c.t0} ms (a switch / relaunch)`); continue; }
      const now = SRC_PROPS(n);
      for (const k of Object.keys(b)) if (JSON.stringify(b[k]) !== JSON.stringify(now[k])) once(id + k, `${id}(${TITLE(n.path)}) ${k} ${JSON.stringify(b[k])} → ${JSON.stringify(now[k])} at +${t - c.t0} ms`);
    }
    if (fit(st) !== fit(b0)) once("fit", `layer fit ${fit(b0)} → ${fit(st)} at +${t - c.t0} ms`);
    if (!!st.graph.player?.paused !== !!b0.graph.player?.paused) once("paused", `player.paused → ${!!st.graph.player?.paused} at +${t - c.t0} ms`);
  }
  if (armedCorrs(b0) !== armedCorrs(c.after.st)) v.push(`the armed switch ${armedCorrs(b0) || "–"} → ${armedCorrs(c.after.st) || "–"} (re-armed)`);
  if (!c.samples.length) v.push("no state samples");
  return v;
}
const APPEAR = {
  "appear:theme": { states: ["idle", "single", "effect", "pending", "paused", "pausedEffect", "muted"], drive: (c) => `await m.select("Theme", ${JSON.stringify(c.theme)});`, saved: (c) => c.after.s.theme === c.theme },
  "appear:aspect": { drive: () => `await m.select("Thumbnail shape", "Widescreen (16:9)");`, saved: (c) => c.after.s.thumbnailAspect === "16:9" },
  "appear:cardSize": { drive: () => `await m.select("Card size", "Large");`, saved: (c) => c.after.s.cardSize === "Large" },
  "appear:gifs": { drive: () => `await m.select("Card previews", "Always animate");`, saved: (c) => c.after.s.previewNotHovered?.[0] === "gif" },
  "appear:wallpaperBg": { drive: () => `m.setCheck(m.input("Wallpaper behind every tab"), true, "bg");`, saved: (c) => c.after.s.liveWallpaperBehindAllTabs === true },
};
for (const [k, a] of Object.entries(APPEAR)) C[k] = { states: a.states ?? ["effect", "pending"], noSwitch: true,
  async pre(c) { if (c.other) { await post("/library/volume", { path: c.other, intValue: 30 }); await post("/library/speed", { path: c.other, doubleValue: 0.8 }); } },
  async run(c) {
    if (k === "appear:theme") { const th = (await http("GET", "/themes")).json || []; c.theme = th.map((t) => t.name).find((n) => n !== (c.before.s.theme || "Catppuccin Mocha")); }
    await ui(`m.tab("Settings"); await m.sleep(500);`);
    c.base = await ctl.call("state");
    const stop = sampler(c, 0); c.t0 = Date.now();
    await ui(a.drive(c)); await sleep(a.ms ?? 1200); await stop();
  }, check: (c) => [...(a.saved(c) ? [] : [`the ${k} change wasn't saved`]), ...untouched(c)] };

// --- Settings → Appearance → "Glow effects" / "Smooth window animations" / "Card previews": UI-only settings. Each cell
// turns its toggle through the real Settings row and reads what the page does, on and off (a precondition: the effect IS
// there with the toggle on, or the off reading proves nothing), and again after a reload of the page.
const GLOW_JS = String.raw`window.__glow = {
  // does a computed box-shadow / filter value hold a coloured, blurred glow? (black shadows are depth, not glow)
  glowy(v) {
    if (!v || v === "none") return false;
    const shadows = [];
    if (v.includes("drop-shadow(")) for (const m of v.matchAll(/drop-shadow\(((?:[^()]|\([^()]*\))*)\)/g)) shadows.push(m[1]);
    else { let d = 0, cur = ""; for (const ch of v) { if (ch === "(") d++; if (ch === ")") d--; if (ch === "," && d === 0) { shadows.push(cur); cur = ""; } else cur += ch; } shadows.push(cur); }
    return shadows.some((x) => {
      x = x.trim();
      const col = (x.match(/^(rgba?\([^)]*\)|color\([^)]*\)|\w+)/) || [""])[0];
      const nums = [...x.slice(col.length).matchAll(/(-?[\d.]+)px/g)].map((m) => +m[1]);
      const ch = (col.match(/[\d.]+/g) || []).map(Number);
      const unit = col.startsWith("color(") ? 0.16 : 40;
      const alpha = col.startsWith("color(") ? (ch.length > 3 ? ch[3] : 1) : (col.startsWith("rgba") && ch.length > 3 ? ch[3] : 1);
      return (nums[2] || 0) > 0 && alpha > 0.02 && ch.slice(0, 3).some((n) => n >= unit);
    });
  },
};
true`;
// each measure: the element (an expression), what to read, and whether the mouse has to be over it
const GLOW_SPECS = [
  { name: "active tab", tab: "Library", el: `document.querySelector(".tabs .tab-pill")`, read: "boxShadow" }, // the sliding pill under the active tab carries its fill + glow
  { name: "Stop button", tab: "Library", el: `document.querySelector(".topbar [aria-label^=Stop]")`, read: "boxShadow" },
  { name: "playing card pulse", tab: "Library", el: `document.querySelector(".lib-scroll .card.playing")`, read: "animation", pseudo: "::after" }, // the pulse: the playing card's own ::after
  // the hovered card's shadow and glow: a static shadow on its .card-glow, faded in on opacity; `fade` also reads what the card
  // animates mid-fade (a box-shadow transition grows a blur radius: a Layerize on every frame)
  { name: "hovered card", tab: "Library", hover: true, fade: true, el: `document.querySelector(".card.lib:not(.playing)")`, read: "glowLayer" },
  { name: "hovered card's playlist toggle", tab: "Library", hover: true, el: `document.querySelector(".card.lib:not(.playing) .pl-toggle")`, read: "filter" },
  { name: "hovered playlist-bar item", tab: "Library", hover: true, el: `document.querySelector(".pl-item:not(.playing)")`, read: "layer" },
  { name: "settings section edge", tab: "Settings", el: `document.querySelector(".ssection")`, read: "boxShadow", pseudo: "::before" },
  { name: "settings section icon", tab: "Settings", el: `document.querySelector(".ssection-ico")`, read: "boxShadow" },
  { name: "settings corner pools", tab: "Settings", el: `document.querySelector(".settings")`, read: "gradient" },
  { name: "hovered settings row bar", tab: "Settings", hover: true, el: `document.querySelectorAll(".settings .srow")[2]`, read: "boxShadow", pseudo: "::before" },
  { name: "hovered settings checkbox", tab: "Settings", hover: true, el: `document.querySelector(".settings input[type=checkbox]")`, read: "boxShadow" }, // the themed box glows with box-shadow, not a filter
];
async function glowLook(c, pass) {
  await js(GLOW_JS);
  const send = (e) => win.webContents.sendInputEvent(e);
  const out = {};
  for (const tab of ["Library", "Settings"]) {
    await ui(`m.tab(${JSON.stringify(tab)}); await m.sleep(450);`);
    for (const sp of GLOW_SPECS.filter((x) => x.tab === tab)) {
      if (sp.hover) {
        const r = await ui(`const e = ${sp.el}; if (!e) return null; e.scrollIntoView({ block: "center" }); const b = e.getBoundingClientRect(); return { x: Math.round(b.x + b.width / 2), y: Math.round(b.y + b.height / 2), w: Math.round(b.width), h: Math.round(b.height) };`);
        if (!r) { out[sp.name] = "missing"; continue; }
        send({ type: "mouseMove", x: r.x - 3, y: r.y }); await sleep(60); send({ type: "mouseMove", x: r.x, y: r.y });
        if (sp.fade) {
          await sleep(30);
          out.hoverFade = await ui(`const e = ${sp.el}; if (!e) return null; const run = (x) => x.getAnimations().filter((a) => a.playState === "running" && a.transitionProperty).map((a) => a.transitionProperty);
            const g = e.querySelector(":scope > .card-glow"); return { card: [...new Set(e.getAnimations({ subtree: true }).filter((a) => a.playState === "running" && a.transitionProperty).map((a) => a.transitionProperty))], layer: g ? run(g) : null };`);
          // the look mid-fade (the hover's transitions held at 100 ms, half the glow's fade) and faded in:
          // appear-glows-<pass>-hover-{mid,full}.png (the card and 40 px around it)
          const clip = { x: Math.max(0, r.x - (r.w >> 1) - 40), y: Math.max(0, r.y - (r.h >> 1) - 40), width: r.w + 80, height: r.h + 80 };
          const save = async (n) => fs.writeFileSync(path.join(OUT, `appear-glows-${pass}-hover-${n}.png`), (await win.webContents.capturePage(clip)).toPNG());
          const hold = (on) => ui(`const e = ${sp.el}; for (const a of e?.getAnimations({ subtree: true }) ?? []) if (a.transitionProperty) { if (${on}) { a.pause(); a.currentTime = 100; } else a.play(); } return true;`);
          await hold(true); await sleep(100); await save("mid"); await hold(false); await sleep(420); await save("full");
        } else await sleep(450);
      }
      out[sp.name] = await ui(`const e = ${sp.el}; if (!e) return "missing"; const cs = getComputedStyle(e, ${JSON.stringify(sp.pseudo ?? null)});
        ${sp.read === "animation" ? `return cs.animationName !== "none";`
          : sp.read === "layer" ? `return document.querySelectorAll(".pl-hover-glow").length > 0;`
          : sp.read === "gradient" ? `return cs.backgroundImage.includes("radial-gradient");`
          : sp.read === "glowLayer" ? `const g = e.querySelector(":scope > .card-glow"); if (!g) return false; const gs = getComputedStyle(g); return +gs.opacity > 0.9 && window.__glow.glowy(gs.boxShadow);`
          : `return window.__glow.glowy(cs.${sp.read});`}`);
      if (sp.hover) { send({ type: "mouseMove", x: 700, y: 4 }); await sleep(120); }
    }
  }
  out.rootClass = await ui(`return document.documentElement.classList.contains("no-glow");`);
  return out;
}
const glowing = (look) => Object.entries(look).filter(([k, v]) => k !== "rootClass" && v === true).map(([k]) => k);
const glowless = (look) => Object.entries(look).filter(([k, v]) => k !== "rootClass" && v === false).map(([k]) => k);
C["appear:glows"] = { states: ["single"], noSwitch: true, async run(c) {
    c.on = await glowLook(c, "on");
    await ui(`m.tab("Settings"); await m.sleep(400); m.setCheck(m.input("Glow effects"), false, "Glow effects"); await m.sleep(500);`);
    c.savedOff = await waitFor(async () => (await getSettings()).glows === false, 4000, 100);
    c.off = await glowLook(c, "off");
    await loadUi(); await sleep(400);
    c.reloaded = await glowLook(c, "reloaded");
    await ui(`m.tab("Settings"); await m.sleep(400); m.setCheck(m.input("Glow effects"), true, "Glow effects"); await m.sleep(500);`);
    c.savedOn = await waitFor(async () => (await getSettings()).glows === true, 4000, 100);
    c.back = await glowLook(c, "back");
  }, check(c) {
    const v = [];
    const missing = Object.entries(c.on).filter(([, x]) => x === "missing").map(([k]) => k);
    if (missing.length) v.push(`probe: no element for ${missing.join(", ")}`);
    const idle = GLOW_SPECS.map((x) => x.name).filter((n) => c.on[n] === false);
    if (idle.length) v.push(`glows on (the default): no glow on ${idle.join(", ")}`);
    if (c.on.rootClass) v.push("glows on: <html> has no-glow");
    const hf = c.on.hoverFade;
    if (!hf) v.push("probe: no hovered card to read its fade from");
    else {
      if (hf.card.includes("box-shadow")) v.push(`a hovered card fades its glow by a box-shadow transition (a blur radius grows: every compositor layer laid out again each frame); running: ${hf.card.join(", ")}`);
      if (!hf.layer?.includes("opacity")) v.push(`a hovered card's glow layer didn't fade in on opacity (its running transitions: ${JSON.stringify(hf.layer)})`);
    }
    if (!c.savedOff) v.push("turning Glow effects off wasn't saved (glows !== false)");
    if (glowing(c.off).length) v.push(`glows off: still glowing: ${glowing(c.off).join(", ")}`);
    if (!c.off.rootClass) v.push("glows off: <html> lacks no-glow");
    if (glowing(c.reloaded).length || !c.reloaded.rootClass) v.push(`glows off, page reloaded: still glowing: ${glowing(c.reloaded).join(", ")}${c.reloaded.rootClass ? "" : " (no no-glow class)"}`);
    if (!c.savedOn) v.push("turning Glow effects back on wasn't saved");
    if (glowless(c.back).length || c.back.rootClass) v.push(`glows back on: no glow on ${glowless(c.back).join(", ")}${c.back.rootClass ? " (no-glow still set)" : ""}`);
    return v;
  } };

// "Smooth window animations": the item sidebar's motion (components/sideMotion.ts, SidePanel.tsx),
// opened from a library card (its menu's Settings) and from a playlist-bar item ("Settings"). On: it slides in, its content
// cascading after it (transform / translate / scale + opacity animations only, nothing else animated), all of it over
// within the slide plus the content's spring (--side-slide-dur + --spring-soft-dur) of opening and nothing left running
// past that; it closes (its close button, or Escape) by sliding out.
// Off: nothing moves — it fades in and out in place (opacity only; per frame: in-between frames, its box still; gone after
// the ~120 ms fade, not at once) — also after a page reload; back on: it slides.
const SIDE_SAMPLE = String.raw`(() => { const p = document.querySelector(".side-panel"); if (!p) return null;
  const run = p.getAnimations({ subtree: true }).filter((a) => a.playState === "running" && !a.effect?.target?.matches?.("img, video"));
  const props = [...new Set(run.flatMap((a) => (a.effect.getKeyframes?.() ?? []).flatMap((k) => Object.keys(k).filter((x) => !["offset", "easing", "composite", "computedOffset"].includes(x)))))];
  const b = p.getBoundingClientRect(), cs = getComputedStyle(p), root = getComputedStyle(document.documentElement);
  const ms = (k) => { const x = root.getPropertyValue(k).trim(); return x ? parseFloat(x) * (x.endsWith("ms") ? 1 : 1000) : 0; };
  // how long the open has run (its longest running animation) and how long until its last one ends
  const t = run.map((a) => [+a.currentTime || 0, (a.effect?.getComputedTiming().endTime ?? 0) - (+a.currentTime || 0)]);
  return { anims: run.length, props, opacity: +cs.opacity, since: Math.round(Math.max(0, ...t.map((x) => x[0]))), left: Math.round(Math.max(0, ...t.map((x) => x[1]))),
    budget: Math.round(ms("--side-slide-dur") + ms("--spring-soft-dur")), rect: [Math.round(b.x), Math.round(b.y), Math.round(b.width), Math.round(b.height)] }; })()`;
async function sideOpen(c, via, { full = false, esc = false } = {}) {
  const t = TITLE(via === "bar" ? c.barItem : c.cardItem);
  const open = via === "bar" ? `m.ctx(m.playlistBar(${JSON.stringify(t)}), "playlistBar");`
    : `m.ctx(m.card(${JSON.stringify(t)})?.querySelector(".thumb-wrap"), "card");`;
  const r = {};
  await ui(`m.tab("Library"); await m.sleep(300);`);
  const smp = full ? js(MO.SAMPLE({ panel: ".side-panel" }, 500)) : null;
  if (smp) await sleep(40);
  await ui(`${open} await m.sleep(60);`);
  r.early = await js(SIDE_SAMPLE);
  if (full) {
    await sleep(400); r.mid = await js(SIDE_SAMPLE);
    await sleep(750); r.late = await js(SIDE_SAMPLE);
    r.fr = (await smp)?.panel;
  }
  const close = esc ? `window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));` : `m.closeModal();`;
  r.closeMs = await ui(`${close} const t0 = performance.now(); while (performance.now() - t0 < 2000) { if (!document.querySelector(".side-panel")) return Math.round(performance.now() - t0); await m.sleep(15); } return -1;`);
  await sleep(250);
  r.after = await ui(`return { panels: document.querySelectorAll(".side-panel").length, focused: document.querySelectorAll(".card.focused").length };`);
  return r;
}
// Also the guard for Settings rows with motion off: the toggle flips under the pointer, so a hovered row's accent bar (and a
// hovered section's lift) must not glide to none; the nightly judge (--nightly) fails it on a transform transition.
C["appear:morphs"] = { states: ["single"], noSwitch: true, async run(c) {
    const inBar = (p) => (c.before.ps?.videoPaths || []).includes(p);
    const cands = K.filter((p) => p !== c.shown && inBar(p));
    c.cardItem = cands[0]; c.barItem = cands[1] ?? cands[0];
    if (!c.cardItem) return c.skip = "no non-playing item in the playlist bar";
    const flip = async (b) => { await ui(`m.tab("Settings"); await m.sleep(400); m.setCheck(m.input("Smooth window animations"), ${b}, "Smooth window animations"); await m.sleep(400);`);
      return waitFor(async () => (await getSettings()).morphs === b, 4000, 100); };
    c.onCard = await sideOpen(c, "card", { full: true }); c.onBar = await sideOpen(c, "bar"); c.onEsc = await sideOpen(c, "card", { esc: true });
    c.savedOff = await flip(false);
    c.offCard = await sideOpen(c, "card", { full: true }); c.offBar = await sideOpen(c, "bar", { full: true }); c.offEsc = await sideOpen(c, "card", { esc: true });
    await loadUi(); await sleep(400);
    c.reloaded = await sideOpen(c, "card");
    c.savedOn = await flip(true);
    c.back = await sideOpen(c, "card");
  }, check(c) {
    const v = [], J = JSON.stringify;
    const on = (n, r) => {
      if (!r.early?.anims) v.push(`animations on, ${n}: the sidebar didn't slide in (+60 ms ${J(r.early)})`);
      const bad = (r.early?.props ?? []).filter((x) => !["transform", "opacity", "translate", "scale"].includes(x));
      if (bad.length) v.push(`animations on, ${n}: it animates ${bad.join(", ")} (transform / opacity only)`);
      if (r.closeMs < 0 || r.after.panels || r.after.focused) v.push(`animations on, ${n}: it didn't close cleanly ${J([r.closeMs, r.after])}`);
    };
    on("card", c.onCard); on("playlist-bar item", c.onBar); on("card, Escape", c.onEsc); on("back on", c.back);
    const m = c.onCard.mid;
    if (m?.anims && m.since + m.left > m.budget) v.push(`animations on: the open runs ${m.since + m.left} ms (want it over within the slide + the content's spring, ${m.budget} ms) ${J(m)}`);
    if (c.onCard.late?.anims) v.push(`animations on: still animating at +1210 ms ${J(c.onCard.late)}`);
    if (!c.savedOff) v.push("turning Smooth window animations off wasn't saved (morphs !== false)");
    const off = (n, r) => {
      for (const k of ["early", "mid", "late"]) { const x = r[k]; if (x?.props?.some((p) => p !== "opacity")) v.push(`animations off, ${n}: it moves at ${k} ${J(x)}`); }
      for (const k of ["mid", "late"]) { const x = r[k]; if (x?.anims) v.push(`animations off, ${n}: still animating at ${k} ${J(x)} (a fade is ~120 ms)`); }
      if (!r.early) v.push(`animations off, ${n}: not there at +60 ms`);
      if (r.mid && r.late && J(r.mid.rect) !== J(r.late.rect)) v.push(`animations off, ${n}: the panel moved after it appeared ${J(r.mid.rect)} → ${J(r.late.rect)}`);
      if (r.fr) v.push(...MO.judge(`animations off, ${n}: the panel`, r.fr, { appear: true }));
      if (r.closeMs < 0 || r.closeMs > 400) v.push(`animations off, ${n}: closing took ${r.closeMs} ms (-1 = never)`);
      else if (r.closeMs < 60) v.push(`animations off, ${n}: it popped out (gone after ${r.closeMs} ms, want the ~120 ms fade)`);
      if (r.after.panels) v.push(`animations off, ${n}: left behind after closing ${J(r.after)}`);
    };
    off("card", c.offCard); off("playlist-bar item", c.offBar); off("card, Escape", c.offEsc); off("card, page reloaded", c.reloaded);
    if (!c.savedOn) v.push("turning Smooth window animations back on wasn't saved");
    return v;
  } };

// "Card previews" → "Always animate" ("Not hovered": GIF, video, still image): library cards and playlist-bar items with no GIF
// play their own video without a hover (k2..k4 here: no gif; k1 has a gif, which plays instead) — EVERY one on screen, no cap
// (components/autoplay.ts): the cards and the playlist bar (k1..k4) hold 6 of them, more than the old cap of 4. Gated: off
// screen (scrolled away, the Library behind another tab), the window unfocused (`appActive`) — none. The default ("Animate
// on hover", the still image first): none plays by itself.
const VT_COUNT = String.raw`(() => { const m = window.__mx;
  const onScreen = (e) => { const b = e.getBoundingClientRect(); return b.width > 0 && b.bottom > 0 && b.top < innerHeight && b.right > 0 && b.left < innerWidth; };
  const els = [...m.cards().map((c) => [c.querySelector(".lib-title")?.dataset.title, c.querySelector(".thumb-wrap")]), ...m.barItems().map((e) => [e.dataset.title, e])];
  const vs = [...document.querySelectorAll(".card.lib video.thumb.anim, .pl-item video.thumb.anim")];
  // one item's layers: its video (mounted / playing), its gif (shown: a gif that has shown stays mounted, hidden —
  // components/MotionThumb.tsx keepHidden), and whether the video is the one on top
  const one = (e) => { const v = e.querySelector("video.thumb.anim"), g = [...e.querySelectorAll("img.thumb.anim")].find((i) => getComputedStyle(i).visibility !== "hidden");
    return { video: !!v, playing: !!v && !v.paused && v.readyState >= 2, gif: !!g, videoOnTop: !!v && (!g || !!(g.compareDocumentPosition(v) & Node.DOCUMENT_POSITION_FOLLOWING)) }; };
  return { total: vs.length, playing: vs.filter((v) => !v.paused && v.readyState >= 2).length,
    cards: document.querySelectorAll(".card.lib video.thumb.anim").length, bar: document.querySelectorAll(".pl-item video.thumb.anim").length,
    eligible: els.filter(([t, e]) => ["k2", "k3", "k4"].includes(t) && e && onScreen(e)).length,
    k1: els.filter(([t, e]) => t === "k1" && e).map(([, e]) => one(e)) }; })()`;
const vtAll = (r) => r.eligible > 0 && r.total === r.eligible && r.playing === r.total; // every on-screen preview plays
const vtSettle = async (pred, ms = 3000) => { let r; await waitFor(async () => pred(r = await js(VT_COUNT)), ms, 100); return r ?? (await js(VT_COUNT)); };
C["appear:videoThumbs"] = { states: ["single"], noSwitch: true,
  async pre() { await post("/playlist/state", { videoPaths: [K[0], K[1], K[2], K[3]], settings: PS(), name: null }); },
  async run(c) {
    c.off = await vtSettle((r) => r.total === 0, 1500);
    await sleep(600); c.off = await js(VT_COUNT);                 // the default: nothing plays by itself
    await ui(`m.tab("Settings"); await m.sleep(400); await m.select("Card previews", "Always animate"); await m.sleep(300);`);
    c.saved = await waitFor(async () => JSON.stringify((await getSettings()).previewNotHovered) === JSON.stringify(["gif", "video", "image"]), 4000, 100);
    await ui(`m.tab("Library"); await m.sleep(400);`);
    c.on = await vtSettle(vtAll, 8000);
    await sleep(700); c.on2 = await js(VT_COUNT);                 // and they stay playing
    // scrolled away: the cards leave the screen and their videos go; the playlist bar's stay
    await ui(`window.__mxVids = [...document.querySelectorAll(".card.lib video.thumb.anim")]; const g = document.querySelector(".card.lib").parentElement; const sp = document.createElement("div"); sp.id = "mx-spacer"; sp.style.height = "4000px"; g.before(sp); await m.sleep(200);`);
    c.away = await vtSettle((r) => r.cards === 0 && vtAll(r), 4000);
    // each one that left dropped its source: a detached <video> still loading keeps its connection (MotionThumb PreviewVideo)
    c.left = await ui(`const vs = window.__mxVids || []; return { n: vs.length, holding: vs.filter((v) => !v.isConnected && (v.getAttribute("src") || v.networkState !== HTMLMediaElement.NETWORK_EMPTY)).length };`);
    await ui(`document.getElementById("mx-spacer")?.remove(); await m.sleep(200);`);
    c.back = await vtSettle(vtAll, 6000);
    // the item sidebar open: the grid stays in view beside it, so its previews keep playing
    await ui(`await m.openSide("k2"); await m.sleep(900);`);
    c.modal = await vtSettle(vtAll, 4000);
    await ui(`m.closeModal(); await m.sleep(900);`);
    c.closed = await vtSettle(vtAll, 4000);
    // the window loses focus (App.tsx's blur listener reads document.hasFocus(); the probe's window has no preload for
    // main.js's liascape:active): nothing plays; focused again: all of them
    await js(`document.hasFocus = () => false; window.dispatchEvent(new Event("blur")); true`);
    c.inactive = await vtSettle((r) => r.total === 0, 3000);
    await js(`delete document.hasFocus; window.dispatchEvent(new Event("focus")); true`);
    c.active = await vtSettle(vtAll, 6000);
    // another tab: the Library page stays mounted but hidden — none of its videos plays behind it
    await ui(`m.tab("Settings"); await m.sleep(300);`);
    c.hidden = await vtSettle((r) => r.cards === 0, 3000);
    await ui(`m.tab("Library"); await m.sleep(300);`);
    c.shownAgain = await vtSettle(vtAll, 6000);
    await loadUi(); await sleep(600);
    c.reloaded = await vtSettle(vtAll, 8000);
    await ui(`m.tab("Settings"); await m.sleep(400); await m.select("Card previews", "Animate on hover"); await m.sleep(300);`);
    await ui(`m.tab("Library"); await m.sleep(300);`);
    c.offAgain = await vtSettle((r) => r.total === 0, 3000);
  }, check(c) {
    const v = [], J = JSON.stringify;
    const every = (n, r) => { if (!vtAll(r)) v.push(`${n}: expected all ${r.eligible} on-screen video previews playing, ${r.total} mounted, ${r.playing} playing ${J(r)}`); };
    if (c.off.total) v.push(`off (the default): ${c.off.total} preview videos mounted without a hover`);
    if (!c.saved) v.push("choosing Always animate wasn't saved (previewNotHovered gif, video, image)");
    if (c.on.eligible <= 4) v.push(`on: only ${c.on.eligible} video previews on screen — more than 4 are needed to show there is no cap: proved nothing`);
    every("on", c.on); every("on, a moment later", c.on2);
    if (c.on.k1.some((x) => x.video)) v.push("on: the gif item (k1) got a video — Not hovered has the GIF before the video, its gif is its preview");
    if (c.away.cards) v.push(`on, cards scrolled off screen: ${c.away.cards} card videos still mounted ${J(c.away)}`);
    every("on, cards scrolled off screen (the playlist bar's)", c.away);
    if (!c.left.n) v.push("on: no card videos to scroll away — the release check proved nothing");
    if (c.left.holding) v.push(`on, cards scrolled off screen: ${c.left.holding} of ${c.left.n} unmounted videos still hold their source (their connection stays open)`);
    every("on, cards back on screen", c.back);
    every("on, the item sidebar open (the grid beside it stays live)", c.modal);
    every("on, sidebar closed", c.closed);
    if (c.inactive.total) v.push(`on, window inactive: ${c.inactive.total} videos still mounted ${J(c.inactive)}`);
    every("on, window active again", c.active);
    if (c.hidden.cards) v.push(`on, the Library behind the Settings tab: ${c.hidden.cards} card videos still mounted`);
    every("on, back on the Library tab", c.shownAgain);
    every("on, page reloaded", c.reloaded);
    if (c.offAgain.total) v.push(`turned off again: ${c.offAgain.total} videos still mounted`);
    return v;
  } };

// "On hover" / "Not hovered" (components/mediaAssets.ts): every card and playlist-bar item shows the first kind it has in
// the list for its state, and "Still image" ends a list. k1 has a GIF and its own video, k2 only its video, s1 (a scene)
// neither. Each pair of orders is set through the Settings lists (they apply live); then every place of k1 / k2 / s1 is read
// unhovered, and each one's card hovered. Unhovered a video is a clip and no gif shows with it (one picture, one decode);
// hovered it is the real file, on top, with a gif that plays unhovered still running beneath (it never restarts).
const PO_HAS = { k1: { video: true, gif: true }, k2: { video: true, gif: false }, s1: { video: false, gif: false } };
const poFirst = (order, t) => order.find((k) => k === "image" || PO_HAS[t][k]);
const PO_STATE = String.raw`(() => { const m = window.__mx;
  const one = (e) => { const v = e.querySelector("video.thumb.anim"), g = [...e.querySelectorAll("img.thumb.anim")].find((i) => getComputedStyle(i).visibility !== "hidden");
    return { video: !!v, playing: !!v && !v.paused && v.readyState >= 2, real: !!v && (v.getAttribute("src") || "").includes("/media?"), gif: !!g,
      videoOnTop: !!v && (!g || !!(g.compareDocumentPosition(v) & Node.DOCUMENT_POSITION_FOLLOWING)) }; };
  const out = {};
  for (const t of ["k1", "k2", "s1"]) out[t] = [m.card(t)?.querySelector(".thumb-wrap"), ...m.barItems().filter((e) => e.dataset.title === t)].filter(Boolean).map(one);
  return out; })()`;
const poIs = (x, want, hovered, idle) => !!x && (want === "video" ? x.playing && x.videoOnTop && x.real === hovered && x.gif === (hovered && idle === "gif")
  : want === "gif" ? x.gif && !x.video : !x.gif && !x.video);
const PO_COMBOS = [
  [["gif", "video", "image"], ["image", "gif", "video"]], // the defaults ("Animate on hover")
  [["video", "gif", "image"], ["gif", "video", "image"]],
  [["gif", "video", "image"], ["video", "gif", "image"]],
  [["image", "video", "gif"], ["video", "image", "gif"]],
  [["video", "image", "gif"], ["gif", "image", "video"]],
];
C["appear:previewOrder"] = { states: ["single"], noSwitch: true,
  async pre() { await post("/playlist/state", { videoPaths: [K[0], K[1]], settings: PS(), name: null }); },
  async run(c) {
    const send = (e) => win.webContents.sendInputEvent(e);
    c.combos = [];
    for (const [hov, idle] of PO_COMBOS) {
      // the Settings page is built on each visit: wait for its rows
      await ui(`m.tab("Settings"); for (let i = 0; i < 50 && !m.row("On hover"); i++) await m.sleep(100);
        await m.order("On hover", ${JSON.stringify(hov)}); await m.order("Not hovered", ${JSON.stringify(idle)});
        await m.sleep(300); m.tab("Library"); await m.sleep(300);`);
      const saved = await waitFor(async () => { const s = await getSettings(); return JSON.stringify([s.previewOnHover, s.previewNotHovered]) === JSON.stringify([hov, idle]); }, 4000, 100);
      const want = (t) => poFirst(idle, t);
      let r = null;
      await waitFor(async () => { r = await js(PO_STATE); return Object.keys(PO_HAS).every((t) => r[t].length && r[t].every((x) => poIs(x, want(t), false))); }, 8000, 150);
      const hovered = {};
      for (const t of Object.keys(PO_HAS)) {
        const pt = await ui(`const e = m.card(${JSON.stringify(t)})?.querySelector(".thumb-wrap"); if (!e) return null; e.scrollIntoView({ block: "nearest" }); await m.sleep(100); const b = e.getBoundingClientRect(); return { x: Math.round(b.x + b.width / 2), y: Math.round(b.y + b.height / 2) };`);
        if (!pt) { hovered[t] = null; continue; }
        send({ type: "mouseMove", x: pt.x - 3, y: pt.y }); await sleep(60); send({ type: "mouseMove", x: pt.x, y: pt.y });
        const wh = poFirst(hov, t);
        let h = null;
        await waitFor(async () => { h = (await js(PO_STATE))[t][0]; return poIs(h, wh, true, want(t)); }, 5000, 120);
        hovered[t] = { want: wh, got: h };
        send({ type: "mouseMove", x: 700, y: 4 }); await sleep(300);
      }
      c.combos.push({ hov, idle, saved, got: r, hovered });
    }
    await ui(`m.tab("Settings"); for (let i = 0; i < 50 && !m.row("Card previews"); i++) await m.sleep(100);
      await m.select("Card previews", "Animate on hover"); await m.sleep(300); m.tab("Library");`);
  }, check(c) {
    const v = [], J = JSON.stringify;
    for (const x of c.combos) {
      const n = `On hover ${x.hov.join(">")}, Not hovered ${x.idle.join(">")}`;
      if (!x.saved) v.push(`${n}: the lists' order wasn't saved`);
      for (const t of Object.keys(PO_HAS)) {
        const places = x.got?.[t] ?? [], want = poFirst(x.idle, t);
        if (places.length < (t === "s1" ? 1 : 2)) v.push(`${n}: ${t} is in ${places.length} places on screen (want its card${t === "s1" ? "" : " and its playlist-bar item"})`);
        places.forEach((y, i) => { if (!poIs(y, want, false)) v.push(`${n}, ${t}'s ${i ? "bar item" : "card"} unhovered: want its ${want}, got ${J(y)}`); });
        const h = x.hovered[t];
        if (!h) v.push(`${n}: no ${t} card to hover`);
        else if (!poIs(h.got, h.want, true, want)) v.push(`${n}, ${t}'s card hovered: want its ${h.want}${h.want === "video" ? " (the real file, on top)" : ""}, got ${J(h.got)}`);
      }
    }
    return v;
  } };

// The preview clips (Web/ClipStore.cs, components/clipSource.ts, components/PreviewPlayer.tsx). k1..k4 are 320×180, as
// narrow as any clip, so these cells import a 1280×720 video of their own (deleted again at the end, which deletes its
// clips too) and play it unhovered ("Not hovered": GIF, video, still image) in its card and its playlist-bar item.
const CLIP_DIR = path.join(E.HOME || "", ".cache", "liascape", "video_clips");
const clipFiles = () => { try { return fs.readdirSync(CLIP_DIR).filter((f) => f.endsWith(".mp4")); } catch { return []; } };
async function clipFixture(title, secs = 30) {
  const f = path.join(OUT, `${title}.mp4`);
  if (!fs.existsSync(f)) cp.execFileSync("ffmpeg", ["-nostdin", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30",
    "-t", String(secs), "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", f], { timeout: 60000 });
  return (await post("/library/import", { path: f, title })).json?.videoPath ?? null;
}
async function dropFixture(p) {
  const it = ((await http("GET", "/library")).json || []).find((i) => i.videoPath === p);
  if (it) await post("/library/delete", it);
}
// what a card's preview shows on every frame for `ms`: the shown video's kind (real = the wallpaper's own file via /media,
// short / full = the clip's file name parts), its time and readiness, the incoming one under it, and how many videos in the
// page play a real file
const CLIP_SAMPLE = (title, ms) => `(() => new Promise((res) => { const m = window.__mx, out = [], t0 = performance.now();
  const kind = (u) => !u ? null : u.includes("/media?") ? "real" : (/[?&]v=([^&]+)/.exec(u) || [])[1] ? decodeURIComponent(/[?&]v=([^&]+)/.exec(u)[1]).split("_").slice(2).join("_") : "clip?";
  const step = () => { const w = m.card(${JSON.stringify(title)})?.querySelector(".thumb-wrap"), v = w?.querySelector("video.thumb.anim"), inc = w?.querySelector("video.thumb:not(.anim)");
    out.push({ t: +(performance.now() - t0).toFixed(1), k: v ? kind(v.src) : null, ct: v ? +v.currentTime.toFixed(3) : null, rs: v ? v.readyState : 0, p: v ? v.paused : null,
      inc: inc ? kind(inc.src) : null, real: [...document.querySelectorAll("video")].filter((x) => (x.getAttribute("src") || "").includes("/media?")).length });
    if (performance.now() - t0 < ${ms}) requestAnimationFrame(step); else res(out); };
  requestAnimationFrame(step); }))()`;
// the frame where the shown video changed from one kind to the other, and whether its time ran on across it: the new one's
// time = the old one's + the wall time between the two frames (within ~3 frames: a frame or two plus the sampling's jitter),
// no frame without a playing video around it, and its time advancing like the clock over the next half second
function clipSwap(sm, from, to) {
  const i = sm.findIndex((x, k) => k > 0 && from(sm[k - 1].k) && to(x.k));
  if (i < 0) return { swapped: false, kinds: [...new Set(sm.map((x) => x.k))] };
  const a = sm[i - 1], b = sm[i], jump = +(b.ct - (a.ct + (b.t - a.t) / 1000)).toFixed(3);
  const after = sm.filter((x) => x.t > b.t && x.t <= b.t + 500 && x.k === b.k), last = after[after.length - 1];
  const ran = last ? +((last.ct - b.ct) - (last.t - b.t) / 1000).toFixed(3) : null;
  const around = sm.filter((x) => x.t >= a.t - 300 && x.t <= b.t + 300);
  return { swapped: true, at: b.t, from: a.k, to: b.k, old: a.ct, now: b.ct, jump, ran, blank: around.filter((x) => !x.k || x.rs < 2 || x.p).length };
}
const swapOk = (r) => r.swapped && Math.abs(r.jump) <= 0.1 && r.ran != null && Math.abs(r.ran) <= 0.15 && r.blank === 0;
// the Settings page is built on each visit: wait for a row before using it
const ROW = (label) => `for (let i = 0; i < 50 && !m.row(${JSON.stringify(label)}); i++) await m.sleep(100); const row = m.row(${JSON.stringify(label)});`;
// the preview backfill's hold while the file exists (test-ui-matrix.sh: LIASCAPE_PREVIEW_HOLD_FILE); its worker looks before each item
function previewHold(on) {
  const f = E.LIASCAPE_PREVIEW_HOLD_FILE;
  if (!f) return;
  if (on) fs.writeFileSync(f, "matrix cell");
  else fs.rmSync(f, { force: true });
}
const isClip = (k) => !!k && k !== "real", isShort = (k) => !!k && k.endsWith("_short"), isFull = (k) => !!k && k.endsWith("_full");

// /clip checks every parameter (Web/ClipStore.cs Handle): a path outside the library 403, a box or quality that isn't one
// 400, a clip id that isn't this item's 400; the cache keeps items apart and re-makes a clip for a wider box, never for a
// smaller one, nor for a quality nobody set (an old page's: the library follows the setting, clip:size).
C["clip:params"] = { states: ["idle"], noSwitch: true, async run(c) {
    await post("/settings", { ...(await getSettings()), videoPreviewQuality: "mid" });
    c.p1 = await clipFixture("clipP1", 12); c.p2 = await clipFixture("clipP2", 12);
    const port = Number(new URL(U).port) + 1, base = `http://127.0.0.1:${port}/clip`;
    const get = async (q) => { const r = await fetch(withToken(`${base}?${q}`)); let j = null; try { j = await r.json(); } catch { /* bytes */ } return { s: r.status, j }; };
    const P = (p) => `path=${encodeURIComponent(p)}`;
    try {
      c.codes = {};
      for (const [n, q] of [["outside", `path=${encodeURIComponent("/etc/passwd")}&info=1&w=200&h=200&q=mid`],
        ["dotdot", `path=${encodeURIComponent(path.dirname(c.p1) + "/../" + path.basename(path.dirname(c.p1)) + "/" + path.basename(c.p1))}&info=1&w=200&h=200&q=mid`],
        ["q", `${P(c.p1)}&info=1&w=200&h=200&q=ultra`], ["w", `${P(c.p1)}&info=1&w=-3&h=200&q=mid`], ["h", `${P(c.p1)}&info=1&w=200&h=2e3&q=mid`],
        ["noBox", `${P(c.p1)}&info=1&q=mid`], ["v", `${P(c.p1)}&v=..%2F..%2Fetc%2Fpasswd`], ["vArgs", `${P(c.p1)}&v=-y%20-i%20x`]])
        c.codes[n] = (await get(q)).s;
      const a = await get(`${P(c.p1)}&info=1&w=200&h=200&q=low`), b = await get(`${P(c.p2)}&info=1&w=200&h=200&q=low`);
      c.a = a.j; c.b = b.j;
      c.foreign = (await get(`${P(c.p1)}&v=${encodeURIComponent(b.j?.v ?? "")}`)).s;
      c.mine = (await get(`${P(c.p1)}&v=${encodeURIComponent(a.j?.v ?? "")}`)).s;
      c.big = (await get(`${P(c.p1)}&info=1&w=9999&h=99999&q=mid`)).j;                    // clamped, then a wider + better clip queued
      c.up = null; await waitFor(async () => { const r = (await get(`${P(c.p1)}&info=1&w=900&h=900&q=mid`)).j; c.up = r; return r && !r.pending; }, 20000, 400);
      c.less = (await get(`${P(c.p1)}&info=1&w=100&h=100&q=low`)).j;                     // a smaller box, a quality not set: the same clip
      c.files = clipFiles();
    } finally { await dropFixture(c.p1); await dropFixture(c.p2); }
    c.left = clipFiles().filter((f) => [c.a?.v, c.b?.v, c.up?.v].some((v) => v && f.startsWith(v.split("_")[0])));
  }, check(c) {
    const v = [], J = JSON.stringify;
    if (!c.p1 || !c.p2) return ["couldn't import the 1280×720 fixtures"];
    const want = { outside: 403, dotdot: 403, q: 400, w: 400, h: 400, noBox: 400, v: 400, vArgs: 400 };
    for (const [n, code] of Object.entries(want)) if (c.codes[n] !== code) v.push(`/clip ${n}: ${c.codes[n]}, expected ${code}`);
    if (!c.a?.v || !c.b?.v) v.push(`no clip named for a fixture ${J([c.a, c.b])}`);
    else if (c.a.v.split("_")[0] === c.b.v.split("_")[0]) v.push(`two videos got the same item key: ${c.a.v} / ${c.b.v}`);
    if (c.foreign !== 400) v.push(`another item's clip id → ${c.foreign}, expected 400`);
    if (c.mine !== 200 && c.mine !== 206) v.push(`its own clip id → ${c.mine}, expected the bytes`);
    if (!c.big?.v) v.push(`a huge box wasn't clamped into a clip: ${J(c.big)}`);
    const parts = (x) => (x?.v || "").split("_");
    if (!c.up?.v || c.up.pending || !c.up.full || Number(parts(c.up)[2]) < 960 || parts(c.up)[3] !== "1") v.push(`a 900 px mid box didn't get a full clip ≥ 960 px at mid: ${J(c.up)}`);
    if (c.less?.v !== c.up?.v || c.less?.pending) v.push(`a smaller box at a quality nobody set re-made the clip: ${J(c.up)} → ${J(c.less)}`);
    if (c.left.length) v.push(`the deleted items' clips are still on disk: ${J(c.left)}`);
    return v;
  } };

// A card asks for a clip sized to its own box (its CSS px × devicePixelRatio × the quality's factor: Low 0.75, Mid 1, High
// 1.5) and its playlist-bar item for its own; the item keeps one clip, as wide as the widest of them needs. Settings →
// "Video preview quality" applies live: once the choice settles, the clip is re-made at exactly it, up and down (the
// library follows the setting: Web/ClipStore.cs); the card's shape changes the box, never the clip (the card crops it).
C["clip:size"] = { states: ["single"], noSwitch: true,
  // imported before the page loads (it reads the library at start)
  async pre(c) {
    c.p = await clipFixture("clipSz", 20);
    if (!c.p) return;
    await post("/playlist/state", { videoPaths: [K[0], c.p], settings: PS(), name: null });
    await post("/settings", { ...(await getSettings()), previewNotHovered: ["gif", "video", "image"], videoPreviewQuality: "low" });
  },
  async run(c) {
    if (!c.p) return;
    try {
      const setQ = (q) => ui(`m.tab("Settings"); ${ROW("Video preview quality")}
        row?.querySelectorAll("[role=radio]")[${["low", "mid", "high"].indexOf(q)}]?.click(); await m.sleep(300); m.tab("Library"); await m.sleep(300);`);
      c.row = await ui(`m.tab("Settings"); ${ROW("Video preview quality")} if (!row?.querySelector("[role=radiogroup]")) return false;
        row.scrollIntoView({ block: "center" }); await m.sleep(600); return true;`);
      // how the row looks, kept beside the results (a new control is looked at, not only counted)
      if (c.row) fs.writeFileSync(path.join(OUT, "clip-quality-settings.png"), (await win.webContents.capturePage()).toPNG());
      // the info requests the page made and what its card and bar item play: [w, h, q] per place, and the clip's name
      const look = () => ui(`const P = ${JSON.stringify(c.p)}; const dpr = devicePixelRatio;
        const reqs = performance.getEntriesByType("resource").map((e) => e.name).filter((u) => u.includes("/clip?") && u.includes("info=1"))
          .map((u) => new URL(u)).filter((u) => u.searchParams.get("path") === P).map((u) => [+u.searchParams.get("w"), +u.searchParams.get("h"), u.searchParams.get("q")]);
        const box = (e) => { const b = e?.getBoundingClientRect(); return b ? [Math.ceil(b.width / 8) * 8, Math.ceil(b.height / 8) * 8] : null; };
        const card = m.card("clipSz")?.querySelector(".thumb-wrap"), bar = m.playlistBar("clipSz");
        const v = (e) => { const s = e?.querySelector("video.thumb.anim")?.src || ""; const x = /[?&]v=([^&]+)/.exec(s); return x ? decodeURIComponent(x[1]) : null; };
        return { dpr, reqs, card: box(card), bar: box(bar), cardV: v(card), barV: v(bar) };`);
      const settle = async (q) => { let r; await waitFor(async () => { r = await look(); const n = r.cardV?.split("_");
        return n && n[4] === "full" && r.barV === r.cardV && Number(n[3]) === ["low", "mid", "high"].indexOf(q) && r.reqs.filter((x) => x[2] === q).length >= 2; }, 40000, 500); return r; };
      await js(`performance.setResourceTimingBufferSize(5000); performance.clearResourceTimings(); true`);
      c.steps = [];
      for (const q of ["low", "mid", "high", "low"]) {
        await js(`performance.clearResourceTimings(); true`);
        await setQ(q);
        const r = await settle(q);
        c.steps.push({ q, ...r, saved: (await getSettings()).videoPreviewQuality });
      }
      await js(`performance.clearResourceTimings(); true`);
      await ui(`m.tab("Settings"); ${ROW("Thumbnail shape")} await m.select("Thumbnail shape", "Widescreen (16:9)"); await m.sleep(300); m.tab("Library"); await m.sleep(800);`);
      c.wide = { ...(await settle("low")) };
    } finally { await post("/playlist/state", { videoPaths: [K[0], K[1], K[2]], settings: PS(), name: null }); await dropFixture(c.p); await sleep(300); }
  }, check(c) {
    const v = [], J = JSON.stringify, F = { low: 0.75, mid: 1, high: 1.5 }, W = [240, 320, 480, 640, 960, 1280, 1920];
    if (!c.p) return ["couldn't import the 1280×720 fixture"];
    if (!c.row) v.push("no \"Video preview quality\" switch in Settings");
    // the clip width a box needs: cover of a 16:9 video, snapped up to the widths, never wider than the source (1280)
    const need = ([w, h]) => Math.min(1280, W.find((x) => x >= Math.max(w, h * 16 / 9)) ?? 1920);
    const exp = (b, q, dpr) => b && [Math.round(b[0] * dpr * F[q]), Math.round(b[1] * dpr * F[q])];
    let prev = null;
    for (const s of [...c.steps, { ...c.wide, q: "low", wide: true }]) {
      const n = `${s.wide ? "16:9 cards, " : ""}quality ${s.q}`;
      if (!s.wide && s.saved !== s.q) v.push(`${n}: the switch didn't save it (videoPreviewQuality ${s.saved})`);
      for (const [place, b] of [["card", s.card], ["bar item", s.bar]]) {
        const e = exp(b, s.q, s.dpr);
        if (!e || !s.reqs.some((r) => r[0] === e[0] && r[1] === e[1] && r[2] === s.q)) v.push(`${n}: the ${place} (box ${J(b)} css px, dpr ${s.dpr}) never asked for ${J(e)} at ${s.q} — asked ${J(s.reqs)}`);
      }
      const parts = (s.cardV || "").split("_"), w = Number(parts[2]), qi = Number(parts[3]);
      if (s.cardV !== s.barV) v.push(`${n}: the card and the bar item play different clips of one item: ${s.cardV} / ${s.barV}`);
      const widest = Math.max(...[s.card, s.bar].map((b) => b ? need(exp(b, s.q, s.dpr)) : 0));
      if (!(w >= widest)) v.push(`${n}: the clip is ${w} px, narrower than the ${widest} px its widest place needs (${s.cardV})`);
      // after the first step: a quality change re-makes the clip, down too (its space goes); the shape change keeps it
      if (prev && s.wide && s.cardV !== prev) v.push(`${n}: the shape change re-made the clip ${prev} → ${s.cardV} (the card crops it)`);
      if (prev && !s.wide && s.cardV === prev) v.push(`${n}: the quality change kept ${prev}`);
      if (s.cardV && ["low", "mid", "high"].indexOf(s.q) !== qi) v.push(`${n}: the clip's quality ${qi} isn't the ${s.q} set`);
      prev = s.cardV;
    }
    return v;
  } };

// The 10 s stand-in plays first and the full clip takes over mid-play the moment it's ready: from the moment the stand-in
// is at, never from frame 0, no frame without a playing video.
// The preview backfill is held from before the import to the end: once any earlier page reported its card box, the backfill
// makes the fixture's full clip ahead of its card (0.3 s here), the card never needs a stand-in, and the cell proves nothing.
C["clip:shortToFull"] = { states: ["single"], noSwitch: true,
  // imported before the page loads (it reads the library at start)
  async pre(c) {
    previewHold(true);
    c.p = await clipFixture("clipSF", 30);
    if (!c.p) return;
    await post("/playlist/state", { videoPaths: [K[0], c.p], settings: PS(), name: null });
    await post("/settings", { ...(await getSettings()), previewNotHovered: ["gif", "video", "image"], videoPreviewQuality: "mid" });
  },
  async run(c) {
    if (!c.p) return;
    try {
      c.sm = await js(CLIP_SAMPLE("clipSF", 14000));
      fs.writeFileSync(path.join(OUT, "clip-shortToFull.json"), JSON.stringify(clipSwap(c.sm, isShort, isFull)));
    } finally { previewHold(false); await post("/playlist/state", { videoPaths: [K[0], K[1], K[2]], settings: PS(), name: null }); await dropFixture(c.p); await sleep(300); }
  }, check(c) {
    if (!c.p) return ["couldn't import the 1280×720 fixture"];
    const r = clipSwap(c.sm, isShort, isFull), J = JSON.stringify;
    if (!c.sm.some((x) => isShort(x.k))) return [`the stand-in never played (kinds ${J([...new Set(c.sm.map((x) => x.k))])})`];
    if (!r.swapped) return [`the full clip never took over within 14 s ${J(r)}`];
    return swapOk(r) ? [] : [`the hand-over from the stand-in to the full clip wasn't seamless ${J(r)}`];
  } };

// A hover hands the playing clip over to the wallpaper's own file at the same moment (only the hovered card loads one), and
// the clip takes back over on the way out, the real file released; with nothing playing unhovered ("Not hovered": the still
// image first) a hover plays the real file straight away.
C["clip:hoverHandoff"] = { states: ["single"], noSwitch: true,
  // imported before the page loads (it reads the library at start)
  async pre(c) {
    c.p = await clipFixture("clipHv", 30);
    if (!c.p) return;
    await post("/playlist/state", { videoPaths: [K[0], c.p], settings: PS(), name: null });
    await post("/settings", { ...(await getSettings()), previewNotHovered: ["gif", "video", "image"], videoPreviewQuality: "mid" });
  },
  async run(c) {
    if (!c.p) return;
    const send = (e) => win.webContents.sendInputEvent(e);
    try {
      // the full clip first (the hand-over from the stand-in has its own cell)
      c.full = await waitFor(async () => isFull((await js(CLIP_SAMPLE("clipHv", 1))).pop()?.k), 20000, 300);
      const pt = await ui(`const e = m.card("clipHv")?.querySelector(".thumb-wrap"); if (!e) return null; e.scrollIntoView({ block: "center" }); await m.sleep(300); const b = e.getBoundingClientRect(); return { x: Math.round(b.x + b.width / 2), y: Math.round(b.y + b.height / 2) };`);
      if (!pt) return;
      await sleep(1200); // into the clip's playback, away from its start
      const hov = js(CLIP_SAMPLE("clipHv", 5000));
      await sleep(400); send({ type: "mouseMove", x: pt.x - 3, y: pt.y }); await sleep(50); send({ type: "mouseMove", x: pt.x, y: pt.y });
      c.hover = await hov;
      const out = js(CLIP_SAMPLE("clipHv", 5000));
      await sleep(400); send({ type: "mouseMove", x: 700, y: 4 });
      c.unhover = await out;
      c.left = await js(`[...document.querySelectorAll("video")].filter((x) => (x.getAttribute("src") || "").includes("/media?")).length`);
      fs.writeFileSync(path.join(OUT, "clip-hoverHandoff.json"), JSON.stringify({ hover: clipSwap(c.hover, isClip, (k) => k === "real"), unhover: clipSwap(c.unhover, (k) => k === "real", isClip) }));
      // nothing unhovered: a hover plays the real file at once
      await ui(`m.tab("Settings"); ${ROW("Not hovered")} await m.order("Not hovered", ["image", "gif", "video"]); await m.sleep(300); m.tab("Library"); await m.sleep(400);`);
      const pt2 = await ui(`const e = m.card("clipHv")?.querySelector(".thumb-wrap"); const b = e.getBoundingClientRect(); return { x: Math.round(b.x + b.width / 2), y: Math.round(b.y + b.height / 2) };`);
      send({ type: "mouseMove", x: pt2.x - 3, y: pt2.y }); await sleep(50); send({ type: "mouseMove", x: pt2.x, y: pt2.y });
      c.plain = (await js(CLIP_SAMPLE("clipHv", 2500))).filter((x) => x.k);
      send({ type: "mouseMove", x: 700, y: 4 }); await sleep(300);
    } finally { await post("/playlist/state", { videoPaths: [K[0], K[1], K[2]], settings: PS(), name: null }); await dropFixture(c.p); await sleep(300); }
  }, check(c) {
    const v = [], J = JSON.stringify;
    if (!c.p) return ["couldn't import the 1280×720 fixture"];
    if (!c.full) v.push("the full clip never played before the hover (see clip:shortToFull)");
    if (!c.hover) return [...v, "no card to hover"];
    const h = clipSwap(c.hover, isClip, (k) => k === "real");
    if (!h.swapped) v.push(`hovered: the real file never took over from the clip ${J(h)}`);
    else if (!swapOk(h)) v.push(`hovered: the hand-over to the real file wasn't seamless ${J(h)}`);
    const most = Math.max(...c.hover.map((x) => x.real));
    if (most !== 1) v.push(`hovered: ${most} videos played a real file at once (only the hovered card loads one)`);
    const u = clipSwap(c.unhover, (k) => k === "real", isClip);
    if (!u.swapped) v.push(`unhovered: the clip never took back over ${J(u)}`);
    else if (!swapOk(u)) v.push(`unhovered: the hand-back to the clip wasn't seamless ${J(u)}`);
    if (c.left) v.push(`unhovered: ${c.left} videos still hold the real file (src not dropped)`);
    if (!c.plain.length || c.plain.some((x) => x.k !== "real")) v.push(`setting off, hovered: expected the real file straight away, got ${J([...new Set(c.plain.map((x) => x.k))])}`);
    return v;
  } };

// "Smooth window animations" off (:root.no-motion, useMotion() false): a hover swaps the card's clip for the real file at
// once and an unhover swaps the clip back (components/PreviewPlayer.tsx, a plain swap). The swap removes the video under the
// pointer; a leave before the browser re-aims the hover at the new one went to the removed node, which React can't map to
// the card, so the card stayed "hovered" on its real file (a pointer brushing across cards left them all on their 1080p-4K
// files). Rounds: brushed past (out 40 ms after in), out the moment the real file shows, out after a pause — each must end
// on the clip with no real file left. Nothing has to be seamless here.
C["clip:hoverHandoffNoMotion"] = { states: ["single"], noSwitch: true,
  async pre(c) {
    c.p = await clipFixture("clipHvOff", 30);
    if (!c.p) return;
    await post("/playlist/state", { videoPaths: [K[0], c.p], settings: PS(), name: null });
    await post("/settings", { ...(await getSettings()), previewNotHovered: ["gif", "video", "image"], videoPreviewQuality: "mid", morphs: false });
  },
  async run(c) {
    if (!c.p) return;
    const send = (e) => win.webContents.sendInputEvent(e);
    const kindNow = async () => (await js(CLIP_SAMPLE("clipHvOff", 1))).pop()?.k ?? null;
    const reals = () => js(`[...document.querySelectorAll("video")].filter((x) => (x.getAttribute("src") || "").includes("/media?")).length`);
    try {
      c.noMotion = await js(`document.documentElement.classList.contains("no-motion")`);
      // the full clip first: nothing is left asking for a better one when the fixture goes (a 404 then)
      c.full = await waitFor(async () => isFull(await kindNow()), 30000, 300);
      const pt = await ui(`const e = m.card("clipHvOff")?.querySelector(".thumb-wrap"); if (!e) return null; e.scrollIntoView({ block: "center" }); await m.sleep(300); const b = e.getBoundingClientRect(); return { x: Math.round(b.x + b.width / 2), y: Math.round(b.y + b.height / 2) };`);
      if (!pt) return;
      c.rounds = [];
      for (const how of ["brushed past", "out at once", "out after a pause"]) {
        await sleep(800);
        send({ type: "mouseMove", x: pt.x - 3, y: pt.y }); send({ type: "mouseMove", x: pt.x, y: pt.y });
        let real = null;
        if (how === "brushed past") await sleep(40);
        else { real = await waitFor(async () => (await kindNow()) === "real", 5000, 20); if (how === "out after a pause") await sleep(800); }
        send({ type: "mouseMove", x: 700, y: 4 });
        const back = await waitFor(async () => isClip(await kindNow()) && (await reals()) === 0, 4000, 100);
        c.rounds.push({ how, real, back, after: await kindNow(), reals: await reals() });
      }
    } finally {
      send({ type: "mouseMove", x: 700, y: 4 });
      await post("/settings", { ...(await getSettings()), morphs: true });
      await post("/playlist/state", { videoPaths: [K[0], K[1], K[2]], settings: PS(), name: null }); await dropFixture(c.p); await sleep(300);
    }
  }, check(c) {
    const v = [], J = JSON.stringify;
    if (!c.p) return ["couldn't import the 1280×720 fixture"];
    if (!c.noMotion) return ["motion never went off (:root.no-motion) — proved nothing"];
    if (!c.full) return ["the card never played its full clip before the hover — proved nothing"];
    if (!c.rounds?.length) return ["no card to hover"];
    for (const r of c.rounds) {
      if (r.real === false) v.push(`${r.how}: the real file never took over`);
      if (!r.back) v.push(`${r.how}: the card never went back to its clip (shows ${J(r.after)}, ${r.reals} videos on a real file)`);
    }
    return v;
  } };

// A gif preview that goes out of sight and comes back goes on from a later frame, never from frame 0 and never fetched
// again, even after a garbage collection while it was away (components/MotionThumb.tsx keepHidden): k1's card on an
// unhover + re-hover, and playing unhovered ("Not hovered": GIF first) scrolled away and back, the window inactive and active again, and
// another tab and back. Out of sight, Chromium decodes none of its frames (counted in a trace: the gating that keeps a
// backgrounded window's gifs from draining the decode threads). k1.gif (test-ui-matrix.sh) codes its frame index in its
// colour: r = 40 + 4·i, g = 200 − 3·i, b = 90, 48 frames at 8 fps.
// The pixel at k1's card's centre, or (`strip`) at the left end of its name strip, from a screenshot: null = not on screen
async function k1Pixel(strip = false) {
  const p = await ui(`const e = m.card("k1")?.querySelector(".thumb-wrap"); if (!e) return null; const b = e.getBoundingClientRect();
    return b.width > 8 && b.top >= 0 && b.bottom <= innerHeight ? { x: Math.round(${strip ? "b.x + 6" : "b.x + b.width / 2"}), y: Math.round(${strip ? "b.bottom - 22" : "b.y + b.height / 2"}) } : null;`);
  if (!p) return null;
  const img = await win.webContents.capturePage({ x: p.x - 2, y: p.y - 2, width: 4, height: 4 });
  const s = img.getSize(), px = img.toBitmap(), i = ((s.height >> 1) * s.width + (s.width >> 1)) * 4;
  return [px[i + 2], px[i + 1], px[i]]; // the bitmap is BGRA
}
// the k1.gif frame k1's card shows now: null = not on screen, -1 = not a k1.gif frame
async function k1Frame() {
  const c = await k1Pixel();
  if (!c) return null;
  const f = Math.round((c[0] - 40) / 4);
  return f >= 0 && f < 48 && Math.abs(c[2] - 90) <= 8 && Math.abs(c[1] - (200 - 3 * f)) <= 10 ? f : -1;
}
C["appear:gifResume"] = { states: ["single"], noSwitch: true,
  // k1 only on its card: the playlist bar's copy would share its decodes
  async pre() { await post("/playlist/state", { videoPaths: [K[1], K[2], K[3]], settings: PS(), name: null }); },
  async run(c) {
    const send = (e) => win.webContents.sendInputEvent(e);
    const frame = k1Frame;
    // wait for k1 to play into frames [lo, hi] (far from both the loop's start and its wrap)
    const playTo = async (lo, hi) => { let f = null; await waitFor(async () => { f = await frame(); return f >= lo && f <= hi; }, 9000, 60); return f; };
    // Chromium's own image decodes over `ms`, with a full garbage collection in the page in it when `collect` (Chromium
    // resets a gif's animation once no <img> of it is left, and an unmounted one goes at the next GC, whenever that
    // runs). The trace comes as JSON events over the page's DevTools session: contentTracing writes only Perfetto
    // protobuf (Electron ≥ 45).
    const decodesDuring = async (ms, collect) => {
      const d = win.webContents.debugger, events = [];
      let complete; const done = new Promise((res) => { complete = res; });
      const onMsg = (_e, method, params) => {
        if (method === "Tracing.dataCollected") events.push(...params.value);
        else if (method === "Tracing.tracingComplete") complete();
      };
      d.attach("1.3"); d.on("message", onMsg);
      try {
        await d.sendCommand("Tracing.start", { transferMode: "ReportEvents",
          traceConfig: { includedCategories: ["blink", "cc", "disabled-by-default-devtools.timeline"], excludedCategories: ["*"] } });
        if (collect) { await sleep(300); await d.sendCommand("HeapProfiler.collectGarbage"); await sleep(ms - 300); } else await sleep(ms);
        await d.sendCommand("Tracing.end");
        await Promise.race([done, sleep(10000)]);
      } finally { d.removeListener("message", onMsg); d.detach(); }
      return events.filter((e) => e.name === "ImageFrameGenerator::decode" && e.ph !== "E").length;
    };
    // one out-of-sight round: k1 playing mid-loop → hidden (decodes counted) → shown → the frame it shows
    // (fetched: the gif's requests that reached the network stack — a memory-cache hit never does)
    const round = async (hide, show) => {
      const before = await playTo(6, 18);
      const h0 = httpLog.length;
      await hide();
      const decodes = await decodesDuring(1500, true);
      await show();
      await sleep(250);
      const after = await frame();
      return { before, decodes, after, fetched: httpLog.slice(h0).filter((r) => r.url.includes("/anim")).length };
    };
    const card = await ui(`const e = m.card("k1")?.querySelector(".thumb-wrap"); if (!e) return null; e.scrollIntoView({ block: "center" }); await m.sleep(200);
      const b = e.getBoundingClientRect(); return { x: Math.round(b.x + b.width / 2), y: Math.round(b.y + b.height / 2) };`);
    c.card = !!card;
    if (!card) return;
    const hover = async () => { send({ type: "mouseMove", x: card.x - 3, y: card.y }); await sleep(40); send({ type: "mouseMove", x: card.x, y: card.y }); };
    const away = async () => { send({ type: "mouseMove", x: 700, y: 4 }); };
    // the default (gifs animate on hover only): unhover, re-hover
    await hover();
    c.playing = await decodesDuring(1500); // the counter's own check: an animating gif decodes ~12 frames in 1.5 s
    c.hover = await round(away, hover);
    await away();
    await ui(`m.tab("Settings"); for (let i = 0; i < 40 && !m.row("Not hovered"); i++) await m.sleep(100);
      await m.order("Not hovered", ["gif", "image", "video"]); await m.sleep(300); m.tab("Library"); await m.sleep(400);`);
    c.saved = await waitFor(async () => (await getSettings()).previewNotHovered?.[0] === "gif", 4000, 100);
    c.scroll = await round(
      () => ui(`const g = document.querySelector(".card.lib").parentElement; const sp = document.createElement("div"); sp.id = "mx-spacer"; sp.style.height = "4000px"; g.before(sp); await m.sleep(100);`),
      () => ui(`document.getElementById("mx-spacer")?.remove(); await m.sleep(50);`));
    c.blur = await round(
      () => js(`document.hasFocus = () => false; window.dispatchEvent(new Event("blur")); true`),
      () => js(`delete document.hasFocus; window.dispatchEvent(new Event("focus")); true`));
    c.tab = await round(() => ui(`m.tab("Settings"); await m.sleep(50);`), () => ui(`m.tab("Library"); await m.sleep(50);`));
  }, check(c) {
    const v = [], J = JSON.stringify;
    if (!c.card) return ["no k1 card on screen"];
    if (!(c.playing >= 6)) v.push(`k1 hovered: the trace counted ${c.playing} gif decodes in 1.5 s (≥ 6 expected at 8 fps) — the hidden counts prove nothing`);
    if (!c.saved) v.push("putting GIF first in Not hovered wasn't saved");
    for (const [n, r] of [["unhover → re-hover", c.hover], ["scrolled away → back", c.scroll], ["window inactive → active", c.blur], ["another tab → back", c.tab]]) {
      if (!r) { v.push(`${n}: never ran`); continue; }
      if (!(r.before >= 6)) { v.push(`${n}: k1 never played into frames 6-18 before going out of sight (${J(r)}) — proved nothing`); continue; }
      if (!(r.after >= 6)) v.push(`${n}: k1 came back at frame ${r.after}, from ${r.before} — it restarted (a later frame than 0 expected) ${J(r)}`);
      if (r.decodes > 2) v.push(`${n}: ${r.decodes} gif decodes while out of sight (none expected) ${J(r)}`);
      if (r.fetched) v.push(`${n}: k1's gif was fetched again ${r.fetched}× (its <img> left the page) ${J(r)}`);
    }
    return v;
  } };

// "Play GIF previews as videos" (components/MotionThumb.tsx, the gif's clip from Web/ClipStore.cs): k1 playing unhovered
// ("Not hovered": GIF first). Its Settings row on: Settings' preview card and then the Library's go from the gif to a <video>
// of it with the gif on every frame until the video has one (never neither); the window inactive pauses the video on the
// frame it shows (its time and the picture hold, and the name strip over it stays as it was) and active again it goes on from
// that time, not from 0; off: the gif is back on the next frame. Per-frame samples of what the card shows.
const GV_SAMPLE = (ms, find = "card") => `(() => new Promise((res) => { const m = window.__mx, out = [], t0 = performance.now();
  const step = () => { const w = m.${find}("k1")?.querySelector(".thumb-wrap"), v = w?.querySelector("video.thumb.anim[data-gif]");
    const g = w && [...w.querySelectorAll("img.thumb.anim")].find((i) => getComputedStyle(i).visibility !== "hidden" && i.complete && i.naturalWidth > 0);
    // the video counts once it has a frame AND is painted (a hidden one is a blank card to the eye)
    const vs = v && getComputedStyle(v), vSeen = !!v && v.readyState >= 2 && vs.visibility !== "hidden" && vs.display !== "none" && +vs.opacity > 0.05;
    // a frame before the tab's page shows has no k1 card to judge: left out
    if (w) out.push({ t: +(performance.now() - t0).toFixed(1), gif: !!g, vid: vSeen, ct: v ? +v.currentTime.toFixed(3) : null, p: v ? v.paused : null });
    if (performance.now() - t0 < ${ms}) requestAnimationFrame(step); else res(out); };
  requestAnimationFrame(step); }))()`;
const gvBlank = (sm) => sm.filter((x) => !x.gif && !x.vid).length;
const GV_NOW = `(() => { const v = window.__mx.card("k1")?.querySelector(".thumb-wrap video.thumb.anim[data-gif]");
  return v ? { ct: +v.currentTime.toFixed(3), p: v.paused, rs: v.readyState } : null; })()`;
C["appear:gifVideo"] = { states: ["single"], noSwitch: true,
  async pre() {
    await post("/playlist/state", { videoPaths: [K[1], K[2], K[3]], settings: PS(), name: null });
    await post("/settings", { previewNotHovered: ["gif", "image", "video"], gifPreviewsAsVideo: false });
  },
  async run(c) {

    c.card = !!(await ui(`const e = m.card("k1")?.querySelector(".thumb-wrap"); if (!e) return false; e.scrollIntoView({ block: "center" }); await m.sleep(300); return true;`));
    if (!c.card) return;
    c.offGif = await waitFor(async () => { const s = await js(GV_SAMPLE(50)); return s.every((x) => x.gif && !x.vid); }, 8000, 150);
    // for the record (no check): the name strip off, as the window goes inactive (the gif hides, the still shows)
    await waitFor(async () => { const f = await k1Frame(); return f >= 10 && f <= 18; }, 9000, 60);
    c.offStrip = [await k1Pixel(true)];
    await js(`document.hasFocus = () => false; window.dispatchEvent(new Event("blur")); true`);
    await sleep(300);
    c.offStrip.push(await k1Pixel(true));
    await js(`delete document.hasFocus; window.dispatchEvent(new Event("focus")); true`);
    await sleep(300);
    // live, where it changes: its row, beside Settings' card preview (the real cards, components/CardPreview.tsx, found by
    // m.previewCard: m.card reads the Library's grid only): every frame from the click on, then the Library's k1 card from
    // the frame the tab shows
    const L = JSON.stringify("Play GIF previews as videos");
    const toggle = (ms) => ui(`m.tab("Settings"); for (let i = 0; i < 50 && !m.row(${L}); i++) await m.sleep(100);
      m.row(${L}).scrollIntoView({ block: "center" });
      const gifUp = () => [...(m.previewCard("k1")?.querySelectorAll("img.thumb.anim") ?? [])].some((i) => getComputedStyle(i).visibility !== "hidden" && i.complete && i.naturalWidth > 0);
      const vidUp = () => { const v = m.previewCard("k1")?.querySelector("video.thumb.anim[data-gif]"); return !!v && v.readyState >= 2 && getComputedStyle(v).visibility !== "hidden"; };
      for (let i = 0; i < 80 && !gifUp() && !vidUp(); i++) await m.sleep(100);
      await m.sleep(300);
      const p = ${GV_SAMPLE(ms, "previewCard")}; await m.sleep(150); m.click(m.input(${L}), ${L}); return await p;`);
    const toLibrary = (ms) => ui(`m.tab("Library"); return await ${GV_SAMPLE(ms)};`);
    c.pvOn = await toggle(6000);
    c.rowSaved = await waitFor(async () => (await getSettings()).gifPreviewsAsVideo === true, 4000, 100);
    c.on = await toLibrary(6000);
    c.playing = await waitFor(async () => { const a = await js(GV_NOW); await sleep(300); const b = await js(GV_NOW); return !!a && !!b && !b.p && b.ct !== a.ct; }, 8000, 100);
    // the window inactive mid-loop: held on its frame; active again: on from there
    // frames 10-18: far from frame 0 (what a still would show: its strip ≥ 24 levels off) and from the loop's wrap
    c.mid = await waitFor(async () => { const f = await k1Frame(); return f >= 10 && f <= 18; }, 9000, 60);
    c.stripActive = await k1Pixel(true);
    await js(`document.hasFocus = () => false; window.dispatchEvent(new Event("blur")); true`);
    await sleep(150);
    c.blur0 = { ...(await js(GV_NOW)), frame: await k1Frame() };
    await sleep(1500);
    c.blur1 = { ...(await js(GV_NOW)), frame: await k1Frame() };
    c.stripInactive = await k1Pixel(true);
    await js(`delete document.hasFocus; window.dispatchEvent(new Event("focus")); true`);
    await sleep(400);
    c.focus = await js(GV_NOW);
    // off: the gif on the next frame, in the preview, then on the Library's card from its first frame
    c.pvOff = await toggle(1500);
    c.rowOff = await waitFor(async () => (await getSettings()).gifPreviewsAsVideo === false, 4000, 100);
    c.off = await toLibrary(1500);
    await post("/settings", { previewNotHovered: ["image", "gif", "video"] });
  }, check(c) {
    const v = [], J = JSON.stringify;
    if (!c.card) return ["no k1 card on screen"];
    // for the record: the name strip as the window goes inactive, off (the still replaces the gif) and on (the video holds)
    console.log(`appear:gifVideo strip: off ${J(c.offStrip)}, on ${J([c.stripActive, c.stripInactive])}; paused ${J([c.blur0, c.blur1])}, resumed ${J(c.focus)}`);
    if (!c.offGif) v.push("off: k1's card never showed its gif alone");
    if (!c.rowSaved || !c.rowOff) v.push(`the Settings row "Play GIF previews as videos" didn't save it (on ${c.rowSaved}, off ${c.rowOff})`);
    // on: the gif on every frame until the video's first, then the video alone; never neither
    for (const [n, sm] of [["on, Settings' preview card", c.pvOn], ["on, the Library's card", c.on]]) {
      const at = sm.findIndex((x) => x.vid);
      if (at < 0) { v.push(`${n}: never showed a video of its gif in 6 s (${J(sm.slice(-3))})`); continue; }
      if (!sm.slice(0, at).every((x) => x.gif)) v.push(`${n}: the gif wasn't there on every frame before the video's first (${J(sm.slice(0, at).filter((x) => !x.gif).slice(0, 3))})`);
      if (gvBlank(sm)) v.push(`${n}: ${gvBlank(sm)} frame(s) with neither the gif nor the video ${J(sm.filter((x) => !x.gif && !x.vid).slice(0, 3))}`);
      if (sm.slice(at + 10).some((x) => x.gif)) v.push(`${n}: the gif stayed shown under the playing video`);
    }
    if (!c.pvOn?.[0]?.gif || c.pvOn[0].vid) v.push(`on, Settings' preview card: it didn't start on its gif alone (${J(c.pvOn?.[0])}) — proved nothing`);
    if (!c.playing) v.push("on: the gif's video never played");
    const b0 = c.blur0, b1 = c.blur1;
    if (!b0?.p || !b1?.p) v.push(`inactive: the video didn't pause (${J([b0, b1])})`);
    else {
      if (b1.ct !== b0.ct) v.push(`inactive: its time moved while paused ${b0.ct} → ${b1.ct}`);
      if (!(b0.frame >= 0) || b1.frame !== b0.frame) v.push(`inactive: the picture changed while paused (frame ${b0.frame} → ${b1.frame})`);
      if (!(b0.ct > 0.5)) v.push(`inactive: paused at ${b0.ct} s, not mid-loop — proved nothing`);
    }
    if (!c.mid) v.push("the video never played into frames 10-18 — the pause proved nothing");
    // the frame or two it played between the two reads moves the strip by ≤ 5 levels (60 % of 4 per frame)
    if (!c.stripActive || !c.stripInactive || c.stripActive.some((x, i) => Math.abs(x - c.stripInactive[i]) > 6))
      v.push(`inactive: the name strip changed ${J(c.stripActive)} → ${J(c.stripInactive)}`);
    const f = c.focus;
    if (!f || f.p) v.push(`active again: the video didn't play on (${J(f)})`);
    else if (!(f.ct > b1.ct && f.ct - b1.ct < 0.8)) v.push(`active again: at ${f.ct} s, not on from ${b1.ct} s (restarted or jumped)`);
    // off: the video goes and the gif is there from the same frame on; the Library's card shows its gif from its first frame
    if (!c.pvOff?.[0]?.vid) v.push(`off, Settings' preview card: no video before the click (${J(c.pvOff?.[0])}) — proved nothing`);
    const offAt = c.pvOff.findIndex((x) => !x.vid);
    if (offAt < 0) v.push("off, Settings' preview card: the video never went");
    else if (!c.pvOff.slice(offAt).every((x) => x.gif)) v.push(`off, Settings' preview card: the gif wasn't back on every frame after the video went (${J(c.pvOff.slice(offAt).filter((x) => !x.gif).slice(0, 3))})`);
    if (gvBlank(c.pvOff)) v.push(`off, Settings' preview card: ${gvBlank(c.pvOff)} frame(s) with neither`);
    if (c.off.length < 20 || c.on.length < 20) v.push(`the Library's k1 card on ${c.off.length} / ${c.on.length} sampled frames — proved nothing`);
    if (c.off.some((x) => x.vid || !x.gif)) v.push(`off, the Library's card: not its gif alone on every frame (${J(c.off.filter((x) => x.vid || !x.gif).slice(0, 3))})`);
    return v;
  } };

// --- Settings → Auto-Mute, against the stack's PRIVATE audio server (test-ui-matrix.sh: its own PulseAudio at
// $XDG_RUNTIME_DIR/pulse/native with one null sink `mx_null`, no device): the backend's AudioMonitor (pactl subscribe +
// parec) and these synthetic streams only ever meet there — the desktop's own audio server is never seen or touched.
const PULSE = E.LIASCAPE_PULSE === "1";
let TONE = null;
const tones = new Set();
function toneWav() { // 12 s of a 440 Hz sine at −12 dBFS, mono 48 kHz (bounded; written once)
  if (TONE) return TONE;
  const sr = 48000, n = sr * 12, b = Buffer.alloc(44 + n * 2);
  b.write("RIFF", 0); b.writeUInt32LE(36 + n * 2, 4); b.write("WAVE", 8); b.write("fmt ", 12); b.writeUInt32LE(16, 16); b.writeUInt16LE(1, 20); b.writeUInt16LE(1, 22);
  b.writeUInt32LE(sr, 24); b.writeUInt32LE(sr * 2, 28); b.writeUInt16LE(2, 32); b.writeUInt16LE(16, 34); b.write("data", 36); b.writeUInt32LE(n * 2, 40);
  for (let i = 0; i < n; i++) b.writeInt16LE(Math.round(8200 * Math.sin(2 * Math.PI * 440 * i / sr)), 44 + i * 2);
  TONE = path.join(OUT, "tone.wav"); fs.writeFileSync(TONE, b); return TONE;
}
// a synthetic stream into the private null sink for `ms` (≤ 12 s); `name` = its application.name
function tone(ms, name) {
  const p = cp.spawn("paplay", ["--device=mx_null", ...(name ? [`--property=application.name=${name}`] : []), toneWav()], { stdio: "ignore" });
  tones.add(p);
  const t = setTimeout(() => p.kill("SIGTERM"), ms);
  p.on("exit", () => { clearTimeout(t); tones.delete(p); });
  p.on("error", () => { clearTimeout(t); tones.delete(p); });
  return p;
}
async function stopTones() { for (const p of tones) p.kill("SIGTERM"); await waitFor(() => tones.size === 0, 3000, 50); }
// a source's mute: AudioMonitor's and the user's slot, or the in-player Signal's (`gain.automute`, LIASCAPE_MATRIX_AUTOMUTE=signal)
const AM_SIGNAL = E.LIASCAPE_MATRIX_AUTOMUTE === "signal";
const amLevel = (n) => Math.min(n.gain?.mute ?? 0, n.gain?.automute ?? 0);
const muteOf = (st) => sourcesOf(st).map(([id, n]) => `${id}(${TITLE(n.path)}) ${Math.round(amLevel(n))}`);
const allMuted = (st, want) => { const s = sourcesOf(st); return s.length > 0 && s.every(([, n]) => near(amLevel(n), want ? -96 : 0, 0.5)); };
const muteNow = async (want) => allMuted(await ctl.call("state"), want);
// the backend's stream watch is up: its `pactl subscribe` is a client of the private server (besides this check's own pactl)
async function amReady() {
  if (AM_SIGNAL) return waitFor(async () => (await ctl.call("state")).graph.player?.automute === true, 5000, 100);
  return waitFor(() => new Promise((res) => cp.execFile("pactl", ["list", "clients"], { timeout: 2000 }, (err, out) =>
    res(!err && (String(out).match(/application\.process\.binary = "pactl"/g) || []).length >= 2))), 5000, 100);
}
const amEnable = settingsTab(`m.setCheck(m.input("Mute when other apps play audio"), true, "auto-mute"); await m.sleep(400);`);
const amSkip = (c) => (PULSE ? false : (c.skip = "no private audio server (pulseaudio) for this stack"));
const amReadyCheck = (c) => (c.ready ? [] : ["auto-mute's stream watch (pactl subscribe) never connected to the stack's audio server"]);
// a stream plays: every live source mutes (ramped, while paused too); it ends: after the unmute delay (2 s) they unmute
// — unless the user muted (then they stay muted)
C["autoMute:tone"] = { states: ["single", "playlist", "effect", "pending", "paused", "pausedEffect", "muted", "noOutput"], async run(c) {
    if (amSkip(c)) return;
    await ui(amEnable); c.ready = await amReady();
    const t0 = Date.now(); tone(3000);
    c.mutedMs = (await waitFor(() => muteNow(true), 3000, 40)) ? Date.now() - t0 : null;
    c.during = await ctl.call("state");
    await waitFor(() => tones.size === 0, 5000, 50); const t1 = Date.now();
    if (c.exp.muted) { await sleep(3000); return; } // user-muted: it must STAY muted past the unmute delay (the oracle)
    c.unmutedMs = (await waitFor(() => muteNow(false), 5000, 50)) ? Date.now() - t1 : null;
  }, check(c) {
    const v = [...amReadyCheck(c)];
    if (c.mutedMs == null) v.push(`a stream played 3 s but the wallpaper wasn't auto-muted: ${JSON.stringify(muteOf(c.during))}`);
    if (!c.exp.muted && c.unmutedMs == null) v.push("the stream ended but the wallpaper stayed muted > 5 s (unmute delay 2 s)");
    if (c.after.s.autoMute !== true) v.push("autoMute not saved on");
    return v;
  } };
// auto-muted, then next: B comes up muted while the stream still plays; the stream ends → both unmute
C["autoMute:tone+next"] = { states: ["single", "playlist", "effect", "pending"], switch: true, async run(c) {
    if (amSkip(c)) return;
    await ui(amEnable); c.ready = await amReady();
    tone(10000); c.muted1 = await waitFor(() => muteNow(true), 3000, 40);
    await cliStep(c, "next"); await sleep(400); await waitSettled(8000);
    c.during = await ctl.call("state"); c.duringTone = tones.size > 0;
    await stopTones();
    c.unmuted = await waitFor(() => muteNow(false), 5000, 50);
  }, check(c) {
    const v = [...amReadyCheck(c), ...stayed(c, "next")];
    if (!c.muted1) v.push("not auto-muted before the next");
    if (!c.duringTone) v.push("the 10 s stream ended before the switch settled");
    else if (!allMuted(c.during, true)) v.push(`after next, the stream still playing: ${JSON.stringify(muteOf(c.during))} — not all muted`);
    if (!c.unmuted) v.push("the stream ended but the wallpaper stayed muted > 5 s");
    return v;
  } };
// toggle-mute ×3 around an auto-mute: auto-muted → the keybind unmutes now (the stream still plays) → mutes (user)
// → the stream ends and the unmute delay passes: STILL muted (the user's) → the keybind unmutes
C["seq:autoMute+toggleMute×3"] = { states: ["single", "playlist"], async run(c) {
    if (amSkip(c)) return;
    await ui(amEnable); c.ready = await amReady();
    tone(12000); c.s = [];
    c.s.push(["auto-muted by the stream", await waitFor(() => muteNow(true), 3000, 40)]);
    await cliStep(c, "toggle-mute"); c.s.push(["toggle-mute while auto-muted: unmuted now", await waitFor(() => muteNow(false), 2000, 40)]);
    await cliStep(c, "toggle-mute"); c.s.push(["toggle-mute again: muted (the user's)", (await waitFor(() => muteNow(true), 2000, 40)) && userMuted()]);
    c.s.push(["the stream still played through all that", tones.size > 0]);
    await stopTones(); await sleep(3000);
    c.s.push(["the stream ended + the unmute delay: still muted (user)", await muteNow(true)]);
    await cliStep(c, "toggle-mute"); c.s.push(["toggle-mute: unmuted", await waitFor(() => muteNow(false), 2000, 40)]);
  }, exp: { muted: false }, check: (c) => [...amReadyCheck(c), ...c.s.filter(([, ok]) => !ok).map(([what]) => `not: ${what}`)] };
// auto-muted, then auto-mute switched off in Settings: unmuted at once, the stream still playing
C["autoMute:offWhileMuted"] = { states: ["single", "effect", "pending"], async run(c) {
    if (amSkip(c)) return;
    await ui(amEnable); c.ready = await amReady();
    tone(10000); c.muted1 = await waitFor(() => muteNow(true), 3000, 40);
    const t = Date.now(); await ui(`m.setCheck(m.input("Mute when other apps play audio"), false, "auto-mute");`);
    c.unmutedMs = (await waitFor(() => muteNow(false), 3000, 40)) ? Date.now() - t : null; c.duringTone = tones.size > 0;
  }, check(c) {
    const v = [...amReadyCheck(c)];
    if (!c.muted1) v.push("not auto-muted by the stream");
    if (c.unmutedMs == null) v.push("auto-mute switched off while muted: still muted 3 s later");
    else if (!c.duringTone) v.push("(the stream had ended — not proven while it plays)");
    if (c.after.s.autoMute !== false) v.push("autoMute not saved off");
    return v;
  } };
// a user's stream calling itself mpv (application.name mpv) is heard: both engines tell the player's own streams apart by
// ownership, never by name (the player's own: the adapter IT § "auto-mute never hears our own switches")
C["autoMute:mpvStream"] = { states: ["single"], async run(c) {
    if (amSkip(c)) return;
    await ui(amEnable); c.ready = await amReady();
    tone(2500, "mpv"); const stop = sampler(c, 40); await waitFor(() => tones.size === 0, 5000, 50); await stop();
    c.unmuted = await waitFor(() => muteNow(false), 5000, 50); // past the unmute delay: the oracle's end state is unmuted
  }, check(c) { const m = c.samples.filter(({ st }) => sourcesOf(st).some(([, n]) => amLevel(n) < -1));
    return [...amReadyCheck(c), ...(m.length ? [] : [`a stream named mpv never auto-muted (${AM_SIGNAL ? "the Signal" : "AudioMonitor"})`]),
      ...(c.unmuted ? [] : ["the stream named mpv ended but the wallpaper stayed muted > 5 s"])]; } };
// "Only mute for media players": a fake MPRIS player on the player's private session bus (app/shell/matrix-mpris-cells.js)
for (const [n, cell] of Object.entries(require("./matrix-mpris-cells")({ ctl, waitFor, sleep, ui, tone, tones, stopTones, sampler, muteNow, sourcesOf, amLevel, amReady, amSkip, amReadyCheck, settingsTab, AM_SIGNAL }))) C[`autoMute:mpris:${n}`] = cell;
C["seq:autoMute+threshold+tone+thresholdBack"] = { states: ["single"], async run(c) {
    if (amSkip(c)) return;
    await ui(settingsTab(`m.setCheck(m.input("Mute when other apps play audio"), true, "auto-mute"); await m.sleep(400); m.setValue(m.input("Ignore sounds below (dB)"), -6, "min level"); await m.sleep(400);`));
    await sleep(500); c.ready = await amReady();
    tone(9000); const stop = sampler(c, 40); await sleep(2500); await stop();
    const t = Date.now(); await ui(`m.setValue(m.input("Ignore sounds below (dB)"), -70, "min level");`);
    c.mutedMs = (await waitFor(() => muteNow(true), 4000, 40)) ? Date.now() - t : null; c.duringTone = tones.size > 0;
    await stopTones(); await waitFor(() => muteNow(false), 5000, 50);
  }, check(c) {
    const v = [...amReadyCheck(c)];
    const m = c.samples.filter(({ st }) => sourcesOf(st).some(([, n]) => amLevel(n) < -1));
    if (m.length) v.push(`a −12 dBFS stream under a −6 dB threshold auto-muted (${m.length}/${c.samples.length} samples)`);
    if (c.mutedMs == null) v.push(`the threshold back to −70 while the stream plays: not muted within 4 s${c.duringTone ? "" : " (the stream had ended)"}`);
    if (c.after.s.autoMuteMinLevelDb !== -70) v.push(`autoMuteMinLevelDb ${c.after.s.autoMuteMinLevelDb}`);
    return v;
  } };
// Mute after 1500 ms: not muted 0.8 s into a stream, muted by 4 s
C["autoMute:delay"] = { states: ["single"], async run(c) {
    if (amSkip(c)) return;
    await ui(settingsTab(`m.setCheck(m.input("Mute when other apps play audio"), true, "auto-mute"); await m.sleep(400); m.setValue(m.input("Fade out after (ms)"), 1500, "delay"); await m.sleep(400);`));
    await sleep(500); c.ready = await amReady();
    const t0 = Date.now(); tone(6000); await sleep(800); c.early = await muteNow(true);
    c.mutedMs = (await waitFor(() => muteNow(true), 3500, 40)) ? Date.now() - t0 : null;
    await stopTones(); await waitFor(() => muteNow(false), 5000, 50);
  }, check(c) {
    const v = [...amReadyCheck(c)];
    if (c.early) v.push("muted 0.8 s into the stream with a 1500 ms mute delay");
    if (c.mutedMs == null) v.push("not muted 4.3 s into the stream (mute delay 1500 ms)");
    if (c.after.s.autoMuteDelayMs !== 1500) v.push(`autoMuteDelayMs ${c.after.s.autoMuteDelayMs}`);
    return v;
  } };
// Unmute after 4000 ms (default 2000): still muted 3 s after the stream ended, unmuted by 8 s
C["autoMute:unmuteDelay"] = { states: ["single"], async run(c) {
    if (amSkip(c)) return;
    await ui(settingsTab(`m.setCheck(m.input("Mute when other apps play audio"), true, "auto-mute"); await m.sleep(400); m.setValue(m.input("Come back after (ms)"), 4000, "unmute delay"); await m.sleep(400);`));
    await sleep(500); c.ready = await amReady();
    tone(10000); c.muted1 = await waitFor(() => muteNow(true), 4000, 40); // muted (under load the watch can take > 2 s)
    await stopTones(); const t1 = Date.now(); // the stream ends here
    await sleep(3000); c.at3 = await muteNow(true);
    c.unmutedMs = (await waitFor(() => muteNow(false), 5000, 50)) ? Date.now() - t1 : null;
  }, check(c) {
    const v = [...amReadyCheck(c)];
    if (!c.muted1) v.push("not auto-muted by the stream");
    if (!c.at3) v.push("unmuted < 3 s after the stream ended with a 4000 ms unmute delay");
    if (c.unmutedMs == null) v.push("still muted 8 s after the stream ended (unmute delay 4000 ms)");
    if (c.after.s.autoUnmuteDelayMs !== 4000) v.push(`autoUnmuteDelayMs ${c.after.s.autoUnmuteDelayMs}`);
    return v;
  } };

// --- the order a shuffle plays. Contract (the player's program, docs/player/modules/programs.md): each CYCLE plays
// every item of the playlist once, in a fresh random order; a new cycle never starts with the item the last one ended
// on (no immediate repeat); turning Shuffle on mid-session keeps what plays and plays the REST once (in random order)
// before the first full cycle; previous walks back through what actually played. Sequential = the playlist bar's order.
const plSeg = (label) => `${plOpen} m.click(m.byText(".pl-modal .seg-opt", ${JSON.stringify(label)}), ${JSON.stringify(label)}); ${plClose}`;
// `n` next keybinds, each settled: the item each one put on screen
async function nexts(c, n, a = "next") {
  const out = [];
  for (let i = 0; i < n; i++) { await cliStep(c, a); await sleep(300); await waitSettled(8000); out.push((await http("GET", "/current")).json?.path ?? null); }
  return out;
}
// `plays` split at `cuts` (index of each cycle's first play) → every cycle a permutation of `items` (the last may be
// partial: no item twice), no item twice in a row
function shuffleOrder(plays, items, first = 0) {
  const v = [], T = (l) => JSON.stringify(l.map(TITLE));
  for (let i = 1; i < plays.length; i++) if (plays[i] === plays[i - 1]) v.push(`${TITLE(plays[i])} played twice in a row (plays ${T(plays)})`);
  for (let at = first; at < plays.length; at += items.length) {
    const cyc = plays.slice(at, at + items.length);
    if (new Set(cyc).size !== cyc.length || cyc.some((p) => !items.includes(p))) v.push(`cycle ${T(cyc)} isn't one pass over ${T(items)} (plays ${T(plays)})`);
  }
  return [...new Set(v)];
}
const notPlaylistBarOrder = (plays, playlistBar, first) => {
  const cyc = []; for (let at = first; at + playlistBar.length <= plays.length; at += playlistBar.length) cyc.push(plays.slice(at, at + playlistBar.length));
  return cyc.length >= 3 && cyc.every((x) => JSON.stringify(x) === JSON.stringify(playlistBar)) ? [`shuffle on, but ${cyc.length} cycles all played the playlist bar's order`] : [];
};
// Shuffle chosen in the playlist modal, then Play, then 11 nexts: 12 plays = three full cycles over the 4 clips
C["shuffle:play+next×11"] = { states: ["idle"], switch: true,
  async pre() { await post("/playlist/state", { videoPaths: [K[0], K[1], K[2], K[3]], settings: PS({ transitionDurationMs: 300 }), name: null }); },
  async run(c) {
    await ui(plSeg("Shuffle")); await sleep(500);
    await ui(`m.click(document.querySelector(".play-btn"), "Play");`); await sleep(400); await waitSettled(10000);
    c.plays = [(await http("GET", "/current")).json?.path ?? null, ...(await nexts(c, 11))];
  }, check(c) {
    const playlistBar = [K[0], K[1], K[2], K[3]];
    const v = [...shuffleOrder(c.plays, playlistBar), ...notPlaylistBarOrder(c.plays, playlistBar, 0)];
    if (c.after.ps?.settings?.order !== 1) v.push(`playlist order ${c.after.ps?.settings?.order}, expected 1 (shuffle)`);
    if (JSON.stringify((c.after.ps?.videoPaths || []).map(TITLE)) !== JSON.stringify(playlistBar.map(TITLE))) v.push(`the playlist bar ${JSON.stringify((c.after.ps?.videoPaths || []).map(TITLE))} — shuffling reordered it`);
    return v;
  } };
// the same order contract for the rotation itself: Shuffle + a 2 s interval, Play, 11 interval switches
C["shuffle:rotation"] = { states: ["idle"], switch: true,
  async pre() { await post("/playlist/state", { videoPaths: [K[0], K[1], K[2], K[3]], settings: PS({ transitionDurationMs: 300, intervalSeconds: 2 }), name: null }); },
  async run(c) {
    await ui(plSeg("Shuffle")); await sleep(500);
    const t0 = Date.now();
    await ui(`m.click(document.querySelector(".play-btn"), "Play");`);
    const sched = () => events.filter((e) => e._t >= t0 && e.event === "transition.scheduled");
    c.done = await waitFor(() => sched().length >= 12, 45000, 100);
    c.plays = sched().slice(0, 12).map((e) => e.path);
    await post("/stop"); // the 2 s rotation would go on switching through the snapshot
  }, exp: { paused: false }, check(c) {
    const playlistBar = [K[0], K[1], K[2], K[3]];
    const v = c.done ? [] : [`only ${c.plays.length} switches in 45 s with a 2 s interval`];
    return [...v, ...shuffleOrder(c.plays, playlistBar), ...notPlaylistBarOrder(c.plays, playlistBar, 0)];
  } };
// Shuffle turned on mid-session (playing k1 of k1..k4): the other three once each, then full cycles
C["shuffle:onMidSession"] = { states: ["playlist4"], switch: true, async run(c) {
    await ui(plSeg("Shuffle")); await sleep(500);
    c.plays = [c.before.cur?.path, ...(await nexts(c, 11))];
  }, check(c) {
    const playlistBar = c.before.ps?.videoPaths || [];
    const v = [...shuffleOrder(c.plays, playlistBar, 4)];
    const rest = c.plays.slice(1, playlistBar.length);
    if (new Set(rest).size !== playlistBar.length - 1 || rest.includes(c.plays[0])) v.push(`after Shuffle on, the rest of the cycle ${JSON.stringify(rest.map(TITLE))} isn't the other ${playlistBar.length - 1} items once each`);
    return [...v, ...psKept(c)];
  } };
// Shuffle on, 2 nexts, Sequential, 4 nexts: from where it is, the playlist bar's order (wrapping)
C["shuffle:offMidSession"] = { states: ["playlist4"], switch: true, async run(c) {
    await ui(plSeg("Shuffle")); await sleep(500);
    c.shuffled = await nexts(c, 2);
    await ui(plSeg("Sequential")); await sleep(500);
    c.plays = await nexts(c, 4);
  }, check(c) {
    const playlistBar = c.before.ps?.videoPaths || [], v = [];
    let prev = c.shuffled[c.shuffled.length - 1];
    c.plays.forEach((p, i) => { const want = succ(playlistBar, prev); if (p !== want) v.push(`Sequential again, next #${i + 1} from ${TITLE(prev)}: ${TITLE(p)}, expected ${TITLE(want)} (the playlist bar's order)`); prev = p; });
    if (c.after.ps?.settings?.order !== 0) v.push(`playlist order ${c.after.ps?.settings?.order}, expected 0`);
    return v;
  } };
// shuffled: previous walks back through what played (not the playlist bar's previous), next forward again
C["shuffle:prev+next"] = { states: ["playlist4"], switch: true, async run(c) {
    await ui(plSeg("Shuffle")); await sleep(500);
    c.fwd = [c.before.cur?.path, ...(await nexts(c, 2))];
    c.back = await nexts(c, 2, "previous");
    c.again = await nexts(c, 1);
  }, check(c) {
    const T = (l) => JSON.stringify(l.map(TITLE)), v = [];
    if (T(c.back) !== T([c.fwd[1], c.fwd[0]])) v.push(`played ${T(c.fwd)}, then previous ×2 gave ${T(c.back)}, expected ${T([c.fwd[1], c.fwd[0]])}`);
    if (c.again[0] !== c.fwd[1]) v.push(`then next gave ${TITLE(c.again[0])}, expected ${TITLE(c.fwd[1])} (forward through what played)`);
    return v;
  } };

// a shuffle that advances on each video's end, over short clips of its own (app/shell/matrix-order-cells.js)
for (const [n, cell] of Object.entries(require("./matrix-order-cells")({ K, events, ui, post, http, sleep, waitFor, PS, clipFixture, dropFixture, shuffleOrder, notPlaylistBarOrder }))) C[`shuffle:${n}`] = cell;

// --- three or more controls in a row (each in the states where all of them share state)
// drag → next → pause → resume → next: both nexts follow the dragged order, the pause in between holds and ends
C["seq5:playlistBarDrag+next+pause+resume+next"] = { states: ["playlist", "effect"], switch: true, async run(c) {
    const s = c.before.ps?.videoPaths || []; if (s.length < 3) return c.skip = "last to second needs 3 items (on 2 the drag is a click: play that item)"; c.want = moved(s, s.length - 1, 1);
    await playlistBarDrag(TITLE(s[s.length - 1]), TITLE(s[1]));
    c.t1 = succ(c.want, c.before.cur?.path); c.t2 = succ(c.want, c.t1);
    c.first = (await nexts(c, 1))[0];
    await cliStep(c, "toggle-pause"); await sleep(600); c.pausedMid = !!(await ctl.call("state")).graph.player?.paused;
    await cliStep(c, "toggle-pause"); await sleep(300);
    await cliStep(c, "next");
  }, exp: { paused: false }, check(c) {
    const v = [...expectShownN(c, c.t2, 2)];
    if (c.first !== c.t1) v.push(`the first next after the drag played ${TITLE(c.first)}, expected ${TITLE(c.t1)} (the new order)`);
    if (!c.pausedMid) v.push("toggle-pause after the next didn't pause");
    const got = (c.after.ps?.videoPaths || []).map(TITLE), w = c.want.map(TITLE);
    if (JSON.stringify(got) !== JSON.stringify(w)) v.push(`playlist ${JSON.stringify(got)}, expected the dragged order ${JSON.stringify(w)}`);
    return v;
  } };
// mute → next → unmute: B came up muted, and everything is unmuted at the end
C["seq3:mute+next+unmute"] = { states: ["single", ...PL_STATES], switch: true, async run(c) {
    await cliStep(c, "toggle-mute"); await sleep(300);
    await cliStep(c, "next"); await sleep(400); await waitSettled(8000);
    c.midSt = await ctl.call("state");
    await cliStep(c, "toggle-mute");
  }, exp: { muted: false }, check: (c) => [...stayed(c, "next"), ...(allMuted(c.midSt, true) ? [] : [`muted, then next: ${JSON.stringify(muteOf(c.midSt))} — not all muted`])] };
// trash the other live item → Undo → next: the undone item is back in its place and the next follows the restored playlistBar
C["seq3:trash+undo+next"] = { states: ["playlist", "pending"], switch: true, async run(c) {
    c.target = c.other; c.idx = (c.before.ps?.videoPaths || []).indexOf(c.target);
    await ui(`m.click(m.card(${JSON.stringify(TITLE(c.target))})?.querySelector(".del"), "trash"); await m.sleep(900); m.click(m.byText(".topbar button", "Undo"), "Undo");`);
    await sleep(900);
    c.want = succ(c.before.ps?.videoPaths, c.before.cur?.path);
    await cliStep(c, "next");
  }, check(c) {
    const at = (c.after.ps?.videoPaths || []).indexOf(c.target);
    return [...(at === c.idx ? [] : [`${TITLE(c.target)} back at playlist index ${at}, was ${c.idx}`]), ...expectShownN(c, c.want, 1), ...armedCheck(c)];
  } };
// pause → drag the playing item's volume → resume: the drag reaches its source while paused and stays after the resume
C["seq3:pause+itemVolDrag+resume"] = { states: ["single", "playlist", "effect"], async run(c) {
    c.target = c.shown;
    await cliStep(c, "toggle-pause"); await sleep(300);
    await ui(`await m.openSide(${JSON.stringify(TITLE(c.target))}); await m.sleep(500); await m.drag(m.modalRange(0), 80, 25, 20, 40, "slider"); await m.sleep(400); m.closeModal();`);
    await sleep(900); c.whilePaused = await ctl.call("state");
    await cliStep(c, "toggle-pause");
  }, check(c) {
    const v = [];
    const ov = (c.after.lib || []).find((i) => i.videoPath === c.target)?.volumeOverride;
    if (ov !== 25) v.push(`${TITLE(c.target)} volumeOverride ${ov}, expected 25`);
    if (!c.whilePaused.graph.player?.paused) v.push("not paused during the drag");
    for (const [id, n] of srcFor({ st: c.whilePaused }, c.target)) if (!near(n.gain?.user ?? 0, VolumeDb(25))) v.push(`while paused the drag didn't reach ${id}(${TITLE(c.target)}): ${n.gain?.user}`);
    return v;
  } };
// global speed → next → previous: back on the first item, at the new global speed (the other one keeps its own)
C["seq3:set:speed+next+prev"] = { states: ["playlist", "effect"], switch: true,
  async pre(c) { if (c.other) await post("/library/speed", { path: c.other, doubleValue: 0.8 }); },
  async run(c) {
    await ui(settingsTab(`m.setValue(m.input("Playback speed"), 1.5, "Playback speed");`)); await sleep(900);
    await nexts(c, 1); await cliStep(c, "previous");
  }, check: (c) => [...(c.after.cur?.path === c.before.cur?.path ? [] : [`speed → next → previous from ${TITLE(c.before.cur?.path)} landed on ${TITLE(c.after.cur?.path)}`]),
    ...(c.after.s.speed === 1.5 ? [] : [`settings.speed ${c.after.s.speed}, expected 1.5`])] };
// next → pause → next: the second next (a user switch from a pause) resumes and switches with its transition
C["seq3:next+pause+next"] = { states: ["playlist", "pending"], switch: true, async run(c) {
    const s = c.before.ps?.videoPaths || []; c.want = succ(s, succ(s, c.before.cur?.path));
    await nexts(c, 1);
    await cliStep(c, "toggle-pause"); await sleep(500); c.pausedMid = !!(await ctl.call("state")).graph.player?.paused;
    await cliStep(c, "next");
  }, exp: { paused: false }, check: (c) => [...expectShownN(c, c.want, 2), ...(c.pausedMid ? [] : ["toggle-pause between the nexts didn't pause"]), ...armedCheck(c)] };
// pause → trash what plays → Undo: the session plays on from the next item (a new session: the pause ends), the
// trashed item is back in its place in the playlist bar, and what plays now stays
C["seq3:pause+trash:shown+undo"] = { states: ["playlist", "pending"], switch: true, async run(c) {
    await cliStep(c, "toggle-pause"); await sleep(300);
    c.target = c.shown; c.idx = (c.before.ps?.videoPaths || []).indexOf(c.target);
    c.want = succ(c.before.ps?.videoPaths, c.target);
    await ui(`m.click(m.card(${JSON.stringify(TITLE(c.target))})?.querySelector(".del"), "trash"); await m.sleep(1200); m.click(m.byText(".topbar button", "Undo"), "Undo");`);
    await sleep(900);
  }, exp: { paused: false }, check(c) {
    const at = (c.after.ps?.videoPaths || []).indexOf(c.target), v = [];
    if (at !== c.idx) v.push(`${TITLE(c.target)} back at playlist index ${at}, was ${c.idx}`);
    if (!(c.after.lib || []).some((i) => i.videoPath === c.target)) v.push(`${TITLE(c.target)} not back in the library`);
    return [...v, ...expectShownN(c, c.want, 1), ...armedCheck(c)];
  } };
// random (keybind), then next / previous: the rotation goes on from the random pick's place in the playlist bar — next =
// the item after it (not the rotation's old position: next must not replay the pick itself, or the item after
// what played before), and an advance-on-end session re-arms to that item; previous = back to what played before
// (the pick replaced the pre-fetched, never-played next — previous went to that instead) and the next after that
// is the pick again (history forward, like next after any previous). Random excludes what plays, so it's repeated
// until it lands on the item two after the starting one (the pick where the old position's successor isn't the
// pick's: the fuzz found it 2 of 3 times in `pending`); an advance-on-end session must re-arm to the playlist bar's next
// after every pick (`c.midV`).
async function randomTo(c) {
  const s = c.before.ps?.videoPaths || [], i = s.indexOf(c.before.cur?.path);
  c.target = s[(i + 2) % s.length]; c.tries = 0; c.midV = [];
  for (let cur = c.before.cur?.path; cur !== c.target && c.tries < 10; c.tries++) {
    c.from = cur; await cliStep(c, "random"); await sleep(300); await waitSettled(8000);
    cur = (await http("GET", "/current")).json?.path ?? null;
    if (c.pending) {
      await waitFor(async () => armedTo(await ctl.call("state")).length > 0, 3000, 50);
      const a = armedTo(await ctl.call("state")), want = succ(s, cur);
      if (a.length !== 1 || a[0] !== want) c.midV.push(`random → ${TITLE(cur)}: armed to ${JSON.stringify(a.map(TITLE))}, expected ${TITLE(want)}`);
    }
  }
}
const randomLanded = (c) => [...(c.midV || []), ...(c.landed === c.target ? [] : [`random never landed on ${TITLE(c.target)} in ${c.tries} tries (on ${TITLE(c.landed)})`])];
C["seq:random+next"] = { states: ["playlist", "pending"], switch: true, async run(c) {
    await randomTo(c); c.landed = (await http("GET", "/current")).json?.path ?? null;
    c.want = succ(c.before.ps?.videoPaths, c.target);
    await cliStep(c, "next");
  }, check: (c) => [...randomLanded(c), ...expectShownN(c, c.want, c.tries + 1), ...armedCheck(c)] };
C["seq:random+prev"] = { states: ["playlist", "pending"], switch: true, async run(c) {
    await randomTo(c); c.landed = (await http("GET", "/current")).json?.path ?? null;
    await cliStep(c, "previous");
  }, check: (c) => [...randomLanded(c), ...expectShownN(c, c.from, c.tries + 1), ...armedCheck(c, c.landed)] }; // history: next after previous = the pick again
// a playlist that only advances at each video's end (interval 0 — no countdown) played, then next: it's taken
C["seq:plPlayAdvanceOnly+next"] = { states: ["pending"], switch: true, async run(c) {
    await post("/playlist/play", { ...PENDING_PL(), settings: PS({ switchWhenVideoEnds: true, transitionDurationMs: 600, intervalSeconds: 0 }) });
    await sleep(500); await waitSettled(8000);
    c.mid = (await http("GET", "/current")).json?.path ?? null; c.want = succ(c.before.ps?.videoPaths, c.mid);
    await cliStep(c, "next");
  }, check: (c) => [...expectShownN(c, c.want, 2), ...armedCheck(c)] };
// a timed playlist of ONE item (600 s), then next / random: the rotation takes it (a switch to that item — the playlist
// bar's next and the only pick), and nothing rotates by itself
for (const a of ["next", "random"]) C[`seq:plPlayOne+${a === "random" ? "random" : "next"}`] = { states: ["single"], switch: true, async run(c) {
    await playFast(c, [K[1]], PS()); c.exp.paused = false; // (+ /playlist/state: the playlist bar follows it)
    await sleep(600);
    c.tStep = Date.now();
    await cliStep(c, a);
  }, check(c) {
    const after = c.evs.filter((e) => e.event === "transition.scheduled" && e._t >= c.tStep);
    const v = [];
    if (!after.some((e) => e.path === K[1] && e.align !== "end")) v.push(`${a} in a one-item timed playlist: no switch to ${TITLE(K[1])} was requested (the queued action was never taken)`);
    if (after.length > 1) v.push(`${after.length} switches after the ${a} (${after.map((e) => `${TITLE(e.path)} ${e.align}`)}), expected one`);
    if (!c.noOutput && c.after.cur?.path !== K[1]) v.push(`expected ${TITLE(K[1])} on screen, /current says ${TITLE(c.after.cur?.path)}`);
    return v;
  } };
// remove the other item from the playlist bar (the session plays on with two), trash what plays (it plays on from the one
// survivor: a one-item session) → Undo (both back) → next: the rotation still takes it while /current says timed
// (fuzz: playlist → playlistBarRemove:other → trashUndo:shown → cli:next)
C["seq3:playlistBarRemove+trashUndo+next"] = { states: ["playlist", "pending"], switch: true, async run(c) {
    c.removed = c.other; if (!c.removed || !(await playlistBarHas(c, c.removed))) return c.skip = "not in playlist bar";
    await ui(`m.click(m.playlistBar(${JSON.stringify(TITLE(c.removed))}).querySelector(".pl-remove"), "remove");`); await sleep(900);
    c.target = c.shown; c.exp.paused = false;
    await ui(`m.click(m.card(${JSON.stringify(TITLE(c.target))})?.querySelector(".del"), "trash"); await m.sleep(1200); m.click(m.byText(".topbar button", "Undo"), "Undo");`);
    await sleep(900); await waitSettled(8000);
    c.mid = (await http("GET", "/current")).json?.path ?? null;
    c.midPs = (await http("GET", "/playlist/state")).json?.videoPaths || [];
    c.want = succ(c.midPs, c.mid);
    await cliStep(c, "next");
  }, check(c) {
    const v = [];
    if (!c.midPs.includes(c.target)) v.push(`${TITLE(c.target)} not back in the playlist after Undo (${JSON.stringify(c.midPs.map(TITLE))})`);
    if (c.mid === c.target || !c.mid) v.push(`trashing ${TITLE(c.target)} left ${TITLE(c.mid)} on screen`);
    return [...v, ...expectShownN(c, c.want, 2), ...armedCheck(c)];
  } };

function expectShown(c, want, { effect }) {
  const v = [];
  if (!c.noOutput && c.after.cur?.path !== want) v.push(`expected ${TITLE(want)} on screen, /current says ${TITLE(c.after.cur?.path)}`);
  const sched = c.evs.filter((e) => e.event === "transition.scheduled");
  const mine = sched.filter((e) => e.path === want);
  if (!mine.length) v.push(`no switch to ${TITLE(want)} was requested`);
  // (c.cutsOk: a fuzz chain switched a transition off earlier — the switch may be a cut; never set by a matrix cell)
  else if (effect && !c.noOutput && !c.cutsOk && mine[mine.length - 1].effect_id == null) v.push(`switch to ${TITLE(want)} was a cut (transitions are on)`);
  if (sched.length > 3) v.push(`${sched.length} switches requested (storm?)`);
  return v;
}
function psKept(c) {
  const s = c.after.ps?.settings; const want = c.before.ps?.settings;
  if (!s || !want) return [];
  const v = ["transitionEnabled", "transitionDurationMs", "switchWhenVideoEnds", "intervalSeconds"].filter((k) => JSON.stringify(s[k]) !== JSON.stringify(want[k]))
    .map((k) => `playlist ${k} ${JSON.stringify(want[k])} → ${JSON.stringify(s[k])}`);
  // playing from an item mustn't reorder the playlist bar (it's saved: the next launch showed the play order)
  const a = (c.before.ps?.videoPaths || []).map(TITLE), b = (c.after.ps?.videoPaths || []).map(TITLE);
  if (JSON.stringify(a) !== JSON.stringify(b)) v.push(`playlist order ${JSON.stringify(a)} → ${JSON.stringify(b)}`);
  return v;
}
// after removing/trashing `p`: the playlist doesn't hold it, and no armed switch still goes to it
function notTargeted(c, p, { gone } = {}) {
  const v = [];
  if ((c.after.ps?.videoPaths || []).includes(p)) v.push(`${TITLE(p)} still in the playlist`);
  if (gone && (c.after.lib || []).some((i) => i.videoPath === p)) v.push(`${TITLE(p)} still in the library`);
  for (const t of c.after.st.transitions || []) {
    const b = c.after.st.graph[t.to];
    if (b?.path === p && t.phase === "waiting_start") v.push(`an armed switch (${t.corr}) still goes to the removed ${TITLE(p)}`);
  }
  return v;
}

// ---------------------------------------------------------------- scene controls
// Every one runs only in the states it lists (the scene states are opt-in) and checks the player itself: the general
// oracle covers a scene source like a video's (gain.user / speed / no_audio / gain.mute / … are resolved per source),
// plus what each control is about — the worker (`state.workers[]`: pid, fps_target, audio.gain_db / no_audio / speed),
// the player props, the index's crash mark, the UI. `allowErr(e)`: a source.error the control causes on purpose.
const scWorker = async (p) => workerOf(await ctl.call("state"), p);
const waitWorker = (p, pred, ms = 5000) => waitFor(async () => { const w = await scWorker(p); return !!w && pred(w); }, ms, 100);
const settingsRow = (label) => `m.tab("Settings"); for (let i = 0; i < 60 && !m.row(${JSON.stringify(label)}); i++) await m.sleep(100);`;
const samePid = (c, p) => { const a = workerOf(c.before.st, p)?.pid, b = workerOf(c.after.st, p)?.pid; return a && a === b ? [] : [`${TITLE(p)}'s worker ${a} → ${b} (a setting must apply live, on the same worker)`]; };
const scLogs = async (kind) => ((await ctl.call("logs", { kind_prefix: kind, limit: 1000 }).catch(() => null))?.events || []);

// apply a scene by clicking its card — from nothing, over a single video, over a running playlist
C["apply:scene"] = { states: ["idle", "single", "playlist"], switch: true, exp: { paused: false },
  async pre() { await scenesOn(); },
  async run(c) { c.target = SC[0]; await ui(`m.click(m.card("s1")?.querySelector(".thumb-wrap"), "card s1");`); c.pe = (await http("GET", "/player-engine")).json; },
  check: (c) => [...expectShown(c, SC[0], { effect: !!c.before.cur?.path }), ...sceneShown(c, SC[0]),
    ...(c.pe?.scenes?.available === true ? [] : [`/player-engine.scenes ${JSON.stringify(c.pe?.scenes)}`])] };

// next in the scene playlist [k1, s1, s2, k2]: V→S, S→S, S→V × every transition method (a keybind, like the user's)
for (const [combo, st] of [["v→s", "sceneV"], ["s→s", "sceneS"], ["s→v", "sceneS2"]]) for (const m of ["full-live", "reveal", "frozen"]) {
  C[`next:${combo}:${m}`] = { states: [st], switch: true,
    async pre() { await scenesOn({ transitionMethod: m }); },
    async run(c) {
      c.from = c.before.cur?.path; c.want = succ(c.before.ps?.videoPaths, c.from); c.aPid = workerOf(c.before.st, c.from)?.pid;
      c.cli = await cli("next");
      // the outgoing scene's worker is reaped once the switch has handed off
      if (c.aPid) { await waitSettled(12000, c.want); c.aGone = await waitFor(() => !pidAlive(c.aPid), 3000, 100); }
    },
    check(c) {
      const v = [...expectShown(c, c.want, { effect: true })];
      if (SC.includes(c.want)) v.push(...sceneShown(c, c.want));
      const sw = lastSwitch(c);
      const started = sw && c.evs.find((e) => e.event === "transition.started" && e.corr === sw.corr);
      if (!started) v.push(`the switch ${sw?.corr ?? "?"} never started`);
      else if (started.method !== m) v.push(`the switch ran method ${started.method}, TransitionMethod is ${m}`);
      if (sw && !c.evs.some((e) => e.event === "transition.handoff" && e.corr === sw.corr)) v.push(`no transition.handoff for ${sw.corr}`);
      if (c.aPid && !c.aGone) v.push(`the outgoing scene ${TITLE(c.from)}'s worker ${c.aPid} still runs after the switch`);
      return v;
    } };
}

// the in-app background (Settings, components/WallpaperBg.tsx) holds still while the wallpaper is paused. WS
// pause-changed reaches it at once; /current.paused on its poll is the backstop
C["pause:appBg"] = { states: ["single"], flipPause: true, async run(c) {
    const bg = `const v = document.querySelector("video.settings-bg"); return v ? { paused: v.paused, t: v.currentTime } : null;`;
    await ui(settingsTab(`await m.sleep(300);`));
    c.b0 = await ui(bg); await sleep(400); c.b1 = await ui(bg);
    const t = Date.now(); c.cli = await cli("toggle-pause");
    c.held = await waitFor(async () => (await ui(bg))?.paused === true, 1500, 50); c.ms = Date.now() - t;
    c.a0 = await ui(bg); await sleep(500); c.a1 = await ui(bg);
  }, check(c) {
    const v = [];
    if (!c.b0) return ["no background video on Settings"];
    if (c.b0.paused || c.b1?.t === c.b0.t) v.push(`the background wasn't playing before the pause (${JSON.stringify([c.b0, c.b1])}): proves nothing`);
    if (!c.held) v.push(`the background still plays 1.5 s after toggle-pause (${JSON.stringify(c.a0)})`);
    else if (c.a1?.t !== c.a0?.t) v.push(`the paused background's time moved: ${c.a0?.t} → ${c.a1?.t}`);
    return v;
  } };

// pause a scene: the player pauses (the oracle), the scene's frames stop (the worker latches nothing, its clock stands
// still, the picture is identical 500 ms apart) and its sound is gated out (gain.pause −96)
C["pause:scene"] = { states: ["scene"], flipPause: true, async run(c) {
    c.cli = await cli("toggle-pause");
    await waitFor(async () => (await pget("player.paused")) === true, 4000, 50);
    await sleep(300); // the pause gate's 30 ms ramp + the hold
    const shot = async (n) => { const f = path.join(OUT, `mx-pause-${process.pid}-${n}.png`); await ctl.call("capture", { target: "out:VIRTUAL-1", path: f }); return fs.readFileSync(f); };
    const w0 = await scWorker(SC[0]); const a = await shot("a");
    await sleep(500);
    const w1 = await scWorker(SC[0]); const b = await shot("b");
    c.sameShot = a.equals(b); c.w0 = w0; c.w1 = w1;
  }, check(c) {
    const v = [];
    if (!c.sameShot) v.push("the picture changed while paused (captures 500 ms apart differ)");
    if (!c.w0 || !c.w1) v.push("no s1 worker while paused");
    else {
      if (c.w1.latched !== c.w0.latched) v.push(`s1's worker latched ${c.w1.latched - c.w0.latched} frames while paused`);
      if (c.w1.scene_time !== c.w0.scene_time) v.push(`s1's scene clock moved while paused: ${c.w0.scene_time} → ${c.w1.scene_time}`);
    }
    for (const id of srcIdsOf(c.after.st, SC[0])) { const gp = c.after.st.graph[id].gain?.pause; if (!(gp <= -95.9)) v.push(`${id}(s1) gain.pause ${gp}, expected −96 while paused`); }
    return v;
  } };

// A scene slow to load (s1 spends 15 s of CPU on it, as a first start on a busy machine or a saturated disk does):
// entering the state waits on the player's own `loading` signal for s1's worker (the player bounds it itself), never a
// fixed 12 s, so the cell runs on the shown scene. Guard for waitSettled's wait on a loading scene.
C["load:sceneSlow"] = { states: ["scene"], async pre(c) {
    c.slowAt = Date.now();
    fs.writeFileSync(SYNTH_SPEC(SC[0]), JSON.stringify({ ...JSON.parse(SYNTH_SEED.get(SC[0])), load_ms: 15000, load_busy: true }));
  }, async run(c) { c.waited = Date.now() - c.slowAt; },
  check(c) { return [...(c.waited >= 12000 ? [] : [`entering the state took ${c.waited} ms: the load wasn't slow, the cell proved nothing`]), ...sceneShown(c, SC[0])]; } };

// mute a scene: gain.mute −96 on its source (the oracle) reaches its worker's stream
C["mute:scene"] = { states: ["scene"], flipMute: true, async run(c) {
    c.cli = await cli("toggle-mute");
    await waitWorker(SC[0], (w) => w.audio?.gain_db <= -95, 4000);
  }, check(c) { const g = workerOf(c.after.st, SC[0])?.audio?.gain_db; return g <= -95 ? [] : [`s1's worker stream gain ${g} dB while muted, expected −96`]; } };

// the global volume on a scene: its source's gain.user (the oracle) and the worker's stream gain follow
C["volume:scene"] = { states: ["scene"], async run(c) {
    await ui(`${settingsRow("Volume")} m.setValue(m.input("Volume"), 55, "Volume");`);
    await waitWorker(SC[0], (w) => near(w.audio?.gain_db, VolumeDb(55), 0.1), 5000);
  }, check(c) {
    const v = c.after.s.volume === 55 ? [] : [`settings.volume ${c.after.s.volume}, expected 55`];
    const g = workerOf(c.after.st, SC[0])?.audio?.gain_db;
    if (!near(g, VolumeDb(55), 0.1)) v.push(`s1's worker stream gain ${g} dB, expected ${VolumeDb(55).toFixed(2)} (Volume 55)`);
    return [...v, ...samePid(c, SC[0])];
  } };

// the scene's own volume / speed (its settings modal): its source only, persisted, live on the same worker — a
// scene's speed scales its animation and its pitch-kept sound under liascape-player (by design), so the slider shows
for (const [k, idx, val, field] of [["itemVol", 0, 37, "volumeOverride"], ["itemSpd", 1, 1.7, "speedOverride"]]) {
  C[`${k}:scene`] = { states: ["scene"], async run(c) {
      await ui(`await m.openSide("s1"); await m.sleep(500); m.setValue(m.modalRange(${idx}), ${val}, "${k} slider");`);
      await waitWorker(SC[0], (w) => (k === "itemVol" ? near(w.audio?.gain_db, VolumeDb(val), 0.1) : near(w.audio?.speed, val, 0.001)), 4000);
      await sleep(500); await ui(`m.closeModal();`);
    }, check(c) {
      const v = [];
      const ov = (c.after.lib || []).find((i) => i.videoPath === SC[0])?.[field];
      if (ov !== val) v.push(`s1 ${field} ${ov}, expected ${val}`);
      const w = workerOf(c.after.st, SC[0]);
      if (k === "itemVol" && !near(w?.audio?.gain_db, VolumeDb(val), 0.1)) v.push(`s1's worker stream gain ${w?.audio?.gain_db}, expected ${VolumeDb(val).toFixed(2)}`);
      if (k === "itemSpd" && !near(w?.audio?.speed, val, 0.001)) v.push(`s1's worker speed ${w?.audio?.speed}, expected ${val}`);
      return [...v, ...samePid(c, SC[0])];
    } };
}

// Mute audio (NoAudio) on a scene: no_audio on its source (the oracle) and its worker, live, same worker
C["noAudio:scene"] = { states: ["scene"], async run(c) {
    await ui(`${settingsRow("Volume")} m.setMute(true);`);
    await waitWorker(SC[0], (w) => w.audio?.no_audio === true, 5000);
  }, check(c) {
    const v = c.after.s.noAudio === true ? [] : [`settings.noAudio ${c.after.s.noAudio}`];
    if (workerOf(c.after.st, SC[0])?.audio?.no_audio !== true) v.push("s1's worker still plays its sound (audio.no_audio false)");
    return [...v, ...samePid(c, SC[0])];
  } };

// trash the playing scene: a single one stops, a playlist plays on from the next item; its worker goes
C["trash:playingScene"] = { states: ["scene", "sceneS"], switch: true, async run(c) {
    c.target = SC[0]; trashEndsPause(c); c.aPid = workerOf(c.before.st, SC[0])?.pid;
    await ui(`m.click(m.card("s1")?.querySelector(".del"), "trash s1");`); await sleep(900);
    c.aGone = await waitFor(() => !pidAlive(c.aPid), 3000, 100);
  }, check: (c) => [...afterTrash(c, SC[0]), ...(c.aGone ? [] : [`s1's worker ${c.aPid} still runs after it was trashed`])] };

// a scene that crashes (s3: 1.5 s after every start) played from the playlist bar: broken after 3 restarts → marked
// crashed in its index entry, its card shows it, the rotation advances to the playlist bar's next (s1); a plain click
// on its card still applies it (a user's pick plays a crashed scene; only rotations skip it)
C["crash:scene"] = { states: ["scene"], switch: true, exp: { paused: false },
  allowErr: (e) => String(e.reason ?? "").includes(SC_KEY(SC[2])), // "scene worker broken (crash record …/900000003-….json)"
  async pre() { await post("/playlist/state", { videoPaths: [SC[2], SC[0]], settings: PS(), name: null }); },
  async run(c) {
    await ui(`m.click(m.playlistBar("s3"), "playlistBar s3");`);
    c.marked = await waitFor(() => readScIndex()[SC_KEY(SC[2])]?.crashed === true, 30000, 200);
    c.advanced = await waitSettled(12000, SC[0]);
    c.card = await waitFor(() => ui(`return !!m.card("s3")?.classList.contains("crashed");`), 5000, 100);
    c.broken = (await scLogs("source.broken")).filter((e) => e.path === SC[2]);
    c.cur1 = (await http("GET", "/current")).json?.path;
    await ui(`m.click(m.card("s3")?.querySelector(".thumb-wrap"), "card s3");`);
    c.reapplied = await waitFor(async () => (await http("GET", "/current")).json?.path === SC[2], 8000, 150);
  }, check(c) {
    const v = [];
    if (!c.broken.length) v.push("no source.broken for s3");
    if (!c.marked) v.push(`s3 not marked crashed in its index entry (${JSON.stringify(readScIndex()[SC_KEY(SC[2])])})`);
    if (!c.card) v.push("the UI doesn't show s3's card as crashed");
    if (c.cur1 !== SC[0]) v.push(`after s3 broke: /current ${TITLE(c.cur1)}, expected s1 (the playlist bar's next)`);
    if (!c.reapplied) v.push("a plain click on the crashed s3's card didn't apply it");
    return v;
  } };

// every output unplugged while a scene plays: it's parked (silent, paused, the worker kept); replugged it shows again
C["noOutput:scene"] = { states: ["scene"], async run(c) {
    c.pid0 = workerOf(c.before.st, SC[0])?.pid; c.ids = srcIdsOf(c.before.st, SC[0]);
    for (const o of ["VIRTUAL-1", "VIRTUAL-2"]) await ctl.call("headless.remove_output", { name: o });
    c.parked = await waitFor(async () => c.ids.includes((await ctl.call("state")).parked), 3000, 50);
    c.pidParked = (await scWorker(SC[0]))?.pid;
    for (const [name, w, h] of [["VIRTUAL-1", 640, 360], ["VIRTUAL-2", 320, 180]]) await ctl.call("headless.add_output", { name, width: w, height: h, hz: 60 });
    c.back = await waitFor(async () => { const st = await ctl.call("state"); const s = screen(st); return Object.keys(s).length === 2 && Object.values(s).every((p) => p === SC[0]); }, 5000, 100);
  }, check(c) {
    const v = [];
    if (!c.parked) v.push(`s1 (${c.ids}) wasn't parked with every output gone`);
    if (c.pidParked !== c.pid0) v.push(`s1's worker ${c.pid0} → ${c.pidParked} while parked (it must be kept)`);
    if (!c.back) v.push("replugged outputs don't show s1 again");
    return [...v, ...samePid(c, SC[0])];
  } };

// Scene frame rate (live): every output's scene_fps and the worker's rate, same worker
C["settings:sceneFps"] = { states: ["scene"], async run(c) {
    await ui(`m.tab("Settings"); let i = null; for (let n = 0; n < 60 && !(i = m.input("Scene frame rate", "input.num")); n++) await m.sleep(100);
      m.setValue(i, 45, "scene frame rate");`);
    c.fps = await waitFor(async () => (await pget("out:VIRTUAL-1.scene_fps")) === 45 && (await pget("out:VIRTUAL-2.scene_fps")) === 45, 5000, 100);
    await waitWorker(SC[0], (w) => near(w.fps_target, 45, 0.5), 3000);
  }, check(c) {
    const v = [];
    if (c.after.s.sceneFps !== 45) v.push(`settings.sceneFps ${JSON.stringify(c.after.s.sceneFps)}, expected 45`);
    if (!c.fps) v.push("the outputs' scene_fps never became 45 on both");
    const w = workerOf(c.after.st, SC[0]);
    if (!near(w?.fps_target, 45, 0.5)) v.push(`s1's worker fps_target ${w?.fps_target}, expected 45`);
    return [...v, ...samePid(c, SC[0])];
  } };

// what each monitor shows and keeps: an output unplugged over a switch, the scene frame rate (app/shell/matrix-monitor-cells.js)
for (const [n, cell] of Object.entries(require("./matrix-monitor-cells")({ ctl, ui, post, sleep, waitFor, screen, pget, samePid, SC, TITLE }))) C[`monitor:${n}`] = cell;

// Settings → Reset all settings, on a playing video (app/shell/matrix-reset-cells.js)
for (const [n, cell] of Object.entries(require("./matrix-reset-cells")({ ui, post, sleep, getSettings }))) C[`settings:${n}`] = cell;

// Settings → Debug mode and its overlay: the page's liascapeDbg bridge and readout (app/shell/matrix-debug-cells.js)
for (const [n, cell] of Object.entries(require("./matrix-debug-cells")({ ui, post, sleep, getSettings }))) C[`debug:${n}`] = cell;

// the GPU / VRAM group (liascape-player): each control → its player prop, live, the scene on the same worker
for (const [name, prop, want, drive, saved] of [
  ["autoThrottleScenes", "player.scene_throttle", false, `${settingsRow("Ease off heavy scenes")} m.setCheck(m.input("Ease off heavy scenes"), false, "auto-throttle");`, (s) => s.autoThrottleScenes === false],
  ["vramLimit", "player.scene_vram_limit_mib", 2048, `${settingsRow("Cap each scene's video memory")} m.setCheck(m.input("Cap each scene's video memory"), true, "VRAM limit"); await m.sleep(300);
    for (let i = 0; i < 30 && !m.input("Video memory cap (MiB)"); i++) await m.sleep(100); m.setValue(m.input("Video memory cap (MiB)"), 2048, "MiB");`, (s) => s.limitVramPerScene === true && s.sceneVramLimitMib === 2048],
  ["vramLowMode", "player.vram_low_mode", "pause", `${settingsRow("When video memory runs low")} await m.select("When video memory runs low", "Pause");`, (s) => s.vramLowMode === "pause"],
  ["vramStopShows", "player.scene_vram_stop_shows", "nothing", `${settingsRow("Cap each scene's video memory")} m.setCheck(m.input("Cap each scene's video memory"), true, "VRAM limit");
    for (let i = 0; i < 30 && !m.row("Stopped scene shows"); i++) await m.sleep(100);
    m.click([...(m.row("Stopped scene shows")?.querySelectorAll(".seg-opt") ?? [])].find((b) => b.textContent.trim() === "Nothing"), "Nothing");`, (s) => s.sceneVramStopShows === "nothing"],
]) {
  C[`settings:${name}`] = { states: ["scene"], async run(c) {
      c.was = await pget(prop);
      await ui(drive);
      c.ok = await waitFor(async () => (await pget(prop)) === want, 5000, 100);
      c.lowActive = await pget("player.vram_low_active");
    }, check(c) {
      const v = [];
      if (!c.ok) v.push(`${prop} ${JSON.stringify(c.was)} → never ${JSON.stringify(want)}`);
      if (!saved(c.after.s)) v.push(`the setting wasn't saved (${JSON.stringify({ autoThrottleScenes: c.after.s.autoThrottleScenes, sceneSpareWorker: c.after.s.sceneSpareWorker, limitVramPerScene: c.after.s.limitVramPerScene, sceneVramLimitMib: c.after.s.sceneVramLimitMib, sceneVramStopShows: c.after.s.sceneVramStopShows, vramLowMode: c.after.s.vramLowMode })})`);
      if (c.lowActive !== false) v.push(`player.vram_low_active ${c.lowActive} (the fake VRAM sample is healthy)`);
      return [...v, ...samePid(c, SC[0])];
    } };
}

// "Keep a scene renderer ready" → `player.scene_spare`, live: on by default (with scenes allowed), so once a scene played a
// spare worker waits (probe `workers` → `spare`); off reaps it at once, the playing scene keeping its own worker. Guard for
// worker::spare's live off with tests/api.rs spare_worker_is_taken_by_the_next_scene_and_replaced.
C["settings:sceneSpare"] = { states: ["scene"], async run(c) {
    const spare = async () => (await ctl.call("probe", { name: "workers" }).catch(() => ({}))).spare || {};
    c.was = await pget("player.scene_spare");
    // the spare comes 2 s after the scene's start, once nothing loads
    await waitFor(async () => { c.sp0 = await spare(); return c.sp0.state === "spare" && c.sp0.hello; }, 10000, 100);
    await ui(`${settingsRow("Keep a scene renderer ready")} m.setCheck(m.input("Keep a scene renderer ready"), false, "spare worker");`);
    c.ok = await waitFor(async () => (await pget("player.scene_spare")) === false, 5000, 100);
    await waitFor(async () => { c.sp1 = await spare(); return c.sp1.state === "none"; }, 3000, 100);
    c.gone = !c.sp0.pid || await waitFor(() => !procAlive(c.sp0.pid), 3000, 50);
  }, check(c) {
    const v = [];
    if (c.was !== true) v.push(`player.scene_spare ${JSON.stringify(c.was)} before (expected the default, true)`);
    if (c.sp0?.state !== "spare" || !c.sp0?.hello) v.push(`no spare worker waited while the scene played: ${JSON.stringify(c.sp0)}`);
    if (!c.ok) v.push(`player.scene_spare never became false`);
    if (c.sp1?.state !== "none" || c.sp1?.why !== "off") v.push(`the spare after "off": ${JSON.stringify(c.sp1)} — expected none, why off`);
    if (!c.gone) v.push(`the spare's process ${c.sp0?.pid} still runs after "off"`);
    if (c.after.s.sceneSpareWorker !== false) v.push(`the setting wasn't saved (sceneSpareWorker ${JSON.stringify(c.after.s.sceneSpareWorker)})`);
    return [...v, ...samePid(c, SC[0])];
  } };

// a scene over the per-scene VRAM limit (the fake probe reports its worker at 2000 MiB > 1536): the player stops it,
// the rotation advances at once, the UI says why — and it is NOT marked crashed
C["vram:exceeded"] = { states: ["sceneS"], switch: true,
  allowErr: (e) => String(e.reason ?? "").includes("vram_exceeded"),
  async pre() { await scenesOn({ limitVramPerScene: true, sceneVramLimitMib: 1536 }); },
  async run(c) {
    c.pid = workerOf(c.before.st, SC[0])?.pid;
    vramFake({ [c.pid]: 2000 });
    c.adv = await waitSettled(12000, SC[1]);
    c.status = "";
    await waitFor(async () => (c.status = String(await ui(`return document.querySelector(".status")?.textContent ?? "";`))).includes("of video memory, over the"), 5000, 100);
    c.ev = (await scLogs("scene.vram_exceeded")).filter((e) => e.path === SC[0]);
    vramFake();
  }, check(c) {
    const v = [...expectShown(c, SC[1], { effect: true })];
    if (!c.ev.length) v.push(`no scene.vram_exceeded for s1 (worker ${c.pid})`);
    if (readScIndex()[SC_KEY(SC[0])]?.crashed) v.push("s1 was marked crashed by a VRAM stop");
    if (!c.status.includes("Stopped s1: it used 2000 MiB of video memory, over the 1536 MiB cap")) v.push(`the status bar says "${c.status}", expected "Stopped s1: it used 2000 MiB of video memory, over the 1536 MiB cap"`);
    return v;
  } };

// the low-VRAM hold says what it holds and why while it holds: video memory low (300 of 8192 MiB free) with s1's worker
// at 3600 MiB → the player stops s1, and the top bar's now-playing line leads with the notice; once the stop freed it
// (3940 free) the line says what the hold waits for (the resume bar 768 + s1's 3600 reserved); free again → the notice
// goes and s1 plays on a new worker. Guard for PlayerHelper.VramHoldMessage, store buildPlayingStatus, /current vramHold,
// BarStatus's tooltip on the line
C["vram:held"] = { states: ["scene"],
  async run(c) {
    // the line coming in: the notice comes and goes as a line of its own, the one it replaces fading out beside it a moment;
    // the pill reads "Low VRAM", the whole message is the line's tooltip
    const status = async () => String(await ui(`const l = document.querySelector(".status .st-layer:not(.out)"); return (l?.title || l?.textContent) ?? "";`));
    c.pid = workerOf(c.before.st, SC[0])?.pid;
    vramFake({ [c.pid]: 3600 }, 300);
    c.engaged = await waitFor(async () => (c.s0 = await status()).includes("Paused: low video memory"), 8000, 100);
    vramFake({}, 3940);
    c.waits = await waitFor(async () => (c.s1 = await status()).includes("3940 MB free, needs 4368 MB"), 8000, 100);
    c.title = await ui(`return document.querySelector(".status [data-st=playing]:not(.out)")?.title ?? null;`);
    fs.writeFileSync(path.join(OUT, "mx-vram-held.png"), (await win.webContents.capturePage({ x: 0, y: 0, width: 1400, height: 120 })).toPNG());
    c.cur = (await http("GET", "/current")).json;
    vramFake();
    c.gone = await waitFor(async () => !(c.s2 = await status()).includes("low video memory"), 10000, 100);
    // released = an answer that says so, never a failed or empty one
    c.cur2Null = await waitFor(async () => { c.cur2 = (await http("GET", "/current")).json; return !!c.cur2 && "vramHold" in c.cur2 && c.cur2.vramHold === null; }, 10000, 100);
    await waitFor(async () => { const w = await scWorker(SC[0]); return !!(c.newPid = w?.pid && w.pid !== c.pid ? w.pid : null); }, 8000, 100);
    // and it plays there: its source ready, the new worker's frames latched and its scene clock moving
    c.plays = !!c.newPid && await waitFor(async () => {
      const st = await ctl.call("state"), w = workerOf(st, SC[0]), id = srcIdsOf(st, SC[0])[0];
      if (!w || w.pid !== c.newPid || st.graph[id]?.ready !== true) return false;
      if (c.w0 == null) { c.w0 = { latched: w.latched, t: w.scene_time }; return false; }
      c.w1 = { latched: w.latched, t: w.scene_time };
      return w.latched > c.w0.latched && w.scene_time > c.w0.t;
    }, 8000, 100);
  }, check(c) {
    const v = [];
    if (!c.pid) v.push("no s1 worker before the low VRAM (proved nothing)");
    if (!c.engaged) v.push(`the status bar never said the wallpaper is held for low video memory: "${c.s0}"`);
    if (!c.waits) v.push(`the status bar says "${c.s1}", expected it to lead with "Paused: low video memory — 3940 MB free, needs 4368 MB"`);
    else if (!c.s1.startsWith("Paused: low video memory — 3940 MB free, needs 4368 MB")) v.push(`the notice isn't first on the line: "${c.s1}"`);
    if (c.cur?.vramHold !== "Paused: low video memory — 3940 MB free, needs 4368 MB") v.push(`/current vramHold ${JSON.stringify(c.cur?.vramHold)} while held`);
    if (c.title !== "Paused: low video memory — 3940 MB free, needs 4368 MB") v.push(`the line's tooltip ${JSON.stringify(c.title)}, expected the whole notice (its numbers can fall past the ellipsis)`);
    if (!c.gone) v.push(`the notice stayed after the memory came back: "${c.s2}"`);
    if (!c.cur2Null) v.push(`/current after the release: ${JSON.stringify(c.cur2)}, expected vramHold: null`);
    if (!c.newPid) v.push("s1 never came back on a new worker after the release");
    else if (!c.plays) v.push(`s1's new worker ${c.newPid} never played (ready, frames latched, scene clock moving): ${JSON.stringify({ w0: c.w0, w1: c.w1 })}`);
    return v;
  } };

// --- advance-on-end play-time limits (wall-clock seconds, 0 = off), live on the `pending` rotation: k4 (10 s) plays
// with its switch to k1 armed for its end. The minimum IS the rotation's interval field (relabelled under "Switch when
// video ends"), the maximum the field below it — both h/m/s groups (PlayTimeInput over NumInput); the drive sets the
// seconds field (a value set without focus commits at once) and fires focusout anyway.
// `where`: the playlist modal (its own rotation) or the Settings page (the globals).
const limitDrive = (where, which, secs) => {
  const label = which === "minimum" ? "Minimum play time" : "Maximum play time";
  return where === "playlist"
    ? `${plOpen} const el = document.querySelector('.pl-modal input[aria-label="${label} seconds"]'); m.setValue(el, ${secs}, "${which}");
       el.dispatchEvent(new FocusEvent("focusout", { bubbles: true })); ${plClose}`
    : settingsTab(`const el = m.row("${label}")?.querySelector('input[aria-label="${label} seconds"]'); m.setValue(el, ${secs}, "${which}");
       el.dispatchEvent(new FocusEvent("focusout", { bubbles: true })); await m.sleep(300);`);
};
// k4's position now → when (wall ms) its current loop ends; skips the cell when too little of it is left to act in
async function k4LoopEnd(c, needMs) {
  const pos = Number(await pget("cur:*.time_pos")), t = Date.now();
  if (!Number.isFinite(pos) || (await http("GET", "/current")).json?.path !== K[3]) return (c.skip = "k4 not playing"), null;
  const end = t + (10 - pos) * 1000;
  if (end - t < needMs) return (c.skip = `k4 at ${pos.toFixed(1)} s: its loop ends too soon to act`), null;
  return { pos, t, end };
}
const limitSaved = (c, where, key, want) => {
  const got = where === "playlist" ? c.after.ps?.settings?.[key] : c.after.s?.[where === "global" ? `global${key[0].toUpperCase()}${key.slice(1)}` : key];
  return got === want ? [] : [`${where} ${key} ${got} after the UI change, expected ${want}`];
};
// minimum 15 s: the switch armed for k4's first loop end is re-requested — k4 loops once more and advances at the end of
// its 2nd loop (align:end, never mid-loop)
for (const where of ["playlist", "global"]) C[`${where}:minPlay`] = { states: [where === "playlist" ? "pending" : "pendingGlobal"], rearms: true, async run(c) {
    c.k4 = await k4LoopEnd(c, 4000); if (!c.k4) return;
    await ui(limitDrive(where, "minimum", 15)); c.tChange = Date.now();
    await waitFor(async () => (await http("GET", "/current")).json?.path === K[0] && (c.tSwitched = Date.now()), 26000, 100);
    await waitSettled(8000);
  }, check(c) {
    const v = limitSaved(c, where, "intervalSeconds", 15);
    if (c.tChange > c.k4.end - 800) v.push(`precondition: the limit landed ${c.tChange - c.k4.end} ms after k4's loop end`);
    const sw = c.evs.filter((e) => e.event === "transition.scheduled" && e.path === K[0]);
    if (!c.tSwitched) v.push("k4 never advanced to k1 within 26 s of a 15 s minimum");
    else if (c.tSwitched < c.k4.end + 8000) v.push(`k4 advanced ${c.tSwitched - c.k4.end} ms after its 1st loop's end — the 15 s minimum wasn't held (its 2nd loop ends +10 s)`);
    if (sw.some((e) => e.align !== "end")) v.push(`a switch to k1 with align ${sw.map((e) => e.align)} — the minimum must end on a loop's end`);
    return v;
  } };
// maximum 4 s: k4 advances once it played 4 s — now (align:now, a transition), long before its end
for (const where of ["playlist", "global"]) C[`${where}:maxPlay`] = { states: [where === "playlist" ? "pending" : "pendingGlobal"], rearms: true, async run(c) {
    c.k4 = await k4LoopEnd(c, 3000); if (!c.k4) return;
    await ui(limitDrive(where, "maximum", 4)); c.tChange = Date.now();
    await waitFor(async () => (c.sw = events.find((e) => e._t >= c.tChange - 2000 && e.event === "transition.scheduled" && e.path === K[0] && e.align !== "end")), 7000, 100);
    await waitSettled(8000);
  }, check(c) {
    const v = limitSaved(c, where, "maxPlaySeconds", 4);
    if (!c.sw) return [...v, "no switch now (align:now) to k1 within 7 s of a 4 s maximum"];
    const played = c.k4.pos + (c.sw._t - c.k4.t) / 1000;
    if (played < 3.6) v.push(`k4 advanced after ${played.toFixed(1)} s of play, before the 4 s maximum`);
    if (c.sw._t > c.k4.end - 200) v.push("the maximum's switch came only at k4's end");
    if (c.sw.effect_id == null) v.push("the maximum's switch was a cut (transitions are on)");
    if (c.after.cur?.path !== K[0]) v.push(`/current ${TITLE(c.after.cur?.path)}, expected k1`);
    return v;
  } };
// a global maximum on a playlist with its OWN rotation (no limits): nothing switches now
C["global:maxPlay:own"] = { states: ["pending"],
  // (the global maximum's row shows with the global advance-on-end; the playlist's own rotation doesn't read it; no
  // global minimum, so a 2 s maximum is allowed — it is never under the minimum)
  async pre() { const s = await getSettings(); await post("/settings", { ...s, globalSwitchWhenVideoEnds: true, globalIntervalSeconds: 0 }); },
  async run(c) {
    c.k4 = await k4LoopEnd(c, 4500); if (!c.k4) return;
    await ui(limitDrive("global", "maximum", 2)); c.tChange = Date.now();
    await sleep(Math.min(3500, c.k4.end - Date.now() - 300));
    c.now = events.filter((e) => e._t >= c.tChange && e.event === "transition.scheduled" && e.align !== "end");
  }, check(c) {
    const v = limitSaved(c, "global", "maxPlaySeconds", 2);
    if (c.now.length) v.push(`a global 2 s maximum switched a playlist with its own rotation now (to ${c.now.map((e) => TITLE(e.path))})`);
    return v;
  } };

// a short playlist interval set while a scene plays (it never ends): the rotation advances off it to the next item
C["playlist:sceneInterval"] = { states: ["sceneS"], async run(c) {
    await ui(`${plOpen} m.setValue(${hms(2)}, 4, "s"); await m.sleep(300); m.setValue(${hms(1)}, 0, "m"); ${plClose}`);
    c.saved = (await http("GET", "/playlist/state")).json?.settings?.intervalSeconds;
    c.tChange = Date.now();
    c.sw = await waitFor(async () => events.some((e) => e._t >= c.tChange - 500 && e.event === "transition.scheduled" && e.path === SC[1]), 9000, 100);
    await waitSettled(8000, SC[1]);
    // stop rotating before the checks (another client's save: the playlist bar re-syncs)
    await post("/playlist/state", { settings: { intervalSeconds: 600 } }); await sleep(500);
  }, check(c) {
    const v = [];
    if (c.saved !== 4) v.push(`playlist interval ${c.saved} after the UI change, expected 4`);
    if (!c.sw) v.push("no switch off the scene within 9 s of a 4 s interval");
    if (c.after.cur?.path !== SC[1]) v.push(`/current ${TITLE(c.after.cur?.path)}, expected s2 (the playlist bar's next after s1)`);
    const e = c.evs.find((x) => x.event === "transition.scheduled" && x.path === SC[1]);
    if (e && e.effect_id == null) v.push("the interval's switch off the scene was a cut (transitions are on)");
    return v;
  } };

// "Separate timing for scenes and pictures" (advance-on-end only; player-adapter.md § Rotation): on → a scene / still image switches
// after "Switch scenes and pictures after" (never 0), the minimum / maximum apply to videos only. Driven through the real UI while s1
// plays: the toggle shows only under "Switch when video ends", the seconds field only while it's on; 4 s → s1 (playing
// for a while already: its play time counts since it showed) moves on to s2 now, with its transition.
const sceneTimingCheck = (c, savedOn, savedSecs) => {
  const v = [];
  if (savedOn !== true || savedSecs !== 4) v.push(`separate timing ${savedOn} / switch scenes after ${savedSecs} after the UI change, expected true / 4`);
  const early = c.evs.filter((e) => e.event === "transition.scheduled" && e._t < c.tChange - 300);
  if (early.length) v.push(`a switch before the scene timing was set (to ${early.map((e) => TITLE(e.path))}) — nothing should move s1 then`);
  if (!c.sw) v.push("no switch off s1 within 9 s of \"Switch scenes and pictures after\" 4 s");
  else {
    if (c.sw.align === "end") v.push("the scene's switch was align:end (a scene never ends — it must switch now)");
    if (c.sw.effect_id == null) v.push("the scene's switch was a cut (transitions are on)");
  }
  if (c.after.cur?.path !== SC[1]) v.push(`/current ${TITLE(c.after.cur?.path)}, expected s2 (the playlist bar's next after s1)`);
  return v;
};
// h + m zeroed BEFORE the seconds: the in-between 0 s total is a draft (PlayTimeInput min 1), never saved; an early
// switch here = it was saved as 1 s
const sceneSecsTo4 = (group) => `const iv = ${group}.querySelectorAll("input"); m.setValue(iv[0], 0, "h"); m.setValue(iv[1], 0, "m"); await m.sleep(200);
  m.setValue(iv[2], 4, "s"); iv[2].dispatchEvent(new FocusEvent("focusout", { bubbles: true }));`;
const plLabels = `[...document.querySelectorAll(".pl-modal .field-label, .pl-modal label.ck")].map((e) => e.textContent.trim())`;
C["playlist:sceneTiming"] = { states: ["sceneS"], async run(c) {
    // its own rotation: a 600 s timer (advance off) → the toggle isn't there; advance on → it is (on by default), with
    // the seconds field; 4 s
    await ui(plOpen); c.lab0 = await js(plLabels);
    await ui(`m.setCheck(m.plCheck("Switch when video ends"), true, "advance"); await m.sleep(400);`); c.lab1 = await js(plLabels);
    await ui(`m.setCheck(m.plCheck("Separate timing for scenes and pictures"), false, "separate off"); await m.sleep(300);`);
    c.rule1 = await ui(`return document.querySelector(".pl-modal [data-scene-rule]")?.textContent ?? "";`);
    await ui(`m.setCheck(m.plCheck("Separate timing for scenes and pictures"), true, "separate"); await m.sleep(300);
      ${sceneSecsTo4(`document.querySelectorAll(".pl-modal .hms")[2]`)} ${plClose}`);
    c.tChange = Date.now();
    await waitFor(async () => (c.sw = events.find((e) => e._t >= c.tChange - 1500 && e.event === "transition.scheduled" && e.path === SC[1])), 9000, 100);
    await waitSettled(8000, SC[1]);
    c.saved = (await http("GET", "/playlist/state")).json?.settings;
    // stop rotating before the checks: 30 min → s2 (a scene) stays
    await post("/playlist/state", { settings: { switchScenesAfterSeconds: 1800 } }); await sleep(500);
  }, check(c) {
    const v = sceneTimingCheck(c, c.saved?.separateSceneTiming, c.saved?.switchScenesAfterSeconds);
    if (c.saved?.switchWhenVideoEnds !== true) v.push(`playlist switchWhenVideoEnds ${c.saved?.switchWhenVideoEnds}, expected true`);
    if (c.lab0?.some((l) => /separate timing|switch scenes after/i.test(l))) v.push(`scene timing shown with "Switch when video ends" off: ${JSON.stringify(c.lab0)}`);
    if (!/switch at the minimum, or at the maximum if the minimum is off/.test(c.rule1 ?? "")) v.push(`the playlist modal (scene timing off) doesn't state the scene rule: ${JSON.stringify(c.rule1)}`);
    if (!c.lab1?.includes("Separate timing for scenes and pictures") || !c.lab1?.includes("SWITCH SCENES AND PICTURES AFTER")) v.push(`modal after advance on: ${JSON.stringify(c.lab1)} — expected "Separate timing for scenes and pictures" + "SWITCH SCENES AND PICTURES AFTER"`);
    return v;
  } };
C["global:sceneTiming"] = { states: ["sceneSGlobal"], async run(c) {
    // the globals: advance on, no limits, toggle off → s1 stays; the toggle row shows, the seconds row doesn't; on → it
    // does; 4 s
    await ui(settingsTab(`await m.sleep(200);`)); c.rows0 = await js(rowLabels);
    c.hint0 = await ui(`return m.row("Separate timing for scenes and pictures")?.querySelector(".shint")?.textContent ?? "";`);
    await ui(`m.setCheck(m.input("Separate timing for scenes and pictures"), true, "separate"); await m.sleep(500);`); c.rows1 = await js(rowLabels);
    await ui(sceneSecsTo4(`m.row("Switch scenes and pictures after")`));
    c.tChange = Date.now();
    await waitFor(async () => (c.sw = events.find((e) => e._t >= c.tChange - 1500 && e.event === "transition.scheduled" && e.path === SC[1])), 9000, 100);
    await waitSettled(8000, SC[1]);
    c.savedS = await getSettings();
    await post("/settings", { ...(await getSettings()), globalSwitchScenesAfterSeconds: 1800 }); await sleep(500);
  }, check(c) {
    const v = sceneTimingCheck(c, c.savedS?.globalSeparateSceneTiming, c.savedS?.globalSwitchScenesAfterSeconds);
    // the scene rule said plainly while the toggle is off (the one set, the minimum if both are — docs/decisions.md §
    // "A scene's minimum play time beats its maximum")
    if (c.hint0) v.push(`"Separate timing for scenes and pictures" has a hint (the owner wants none): ${JSON.stringify(c.hint0)}`);
    if (!c.rows0?.includes("Separate timing for scenes and pictures") || c.rows0?.includes("Switch scenes and pictures after")) v.push(`rotation rows with the toggle off: ${JSON.stringify(c.rows0)} — expected the toggle, no "Switch scenes and pictures after"`);
    if (!c.rows1?.includes("Switch scenes and pictures after")) v.push(`rotation rows with the toggle on: ${JSON.stringify(c.rows1)} — expected "Switch scenes and pictures after"`);
    return v;
  } };

// the backend restarted (dotnet watch, an app relaunch) while a scene plays: the same scene stays — no switch, the same
// worker — and the new backend says so (/current, the UI's playing mark)
let backendPid = Number(E.LIASCAPE_BACKEND_PID || 0);
const procAlive = (pid) => { try { return !/^\d+ \(.*\) Z/.test(fs.readFileSync(`/proc/${pid}/stat`, "utf8")); } catch { return false; } };
// SIGTERM, SIGKILL after `graceMs` (0: SIGKILL at once — the restart landing mid-request). An open page's WebSocket
// holds a graceful shutdown open (Kestrel's 30 s), as under `dotnet watch`, whose restart then kills it.
async function stopBackend(graceMs = 35000) {
  const old = backendPid;
  if (!old || !procAlive(old)) return;
  process.kill(old, graceMs ? "SIGTERM" : "SIGKILL");
  if (!(await waitFor(() => !procAlive(old), graceMs || 5000, 50))) { process.kill(old, "SIGKILL"); await waitFor(() => !procAlive(old), 5000, 50); }
}
async function restartBackend() {
  await win.loadURL("about:blank"); // the page's WebSocket would hold the old backend's shutdown open (Kestrel's 30 s)
  await stopBackend();
  return startBackend();
}
// a new backend on the same port (LIASCAPE_PORT), recorded for test-ui-matrix.sh's cleanup; true once it answers /health
async function startBackend() {
  const env = { ...process.env, LIASCAPE_PORT: new URL(U).port };
  for (const k of ["DISPLAY", "LIASCAPE_URL", "LIASCAPE_CLIPS", "LIASCAPE_OUT", "LIASCAPE_ONLY", "LIASCAPE_SHARD"]) delete env[k];
  const log = fs.openSync(E.LIASCAPE_BACKEND_LOG, "a");
  const ch = cp.spawn(E.LIASCAPE_DOTNET, [E.LIASCAPE_DLL, "serve"], { env, stdio: ["ignore", log, log] });
  fs.closeSync(log);
  backendPid = ch.pid; if (E.LIASCAPE_BACKEND_PID_FILE) fs.writeFileSync(E.LIASCAPE_BACKEND_PID_FILE, String(ch.pid));
  return waitFor(async () => (await http("GET", "/health")).json?.ok === true, 40000, 200);
}
C["restore:scene"] = { states: ["scene"], noSwitch: true, async run(c) {
    c.pid0 = workerOf(c.before.st, SC[0])?.pid;
    c.up = await restartBackend();
    await loadUi(); await sleep(500);
  }, check(c) {
    const v = [...sceneShown(c, SC[0]), ...samePid(c, SC[0])];
    if (!c.up) v.push("the restarted backend didn't answer /health");
    return v;
  } };

// The backend restarted UNDER AN OPEN PAGE (e.g. `dotnet watch` restarts the dev backend on a source change while the
// app stays open, and Vite's HMR of the same change re-runs the store's init into the outage — without a retry the
// Library tab shows the empty library's welcome for good, the playing wallpaper's title in the header). The page must pick
// up everything it mirrors from the backend by itself — no reload: the library (cards), the playlist bar, the settings
// (thumbnailAspect → --thumb-aspect), what plays — and never show [] for a read that failed.
const CFG = path.dirname(E.LIASCAPE_USER_MUTE); // the stack's ~/.config/liascape (settings.json, playlist_state.json)
const K5 = () => path.join(path.dirname(path.dirname(K[0])), "k5", "k5.mp4");
const ASPECT_CSS = { "1:1": "1 / 1", "16:9": "16 / 9" };
function editJson(file, fn) {
  const j = JSON.parse(fs.readFileSync(file, "utf8")); fn(j);
  fs.writeFileSync(file + ".mx", JSON.stringify(j, null, 2)); fs.renameSync(file + ".mx", file);
}
const keyIn = (o, name) => Object.keys(o).find((k) => k.toLowerCase() === name.toLowerCase()) ?? name[0].toUpperCase() + name.slice(1);
// what the page shows of the backend's data (read from the DOM, whichever tab — the cards are mounted on Library)
// (only what shows: a page kept hidden while another tab shows is still in the document — App.tsx)
const pageData = () => js(`({ cards: [...document.querySelectorAll(".card.lib:not([data-leaving])")].filter((c) => c.getClientRects().length).map((c) => c.querySelector(".lib-title")?.dataset.title).filter(Boolean).sort(),
  empty: !!document.querySelector('[data-welcome="empty"]'), playlistBar: [...document.querySelectorAll(".pl-item:not([data-leaving])")].filter((e) => e.getClientRects().length).map((e) => e.dataset.title),
  aspect: document.documentElement.style.getPropertyValue("--thumb-aspect") })`);
const libTitles = async () => ((await http("GET", "/library")).json || []).map((i) => i.title).sort();
// k5 (a copy of k4) leaves the library through the backend's own delete (the page's stale card is fine: the next cell reloads)
async function dropK5() {
  const it = ((await http("GET", "/library").catch(() => null))?.json || []).find((i) => i.videoPath === K5());
  if (it) await post("/library/delete", it);
}
C["restart:backend"] = { states: ["idle", "playlist"], noSwitch: true, async run(c) {
    // programArmed: the playlist bar on disk stays as it is (the program's items are the bar; rewriting it under a running
    // program is another cell's business) — the new backend must leave the armed program alone and the page resync to it
    c.prog0 = STATES[c.state].prog ? progOf(c.before.st) : null;
    c.wantBar = c.prog0 ? (c.before.ps?.videoPaths || []).map(TITLE) : ["k3", "k1"];
    const wantTitles = [...(await libTitles()), "k5"].sort();
    await stopBackend(3000);
    try {
      // while it's down, what another process changes (a CLI's WE sync, a hand edit, the next build's startup): an item
      // added, the thumbnail aspect flipped, the playlist bar rewritten
      fs.mkdirSync(path.dirname(K5()), { recursive: true }); fs.copyFileSync(K[3], K5());
      editJson(path.join(CFG, "settings.json"), (s) => { const k = keyIn(s, "thumbnailAspect"); c.aspect = (s[k] ?? "1:1") === "16:9" ? "1:1" : "16:9"; s[k] = c.aspect; });
      if (!c.prog0) editJson(path.join(CFG, "playlist_state.json"), (p) => { p[keyIn(p, "videoPaths")] = [K[2], K[0]]; });
      await sleep(500);
      c.up = await startBackend();
      c.firstLib = await libTitles(); // the new backend's first /library: whole, never an empty list while it loads
      c.recovered = await waitFor(async () => { const d = (c.page = await pageData());
        return JSON.stringify(d.cards) === JSON.stringify(wantTitles) && JSON.stringify(d.playlistBar) === JSON.stringify(c.wantBar) && d.aspect === ASPECT_CSS[c.aspect]; }, 12000, 200);
      c.want = { cards: wantTitles, playlistBar: c.wantBar, aspect: ASPECT_CSS[c.aspect] };
    } finally { await dropK5(); }
  }, check(c) {
    const v = [];
    if (!c.up) v.push("the restarted backend didn't answer /health");
    if (JSON.stringify(c.firstLib) !== JSON.stringify(c.want?.cards)) v.push(`the restarted backend's first /library: ${JSON.stringify(c.firstLib)}, expected ${JSON.stringify(c.want?.cards)}`);
    if (!c.recovered) v.push(`the open page didn't take the restarted backend's data within 12 s (no reload): shows ${JSON.stringify(c.page)}, expected ${JSON.stringify(c.want)}`);
    if (c.prog0) {
      // an armed program rides out the backend: the same item, the same armed switch, a play time that kept counting, and no
      // switch requested by anybody (noSwitch) — the page then shows what prog:main plays
      const p1 = progOf(c.after.st);
      if (!p1) v.push("the player's program is gone after the backend restart");
      else {
        if (p1.path !== c.prog0.path) v.push(`prog:main moved ${TITLE(c.prog0.path)} → ${TITLE(p1.path)} across the backend restart`);
        if (p1.played_ms < c.prog0.played_ms) v.push(`prog:main's play time ${c.prog0.played_ms} → ${p1.played_ms} ms across the backend restart (must only grow)`);
        if (p1.corr !== c.prog0.corr) v.push(`the armed switch was replaced across the backend restart (${c.prog0.corr} → ${p1.corr})`);
      }
    }
    return v;
  } };
// the page's first /library in flight when the backend dies (held at the request, the backend SIGKILLed, then let go):
// the failed read must not become the empty library's welcome, and the page fills itself once the backend is back
C["restart:midLibrary"] = { states: ["idle"], noSwitch: true, async run(c) {
    const wantTitles = await libTitles();
    let seen = false, release;
    const go = new Promise((r) => (release = r));
    const filter = { urls: [`${U}/library`] };
    session.defaultSession.webRequest.onBeforeRequest(filter, (d, cb) => { if (seen) return cb({}); seen = true; go.then(() => cb({})); });
    try {
      await win.loadURL(withToken(U + "/"));
      c.held = await waitFor(() => seen, 8000, 20);
      await sleep(600); // the page's other startup reads land
      await stopBackend(0);
    } finally { release(); session.defaultSession.webRequest.onBeforeRequest(filter, null); }
    await sleep(1500);
    c.during = await pageData();
    c.up = await startBackend();
    c.recovered = await waitFor(async () => JSON.stringify((c.page = await pageData()).cards) === JSON.stringify(wantTitles), 12000, 200);
    c.want = wantTitles;
    await js(PAGE);
  }, check(c) {
    const v = [];
    if (!c.held) v.push("the page's /library was never seen (nothing was held)");
    if (!c.up) v.push("the restarted backend didn't answer /health");
    if (!c.recovered) v.push(`after its /library failed mid-restart the page didn't recover the library within 12 s (no reload): shows ${JSON.stringify(c.page)}, expected cards ${JSON.stringify(c.want)}`);
    return v;
  } };
// the page STARTS while the backend is down (the dev UI is Vite's, another origin: an HMR update re-runs the store's
// init — the incident's path. Here: the built UI from file:// with ?api=<port>), then the backend comes up
C["restart:initDown"] = { states: ["idle"], noSwitch: true, async run(c) {
    const wantTitles = await libTitles();
    const ps = (await http("GET", "/playlist/state")).json;
    c.want = { cards: wantTitles, playlistBar: (ps?.videoPaths || []).map(TITLE), aspect: ASPECT_CSS[BASE_SETTINGS.thumbnailAspect ?? "1:1"] };
    await win.loadURL("about:blank");
    await stopBackend();
    await win.loadURL(withToken(`file://${E.LIASCAPE_UI_DIR}/index.html?api=${new URL(U).port}`)); // the backend admits its Origin "null" (test-ui-matrix.sh: LIASCAPE_DEV_ORIGINS)
    await sleep(2500);
    c.during = await pageData();
    c.up = await startBackend();
    c.recovered = await waitFor(async () => { const d = (c.page = await pageData());
      return JSON.stringify(d.cards) === JSON.stringify(c.want.cards) && JSON.stringify(d.playlistBar) === JSON.stringify(c.want.playlistBar) && d.aspect === c.want.aspect; }, 12000, 200);
    await js(PAGE);
  }, check(c) {
    const v = [];
    if (!c.up) v.push("the restarted backend didn't answer /health");
    if (!c.recovered) v.push(`a page started while the backend was down didn't load once it came up (12 s, no reload): shows ${JSON.stringify(c.page)}, expected ${JSON.stringify(c.want)}`);
    return v;
  } };

// A page loaded while an /apply is on its way (a reload, a second window): the backend announces B at the request
// (wallpaper-changed), the player starts it a moment later, and /current names B only from then. A page that missed the
// announcement and read /current before the start must still end on B — Stop, the now-playing line, B's card marked — with
// no further action.
//   reload      the real path: the page reloads the moment /apply answered (nothing held; the player takes ~0.4–1 s to start B
//               here, the page asks /current within ~0.1 s of loading)
// The others are made deterministic by holding the page's first /current and its /events socket:
//   wsLate      /current answered before the apply; the socket opens only after the player started B
//   wsEarly     /current answered before the apply; the socket opens the moment the announcement went out (seen on the
//               probe's own socket), before the player starts B (it takes ≥ 0.3 s to load B here)
//   staleReply  the socket is up for the announcement; /current, asked before the apply, answers only after B started
// (wsLate / wsEarly release nothing on /apply's reply: on a loaded box it can come as late as the player's start, the
// very moment the page's reads must straddle.)
for (const how of ["reload", "wsLate", "wsEarly", "staleReply"]) C[`load:afterApply:${how}`] = { states: ["idle", "single"], switch: true, async run(c) {
    c.target = c.state === "idle" ? K[1] : c.other;
    const t = TITLE(c.target), wsUrl = `${U.replace(/^http/, "ws")}/events*`, curUrl = `${U}/current*`;
    let curSeen = false, wsSeen = false, releaseCur, releaseWs;
    const curGo = new Promise((r) => (releaseCur = r)), wsGo = new Promise((r) => (releaseWs = r));
    const wr = session.defaultSession.webRequest;
    if (how === "reload") { /* nothing held */ } else if (how === "staleReply") wr.onHeadersReceived({ urls: [curUrl] }, (d, cb) => { if (curSeen) return cb({}); curSeen = true; curGo.then(() => cb({})); });
    else {
      wr.onBeforeRequest({ urls: [curUrl, wsUrl] }, (d, cb) => {
        if (/\/events/.test(d.url)) { if (wsSeen) return cb({}); wsSeen = true; return wsGo.then(() => cb({})); }
        if (curSeen) return cb({}); curSeen = true; curGo.then(() => cb({}));
      });
    }
    const started = () => events.find((e) => e._t >= c.t0 && e.event === "transition.started" && e.b?.path === c.target);
    try {
      c.tLoad = Date.now();
      if (how === "reload") {
        c.held = true; c.t0 = Date.now();
        const ap = await post("/apply", { path: c.target });
        if (ap.status !== 200) c.applyErr = `${ap.status} ${JSON.stringify(ap.json)}`;
        c.tLoad = Date.now();
        await win.loadURL(withToken(U + "/"));
        c.startedSeen = await waitFor(() => !!started(), 8000, 10);
        c.tStart = started()?._t;
      } else if (how === "staleReply") {
      const loading = win.loadURL(withToken(U + "/"));
      c.held = await waitFor(() => curSeen, 8000, 10);
      // the page's socket is up before the apply (its announcement reaches the page)
      c.wsUp = await waitFor(() => httpLog.some((r) => r.t >= c.tLoad && /\/events/.test(r.url)), 4000, 20);
      c.t0 = Date.now();
      const ap = await post("/apply", { path: c.target });
      if (ap.status !== 200) c.applyErr = `${ap.status} ${JSON.stringify(ap.json)}`;
      c.startedSeen = await waitFor(() => !!started(), 8000, 10);
      c.tStart = started()?._t;
      await sleep(150);
      c.tRelease = Date.now(); releaseCur();
      await loading;
      } else {
      const loading = win.loadURL(withToken(U + "/"));
      c.held = await waitFor(() => curSeen && wsSeen, 8000, 10);
      releaseCur();
      c.curBack = await waitFor(() => httpLog.some((r) => r.t >= c.tLoad && /\/current/.test(r.url)), 4000, 10);
      // the probe's own socket hears the announcement at the moment every open page would
      const ann = await backendEvents((m) => m.type === "wallpaper-changed" && m.payload?.path === c.target);
      try {
        c.t0 = Date.now();
        const ap = post("/apply", { path: c.target });
        c.announced = await ann.seen(8000);
        c.tAnn = ann.t;
        if (how === "wsEarly") releaseWs();
        const r = await ap;
        if (r.status !== 200) c.applyErr = `${r.status} ${JSON.stringify(r.json)}`;
        c.startedSeen = await waitFor(() => !!started(), 8000, 10);
        c.tStart = started()?._t;
        await sleep(150);
        releaseWs();
      } finally { ann.close(); }
      await loading;
      }
    } finally {
      releaseCur(); releaseWs();
      if (how === "staleReply") wr.onHeadersReceived(null); else if (how !== "reload") wr.onBeforeRequest(null);
    }
    await js(PAGE);
    c.page = null;
    c.shows = await waitFor(async () => { const p = (c.page = await ui(`return { stop: !!document.querySelector(".topbar [aria-label^=Stop]"),
        line: document.querySelector(".playlist-bar-head .status [data-st=playing]")?.textContent ?? null, marks: m.playing().cards };`));
      return p.stop && (p.line ?? "").includes(t) && p.marks.length === 1 && p.marks[0] === t; }, 4000, 100);
    // the top bar and the first card rows once the slot's cross-fade and the cards' glow settled (looked at: Stop, the
    // now-playing line, the marked card)
    await sleep(900);
    fs.writeFileSync(path.join(OUT, `mx-load-${how}-${c.state}.png`), (await win.webContents.capturePage({ x: 0, y: 0, width: 1400, height: 420 })).toPNG());
    // when the page's first /current and its socket came back (the order is the variant: proved nothing if it ran the other way)
    // (staleReply: the held one, released last — the page may ask /current again meanwhile)
    const back = (re, from = c.tLoad) => httpLog.find((r) => r.t >= from && re.test(r.url))?.t;
    c.tCur = back(/\/current/, how === "staleReply" ? c.tRelease : c.tLoad); c.tWs = back(/\/events/);
  }, check(c) {
    const v = [], t = TITLE(c.target), how = c.control.split(":").pop(), held = how === "wsLate" || how === "wsEarly";
    if (!c.held) return ["the page's first /current (and /events) were never seen — nothing was held, proved nothing"];
    if (c.applyErr) v.push(`/apply answered ${c.applyErr}`);
    if (held && !c.curBack) return [...v, "the page's held /current never came back before the apply — proved nothing"];
    if (held && !c.announced) return [...v, `the backend never announced ${t} (no wallpaper-changed on the probe's socket) — proved nothing`];
    if (!c.startedSeen) return [...v, `the player never started ${t} (no transition.started) — proved nothing`];
    const order = `/current back +${c.tCur - c.t0} ms, socket +${c.tWs - c.t0} ms, player started ${t} +${c.tStart - c.t0} ms`;
    console.log(`        ${c.state} × ${c.control}: ${order}`);
    if (c.tCur == null || c.tWs == null) return [...v, `the page's /current or socket never completed (${order}) — proved nothing`];
    if (how !== "staleReply" && c.tCur >= c.tStart) v.push(`/current came back after the player started ${t} (${order}) — proved nothing`);
    if (how === "reload" && c.tWs <= c.tLoad) v.push(`the page's socket opened before the apply (${order}) — proved nothing`);
    if (how === "wsLate" && c.tWs <= c.tStart) v.push(`the socket opened before the player started ${t} (${order}) — proved nothing`);
    if (how === "wsEarly" && c.tWs >= c.tStart) v.push(`the socket opened after the player started ${t} (${order}) — proved nothing`);
    if (held && c.tWs < c.tAnn) v.push(`the socket opened before the announcement (${order}, announced +${c.tAnn - c.t0} ms): the page heard it — proved nothing`);
    if (how === "staleReply" && (!c.wsUp || c.tCur <= c.tStart)) v.push(`the socket wasn't up before the apply, or /current came back before the player started ${t} (${order}) — proved nothing`);
    if (!c.shows) v.push(`the page loaded during the apply doesn't show ${t} playing 4 s after the player started it: Stop ${c.page?.stop}, now-playing line ${JSON.stringify(c.page?.line)}, marked ${JSON.stringify(c.page?.marks)}`);
    return v;
  } };

// A page loaded while the player doesn't answer (its compositor SIGSTOPped: the backend's quick queries time out and its
// stall breaker opens) still marks what plays: /current names the last path the player reported, never "nothing plays" —
// no event follows to correct it (LiascapePlayerMedia.CurrentPathOrLast).
C["load:duringStall"] = { states: ["single"], noSwitch: true, async run(c) {
    c.target = c.shown;
    const pid = (await ctl.call("hello")).pid;
    const state = () => { try { return fs.readFileSync(`/proc/${pid}/stat`, "utf8").replace(/^.*\) /, "")[0]; } catch { return null; } };
    await win.loadURL("about:blank");
    process.kill(pid, "SIGSTOP");
    try {
      c.stopped = await waitFor(() => state() === "T", 2000, 20);
      c.cur = (await http("GET", "/current")).json;
      await loadUi();
      c.shows = await waitFor(async () => { const p = (c.page = await ui(`return { marks: m.playing().cards, line: document.querySelector(".playlist-bar-head .status [data-st=playing]")?.textContent ?? null };`));
        return p.marks.length === 1 && p.marks[0] === TITLE(c.target) && (p.line ?? "").includes(TITLE(c.target)); }, 3000, 100);
      c.stillStopped = state() === "T";
    } finally { process.kill(pid, "SIGCONT"); }
    await sleep(3300); // the backend's stall breaker lets requests through 3 s after its last timeout
  }, check(c) {
    const t = TITLE(c.target);
    if (!c.stopped || !c.stillStopped) return [`the player's compositor wasn't stopped throughout (stopped ${c.stopped}, still ${c.stillStopped}) — proved nothing`];
    const v = [];
    if (c.cur?.path !== c.target) v.push(`/current during the stall named ${JSON.stringify(TITLE(c.cur?.path))}, want ${t} (what the player last reported)`);
    if (!c.shows) v.push(`a page loaded during the stall doesn't show ${t} playing: marked ${JSON.stringify(c.page?.marks)}, now-playing line ${JSON.stringify(c.page?.line)}`);
    return v;
  } };

// A page loaded while the player restarts (its compositor SIGKILLed: the supervisor brings it back from the snapshot with
// the same item) ends up marking what plays: in the gap /current says nothing plays (no player answers), and the restarted
// player resumes without a switch, so the backend tells every page what it shows once it's back
// (LiascapePlayerMedia.AnnounceShownAfterRestart). The page's first /current and its socket are held until the old
// compositor is gone, then let go together, so both are answered inside the gap (the socket's own re-read of /current too).
C["load:duringRestart"] = { states: ["single"], noSwitch: true, async run(c) {
    c.target = c.shown;
    c.pid0 = (await ctl.call("hello")).pid;
    const wsUrl = `${U.replace(/^http/, "ws")}/events*`, curUrl = `${U}/current*`;
    let curSeen = false, wsSeen = false, release;
    const go = new Promise((r) => (release = r));
    const wr = session.defaultSession.webRequest;
    wr.onBeforeRequest({ urls: [curUrl, wsUrl] }, (d, cb) => {
      if (/\/events/.test(d.url)) { if (wsSeen) return cb({}); wsSeen = true; return go.then(() => cb({})); }
      if (curSeen) return cb({}); curSeen = true; go.then(() => cb({}));
    });
    let loading;
    try {
      await win.loadURL("about:blank");
      loading = loadUi();
      c.held = await waitFor(() => curSeen && wsSeen, 8000, 10);
      process.kill(c.pid0, "SIGKILL");
      c.dead = await waitFor(() => !procAlive(c.pid0), 3000, 10);
      c.gapCur = (await http("GET", "/current")).json;
      c.tRel = Date.now(); release();
      // when the restarted compositor first answered (the page's reads must have come back before it)
      c.up = await waitFor(async () => { const h = await ctl.call("hello", {}, 500).catch(() => null); if (h && h.pid !== c.pid0) { c.tUp = Date.now(); return true; } return false; }, 10000, 20);
    } finally { release(); wr.onBeforeRequest(null); }
    await loading;
    const back = (re) => httpLog.find((r) => r.t >= c.tRel && re.test(r.url))?.t;
    c.tCur = back(/\/current/); c.tWs = back(/\/events/);
    c.shows = await waitFor(async () => { const p = (c.page = await ui(`return { marks: m.playing().cards, line: document.querySelector(".playlist-bar-head .status [data-st=playing]")?.textContent ?? null };`));
      return p.marks.length === 1 && p.marks[0] === TITLE(c.target) && (p.line ?? "").includes(TITLE(c.target)); }, 6000, 100);
    // /current and the page name the restored wallpaper while it still loads (`outputs[].pending`): the screen is judged once it
    // shows, however slow that load was. One that never does fails the oracle
    await waitFor(async () => { const o = Object.values((await ctl.call("state")).outputs ?? {}); return o.length > 0 && o.every((x) => !x.pending); }, 10000, 50);
  }, check(c) {
    const t = TITLE(c.target);
    if (!c.held) return ["the page's first /current and /events were never seen — nothing was held, proved nothing"];
    if (!c.dead) return [`the compositor ${c.pid0} didn't die after SIGKILL — proved nothing`];
    if (!c.up) return [`no restarted compositor answered within 10 s of SIGKILL of ${c.pid0}`];
    const order = `/current back +${c.tCur - c.tRel} ms, socket +${c.tWs - c.tRel} ms, restarted player answered +${c.tUp - c.tRel} ms`;
    console.log(`        ${c.state} × ${c.control}: ${order}`);
    if (c.gapCur?.path != null) return [`/current right after the kill named ${TITLE(c.gapCur.path)}: the player was already back — not in the gap, proved nothing`];
    if (c.tCur == null || c.tWs == null || c.tCur >= c.tUp || c.tWs >= c.tUp) return [`the page's /current or socket didn't come back inside the restart's gap (${order}) — proved nothing`];
    const v = [];
    if (!c.shows) v.push(`a page loaded during the player's restart doesn't show ${t} playing 6 s after: marked ${JSON.stringify(c.page?.marks)}, now-playing line ${JSON.stringify(c.page?.line)}`);
    return v;
  } };

// a scene's user properties (the card settings modal's "Scene properties"): s1's project.json declares `color` (the synthetic
// renderer's colour, WE-encoded — red by default), `clock` (bool) and `bars` (shown while clock is on). Oracle: s1's own
// picture (a pixel of its source), its source's scene_props, the worker's `properties` answer, the index, the modal.
const SP_GREEN = "0 255 0", SP_RED = "255 0 0";
async function scPixel(p) {
  const id = srcIdsOf(await ctl.call("state"), p)[0];
  if (!id) return null;
  const f = path.join(OUT, `mx-sp-${process.pid}.png`);
  try { await ctl.call("capture", { target: id, path: f }); } catch { return null; }
  return [...cp.execFileSync("ffmpeg", ["-nostdin", "-loglevel", "error", "-i", f, "-vf", "crop=1:1:100:100", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])].join(" ");
}
const waitPixel = (p, want, ms = 6000) => waitFor(async () => (await scPixel(p)) === want, ms, 150);
const liveSp = (st, p) => { const id = srcIdsOf(st, p)[0]; return id ? st.graph[id].scene_props : undefined; };
const spColor = (sp) => (Array.isArray(sp?.color) ? sp.color.map((x) => Math.round(x)) : sp?.color);
const spIndex = () => readScIndex()[SC_KEY(SC[0])]?.sceneProps ?? null;
const openSpModal = `await m.openSide("s1"); for (let i = 0; i < 50 && !document.querySelector("[data-scene-prop=color]"); i++) await m.sleep(100);`;
const spSet = (name, value) => post("/library/scene-props", { path: SC[0], name, value });
// set in the modal → live on the playing scene (same worker) → persisted; the bool hides its dependant at once
C["sceneProp:set"] = { states: ["scene"], async run(c) {
    await ui(`${openSpModal} m.setValue(document.querySelector('[data-scene-prop=color] input[type=color]'), "#00ff00", "color input");`);
    c.green = await waitPixel(SC[0], SP_GREEN);
    c.barsBefore = await ui(`return !!document.querySelector('[data-scene-prop=bars]');`);
    await ui(`m.setCheck(document.querySelector('[data-scene-prop=clock] input[type=checkbox]'), false, "clock");`);
    c.barsHidden = await waitFor(() => ui(`return !document.querySelector('[data-scene-prop=bars]');`), 4000, 100);
    c.workerOk = await waitFor(async () => (await workersProbe()).find((w) => w.path === SC[0])?.properties?.color?.ok === true, 4000, 100);
    await sleep(400); await ui(`m.closeModal();`);
  }, check(c) {
    const v = [];
    if (!c.green) v.push("s1 didn't turn green live");
    if (!c.workerOk) v.push("s1's worker never answered the colour (workers.properties.color.ok)");
    if (!c.barsBefore || !c.barsHidden) v.push(`"Bars" (condition clock.value): shown before ${c.barsBefore}, hidden after clock off ${c.barsHidden}`);
    const ix = spIndex();
    if (ix?.color !== "0 1 0" || ix?.clock !== false || Object.keys(ix).length !== 2) v.push(`s1's index sceneProps ${JSON.stringify(ix)}, expected {"color":"0 1 0","clock":false}`);
    const sp = liveSp(c.after.st, SC[0]);
    if (JSON.stringify(spColor(sp)) !== "[0,1,0]" || sp?.clock !== false) v.push(`s1's source scene_props ${JSON.stringify(sp)}`);
    return [...v, ...samePid(c, SC[0])];
  } };
// saved before s1 opens → applied at open; switched away (s2) and back (a new source): still applied
C["sceneProp:switch"] = { states: ["scene"], switch: true,
  async pre() { await spSet("color", "0 1 0"); },
  async run(c) {
    c.atOpen = await waitPixel(SC[0], SP_GREEN);
    await ui(`m.click(m.card("s2")?.querySelector(".thumb-wrap"), "card s2");`);
    c.away = await waitSettled(12000, SC[1]);
    await ui(`m.click(m.card("s1")?.querySelector(".thumb-wrap"), "card s1");`);
    c.back = await waitSettled(12000, SC[0]);
    c.green = await waitPixel(SC[0], SP_GREEN);
  }, check(c) {
    const v = [...sceneShown(c, SC[0])];
    if (!c.atOpen) v.push("a saved colour wasn't applied when s1 opened");
    if (!c.away || !c.back) v.push(`the switches didn't settle (away ${c.away}, back ${c.back})`);
    if (!c.green) v.push("after switching away and back, s1 isn't green (not re-applied at open)");
    if (JSON.stringify(spColor(liveSp(c.after.st, SC[0]))) !== "[0,1,0]") v.push(`s1's new source scene_props ${JSON.stringify(liveSp(c.after.st, SC[0]))}`);
    return v;
  } };
// a player crash (its compositor killed → supervised restart from the snapshot, then the settings re-apply): still applied
C["sceneProp:restart"] = { states: ["scene"],
  async pre() { await spSet("color", "0 1 0"); },
  async run(c) {
    c.pid0 = (await ctl.call("hello")).pid;
    process.kill(c.pid0, "SIGKILL");
    c.up = await waitFor(async () => { const h = await ctl.call("hello").catch(() => null); return !!h && h.pid !== c.pid0; }, 10000, 150);
    c.green = await waitPixel(SC[0], SP_GREEN, 10000);
  }, check(c) {
    const v = [...sceneShown(c, SC[0])];
    if (!c.up) v.push(`no new compositor after SIGKILL of ${c.pid0}`);
    if (!c.green) v.push("after the player restart, s1 isn't green");
    if (JSON.stringify(spColor(liveSp(c.after.st, SC[0]))) !== "[0,1,0]") v.push(`s1's restored source scene_props ${JSON.stringify(liveSp(c.after.st, SC[0]))}`);
    return v;
  } };
// the modal's "Default": live back to the scene's own value (sent explicitly — LWE has no reset), dropped from the index
C["sceneProp:reset"] = { states: ["scene"],
  async pre() { await spSet("color", "0 1 0"); },
  async run(c) {
    c.atOpen = await waitPixel(SC[0], SP_GREEN);
    await ui(`${openSpModal} m.click(document.querySelector('[data-scene-prop=color] button'), "color Default");`);
    c.red = await waitPixel(SC[0], SP_RED);
    await sleep(300); await ui(`m.closeModal();`);
  }, check(c) {
    const v = [];
    if (!c.atOpen) v.push("the saved colour wasn't applied at open");
    if (!c.red) v.push("Default didn't bring s1 back to red live");
    if (spIndex() !== null) v.push(`s1's index sceneProps ${JSON.stringify(spIndex())}, expected none`);
    if (JSON.stringify(spColor(liveSp(c.after.st, SC[0]))) !== "[1,0,0]") v.push(`s1's source scene_props ${JSON.stringify(liveSp(c.after.st, SC[0]))} (the default must be sent)`);
    return [...v, ...samePid(c, SC[0])];
  } };

// ================================================================ programs at the seams
// Every rotation runs inside the player's `prog:main` (state.programs[]); the backend only feeds it. These cells put the UI
// through the seams a program adds: its clocks standing still (a user pause, the cover hold, no monitor), an armed
// switch under edits, a backend that comes and goes, the start choice, the expert tier. The Signal's fake source is
// `headless.cover` (what Hyprland/Sway/wlr-ft report on Wayland); the stack's baseline settings never name
// PauseWhenCovered (default `maximized`).
async function coverFacts() {
  const srcs = (await ctl.call("probe", { name: "sources" }).catch(() => ({}))).sources || [];
  const st = await ctl.call("state");
  return { hold: await heldNow(), paused: (await ctl.call("get", { path: "player.paused" })).value === true, n: srcs.length, st,
    // `live`: not paused by its own node (an armed B waits paused by design — its pause ramp stays up, it plays at the handoff)
    eff: srcs.map((s) => s.effective_paused), live: srcs.map((s) => s.paused !== true), gp: srcs.map((s) => s.gains?.pause),
    pos: Object.fromEntries(srcs.map((s) => [s.id, s.time_pos])),
    fx: Object.entries(st.graph).filter(([, n]) => n && n.effect_id !== undefined).map(([id, n]) => [id, n.progress]), prog: progOf(st) };
}
const allEff = (f, want) => f.n > 0 && f.eff.every((e, i) => (want ? e === true : !f.live[i] || e === false));
const livePause = (f) => f.gp.filter((_, i) => f.live[i]);
const posMoved = (a, b) => Object.keys(a).some((id) => id in b && typeof a[id] === "number" && typeof b[id] === "number" && Math.abs(b[id] - a[id]) > 0.15);
const fxMoved = (a, b) => a.fx.some(([id, p]) => b.fx.some(([id2, p2]) => id === id2 && p !== p2));
const playedOf = (f) => f.prog?.played_ms;
// what a covered, held player looks like (f), as the Rust tests assert it: the user's pause never written, every source
// effectively paused with its pause ramp down
function heldFacts(f, what) {
  const v = [];
  if (!f.hold) v.push(`${what}: player.cover_hold_active is false`);
  if (!allEff(f, true)) v.push(`${what}: sources not all effective_paused ${JSON.stringify(f.eff)}`);
  if (livePause(f).some((g) => !(g <= -60))) v.push(`${what}: gain.pause ${JSON.stringify(f.gp)} (the pause ramp should be down)`);
  return v;
}
function liveFacts(f, what) {
  const v = [];
  if (f.hold) v.push(`${what}: player.cover_hold_active is still true`);
  if (!allEff(f, false)) v.push(`${what}: sources effective_paused ${JSON.stringify(f.eff)}`);
  if (livePause(f).some((g) => !(g >= -1))) v.push(`${what}: gain.pause ${JSON.stringify(f.gp)} (the pause ramp should be back up)`);
  return v;
}
async function uncover(c, key = "fEnd") {
  await cover("none"); c.released = await waitFor(async () => !(await heldNow()), 3000, 25);
  await sleep(800); c[key] = await coverFacts();
}

// --- cover:* — a window over the wallpaper pauses it (mode maximized by default), through every state that plays
const COVER_STATES = ["single", "playlist", "effect", "pending"];
C["cover:fullscreen"] = { states: COVER_STATES, noSwitch: true, async run(c) {
    c.f0 = await coverFacts();
    await cover("fullscreen"); c.t0 = Date.now();
    c.engaged = await waitFor(heldNow, 3000, 25); c.engMs = Date.now() - c.t0;
    await sleep(400); c.f1 = await coverFacts(); await sleep(1000); c.f2 = await coverFacts();
    await uncover(c, "f3");
    await waitSettled(10000); c.mid = false;
  }, check(c) {
    if (!c.engaged) return ["no cover hold within 3 s of a fullscreen window over every output (mode maximized)"];
    const v = [];
    if (c.engMs < 250) v.push(`the hold engaged after ${c.engMs} ms, under the 300 ms debounce`);
    v.push(...liveFacts(c.f0, "before the cover"), ...heldFacts(c.f1, "covered"));
    if (c.f1.paused || c.f2.paused) v.push("the cover wrote the user's pause (player.paused true)");
    if (posMoved(c.f1.pos, c.f2.pos)) v.push(`a source kept playing under the cover (${JSON.stringify(c.f1.pos)} → ${JSON.stringify(c.f2.pos)})`);
    if (fxMoved(c.f1, c.f2)) v.push(`the running effect moved under the cover (${JSON.stringify(c.f1.fx)} → ${JSON.stringify(c.f2.fx)})`);
    if (c.f1.prog && Math.abs(playedOf(c.f2) - playedOf(c.f1)) > 120) v.push(`the program's play time ran under the cover (${playedOf(c.f1)} → ${playedOf(c.f2)} ms)`);
    if (!c.released) v.push("the hold didn't release within 3 s of the window leaving");
    v.push(...liveFacts(c.f3, "uncovered"));
    if (!posMoved(c.f2.pos, c.f3.pos)) v.push("the picture didn't move again after the cover left");
    if (c.f3.prog && !(playedOf(c.f3) > playedOf(c.f2) + 300)) v.push(`the program's play time stayed (${playedOf(c.f2)} → ${playedOf(c.f3)} ms) after the cover left`);
    if (c.state === "effect" && c.after.st.transitions?.some((t) => t.phase === "running")) v.push("the effect never finished after the cover left");
    return v;
  } };
// one covered output of two keeps the wallpaper playing; both pause it; one leaving releases it
C["cover:oneOfTwo"] = { states: ["playlist"], noSwitch: true, async run(c) {
    await cover("fullscreen", "VIRTUAL-1"); await sleep(1100); c.one = await coverFacts();
    await cover("fullscreen", "VIRTUAL-2"); c.both = await waitFor(heldNow, 3000, 25); await sleep(300); c.fBoth = await coverFacts();
    await cover("none", "VIRTUAL-2"); c.rel = await waitFor(async () => !(await heldNow()), 3000, 25); await sleep(500); c.fOne = await coverFacts();
    await cover("none"); await sleep(300);
  }, check(c) {
    const v = [];
    if (c.one.hold || !allEff(c.one, false)) v.push(`one output of two covered: hold ${c.one.hold}, effective_paused ${JSON.stringify(c.one.eff)} (the wallpaper is still visible)`);
    if (!c.both) v.push("both outputs covered: no hold");
    else v.push(...heldFacts(c.fBoth, "both covered"));
    if (!c.rel) v.push("one output uncovered: the hold stayed"); else v.push(...liveFacts(c.fOne, "one uncovered"));
    return v;
  } };
// the setting live from the UI: fullscreen-only ignores a maximized window; Off releases at once; the default counts both
C["cover:modeLive"] = { states: ["playlist"], noSwitch: true, async run(c) {
    const pick = (opt) => ui(`m.tab("Settings"); for (let i = 0; i < 60 && !m.row("Pause behind windows"); i++) await m.sleep(100); await m.sleep(300); await m.select("Pause behind windows", ${JSON.stringify(opt)}); await m.sleep(400);`);
    await pick("A fullscreen window");
    c.saved = await waitFor(async () => (await getSettings()).pauseWhenCovered === "fullscreen", 4000);
    await cover("maximized"); await sleep(1100); c.maxIgnored = !(await heldNow());
    await cover("fullscreen"); c.fsHeld = await waitFor(heldNow, 3000, 25);
    await pick("Off"); c.offRel = await waitFor(async () => !(await heldNow()), 3000, 25);
    await pick("A fullscreen or maximized window");
    await cover("maximized"); c.maxHeld = await waitFor(heldNow, 3000, 25);
    await cover("none"); c.rel = await waitFor(async () => !(await heldNow()), 3000, 25);
    await sleep(500); c.fEnd = await coverFacts();
  }, check(c) {
    const v = [];
    if (!c.saved) v.push("pauseWhenCovered not saved as fullscreen");
    if (!c.maxIgnored) v.push("mode fullscreen: a maximized window held the wallpaper");
    if (!c.fsHeld) v.push("mode fullscreen: a fullscreen window didn't hold it");
    if (!c.offRel) v.push("switching the mode to Off while covered didn't release the hold (settings apply live)");
    if (!c.maxHeld) v.push("mode maximized: a maximized window didn't hold the wallpaper");
    if (!c.rel) v.push("the window leaving didn't release the hold");
    return [...v, ...liveFacts(c.fEnd, "end")];
  } };
// a fresh settings file (no PauseWhenCovered key) pauses on a maximized cover: the backend's default asserted onto a player
// whose prop was off — after a backend restart and the first switch (a new backend asserts its settings per player process)
C["cover:default"] = { states: ["single"], noSwitch: false, async run(c) {
    await ctl.call("set", { path: "player.pause_when_covered", value: "off" });
    await win.loadURL("about:blank"); await stopBackend(3000);
    editJson(path.join(CFG, "settings.json"), (s) => { delete s[keyIn(s, "pauseWhenCovered")]; c.hadKey = Object.keys(s).some((k) => k.toLowerCase() === "pausewhencovered"); });
    c.up = await startBackend();
    await post("/apply", { path: K[2] }); await waitSettled(10000, K[2]);
    c.setting = (await getSettings()).pauseWhenCovered;
    c.prop = await waitFor(async () => (await pget("player.pause_when_covered")) === "maximized", 5000, 100);
    await loadUi();
    await cover("maximized"); c.engaged = await waitFor(heldNow, 3000, 25); await sleep(300); c.f1 = await coverFacts();
    await uncover(c);
  }, check(c) {
    const v = [];
    if (!c.up) v.push("the restarted backend didn't answer /health");
    if (c.hadKey) v.push("the settings file still names pauseWhenCovered (the cell's fixture failed)");
    if (c.setting !== "maximized") v.push(`a settings file without PauseWhenCovered reads ${JSON.stringify(c.setting)}, expected maximized`);
    if (!c.prop) v.push("the player's pause_when_covered never became maximized after the new backend's first switch");
    if (!c.engaged) v.push("a maximized window over every output didn't hold the wallpaper with the default settings");
    else v.push(...heldFacts(c.f1, "covered by default"));
    return [...v, ...liveFacts(c.fEnd, "uncovered")];
  } };

// --- coverHeld: a playlist already held by the cover; the user's controls go through it
// user pause during the hold: the hold ends, the pause stays; the user's resume plays
C["cover:pause"] = { states: ["coverHeld"], noSwitch: true, async run(c) {
    c.f0 = await coverFacts();
    await cliStep(c, "toggle-pause"); await sleep(700); c.f1 = await coverFacts();
    await uncover(c, "f2");
    await cliStep(c, "toggle-pause"); await sleep(1000); c.f3 = await coverFacts();
  }, check(c) {
    const v = [...heldFacts(c.f0, "covered")];
    if (!c.f1.paused) v.push("the user's pause while covered didn't set player.paused");
    v.push(...heldFacts(c.f1, "paused while covered"));
    if (!c.f2.paused) v.push("the user's pause was lost when the cover left (player.paused false)");
    if (!allEff(c.f2, true)) v.push(`cover left: sources should stay paused by the user's pause ${JSON.stringify(c.f2.eff)}`);
    if (c.f2.hold) v.push("the cover hold is still active after the window left");
    if (c.f3.paused || !allEff(c.f3, false) || c.f3.hold) v.push(`the user's resume didn't play: paused ${c.f3.paused}, effective ${JSON.stringify(c.f3.eff)}`);
    if (!posMoved(c.f2.pos, c.f3.pos)) v.push("the picture didn't move after the user's resume");
    return v;
  } };
// pause then resume while still covered: the cover keeps holding; the window leaving then plays
C["cover:pauseResume"] = { states: ["coverHeld"], noSwitch: true, async run(c) {
    await cliStep(c, "toggle-pause"); await sleep(500); c.f1 = await coverFacts();
    await cliStep(c, "toggle-pause"); await sleep(800); c.f2 = await coverFacts();
    await uncover(c, "f3");
  }, check(c) {
    const v = [];
    if (!c.f1.paused) v.push("pause while covered: player.paused false");
    if (c.f2.paused) v.push("resume while covered: player.paused still true");
    v.push(...heldFacts(c.f2, "resumed but still covered"));
    return [...v, ...liveFacts(c.f3, "cover left")];
  } };
// a user switch under the cover: the hold stays (a switch is not a window leaving); B shows once the cover leaves
C["cover:next"] = { states: ["coverHeld"], async run(c) {
    c.want = succ(c.before.ps?.videoPaths, c.before.cur?.path);
    c.f0 = await coverFacts();
    await cliStep(c, "next"); await sleep(1500); c.f1 = await coverFacts();
    c.cur1 = (await http("GET", "/current")).json?.path;
    await uncover(c, "f2");
    await waitSettled(10000);
  }, check(c) {
    const v = [...heldFacts(c.f0, "covered")];
    if (!c.f1.hold) v.push("a next under the cover lifted the hold");
    if (!c.cli || c.cli.code !== 0) v.push("next failed");
    if (c.cur1 !== c.want) v.push(`/current ${TITLE(c.cur1)} 1.5 s after next under the cover, expected ${TITLE(c.want)}`);
    v.push(...expectShown(c, c.want, { effect: true }), ...liveFacts(c.f2, "cover left"));
    if (!c.after.st.programs?.[0] || progOf(c.after.st).path !== c.want) v.push(`prog:main is on ${TITLE(progOf(c.after.st)?.path)}, expected ${TITLE(c.want)}`);
    return v;
  } };
// the volume slider under the cover: applied to the held sources at once (the oracle checks gain.user), the hold unchanged
C["cover:volume"] = { states: ["coverHeld"], noSwitch: true, async run(c) {
    await ui(`m.tab("Settings"); await m.sleep(500); m.setValue(m.input("Volume"), 55, "Volume");`); await sleep(1000);
    c.f1 = await coverFacts();
    await uncover(c);
  }, check(c) {
    const v = [...heldFacts(c.f1, "volume changed under the cover")];
    if (c.after.s.volume !== 55) v.push(`settings.volume ${c.after.s.volume}, expected 55`);
    return [...v, ...liveFacts(c.fEnd, "cover left")];
  } };
// mute under the cover: muted at once, still muted when the cover leaves
C["cover:mute"] = { states: ["coverHeld"], flipMute: true, noSwitch: true, async run(c) {
    await cliStep(c, "toggle-mute"); await sleep(600); c.f1 = await coverFacts();
    await uncover(c);
  }, check(c) {
    const v = [...heldFacts(c.f1, "muted under the cover")];
    if (!userMuted()) v.push("the user mute isn't on");
    return [...v, ...liveFacts(c.fEnd, "cover left")];
  } };

// --- programHeld: the pending program (k4 → k1 → k2) paused by the user at ≥ 2.5 s of play: its clocks stand still
// user switches from the hold resume it (I1) and go through the program's own verbs
for (const a of ["next", "previous", "random"]) C[`prog:${a}`] = { ...C[`cli:${a}`], states: ["programHeld"], progOnly: true };
C["prog:trash:shown"] = { ...C["trash:shown"], states: ["programHeld"] };
const holdNoSwitch = (c) => c.evs.filter((e) => e.event === "transition.scheduled" && e.align !== "end").map((e) => `a switch was requested while held (to ${TITLE(e.path)}, align ${e.align})`);
const sameClock = (c) => {
  const a = progOf(c.before.st), b = progOf(c.after.st), v = [];
  if (!a || !b) return ["no program"];
  if (Math.abs(b.played_ms - a.played_ms) > 200) v.push(`the held program's play time moved ${a.played_ms} → ${b.played_ms} ms`);
  if (b.path !== a.path) v.push(`the held program moved ${TITLE(a.path)} → ${TITLE(b.path)}`);
  return v;
};
// a new minimum while held: saved, nothing switches, the clocks stand
C["prog:minPlay"] = { states: ["programHeld"], rearms: true, async run(c) {
    await ui(limitDrive("playlist", "minimum", 15)); c.tChange = Date.now(); await sleep(3000);
  }, check: (c) => [...limitSaved(c, "playlist", "intervalSeconds", 15), ...holdNoSwitch(c), ...sameClock(c)] };
// a maximum below the time already played, while held: nothing now; the user's resume then switches at once (the program
// saw the new maximum while its clock stood)
C["prog:maxPlay"] = { states: ["programHeld"], rearms: true, switch: true, async run(c) {
    await ui(limitDrive("playlist", "maximum", 2)); c.tChange = Date.now(); await sleep(3500);
    c.heldEvs = events.filter((e) => e._t >= c.tChange && e.event === "transition.scheduled" && e.align !== "end").length;
    c.held = await coverFacts();
    c.exp.paused = false; await cliStep(c, "toggle-pause"); c.tResume = Date.now();
    c.sw = await waitFor(async () => events.some((e) => e._t >= c.tResume - 200 && e.event === "transition.scheduled" && e.path === K[0] && e.align !== "end"), 6000, 100);
  }, check(c) {
    const v = limitSaved(c, "playlist", "maxPlaySeconds", 2);
    if (c.heldEvs) v.push(`${c.heldEvs} switch(es) requested while the program was held`);
    if (!c.held.paused) v.push("the user's pause was lifted by editing the maximum");
    if (Math.abs((playedOf(c.held) ?? 0) - (progOf(c.before.st)?.played_ms ?? 0)) > 200) v.push(`the held play time moved ${progOf(c.before.st)?.played_ms} → ${playedOf(c.held)} ms`);
    if (!c.sw) v.push("resuming past the new maximum didn't switch to k1 within 6 s");
    return v;
  } };

// --- programArmed: an edit under the armed switch keeps prog:main's next on the playlist bar's next (afterControl's progCheck).
// The existing edit cells also run there (an opt-in state is only entered by the controls that list it): the transition picker's
// effect (plTrEffect), the order (plShuffle), the incoming B removed from the playlist bar, and the incoming B trashed
const alsoIn = (name, st) => { C[name].states = [...(C[name].states ?? Object.keys(STATES).filter((n) => !STATES[n].optIn)), st]; };
alsoIn("playlistBarRemove:other", "programArmed");
alsoIn("trash:other", "programArmed");
alsoIn("restart:backend", "programArmed");

// --- plStart: "When the playlist starts again" (§ Playlist start)
const START_LABEL = { start_over: "Start over", resume: "Resume where it left off" };
const pickStart = (mode) => `${plOpen} m.click(m.byText(".pl-modal .seg-opt", ${JSON.stringify(START_LABEL[mode])}), "start choice"); ${plClose}`;
const startMode = async () => (await ctl.call("get", { path: "prog:main.start_mode" }).catch(() => ({}))).value;
const curPath = async () => (await http("GET", "/current")).json?.path;
const playBtn = `m.click(document.querySelector(".play-btn"), "Play");`;
const loadNamed = (name) => ui(`m.click(document.querySelector('button[title="Load playlist"]'), "load"); await m.sleep(500);
  m.click(m.byText(".pl-modal .pl-name", ${JSON.stringify(name)}), ${JSON.stringify(name)}); await m.sleep(150); m.click(m.byText(".pl-modal button", "Load"), "Load"); await m.sleep(900);`);
const PS_STATES = ["playlist", "pending"];
// B shown by the switch the cell's LAST step made (since `t`) — not the setup's own switches (a next, a Stop), which expectShown would count
function shownSince(c, want, t, { effect }) {
  const v = [], mine = c.evs.filter((e) => e._t >= t - 100 && e.event === "transition.scheduled" && e.align !== "end");
  if (c.after.cur?.path !== want) v.push(`expected ${TITLE(want)} on screen, /current says ${TITLE(c.after.cur?.path)}`);
  const to = mine.filter((e) => e.path === want);
  if (!to.length) v.push(`no switch to ${TITLE(want)} was requested by the last step (${JSON.stringify(mine.map((e) => TITLE(e.path)))})`);
  else if (effect && to[to.length - 1].effect_id == null) v.push(`switch to ${TITLE(want)} was a cut (transitions are on)`);
  if (mine.length > 2) v.push(`${mine.length} switches requested by the last step (storm?)`);
  return v;
}
// changing the choice while a playlist plays never moves the current play
C["plStart:change"] = { states: PS_STATES, rearms: true, noSwitch: true, async run(c) {
    c.p0 = progOf(await ctl.call("state"));
    await ui(pickStart("resume")); await sleep(600); c.m1 = await startMode(); c.s1 = (await http("GET", "/playlist/state")).json?.settings?.playlistStart;
    await ui(pickStart("start_over")); await sleep(600); c.m2 = await startMode(); c.s2 = (await http("GET", "/playlist/state")).json?.settings?.playlistStart;
  }, check(c) {
    const v = [...keptShown(c)];
    if (c.s1 !== "resume" || c.s2 !== "start_over") v.push(`the playlist saved ${c.s1} then ${c.s2}, expected resume then start_over`);
    if (c.m1 !== "resume" || c.m2 !== "start_over") v.push(`prog:main.start_mode ${c.m1} then ${c.m2}, expected resume then start_over (live)`);
    const p1 = progOf(c.after.st);
    if (p1 && c.p0 && (p1.path !== c.p0.path || p1.played_ms < c.p0.played_ms)) v.push(`the current play jumped: ${TITLE(c.p0.path)} @${c.p0.played_ms} → ${TITLE(p1.path)} @${p1.played_ms} ms`);
    return v;
  } };
// the global choice (a playlist that follows the globals): live on the program, the row says it applies next start
C["plStart:global"] = { states: ["playlistGlobal"], noSwitch: true, async run(c) {
    c.p0 = progOf(await ctl.call("state"));
    await ui(`m.tab("Settings"); for (let i = 0; i < 60 && !m.row("When the playlist starts again"); i++) await m.sleep(100); await m.sleep(300);
      await m.select("When the playlist starts again", "Resume where it left off"); await m.sleep(600);`);
    c.m1 = await startMode(); c.hint = await ui(`return m.row("When the playlist starts again")?.querySelector(".shint")?.textContent ?? "";`);
    c.saved = (await getSettings()).globalPlaylistStart;
  }, check(c) {
    const v = [...keptShown(c)];
    if (c.saved !== "resume") v.push(`globalPlaylistStart ${c.saved}, expected resume`);
    if (c.m1 !== "resume") v.push(`prog:main.start_mode ${c.m1}, expected resume (live)`);
    if (!/what's playing now carries on/.test(c.hint)) v.push(`the row's hint while a playlist plays: ${JSON.stringify(c.hint)}`);
    const p1 = progOf(c.after.st);
    if (p1 && c.p0 && (p1.path !== c.p0.path || p1.played_ms < c.p0.played_ms)) v.push(`the current play jumped: ${TITLE(c.p0.path)} → ${TITLE(p1.path)}`);
    return v;
  } };
for (const mode of ["start_over", "resume"]) {
  const name = mode === "start_over" ? "startOver" : "resume";
  // next (to the 2nd item), then Play on the playlist that is playing now: start over → item 1 at 0; resume → keeps playing where it is
  C[`plStart:${name}:playAgain`] = { states: PS_STATES, switch: true, rearms: true, async run(c) {
      await ui(pickStart(mode)); await sleep(500);
      c.bar = (await http("GET", "/playlist/state")).json?.videoPaths || [];
      await cliStep(c, "next"); await sleep(400); await waitSettled(10000); await sleep(1500);
      c.cur1 = await curPath(); c.p1 = progOf(await ctl.call("state")); c.tPlay = Date.now();
      await ui(playBtn); await sleep(1500);
    }, check(c) {
      const v = [];
      if (mode === "start_over") v.push(...shownSince(c, c.bar[0], c.tPlay, { effect: true }));
      else {
        v.push(...c.evs.filter((e) => e._t >= c.tPlay - 100 && e.event === "transition.scheduled" && e.align !== "end").map((e) => `Play on the playing playlist (resume) switched to ${TITLE(e.path)}`));
        if (c.after.cur?.path !== c.cur1) v.push(`/current ${TITLE(c.after.cur?.path)}, expected ${TITLE(c.cur1)} to keep playing`);
        const p = progOf(c.after.st);
        if (p && c.p1 && p.played_ms < c.p1.played_ms) v.push(`resume restarted the play time (${c.p1.played_ms} → ${p.played_ms} ms)`);
      }
      return [...v, ...armedCheck(c)];
    } };
  // next, Stop, Play: start over → item 1; resume → its resume point (the item it was on)
  C[`plStart:${name}:stopPlay`] = { states: PS_STATES, switch: true, rearms: true, async run(c) {
      await ui(pickStart(mode)); await sleep(500);
      c.bar = (await http("GET", "/playlist/state")).json?.videoPaths || [];
      await cliStep(c, "next"); await sleep(400); await waitSettled(10000); await sleep(1500);
      c.cur1 = await curPath(); c.p1 = progOf(await ctl.call("state"));
      await ui(`m.click(m.stopBtn(), "Stop");`);
      c.stopped = await waitFor(async () => !(await curPath()), 6000, 100);
      c.tPlay = Date.now(); await ui(playBtn); await sleep(1500);
    }, check(c) {
      const want = mode === "start_over" ? c.bar[0] : c.cur1;
      const v = [...shownSince(c, want, c.tPlay, { effect: false })];
      if (!c.stopped) v.push("Stop didn't stop");
      const p = progOf(c.after.st);
      if (mode === "resume" && p && c.p1 && p.played_ms < c.p1.played_ms - 200) v.push(`resume lost the play time (${c.p1.played_ms} → ${p.played_ms} ms)`);
      if (mode === "start_over" && p && p.played_ms > 4000) v.push(`start over began at ${p.played_ms} ms of play`);
      return [...v, ...armedCheck(c)];
    } };
  // A → B → A through the Load modal + Play: start over → A's first; resume → where A was left
  C[`plStart:${name}:ABA`] = { states: PS_STATES, switch: true, rearms: true,
    // (names unique per cell: a playlist's resume point lives in the player's resume.json for as long as the stack does)
    async pre(c) {
      c.nameA = `mxA-${c.state}-${mode}`; c.nameB = `mxB-${c.state}-${mode}`;
      await post("/playlist/save", { name: c.nameA, playlist: { videoPaths: [K[0], K[1], K[2]], settings: PS({ playlistStart: mode }), name: c.nameA } });
      await post("/playlist/save", { name: c.nameB, playlist: { videoPaths: [K[2], K[1], K[3]], settings: PS({ playlistStart: mode, intervalSeconds: 300 }), name: c.nameB } });
    },
    async run(c) {
      await loadNamed(c.nameA); await ui(playBtn); await sleep(800); await waitSettled(10000);
      c.a1 = await curPath();
      await cliStep(c, "next"); await sleep(400); await waitSettled(10000); await sleep(1200);
      c.a2 = await curPath();
      await loadNamed(c.nameB); await ui(playBtn); await sleep(800); await waitSettled(10000);
      c.b1 = await curPath();
      await loadNamed(c.nameA); c.tPlay = Date.now(); await ui(playBtn); await sleep(1500); await waitSettled(10000);
    }, check(c) {
      const v = [];
      if (c.a1 !== K[0]) v.push(`A played from ${TITLE(c.a1)}, expected its first item k1`);
      if (c.a2 !== K[1]) v.push(`A's next was ${TITLE(c.a2)}, expected k2`);
      if (c.b1 !== K[2]) v.push(`B played from ${TITLE(c.b1)}, expected its first item k3`);
      const want = mode === "start_over" ? K[0] : K[1];
      if (c.after.cur?.path !== want) v.push(`A → B → A (${mode}): A came back on ${TITLE(c.after.cur?.path)}, expected ${TITLE(want)}`);
      return v;
    } };
}

// --- parked: no monitor shows the wallpaper — rotating invisibly by default, held at the Expert level's "Hold"
// 3 s interval on a 3-clip timed playlist; outputs removed, then returned
const LEVEL = (l) => `for (let i = 0; i < 60 && !document.querySelector('[data-settings-level] [data-level="${l}"]'); i++) await m.sleep(100);
  m.click(document.querySelector('[data-settings-level] [data-level="${l}"]'), "level ${l}"); await m.sleep(400);`;
const EXPERT_HOLD = `m.tab("Settings"); ${LEVEL("expert")} for (let i = 0; i < 60 && !m.row("When no monitor shows the wallpaper"); i++) await m.sleep(100); await m.sleep(300);
  await m.select("When no monitor shows the wallpaper", "Hold until a monitor returns"); await m.sleep(500); m.tab("Library"); await m.sleep(500);`;
async function parkedRun(c, hold) {
  if (hold) { await ui(EXPERT_HOLD); c.heldSet = await waitFor(async () => (await getSettings()).rotateWhileParked === false && (await pget("prog:main.while_parked")) === "hold", 5000, 100); }
  await ctl.call("headless.remove_output", { name: "VIRTUAL-1" }); await ctl.call("headless.remove_output", { name: "VIRTUAL-2" });
  c.parked = await waitFor(async () => progOf(await ctl.call("state"))?.phase === "parked", 5000, 50);
  const ps = (await http("GET", "/playlist/state")).json;
  // hold: the interval counts from what the held item already played (the UI steps before parking take a few seconds),
  // so it's still 3 s short of due when the outputs return and the held item is what comes back
  const played = hold ? (progOf(await ctl.call("state"))?.played_ms ?? 0) : 0;
  await post("/playlist/state", { videoPaths: ps.videoPaths, settings: { ...ps.settings, intervalSeconds: hold ? Math.ceil((played + 3000) / 1000) : 3 }, name: null });
  c.p0 = progOf(await ctl.call("state")); c.t0 = Date.now();
  await sleep(hold ? 7000 : 9500);
  c.p1 = progOf(await ctl.call("state"));
  c.evParked = events.filter((e) => e._t >= c.t0 && e.event === "transition.scheduled");
  c.tBack = Date.now();
  await ctl.call("headless.add_output", { name: "VIRTUAL-1", width: 640, height: 360, hz: 60 });
  await ctl.call("headless.add_output", { name: "VIRTUAL-2", width: 320, height: 180, hz: 60 });
  c.shown = await waitFor(async () => { const s = Object.values(screen(await ctl.call("state"))); return s.length === 2 && s.every(Boolean); }, 8000, 100);
  await sleep(600); await waitSettled(8000);
  c.p2 = progOf(await ctl.call("state")); c.scr = Object.values(screen(await ctl.call("state")));
  c.sw2 = await waitFor(async () => events.some((e) => e._t >= c.tBack + 600 && e.event === "transition.scheduled"), 8000, 100);
  await waitSettled(8000);
}
C["parked:rotate"] = { states: ["playlist"], switch: true, rearms: true, async run(c) { await parkedRun(c, false); }, check(c) {
    const v = [];
    if (!c.parked) v.push("outputs gone: the program never reported phase parked");
    const n = c.evParked.length;
    if (n < 2 || n > 4) v.push(`${n} switches in 9.5 s parked at a 3 s interval, expected 2–4: ${c.evParked.map((e) => TITLE(e.path))}`);
    if (c.evParked.some((e) => e.parked !== true)) v.push("a parked switch wasn't requested as parked");
    if (c.evParked.some((e) => !String(e.origin).startsWith("program:"))) v.push(`a parked switch from ${c.evParked.map((e) => e.origin)}, expected the program`);
    if (new Set(c.evParked.map((e) => e.path)).size < 2) v.push(`parked 9.5 s at a 3 s interval and it showed ${JSON.stringify([...new Set(c.evParked.map((e) => TITLE(e.path)))])}: the rotation didn't run invisibly`);
    if (!c.shown) v.push("the outputs returned but nothing was shown");
    const last = c.p2?.path;
    if (c.scr.some((p) => p !== last)) v.push(`back from parked the screen shows ${c.scr.map(TITLE)}, prog:main is on ${TITLE(last)} (the last target)`);
    if (!c.sw2) v.push("the rotation didn't carry on after the outputs returned (no switch within 8 s of a 3 s interval)");
    return v;
  } };
C["parked:hold"] = { states: ["playlist"], switch: true, rearms: true, async run(c) { await parkedRun(c, true); }, check(c) {
    const v = [];
    if (!c.heldSet) v.push("the expert setting (Hold until a monitor returns) didn't reach prog:main.while_parked");
    if (!c.parked) v.push("outputs gone: the program never reported phase parked");
    if (c.evParked.length) v.push(`${c.evParked.length} switch(es) while parked in hold mode: ${c.evParked.map((e) => TITLE(e.path))}`);
    if (c.p1?.path !== c.p0?.path) v.push(`held program moved ${TITLE(c.p0?.path)} → ${TITLE(c.p1?.path)}`);
    if (Math.abs((c.p1?.played_ms ?? 0) - (c.p0?.played_ms ?? 0)) > 300) v.push(`the play time ran while parked in hold mode (${c.p0?.played_ms} → ${c.p1?.played_ms} ms)`);
    if (c.scr.some((p) => p !== c.p0?.path)) v.push(`back from parked the screen shows ${c.scr.map(TITLE)}, expected the held ${TITLE(c.p0?.path)}`);
    if (!c.sw2) v.push("the held rotation didn't resume after the outputs returned");
    return v;
  } };

// --- expert:toggle — the Settings levels through the UI (the top-bar picker), and what hiding does to the player: an
// Expert row hidden at Standard keeps its value and stays live; the "tucked away" note counts it and its Show raises the level (the
// pure-UI cases: probe-expert.js)
C["expert:toggle"] = { states: ["idle", "playlist"], noSwitch: true,
  async pre() { await post("/settings", { settingsLevel: "standard" }); },
  async run(c) {
    const R = JSON.stringify("When no monitor shows the wallpaper");
    const snap = () => ui(`const sec = [...document.querySelectorAll(".settings .ssection h3")].map((h) => h.textContent.trim());
      return { level: document.querySelector("[data-settings-level]")?.dataset.settingsLevel ?? null, sections: sec, expertRows: document.querySelectorAll("[data-expert]").length, row: !!m.row(${R}),
        tag: !!m.row(${R})?.querySelector("[data-expert-tag]"), sel: m.row(${R})?.querySelector(".sel")?.textContent?.trim() ?? null,
        hidden: document.querySelector("[data-hidden-changed]")?.dataset.hiddenChanged ?? null };`);
    const wp = () => (c.state === "playlist" ? pget("prog:main.while_parked") : Promise.resolve(null));
    await ui(`m.tab("Settings"); ${LEVEL("standard")} await m.sleep(300);`);
    c.s0 = await snap(); c.wp0 = await wp(); c.n0 = +(c.s0.hidden ?? 0); // the stack's own non-default hidden settings
    await ui(LEVEL("expert")); c.s1 = await snap();
    await ui(`await m.select(${R}, "Hold until a monitor returns"); await m.sleep(500);`);
    c.saved1 = await waitFor(async () => (await getSettings()).rotateWhileParked === false, 4000, 100);
    if (c.state === "playlist") await waitFor(async () => (await wp()) === "hold", 4000, 100);
    c.wp1 = await wp();
    await ui(LEVEL("standard")); c.s2 = await snap();
    c.kept = (await getSettings()).rotateWhileParked; c.wp2 = await wp();
    await ui(`m.click(document.querySelector("[data-hidden-show]"), "show"); await m.sleep(500);`); c.s2b = await snap();
    await ui(`m.row(${R})?.querySelector(".s-reset")?.click(); await m.sleep(600);`);
    await ui(LEVEL("standard"));
    c.saved3 = await waitFor(async () => (await getSettings()).rotateWhileParked === true, 4000, 100);
    if (c.state === "playlist") await waitFor(async () => (await wp()) === "rotate", 4000, 100);
    c.s3 = await snap(); c.wp3 = await wp(); c.lv3 = (await getSettings()).settingsLevel;
  }, check(c) {
    const v = [];
    if (c.s0.level !== "standard" || c.s0.expertRows || c.s0.row) v.push(`Standard hides the Expert rows: ${JSON.stringify(c.s0)}`);
    if (c.s1.level !== "expert" || !c.s1.row || !c.s1.tag || c.s1.sel !== "Keep rotating") v.push(`Expert shows them: ${JSON.stringify(c.s1)}`);
    if (!c.saved1) v.push("Hold until a monitor returns wasn't saved");
    if (c.state === "playlist") {
      if (c.wp0 !== "rotate") v.push(`prog:main.while_parked ${c.wp0} by default, expected rotate`);
      if (c.wp1 !== "hold") v.push(`prog:main.while_parked ${c.wp1} after choosing Hold, expected hold (live)`);
      if (c.wp2 !== "hold") v.push(`prog:main.while_parked ${c.wp2} after going back to Standard: hiding must not reset it`);
      if (c.wp3 !== "rotate") v.push(`prog:main.while_parked ${c.wp3} after the row's reset, expected rotate`);
    }
    if (c.s2.expertRows || c.s2.row) v.push(`hidden again at Standard: ${JSON.stringify(c.s2)}`);
    if (c.kept !== false) v.push(`going back to Standard changed rotateWhileParked to ${c.kept}`);
    if (+(c.s2.hidden ?? 0) !== c.n0 + 1) v.push(`the "tucked away" note should count one more (${c.n0 + 1}) while a hidden Expert value differs: ${JSON.stringify(c.s2)}`);
    if (c.s2b.level !== "expert" || !c.s2b.row) v.push(`the note's Show didn't raise the level to Expert: ${JSON.stringify(c.s2b)}`);
    if (!c.saved3) v.push("the row's reset didn't restore rotateWhileParked");
    if (+(c.s3.hidden ?? 0) !== c.n0) v.push(`after the reset the note should be back to ${c.n0}: ${JSON.stringify(c.s3)}`);
    return v;
  } };

// --- the backend away: a keybind reaches the program with no backend; a backend restart under an armed program doesn't move it
C["cli:next:backendDown"] = { states: ["playlist"], switch: true, async run(c) {
    c.bar = c.before.ps?.videoPaths || []; c.want = c.bar[2];
    await win.loadURL("about:blank");
    await stopBackend(3000); c.down = !procAlive(backendPid);
    const rs = await Promise.all([cli("next"), cli("next")]); // two keybinds at once, no backend: each reaches the player itself
    c.cli = rs.find((r) => r.code !== 0) ?? rs[0]; c.rs = rs;
    c.landed = await waitFor(async () => progOf(await ctl.call("state"))?.path === c.want, 8000, 100);
    await waitSettled(10000);
    c.progDown = progOf(await ctl.call("state"));
    c.up = await startBackend();
    await loadUi(); await sleep(500);
    await waitSettled(8000, c.want);
  }, check(c) {
    const v = [];
    if (!c.down) v.push("the backend didn't stop (the fixture failed)");
    if (!c.up) v.push("the restarted backend didn't answer /health");
    if (!c.landed) v.push(`two keybinds with no backend: prog:main is on ${TITLE(c.progDown?.path)}, expected ${TITLE(c.want)} (two items on)`);
    for (const e of c.evs) if (e.event === "transition.scheduled" && !String(e.origin).startsWith("program:")) v.push(`a switch from ${e.origin} to ${TITLE(e.path)} with no backend`);
    if (c.after.cur?.path !== c.want) v.push(`the new backend says ${TITLE(c.after.cur?.path)} plays, expected ${TITLE(c.want)}`);
    return v;
  } };

// `liascape toggle-loop-current` (a keybind toggle that loops the current wallpaper): a 3 s timed playlist;
// the keybind → prog:main.keep, no switch for 7 s, the topbar says so, /screens allLooping; again → the rotation resumes (a switch
// within ~4.5 s); with the backend stopped (the app closed) the CLI toggles it on the player itself and the new backend
// reports it; a Play of the playlist lifts it.
C["cli:loopCurrent"] = { states: ["playlist"], switch: true, async run(c) {
    const ps = (await http("GET", "/playlist/state")).json;
    await post("/playlist/state", { videoPaths: ps.videoPaths, settings: { ...ps.settings, intervalSeconds: 3 }, name: ps.name });
    await sleep(400);
    c.on = await cliStep(c, "toggle-loop-current"); c.tOn = Date.now();
    c.keep1 = await pget("prog:main.keep"); c.cur1 = await curPath();
    c.status1 = await ui(`await m.sleep(300); return document.querySelector(".playlist-bar-head .status")?.textContent ?? "";`);
    c.curKeep = (await http("GET", "/screens")).json?.allLooping;
    await sleep(7000);
    c.switchesKept = events.filter((e) => e._t >= c.tOn && e.event === "transition.scheduled").length;
    { const st = await ctl.call("state"); const lay = Object.entries(st.graph).find(([id]) => id.startsWith("lay:") && id.endsWith(":main"))?.[1];
      c.loop = lay?.content ? st.graph[lay.content]?.loop : undefined; }
    c.off = await cliStep(c, "toggle-loop-current"); c.tOff = Date.now();
    c.keep2 = await pget("prog:main.keep");
    c.status2 = await ui(`await m.sleep(300); return document.querySelector(".playlist-bar-head .status")?.textContent ?? "";`);
    c.resumed = await waitFor(() => events.some((e) => e._t >= c.tOff && e.event === "transition.scheduled"), 5500, 100);
    await waitSettled(8000);
    // the app closed: the one-shot CLI reaches the player itself; the next backend reads it from there
    await win.loadURL("about:blank");
    await stopBackend(3000); c.down = !procAlive(backendPid);
    c.closed = await cli("toggle-loop-current");
    c.keep3 = await pget("prog:main.keep");
    c.up = await startBackend(); await loadUi(); await sleep(500);
    c.curKeep3 = (await http("GET", "/screens")).json?.allLooping;
    // the now-playing line (it comes back after any timed status the page's startup shows)
    await waitFor(async () => /looping this one/.test(c.status3 = await ui(`return document.querySelector(".playlist-bar-head .status")?.textContent ?? "";`)), 9000, 200);
    // a Play lifts it
    await ui(`m.click(document.querySelector(".play-btn"), "Play");`); await sleep(800); await waitSettled(8000);
    c.keep4 = await pget("prog:main.keep");
    await post("/playlist/state", { videoPaths: ps.videoPaths, settings: ps.settings, name: ps.name });
  }, check(c) {
    const v = [];
    if (c.on?.code !== 0 || !/Looping .*\. The playlist stays on it until you toggle the loop again\./.test(c.on?.out ?? "")) v.push(`toggle-loop-current (on): exit ${c.on?.code}, said ${JSON.stringify(c.on?.out)}`);
    if (c.keep1 !== true) v.push(`prog:main.keep after toggle-loop-current: ${c.keep1}, expected true`);
    if (c.curKeep !== true) v.push(`/screens allLooping ${c.curKeep}, expected true`);
    if (!/^Looping /.test(c.status1 ?? "")) v.push(`topbar after toggle-loop-current: ${JSON.stringify(c.status1)}`);
    if (c.switchesKept) v.push(`${c.switchesKept} switch(es) within 7 s under the keep (3 s interval) — it must stay on ${TITLE(c.cur1)}`);
    if (c.loop !== true) v.push(`the kept video's loop ${c.loop}, expected true`);
    if (c.off?.code !== 0 || !/: The playlist moves on again from /.test(c.off?.out ?? "")) v.push(`toggle-loop-current (off): exit ${c.off?.code}, said ${JSON.stringify(c.off?.out)}`);
    if (c.keep2 !== false) v.push(`prog:main.keep after the 2nd toggle-loop-current: ${c.keep2}, expected false`);
    if (!/^The playlist moves on again from /.test(c.status2 ?? "")) v.push(`topbar after the 2nd toggle-loop-current: ${JSON.stringify(c.status2)}`);
    if (!c.resumed) v.push("no switch within 5.5 s of lifting the keep (3 s interval)");
    if (!c.down) v.push("the backend didn't stop (the fixture failed)");
    if (c.closed?.code !== 0 || c.keep3 !== true) v.push(`toggle-loop-current with the app closed: exit ${c.closed?.code} (${JSON.stringify(c.closed?.out)}), prog:main.keep ${c.keep3}`);
    if (!c.up) v.push("the restarted backend didn't answer /health");
    if (c.curKeep3 !== true) v.push(`the new backend's /screens allLooping ${c.curKeep3}, expected true (the player kept it)`);
    if (!/looping this one/.test(c.status3 ?? "")) v.push(`the reopened page's status line doesn't say it loops: ${JSON.stringify(c.status3)}`);
    if (c.keep4 !== false) v.push(`prog:main.keep after a Play: ${c.keep4}, expected false (a Play starts the rotation)`);
    return v;
  } };

// The hold ends or changes while the page is open and nobody tells it in the page's own words: a command plays what plays as
// a single wallpaper; the player crashes and is restored with the hold; the backend goes away, a command ends the hold on the
// player itself, and the next backend finds it so. After each the now-playing line says what the player has.
C["cli:loopEnds"] = { states: ["playlist"], switch: true, async run(c) {
    const ps = (await http("GET", "/playlist/state")).json; c.steps = [];
    await post("/playlist/state", { videoPaths: ps.videoPaths, settings: { ...ps.settings, intervalSeconds: 600 }, name: ps.name });
    await post("/playlist/play", { paths: ps.videoPaths }); await waitSettled(8000);
    const line = () => ui(`return document.querySelector(".playlist-bar-head .status [data-st=playing]:not(.out)")?.textContent ?? "";`);
    const step = async (when, want) => {
      const keep = await waitFor(async () => ((await pget("prog:main.keep")) === true) === want, 10000, 100);
      let l; const ok = await waitFor(async () => { l = await line(); return l && /looping this one/.test(l) === want; }, 12000, 100);
      c.steps.push({ when, want, keep: !!keep, ok: !!ok, line: l });
    };
    const loop = () => cliStep(c, "toggle-loop-current");
    await loop(); await step("held", true);
    const pid0 = (await ctl.call("hello")).pid;
    process.kill(pid0, "SIGKILL");
    c.up = await waitFor(async () => { const h = await ctl.call("hello", {}, 500).catch(() => null); return h && h.pid !== pid0; }, 10000, 50);
    await step("the player crashed and was restored", true);
    await stopBackend(3000); c.down = !procAlive(backendPid);
    c.closed = await cli("toggle-loop-current");
    c.upB = await startBackend();
    await step("let go while the backend was away", false);
    await loop(); await step("held again", true);
    c.applied = await cli(["apply", await curPath()]); await sleep(300);
    await step("liascape apply of what plays", false);
    await post("/playlist/play", { paths: ps.videoPaths }); await waitSettled(8000);
    await post("/playlist/state", { videoPaths: ps.videoPaths, settings: ps.settings, name: ps.name });
  }, check(c) {
    const v = [];
    if (!c.up || !c.down || !c.upB) v.push(`the fixture failed: player back ${c.up}, backend down ${c.down}, up ${c.upB}`);
    if (c.closed?.code !== 0 || c.applied?.code !== 0) v.push(`the commands: ${JSON.stringify([c.closed, c.applied])}`);
    for (const s of c.steps) if (!s.keep) v.push(`${s.when}: the player's keep isn't ${s.want} — proved nothing`);
      else if (!s.ok) v.push(`${s.when}: the line ${s.want ? "doesn't say" : "still says"} it loops: ${JSON.stringify(s.line)}`);
    return v;
  } };

// The runner's per-cell watchdog (test-ui-matrix.sh LIASCAPE_MATRIX_CELL_LIMIT) proven on a cell that never answers and
// whose Electron ignores SIGTERM, as a wedged one can: the run names it as an ERROR within
// the limit and goes on with the cells after it. Present only with LIASCAPE_MATRIX_TEST_HANG=1.
// Guard: scripts/test-matrix-watchdog.sh
if (E.LIASCAPE_MATRIX_TEST_HANG === "1") {
  C["mx:hang"] = { states: ["idle"], noSwitch: true, async run() {
      process.on("SIGTERM", () => {}); fs.writeFileSync(path.join(OUT, "mx-hang.started"), ""); await new Promise(() => {}); } };
  C["mx:passA"] = { states: ["idle"], noSwitch: true, async run() {} };
  C["mx:passB"] = { states: ["idle"], noSwitch: true, async run() {} };
}

// The runner's start-up marker (matrix-up.js) proven on a window whose page finished loading before the marker's listener
// was installed (Electron's `ready` and the first load can land before the setImmediate it waits for): loaded again now,
// long after this window loaded, it must still mark the probe up. Present only with LIASCAPE_MATRIX_TEST_LATEUP=1.
// Guard: scripts/test-matrix-watchdog.sh lateup
if (E.LIASCAPE_MATRIX_TEST_LATEUP === "1") {
  C["mx:lateUp"] = { states: ["idle"], noSwitch: true, async run(c) {
      const f = path.join(OUT, "late.up"), mod = require.resolve("./matrix-up"), was = process.env.LIASCAPE_MATRIX_UP_FILE;
      fs.rmSync(f, { force: true });
      process.env.LIASCAPE_MATRIX_UP_FILE = f; delete require.cache[mod];
      try { require(mod); await sleep(1500); } finally { process.env.LIASCAPE_MATRIX_UP_FILE = was; }
      c.lateUp = fs.existsSync(f);
      // The fallback for a window already there (matrix-up.js finishedLoad) is judged on stand-in web contents, one per state a
      // real one can be in. A real crashed renderer is not exercised: forcefullyCrashRenderer() doesn't make isCrashed() true
      // in the matrix's Electron, so the crashed stand-in only pins what finishedLoad does when isCrashed() is true.
      const { finishedLoad } = require(mod);
      const wc = (o) => ({ isDestroyed: () => false, isCrashed: () => false, isLoading: () => false, getURL: () => "http://127.0.0.1:1/", ...o });
      c.states = {
        loaded: finishedLoad(wc({})),
        crashed: finishedLoad(wc({ isCrashed: () => true })),
        loading: finishedLoad(wc({ isLoading: () => true })),
        noUrl: finishedLoad(wc({ getURL: () => "" })),
        errorPage: finishedLoad(wc({ getURL: () => "chrome-error://chromewebdata/" })),
        destroyed: finishedLoad(wc({ isDestroyed: () => true })),
      };
    }, check: (c) => [...(c.lateUp ? [] : ["matrix-up.js installed after the window's page had loaded wrote no marker: a window that opens before its listener would fail a healthy stack's start-up deadline"]),
      ...Object.entries({ loaded: true, crashed: false, loading: false, noUrl: false, errorPage: false, destroyed: false })
        .filter(([k, want]) => c.states[k] !== want).map(([k, want]) => `matrix-up.js finishedLoad(${k}) is ${c.states[k]}, expected ${want}: a window not up must not mark the stack up`)] };
}

// The failure recorder (failure-recorder.js) proven on a cell that fails on purpose: 25 waits (more than the ring keeps),
// a console error, a page request the backend answers 404 (its address carries the API token), a tab click, then a failed
// check. Present only with LIASCAPE_MATRIX_TEST_FAIL=1; mx:recPass is its passing neighbour (it must leave no files).
// Guard: scripts/test-failure-recorder.sh
if (E.LIASCAPE_MATRIX_TEST_FAIL === "1") {
  C["mx:recFail"] = { states: ["idle"], noSwitch: true, async run(c) {
      await js("window.__recFirst = 1");
      for (let i = 0; i < 25; i++) await sleep(3);
      await js(`console.error("recorder marker: the page complained")`);
      await js(`fetch("/no-such-recorder-path?token=" + sessionStorage.liascape_token).then((r) => r.status)`);
      await ui(`m.tab("Settings"); await m.sleep(100);`);
      // the screenshot shows what the page renders: the API token must be in none of its text or fields
      c.tokenShown = await js(`(() => { const t = sessionStorage.liascape_token; if (!t) return "the page has no token to look for";
        return (document.body.innerText + " " + [...document.querySelectorAll("input,textarea")].map((e) => e.value).join(" ")).includes(t); })()`);
    }, check: (c) => ["deliberate failure of the recorder's guard cell", ...(c.tokenShown === false ? [] : [`TOKEN VISIBLE in the page: ${c.tokenShown}`])] };
  C["mx:recPass"] = { states: ["idle"], noSwitch: true, async run() { await js("window.__recPass = 1"); } };
}

// Cells whose expectation waits on an owner decision: reported as KNOWN (with the reason), not FAIL.
const KNOWN = [];

// ---------------------------------------------------------------- run
// test-ui-matrix.sh's per-cell watchdog reads LIASCAPE_MATRIX_CELL_FILE while a cell runs: "<start ms>\t<last phase
// finished>\t<cell>" (gone between cells). A cell past the limit is killed with its Electron and named from this.
const CELL_FILE = E.LIASCAPE_MATRIX_CELL_FILE;
let cellT0 = 0;
function heartbeat(name, phase) {
  if (!CELL_FILE) return;
  if (phase === "start") cellT0 = Date.now();
  fs.writeFileSync(CELL_FILE + ".tmp", `${cellT0}\t${phase}\t${name}\n`); fs.renameSync(CELL_FILE + ".tmp", CELL_FILE);
}
const cellDone = () => { if (CELL_FILE) fs.rmSync(CELL_FILE, { force: true }); };
// a state's entry that didn't get there: what it saw (a SETUP is usually load: the run's timing, not a product bug)
async function notReached(stateName, logAt) {
  const st = await ctl.call("state").catch(() => null);
  return { result: "SETUP", violations: [`state ${stateName} not reached`],
    seen: st && { transitions: (st.transitions || []).map((t) => `${t.corr} ${t.phase} → ${TITLE(st.graph[t.to]?.path)}`), screen: Object.values(screen(st)).map(TITLE),
      current: TITLE((await http("GET", "/current")).json?.path) }, logs: logsSince(logAt) };
}
async function runCell(stateName, ctlName) {
  const S = STATES[stateName], K_ = C[ctlName];
  const c = { state: stateName, control: ctlName, exp: { ...S.exp } };
  // where each cell's time goes (cells.jsonl `phases`, ms) — what the matrix's speed work measures against
  let tp = Date.now(); const ph = (c.phases = {}); const lap = (k) => { const n = Date.now(); ph[k] = (ph[k] ?? 0) + n - tp; tp = n; heartbeat(`${stateName} × ${ctlName}`, k); };
  [c.shown, c.other] = S.roles();
  await reset(S.playlist?.()); lap("reset");
  if (S.pre) await S.pre(c);
  if (K_.pre) await K_.pre(c); // before the UI loads: it reads overrides/settings at start, like a real session
  const logAt = logSizes();
  await S.enter(c); lap("enter");
  if (c.ok !== false) { const miss = await loadUi(); lap("ui");
    if (miss) return { state: stateName, control: ctlName, result: "SETUP", violations: [miss], logs: logsSince(logAt) }; }
  if (c.ok !== false && S.late) { await S.late(c); lap("enter"); }
  if (c.ok === false) return { state: stateName, control: ctlName, ...(await notReached(stateName, logAt)) };
  c.before = await snapshot(); lap("snap");
  const t0 = Date.now(); const h0 = httpLog.length;
  try { await K_.run(c); } catch (e) { return { ...c, result: "ERROR", violations: [`control failed: ${e.message}`] }; }
  lap("run");
  if (c.skip) return { ...c, result: "SKIP" };
  const a = await afterControl(c, K_, ctlName, { t0, h0, lap, logAt });
  const v = a.violations;
  const known = v.length ? KNOWN.find(([re]) => re.test(`${stateName} × ${ctlName}`))?.[1] : undefined;
  return { state: stateName, control: ctlName, result: !v.length ? "PASS" : known ? "KNOWN" : "FAIL", violations: v, known, warnings: a.warnings, phases: ph,
    target: c.target ? TITLE(c.target) : undefined, shown: c.shown ? TITLE(c.shown) : undefined,
    logs: a.logs, player: a.player, http: a.http, events: a.events };
}

// After a control ran (c.before taken; `t0` / `h0` marked as it started): settle the way the control asks, snapshot, then
// EVERY check — the oracle against the expectations (the state's, the control's `exp` / flipPause / flipMute, what its
// `run` set), the control's own `check`, the events (a failed / errored switch, a rejected property, an unexpected cancel,
// a switch from a noSwitch control), HTTP errors, the CLI's exit, and the UI's playing mark + playlistBar against the backend.
// Shared by a matrix cell (runCell) and every fuzz step (fuzzStep).
// `fuzz`: in a chain an armed advance-on-end switch can fire ON ITS OWN mid-step (k4 is 10 s) — `rotated`. What that makes
// unknowable from outside is skipped: the control's own check (its before/after comparisons) and the "no switch" / "no
// cancel" event checks; the oracle and every other check still run.
// A keybind switch (next / previous / random) in a program is taken once the program reported a `program.current` since the step
// began, or its prog:main.path moved off what the step started with. Not owed: a single wallpaper (no program, or < 2 items —
// the backend's library step), `previous` at a fresh session's first item (nothing before it).
const KEYBIND_SWITCH = /^cli:(next|previous|random)(-keep)?$/;
async function keybindTaken(c, ctlName, t0) {
  if (!KEYBIND_SWITCH.test(ctlName)) return true;
  const p0 = c.before && progOf(c.before.st);
  if (!p0 || (p0.items ?? 0) < 2 || (ctlName.startsWith("cli:previous") && c.fresh)) return true;
  if (events.some((e) => e._t >= t0 && e.event === "program.current")) return true;
  return progOf(await ctl.call("state"))?.path !== p0.path;
}
// The player's program against what the backend and the screen say (the `prog` states): it exists, it is on /current's item,
// and the switch it armed goes where the player's transition goes
function progCheck(c) {
  const p = progOf(c.after.st), v = [];
  if (!p) return ["the player has no program (prog:main): a rotation runs inside it"];
  if (!c.noOutput && c.exp.settled && c.after.cur?.path && p.path && p.path !== c.after.cur.path) v.push(`prog:main is on ${TITLE(p.path)} but /current says ${TITLE(c.after.cur.path)}`);
  const armed = armedTo(c.after.st);
  if (c.pending && !c.noOutput && armed.length === 1) {
    if (p.next && p.next !== armed[0]) v.push(`prog:main.next is ${TITLE(p.next)} but the armed switch goes to ${TITLE(armed[0])}`);
    if (!c.exp.paused && p.phase !== "armed") v.push(`prog:main.phase ${p.phase} with a switch armed (expected armed)`);
  }
  return v;
}
async function afterControl(c, K_, ctlName, { t0, h0, lap, logAt, fuzz = false }) {
  // fuzz: what the page sent is answered, and a keybind's switch the program hasn't taken yet (no `program.current` since the
  // step began and prog:main.path unmoved) is taken, before the step settles and before it looks — a cell's fixed waits assume an
  // unloaded box; a chain runs long enough to meet a loaded one (a debounced persist still in flight, a next that "stayed")
  const pageQuiet = () => (fuzz ? waitFor(async () => (await keybindTaken(c, ctlName, t0)) && (await js("window.__mxInflight || 0")) === 0, 4000, 50) : null);
  await pageQuiet();
  if (K_.exp) Object.assign(c.exp, K_.exp);
  if (K_.flipPause) c.exp.paused = !c.exp.paused;
  if (K_.flipMute) c.exp.muted = !(c.exp.muted ?? false);
  if (K_.switch) { await sleep(400); await waitSettled(); c.exp.settled = true; } else await sleep(800);
  // fuzz: an armed advance-on-end switch fired ON ITS OWN during the step — let it land, so the checks below see where
  // it went, not its middle (mid-effect /current is already the incoming side while the screen + UI still show A)
  if (fuzz && rotatedDuring(c.before, events.filter((e) => e._t >= t0))) await waitSettled();
  await pageQuiet();
  lap("settle");
  if (!c.mid) c.exp.settled = c.exp.settled ?? !c.pending;
  if (c.mid) c.exp.settled = false;
  c.after = await snapshot(); lap("snap");
  c.evs = events.filter((e) => e._t >= t0);
  const rotated = fuzz && rotatedDuring(c.before, c.evs);
  const v = [...oracle(c.after, c.exp), ...(K_.check && !rotated ? K_.check(c, c.before, c.after) : [])];
  // a keybind's next/prev/random in a program is a verb the player's program takes: no `program.current` after the waits above
  // and prog:main.path unmoved — the program never took it (the keybind did nothing)
  if (fuzz && !rotated && !(await keybindTaken(c, ctlName, t0))) v.push(`the program never took a keybind's "${ctlName.replace(/^cli:/, "")}" (no program.current since the step began, prog:main.path unmoved > 4 s later; /current timed=${c.after.cur?.timed})`);
  if (STATES[c.state]?.prog && !rotated) v.push(...progCheck(c));
  if (K_.progOnly) for (const e of c.evs) if (e.event === "transition.scheduled" && !String(e.origin).startsWith("program:")) v.push(`a switch from ${e.origin} to ${TITLE(e.path)}: the program's own verbs should drive a rotation`);
  for (const e of c.evs) {
    if (e.event === "transition.failed" && !K_.expectFail) v.push(`transition.failed ${e.corr}: ${e.reason}`);
    if (e.event === "source.error" && !K_.expectFail && !(K_.allowErr && K_.allowErr(e))) v.push(`source.error ${e.source ?? ""}: ${e.reason}`);
    if (e.event === "source.rejected") v.push(`source.rejected ${e.prop}: ${e.reason}`);
    if (rotated) continue;
    if (e.event === "transition.cancelled" && !K_.switch && !K_.rearms && !ctlName.startsWith("pl") && !ctlName.startsWith("playlistBar") && !ctlName.startsWith("trash")) v.push(`a switch was cancelled (${e.corr}, ${e.reason})`);
    if (e.event === "transition.scheduled" && K_.noSwitch) v.push(`a switch was requested (${TITLE(e.path)})`);
  }
  const asset = /\/(media|img|anim|assets|transitions)\b|favicon|icons\.svg/;
  // the item sidebar's Workshop lookups answer 404 for an id Steam has no public item for — every fixture's made-up id, so
  // the sidebar shows none of them; any other status from them is still a failure
  const noSuchItem = /\/workshop\/(comments|creator|counts)\?/;
  for (const r of httpLog.slice(h0)) if (r.status >= 400 && r.status !== 409 && !asset.test(r.url) && !(r.status === 404 && noSuchItem.test(r.url))) v.push(`HTTP ${r.status} ${r.method} ${r.url.replace(U, "")}`);
  // the page as the cell left it, before the checks below bring it back to the Library
  if (v.length) await rec.capture();
  if (c.exp.settled && !c.noOutput) {
    const p = await ui(`await m.toLibrary(); return m.playing();`).catch(() => null);
    const cur = c.after.cur?.path ? TITLE(c.after.cur.path) : null;
    if (p && cur && !p.cards.includes(cur)) v.push(`UI marks ${JSON.stringify(p.cards)} as playing, backend plays ${cur}`);
  }
  // the playlist bar the UI shows == the backend's playlist (a stale playlistBar saves itself back over it)
  const playlistBar = await ui(`await m.toLibrary(); return m.barItems().map((e) => e.dataset.title);`).catch(() => null);
  const want = (c.after.ps?.videoPaths || []).map(TITLE);
  if (playlistBar && JSON.stringify(playlistBar) !== JSON.stringify(want)) v.push(`UI playlistBar ${JSON.stringify(playlistBar)}, backend playlist ${JSON.stringify(want)}`);
  // what the page showed when its marks or bar disagreed (another tab, still loading, reloaded, "nothing plays")
  if (v.some((x) => /^UI (marks|playlistBar)/.test(x))) v.push(`  the page: ${JSON.stringify(await js(PAGE_SEEN).catch((e) => String(e)))}`);
  if (c.cli && c.cli.code !== 0) v.push(`the command exit ${c.cli.code} (${c.cli.ms} ms): ${c.cli.out.trim().slice(0, 200)}`);
  // load-dependent (the user's desktop shares the machine): a warning with the CLI's own phase line, not a FAIL
  const warnings = c.cli && c.cli.code === 0 && c.cli.ms > 3000 ? [`the command took ${c.cli.ms} ms: ${c.cli.out.trim().slice(0, 300)}`] : undefined;
  lap("post");
  // a failed switch: the player's own story of it (ctl logs {corr}) + what each source was doing, while the stack lives
  let player;
  const failed = v.length && c.evs.find((e) => e.event === "transition.failed");
  if (failed) player = {
    logs: ((await ctl.call("logs", { corr: failed.corr, limit: 120 }).catch(() => null))?.events || [])
      .map((e) => `${e.t_mono_ms?.toFixed(0)} ${e.comp} ${e.kind} ${JSON.stringify(Object.fromEntries(Object.entries(e).filter(([k]) => !["t_mono_ms", "t_wall", "comp", "kind", "corr", "level"].includes(k))))}`.slice(0, 400)),
    warns: ((await ctl.call("logs", { min_level: "warn", limit: 40 }).catch(() => null))?.events || []).map((e) => `${e.t_mono_ms?.toFixed(0)} ${e.kind} ${JSON.stringify(e).slice(0, 300)}`),
    sources: await ctl.call("probe", { name: "sources" }).catch((e) => String(e)),
    source: ((await ctl.call("logs", { kind_prefix: "source.", limit: 300 }).catch(() => null))?.events || [])
      .filter((e) => e.kind !== "source.position").map((e) => `${e.t_mono_ms?.toFixed(0)} ${e.kind} ${JSON.stringify(Object.fromEntries(Object.entries(e).filter(([k]) => !["t_mono_ms", "t_wall", "comp", "kind", "level"].includes(k))))}`.slice(0, 300)),
  };
  return { violations: v, warnings, player, rotated,
    logs: v.length ? logsSince(logAt) : undefined,
    http: v.length ? httpLog.slice(h0).filter((r) => !asset.test(r.url)).map((r) => `+${r.t - t0}ms ${r.method} ${r.url.replace(U, "")} ${r.status}`) : undefined,
    events: v.length || rotated ? c.evs.map((e) => `+${e._t - t0}ms ${e.event} ${e.corr ?? ""} ${e.path ? TITLE(e.path) : ""} ${e.reason ?? ""} ${e.effect_id ?? ""}${e.align ? ` align:${e.align}` : ""}`.trim()) : undefined };
}
// an armed align:end switch (advance-on-end) fired on its own around this step: in flight when it began, or started /
// handed off / done during it
const alignOf = (corr) => events.find((e) => e.event === "transition.scheduled" && e.corr === corr)?.align;
function rotatedDuring(before, evs) {
  if ((before.st.transitions || []).some((t) => t.phase !== "waiting_start" && t.phase !== "done" && alignOf(t.corr) === "end")) return true;
  return evs.some((e) => (e.event === "transition.started" || e.event === "transition.handoff" || e.event === "transition.done") && alignOf(e.corr) === "end");
}

// ================================================================ fuzz: random chains of controls (test-ui-matrix.sh --fuzz)
// A cell runs ONE control from a fresh state; bugs keep turning up at combinations nobody listed. A fuzz run enters a
// random start state (the matrix's own, minus the opt-in ones), then applies LIASCAPE_FUZZ_STEPS controls picked at random —
// a seeded PRNG (LIASCAPE_FUZZ_SEED + the run's index → the same picks) — from the ones eligible in the state the stack is in
// NOW, and after EACH step runs every check a cell runs (afterControl). A run stops at its first failing step.
//   - The state a step sees is DERIVED from what runs (fuzzContext): its label (a STATES name, by precedence idle >
//     noOutput > pausedEffect > effect > paused > muted > pending(Global) > playlist(Global) > single — a control's
//     `states` must list it; an unrestricted control runs under every label: the matrix leaves its opt-in states to the
//     controls that list them only to bound its size), the roles (shown = on screen / the outgoing A, other = the
//     incoming B / the armed B / the playlist bar's next / an off-screen item) and the flags the checks read (playlist, pending
//     = advance-on-end, fresh = at the session's first history item, mid = mid-effect, cutsOk = a transition is off).
//   - The EXPECTATIONS carry across steps instead: paused / muted go from the start state's `exp` through every control's
//     exp / flipPause / flipMute / what its run set, exactly as in a cell — a pause or mute silently lost still fails;
//     noOutput holds for the whole run.
//   - A control's `pre` (its fixture — an override, a saved playlist, a setting — written over HTTP BEFORE the UI loads
//     in a cell) runs right before its step, then the UI reloads: the backend pushes none of those writes to the page.
//   - Between steps the page goes back to the Library tab with no selection: a cell starts on a fresh page, and a
//     leftover Ctrl+click selection makes a later card action repeat to every selected card.
// LIASCAPE_FUZZ_REPLAY='<state>:<c1>,<c2>,…' reruns exactly that sequence (what a failure prints), eligibility unchecked.
// The seed reproduces a run's picks while the states it passes through derive the same (a natural advance-on-end switch
// can land a step earlier or later under load); the replay is exact. Results: <LIASCAPE_OUT>/fuzz.jsonl, one record per run.
//
// Which controls a chain may use, and when — the first matching rule wins; every other control: any step its `states`
// allow.  exclude: never.  last: only as a run's LAST step — what it leaves behind, the later controls' expectations
// can't follow.  when(x): only while x (the derived context) holds — the control's drive or check assumes a starting
// value.  shrinks: takes an item out of the playlist bar — only while it holds ≥ 3 (never below 2: a one-item playlist has
// nowhere to go next, an empty one isn't specified).  removes(x): the item it takes out — when that's what a running
// playlist plays, only as the last step (the backend goes on from the removed item's old place, which no later "the
// playlistBar's next" expectation can know).
const sameIds = (a, b) => JSON.stringify(a) === JSON.stringify(b);
const ownTr = (x, ids, ms) => x.ps.transitionEnabled !== false && sameIds(x.ps.transitionEffectIds, ids) && (ms === undefined || x.ps.transitionDurationMs === ms);
const gTrOn = (x) => x.s.globalTransitionEnabled !== false;
const notInPlaylistBar = (x) => K.some((p) => !x.playlistBar.includes(p));
// an item control's check wants its value saved as the item's own — one equal to the global is saved as "follows the
// global" instead (LibraryService.SaveVolumeOverride/SaveSpeedOverride), so only while the global is something else
const offGlobal = (vol, spd) => (x) => (vol === undefined || ![].concat(vol).includes(x.s.volume)) && (spd === undefined || Math.abs(x.s.speed - spd) > 1e-6);
const FUZZ_RULES = [
  [/^race:|^plState:partial$/, { exclude: "backend-only HTTP stress (no UI) that rewrites the playlist / index under the run" }],
  [/^apply:broken$/, { exclude: "a switch that FAILS on purpose (expectFail): its transition.failed would fail every later step" }],
  [/[sS]cene|^vram:|^settings:vram|^next:[sv]→/, { exclude: "the scene controls: scene support on + their own scene fixtures (a crashing scene, the fake VRAM probe, a backend restart)" }],
  [/autoMute/, { exclude: "synthetic streams on the private audio server + Auto-Mute's delays outlive a step" }],
  [/^settings:resetAll$/, { exclude: "puts every setting back to its default: the later steps' expectations (volume, speed, the level) can't follow" }],
  [/^debug:/, { exclude: "turn the page's debug bridge and readout on and off, which a chain's later steps would then measure through" }],
  [/^monitor:/, { exclude: "unplugs outputs and sets a monitor's rate: their own fixtures" }],
  [/^shuffle:/, { exclude: "their own idle / playlist4 fixtures (a 4-item playlist, 12-switch chains)" }],
  [/^set:normalizeFresh$/, { exclude: "forgets every measurement in the index file + a 30 s backfill" }],
  [/^(cover:|prog:|plStart:|parked:|expert:|cli:next:backendDown$)/, { exclude: "Phase 3 Task 11: the cover Signal's fake source, a program held by a pause, the start choice, outputs removed, the expert tier or a backend down — their own fixtures" }],
  [/^appear:(glows|morphs|videoThumbs)$/, { exclude: "real mouse hovers + a reload of the page, and they leave the page's look toggled" }],
  [/^restart:/, { exclude: "restarts the backend under the page (their own fixtures: an item added on disk, a held request, a file:// page)" }],
  [/^load:duringStall$/, { exclude: "stops the player's compositor; the backend's stall breaker then fails the next step's queries for 3 s" }],
  [/^load:duringRestart$/, { exclude: "kills the player's compositor; its restart from the snapshot lands under the next step" }],
  [/^(playlist|global):(minPlay|maxPlay)/, { exclude: "timed against the pending fixture's k4 (10 s, fresh); a limit left set reshapes every later step's rotation" }],
  [/^(trash:|selTrash:|selRange\+Delete$)/, { last: "trashed items stay gone — the later controls name k1..k4's cards" }],
  [/^plShuffle$/, { last: "a shuffled order makes every later 'the playlist bar's next' expectation (armedCheck, *+next) unknowable" }],
  [/^(plInterval|plIntervalZero|plAdvanceRelabel|gInterval8s|gAdvanceRelabel|seq:pause\+plInterval)$/, { last: "leaves a 4–8 s rotation switching on its own between the later steps" }],
  [/-keep$/, { last: "StayPausedWhenSwitching stays on — every later switch from a pause expects it to resume" }],
  [/^cli:volume-(up|down):global$/, { last: "VolumeKeyTarget stays global — the later volume keys expect auto", when: (x) => offGlobal(30)(x) }], // its pre: own 30
  [/^cli:volume-(up|down):item$/, { last: "VolumeKeyTarget stays item — the later volume keys expect auto",
    when: (x) => [x.cur, x.shown, x.other].every((p) => !p || x.ownVol(p) == null) }], // its check: nothing live had its own volume
  [/^(plTrEffect|seq:plTrEffect\+next)$/, { when: (x) => ownTr(x, ["fade"]) }], // the drive toggles Crosswarp on + Fade off
  [/^(plTr(Duration|Short|Zero)|seq:plTr(Duration|Short|Zero)\+next)$/, { when: (x) => x.ps.transitionEnabled !== false }], // a cut has no duration
  // in `pending` their check wants the pending fixture's own fade 600 untouched; in `pendingGlobal` the globals on
  [/^gTrEffect$/, { when: (x) => (x.label === "pending" ? ownTr(x, ["fade"], 600) : gTrOn(x) && sameIds(x.s.globalTransitionEffectIds, ["fade"])) }],
  [/^(gTrOff|gTrDuration|gTrShort|gTrZero|gMethodFrozen)$/, { when: (x) => (x.label === "pending" ? ownTr(x, ["fade"], 600) : gTrOn(x)) }],
  [/^seq:plOverrideOn\+advanceOn$/, { when: (x) => ownTr(x, ["fade"], PS().transitionDurationMs) }], // its check: PS()'s own transition
  [/^plAdvanceOff$/, { when: (x) => x.ps.overrideGlobalSettings !== false }], // the modal's checkbox is disabled while the playlist follows the globals
  [/^(selToggle:add|cardToggle:add)$/, { when: notInPlaylistBar }], // adds an item the playlist bar doesn't hold
  [/^selToggle:remove$/, { when: notInPlaylistBar, shrinks: true, removes: (x) => x.other }],
  [/^(playlistBarRemove|playlistBarRemoveCard):(shown|other|off)$/, { shrinks: true, removes: (x, n) => removeTarget(x, n.split(":")[1]) }],
  [/^cardToggle:shown$/, { shrinks: true, removes: (x) => x.shown }],
  [/^seq:playlistBarRemove\+next:/, { shrinks: true }],
  [/^seq3:playlistBarRemove\+trashUndo\+next$/, { shrinks: true }], // removes one, then trashes what plays: needs a survivor after both
  // Settings → Volume's mute chip on disables the Volume slider and "Audio normalization" (and hides the target): their drive
  // would click a disabled input
  [/^(set:volume|globalDragVol|seq:set:volume\+next|set:normalize(On|Off|Target)|seq:set:normalizeOn\+next)$/, { when: (x) => !x.s.noAudio }],
  [/^itemVol:/, { when: offGlobal(37) }], [/^itemSpd:/, { when: offGlobal(undefined, 1.7) }], [/^playlistBarVol:/, { when: offGlobal(42) }],
  [/^itemVolDrag:/, { when: offGlobal(20) }], [/^itemSpdDrag:/, { when: offGlobal(undefined, 2.6) }], [/^itemVolDragEsc:/, { when: offGlobal(30) }],
  [/^selVol:/, { when: offGlobal(33) }], [/^seq:itemVolDrag\+next:/, { when: offGlobal(25) }], [/^seq:itemSpdDrag\+next:/, { when: offGlobal(undefined, 2.2) }],
  [/^seq3:pause\+itemVolDrag\+resume$/, { when: offGlobal(25) }], [/^seq:previewDrag\+reopen$/, { when: offGlobal(undefined, 1.8) }],
  [/^cli:volume-(up|down):overridden$/, { when: offGlobal(30) }], [/^cli:volume-up:modalOpen$/, { when: offGlobal([30, 35]) }], // their pre: own 30
];
const fuzzRule = (n) => (FUZZ_RULES.find(([re]) => re.test(n)) || [null, {}])[1];
function fuzzEligible(n, x, last) {
  const r = fuzzRule(n), states = C[n].states;
  if (r.exclude || (r.last && !last)) return false;
  if (states && !states.includes(x.label)) return false;
  if (r.when && !r.when(x)) return false;
  if (r.shrinks && x.playlistBar.length < 3) return false;
  if (r.removes && !last && x.playlist && r.removes(x, n) === x.cur) return false;
  return true;
}

// what runs now, as a control sees it (see above)
function fuzzContext(snap, fz) {
  const { st } = snap, trs = st.transitions || [];
  const pathOf = (id) => st.graph[id]?.path ?? null;
  const midT = trs.find((t) => (t.phase === "running" || t.phase === "handoff") && (t.from || []).length > 0);
  const armedT = trs.find((t) => t.phase === "waiting_start");
  const paused = !!st.graph.player?.paused;
  // with no output nothing is "shown", so /current is null: what plays is the session's own bookkeeping then
  const live = !!snap.cur?.path || (fz.noOutput && sourcesOf(st).length > 0);
  const playlist = live && !!snap.cur?.timed;
  // the rotation: the player's program (its mode on the node, what plays and its place in the history in `state.programs`)
  const prog = playlist ? progOf(st) : null;
  const pending = playlist && st.graph["prog:main"]?.mode === "on_end";
  const hi = prog ? prog.history_index : -1;
  const cur = snap.cur?.path ?? (live ? (playlist ? prog?.path : snap.s.lastSession?.paths?.[0]) ?? null : null);
  const playlistBar = snap.ps?.videoPaths || [], ps = snap.ps?.settings || {}, own = ps.overrideGlobalSettings !== false;
  let shown = cur, other = null;
  if (midT) { other = pathOf(midT.to) ?? cur; shown = [...midT.from.map(pathOf), ...sourcesOf(st).map(([, n]) => n.path)].find((p) => p && p !== other) ?? cur; }
  else if (armedT) other = pathOf(armedT.to);
  else if (playlist) other = succ(playlistBar, cur);
  if (!live) shown = other = null;
  else if (!other || other === shown) other = [K[2], K[1], K[3], K[0]].find((p) => p !== shown);
  const label = !live ? "idle" : fz.noOutput ? "noOutput" : midT ? (paused ? "pausedEffect" : "effect") : paused ? "paused" : snap.muted ? "muted"
    : pending && armedT ? (own ? "pending" : "pendingGlobal") : playlist ? (own ? "playlist" : "playlistGlobal") : "single";
  return { label, cur, shown, other, playlist, pending, fresh: playlist && hi === 0, mid: !!midT, playlistBar, ps, s: snap.s, before: snap,
    ownVol: (p) => (snap.lib || []).find((i) => i.videoPath === p)?.volumeOverride ?? null,
    cutsOk: snap.s.globalTransitionEnabled === false || ps.transitionEnabled === false };
}
// a page (re)load in a chain: the Settings view is a lazy chunk, loaded on its first visit — under load that took past
// the 500 ms a Settings control waits ("not found: Speed" after a reload). Load it once now, back on the Library tab.
async function loadUiFuzz() {
  const miss = await loadUi();
  await ui(`m.tab("Settings"); for (let i = 0; i < 100 && !document.querySelector(".settings .srow"); i++) await m.sleep(50);
    await m.toLibrary();`).catch(() => {});
  return miss;
}
// between steps: the Library tab, no selection (a click on the grid's background clears it)
const tidyUi = () => ui(`await m.toLibrary();
  const g = document.querySelector(".lib-scroll .grid"); if (g) { g.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true })); await m.sleep(80); }`).catch(() => {});

async function fuzzStep(name, x, fz) {
  const K_ = C[name];
  const c = { state: x.label, control: name, exp: { ...fz.exp }, shown: x.shown, other: x.other, playlist: x.playlist, pending: x.pending,
    fresh: x.fresh, mid: x.mid, noOutput: fz.noOutput, cutsOk: x.cutsOk, before: x.before };
  let tp = Date.now(); const ph = {}; const lap = (k) => { const n = Date.now(); ph[k] = (ph[k] ?? 0) + n - tp; tp = n; };
  const base = { control: name, state: x.label, shown: x.shown ? TITLE(x.shown) : undefined, other: x.other ? TITLE(x.other) : undefined, phases: ph };
  const logAt = logSizes();
  if (K_.pre) { await K_.pre(c); const miss = await loadUiFuzz(); if (miss) return { ...base, result: "SETUP", violations: [miss] }; c.before = await snapshot(); lap("pre"); }
  await tidyUi(); lap("tidy");
  const t0 = Date.now(), h0 = httpLog.length;
  try { await K_.run(c); } catch (e) { return { ...base, result: "ERROR", violations: [`control failed: ${e.message}`] }; }
  lap("run");
  if (c.skip) return { ...base, result: "SKIP", skip: c.skip };
  const a = await afterControl(c, K_, name, { t0, h0, lap, logAt, fuzz: true });
  fz.exp = { paused: c.exp.paused, muted: c.exp.muted };
  return { ...base, result: a.violations.length ? "FAIL" : "PASS", violations: a.violations.length ? a.violations : undefined, rotated: a.rotated || undefined,
    warnings: a.warnings, target: c.target ? TITLE(c.target) : undefined, exp: { ...fz.exp },
    after: { cur: TITLE(c.after.cur?.path ?? null), playlistBar: (c.after.ps?.videoPaths || []).map(TITLE), paused: !!c.after.st.graph.player?.paused, muted: c.after.muted },
    logs: a.logs, player: a.player, http: a.http, events: a.events };
}

const FUZZ_STARTS = Object.keys(STATES).filter((s) => !STATES[s].optIn);
const FUZZ_POOL = Object.keys(C).filter((n) => !fuzzRule(n).exclude);
// mulberry32 — one stream per (seed, run), so a run's picks don't depend on how the runs are split across shards
function prng(seed) {
  let a = seed >>> 0;
  return () => { a = (a + 0x6D2B79F5) >>> 0; let t = a; t = Math.imul(t ^ (t >>> 15), t | 1); t ^= t + Math.imul(t ^ (t >>> 7), t | 61); return ((t ^ (t >>> 14)) >>> 0) / 4294967296; };
}
const runRng = (seed, run) => prng((Math.imul(seed >>> 0, 0x9E3779B1) ^ Math.imul(run + 1, 0x85EBCA77)) >>> 0);
const pickOf = (rng, list) => list[Math.floor(rng() * list.length)];
function parseReplay(s) {
  const i = s.indexOf(":"), state = i < 0 ? s : s.slice(0, i);
  const controls = i < 0 ? [] : s.slice(i + 1).split(",").map((n) => n.trim()).filter(Boolean);
  if (!STATES[state]) throw new Error(`--fuzz-replay: no state "${state}" (${Object.keys(STATES).join(", ")})`);
  for (const n of controls) if (!C[n]) throw new Error(`--fuzz-replay: no control "${n}"`);
  return { state, controls };
}

async function fuzzRun({ run, seed, steps, replay }) {
  const rng = replay ? null : runRng(seed, run);
  const start = replay ? replay.state : pickOf(rng, FUZZ_STARTS);
  const S = STATES[start];
  const rec = { seed, run, shard: E.LIASCAPE_SHARD || undefined, start, sequence: [], steps: [] };
  const t0 = Date.now();
  const c0 = { state: start, exp: { ...S.exp } };
  [c0.shown, c0.other] = S.roles();
  const logAt = logSizes();
  await reset(S.playlist?.());
  if (S.pre) await S.pre(c0);
  await S.enter(c0);
  const miss = c0.ok !== false ? await loadUiFuzz() : null;
  if (miss) return { ...rec, result: "SETUP", violations: [miss], logs: logsSince(logAt), replay: `${start}:` };
  if (c0.ok !== false && S.late) await S.late(c0);
  rec.setupMs = Date.now() - t0;
  if (c0.ok === false) return { ...rec, ...(await notReached(start, logAt)), replay: `${start}:` };
  const fz = { exp: { paused: S.exp.paused, muted: S.exp.muted }, noOutput: !!c0.noOutput };
  const n = replay ? replay.controls.length : steps;
  console.log(`---- run ${run}${replay ? " (replay)" : ` (seed ${seed})`}: ${start}`);
  for (let k = 0; k < n; k++) {
    let x, name, r;
    try {
      x = fuzzContext(await snapshot(), fz);
      if (replay) name = replay.controls[k];
      else {
        const pool = FUZZ_POOL.filter((m) => fuzzEligible(m, x, k === n - 1));
        if (!pool.length) { rec.stopped = `no eligible control under ${x.label}`; break; }
        name = pickOf(rng, pool);
      }
      rec.sequence.push(name);
      r = await fuzzStep(name, x, fz);
    } catch (e) { r = { control: name, state: x?.label, result: "ERROR", violations: [String((e && e.stack) || e)] }; }
    rec.steps.push(r);
    console.log(`  ${String(k + 1).padStart(2)}/${n} ${r.result.padEnd(5)} [${r.state}] ${name}${r.skip ? ` (skip: ${r.skip})` : ""}${r.rotated ? " (an advance-on-end switch fired in the step: its own check skipped)" : ""}`);
    if (r.result === "FAIL" || r.result === "ERROR" || r.result === "SETUP") { rec.failedAt = k; break; }
  }
  rec.result = rec.failedAt === undefined ? "PASS" : rec.steps[rec.failedAt].result;
  rec.replay = `${start}:${rec.sequence.join(",")}`;
  return rec;
}

async function fuzzMain() {
  const seed = Number(E.LIASCAPE_FUZZ_SEED || 0) >>> 0, steps = Number(E.LIASCAPE_FUZZ_STEPS || 0), runs = Number(E.LIASCAPE_FUZZ_RUNS || 1);
  const replay = E.LIASCAPE_FUZZ_REPLAY ? parseReplay(E.LIASCAPE_FUZZ_REPLAY) : null;
  const out = fs.createWriteStream(path.join(OUT, "fuzz.jsonl"));
  // normalization's controls find every clip measured (their `pre` is then instant)
  if (!(await measureAll())) console.log("(the clips weren't measured in 30 s — the normalization steps report it)");
  const plan = replay ? [{ run: 0, replay }] : [...Array(runs).keys()].filter((r) => !SHARD || r % SHARD[1] === SHARD[0]).map((run) => ({ run, seed, steps }));
  const results = [];
  for (const p of plan) {
    await thermalGate(E.LIASCAPE_MATRIX_THERMAL_HOLD, E.LIASCAPE_MATRIX_STACK ? +E.LIASCAPE_MATRIX_STACK : SHARD ? SHARD[0] : 0);
    let r; const t0 = Date.now();
    try { r = await fuzzRun(p); } catch (e) { r = { seed: p.seed, run: p.run, result: "ERROR", sequence: [], steps: [], violations: [String((e && e.stack) || e)] }; }
    r.ms = Date.now() - t0;
    results.push(r); out.write(JSON.stringify(r) + "\n");
    const fail = r.failedAt !== undefined ? r.steps[r.failedAt] : null;
    console.log(`${r.result.padEnd(5)} run ${r.run}${replay ? "" : ` (seed ${r.seed})`}: ${[r.start, ...r.sequence].join(" → ")}${r.stopped ? ` (stopped: ${r.stopped})` : ""}`
      + (r.result === "PASS" ? "" : (fail ? `\n        at step ${r.failedAt + 1}: [${fail.state}] ${fail.control}` : "")
        + ((fail?.violations ?? r.violations) || []).map((v) => `\n        - ${v}`).join("")
        + (r.replay ? `\n        replay: scripts/test-ui-matrix.sh --fuzz-replay '${r.replay}'` : "")));
  }
  out.end();
  const n = (x) => results.filter((r) => r.result === x).length;
  console.log(`FUZZ runs=${results.length} pass=${n("PASS")} fail=${n("FAIL")} error=${n("ERROR")} setup=${n("SETUP")} steps=${results.reduce((a, r) => a + (r.steps || []).length, 0)}${replay ? " (replay)" : ` seed=${seed}`}`);
  await reset().catch(() => {});
  app.exit(n("FAIL") + n("ERROR") + n("SETUP") ? 1 : 0);
}

app.whenReady().then(async () => {
  // An Electron that never comes up (no page ever loads; deaf to SIGTERM, as a wedged one can be), for the runner's
  // start-up deadline (test-ui-matrix.sh LIASCAPE_MATRIX_STARTUP_LIMIT). Present only with LIASCAPE_MATRIX_TEST_NOSTART=1.
  // Guard: scripts/test-matrix-watchdog.sh startup
  if (E.LIASCAPE_MATRIX_TEST_NOSTART === "1") { process.on("SIGTERM", () => {}); await new Promise(() => {}); }
  const wr0 = session.defaultSession.webRequest;
  wr0.onCompleted({ urls: ["<all_urls>"] }, (d) => { rec.noteHttp(d); httpLog.push({ url: redact(d.url), // the API token rides in some addresses; httpLog feeds cells.jsonl and the run log
     method: d.method, status: d.statusCode, t: Date.now() }); for (const f of httpDone) f(d); });
  wr0.onCompleted = () => { throw new Error("webRequest.onCompleted would replace the run's httpLog: add a function to httpDone instead"); };
  // SHOWN (on the private Xvfb — nothing reaches the session's display) and focused, like the real app: a
  // hidden window renders no frames — requestAnimationFrame never fires, so framer-motion/WAAPI animations
  // never finish (an exiting modal stayed in the DOM), dnd-kit's drop never lands (pointermoves are
  // rAF-aligned: they coalesced and the drop saw a stale target) and gifs/the live bg stayed paused (unfocused)
  win = new BrowserWindow({ show: !E.LIASCAPE_MATRIX_HIDDEN, x: 0, y: 0, width: 1400, height: 900, useContentSize: true, webPreferences: { backgroundThrottling: false } });
  win.focus();
  rec.attach(win, { ownHttp: false }); // httpLog above is the one onCompleted listener
  subscribe();
  // the baseline every cell's reset() restores: read once per run and kept beside the stack, so an Electron the runner
  // started again after a hung cell restores the run's baseline, not whatever the hung cell left set
  const baseFile = E.LIASCAPE_MATRIX_BASE_SETTINGS;
  try { BASE_SETTINGS = baseFile && JSON.parse(fs.readFileSync(baseFile, "utf8")); } catch { /* the run's first Electron */ }
  if (!BASE_SETTINGS) { BASE_SETTINGS = await getSettings(); if (baseFile) fs.writeFileSync(baseFile, JSON.stringify(BASE_SETTINGS)); }
  if (E.LIASCAPE_FUZZ_STEPS || E.LIASCAPE_FUZZ_REPLAY) return fuzzMain();
  const list = [];
  let idx = -1;
  for (const st of Object.keys(STATES)) for (const k of Object.keys(C)) {
    if (ONLY && !ONLY.test(`${st} × ${k}`)) continue;
    if (C[k].states ? !C[k].states.includes(st) : STATES[st].optIn) continue;
    if (SHARD && ++idx % SHARD[1] !== SHARD[0]) continue;
    list.push([st, k]);
  }
  // this instance's slice: the runner sizes the whole run's ceiling from it
  fs.writeFileSync(path.join(OUT, "cells.total"), `${list.length}\n`);
  // LIASCAPE_MATRIX_RESUME_AFTER=<cell>: the runner killed an earlier Electron on that hung cell (and recorded it): go on
  // after it, the summary counting what the earlier instances recorded
  const cellsFile = path.join(OUT, "cells.jsonl");
  const after = E.LIASCAPE_MATRIX_RESUME_AFTER;
  const results = [];
  let from = 0;
  if (after) {
    from = list.findIndex(([st, k]) => `${st} × ${k}` === after) + 1;
    if (!from) { console.log(`ERROR resume: no cell ${JSON.stringify(after)} in this slice`); app.exit(1); return; }
    try { for (const l of fs.readFileSync(cellsFile, "utf8").split("\n")) if (l.trim()) results.push(JSON.parse(l)); } catch { /* none yet */ }
  } else fs.writeFileSync(cellsFile, "");
  for (const [st, k] of list.slice(from)) {
    const name = `${st} × ${k}`;
    // before the heartbeat: the per-cell limit doesn't count a wait for the drive to cool
    await thermalGate(E.LIASCAPE_MATRIX_THERMAL_HOLD, E.LIASCAPE_MATRIX_STACK ? +E.LIASCAPE_MATRIX_STACK : SHARD ? SHARD[0] : 0);
    let r; const t0 = Date.now();
    heartbeat(name, "start");
    rec.begin(name);
    try { r = await runCell(st, k); } catch (e) { r = { state: st, control: k, result: "ERROR", violations: [String(e && e.stack || e)] }; }
    r.ms = Date.now() - t0;
    // a passing cell writes nothing; a failed one leaves what it did and saw beside its log
    if (r.result === "FAIL" || r.result === "ERROR" || r.result === "SETUP") { const d = await rec.save(r.violations).catch(() => null); if (d) r.failure = path.relative(OUT, d); }
    rec.end();
    // written at once: a later cell's hang ends this Electron with a KILL
    results.push(r); fs.appendFileSync(cellsFile, JSON.stringify(r) + "\n");
    cellDone();
    console.log(`${r.result.padEnd(5)} ${name}${r.violations?.length ? "\n        - " + r.violations.join("\n        - ") : ""}${r.warnings?.length ? "\n        ! " + r.warnings.join("\n        ! ") : ""}`);
  }
  const n = (x) => results.filter((r) => r.result === x).length;
  console.log(`MATRIX pass=${n("PASS")} fail=${n("FAIL")} error=${n("ERROR")} skip=${n("SKIP")} setup=${n("SETUP")} known=${n("KNOWN")}`);
  await reset().catch(() => {});
  app.exit(n("FAIL") + n("ERROR") + n("SETUP") ? 1 : 0);
});
