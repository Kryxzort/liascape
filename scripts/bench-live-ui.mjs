// Live UI benchmark — NOT hermetic: drives a running app window through its debug port with synthetic input, while
// recording a Chromium trace + CPU profile. The target: the agent window (bash scripts/agent-window.sh up) by default;
// --owner drives the user's own window (LIASCAPE_DEBUG=1, CDP on :9222) instead (app/shell/cdp.js cdpPort).
// The repeatable half of the performance standard: the UI matrix gates refresh-independent COUNTS (layers, forced
// layouts, renders); this measures real TIME on real hardware, judged in frames of the display's measured refresh rate.
// Harmless input only: pointer moves, wheel scrolls, tab clicks, right-click (opens the item sidebar without applying) +
// Escape; on Browse its filter column, the Workshop's Sources row, Refresh and typing in the search box. Never a left-click
// on a card (applies it), Enter (plays) or any other button, but for `play` (the agent window only: it presses Play, see
// playRun). Restores the tab (and the Library's scroll position) it started on, and Browse's ticked sources and filter column.
// Usage: node scripts/bench-live-ui.mjs <idle|plhover|plhover-slow|libscroll|tabs|sidebar|browse|play> [out-label] [--profile high|typical] [--owner]
//   [--search <words>] (browse: what it searches, "anime" by default; Browse keeps the lists it showed lately, so a run that
//   repeats the last one's search within minutes times the kept list: give each run its own words)
//   prints one JSON line (hz, budgetMs, overBudget = main-thread tasks longer than one frame, over2Frames, main-thread ms by
//   phase (benchEval: what the bench's own evaluations cost the page), worst tasks, libscroll's time between the scroll's
//   frames on screen (frameMs: median, p95, p99, max, missed; browse's next-page scroll: scrollFrameMs),
//   layouts, the preview <video>s' decode: how many play, frames decoded / dropped, and the renderer + GPU processes' CPU
//   time as % of one core) + the top JS self-time; writes <label>.trace.json + <label>.cpuprofile in the cwd.
// Compare runs only at the same refresh rate, build (Vite dev vs packaged) and tab. Rules: .claude/rules/testing.md.
import fs from "node:fs";
import { spawnSync } from "node:child_process";
import { createRequire } from "node:module";
// one heavy test run at a time on this machine (scripts/test-lock.sh): a matrix running beside a bench skews its frame times
if (!process.env.LIASCAPE_TEST_LOCK_HELD) {
  const r = spawnSync("bash", [new URL("./test-lock.sh", import.meta.url).pathname, process.execPath, ...process.argv.slice(1)], { stdio: "inherit" });
  process.exit(r.status ?? 1);
}
// --profile high (default): this machine's CPU, judged at the display's measured refresh rate.
// --profile typical: the CPU slowed 4× (Chromium's DevTools throttling) and judged at 60 Hz — most users' screens, on a
// weaker PC. A change must hold up under both.
const require = createRequire(import.meta.url);
const { port, args } = require("../app/shell/cdp.js").cdpPort(process.argv.slice(2));
const BS = require("../app/shell/browse-source.js"); // only(name): Browse shows one source, by its Sources row
const pi = args.indexOf("--profile");
const profile = pi >= 0 ? args.splice(pi, 2)[1] : "high";
if (!["high", "typical"].includes(profile)) { console.error("--profile high|typical"); process.exit(2); }
const si = args.indexOf("--search");
const searchWords = si >= 0 ? args.splice(si, 2)[1] : "anime";
const scen = args[0], label = args[1] || `${scen}-${profile}`;
// a run that never ends holds the machine's test lock for everyone (every await below waits on the page or the browser): past
// LIASCAPE_BENCH_MAX_S seconds (600) it names the step it was waiting on and exits; the browser drops this session's
// throttling with it
let step = "connect";
const maxS = Number(process.env.LIASCAPE_BENCH_MAX_S || 600);
setTimeout(() => { console.error(`bench: no result after ${maxS} s, waiting on: ${step}`); process.exit(1); }, maxS * 1000);
const list = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
const ws = new WebSocket(list.find((x) => x.type === "page").webSocketDebuggerUrl);
let id = 0; const pend = new Map(); const events = []; let done;
const finished = new Promise((r) => (done = r));
ws.onmessage = (ev) => {
  const m = JSON.parse(ev.data);
  if (m.method === "Tracing.dataCollected") events.push(...m.params.value);
  if (m.method === "Tracing.tracingComplete") done();
  if (pend.has(m.id)) { pend.get(m.id)(m); pend.delete(m.id); }
};
await new Promise((r) => ws.addEventListener("open", r));
const call = (method, params = {}) => new Promise((r) => { const i = ++id; pend.set(i, r); ws.send(JSON.stringify({ id: i, method, params })); });
const ev = async (expr) => (await call("Runtime.evaluate", { expression: expr, returnByValue: true, awaitPromise: true })).result?.result?.value;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const move = (x, y) => call("Input.dispatchMouseEvent", { type: "mouseMoved", x, y });
const key = async (k, code, vk) => { await call("Input.dispatchKeyEvent", { type: "rawKeyDown", key: k, code, windowsVirtualKeyCode: vk }); await call("Input.dispatchKeyEvent", { type: "keyUp", key: k, code, windowsVirtualKeyCode: vk }); };
const rightClick = async (x, y) => { await move(x, y); await call("Input.dispatchMouseEvent", { type: "mousePressed", x, y, button: "right", clickCount: 1 }); await call("Input.dispatchMouseEvent", { type: "mouseReleased", x, y, button: "right", clickCount: 1 }); };
const leftClickTab = async (name) => {
  const r = await ev(`(() => { const t = [...document.querySelectorAll("button.tab")].find((b) => b.textContent.trim() === ${JSON.stringify(name)}); if (!t) return null; const b = t.getBoundingClientRect(); return { x: b.x + b.width / 2, y: b.y + b.height / 2 }; })()`);
  if (!r) throw new Error("no tab " + name);
  await move(r.x, r.y); await call("Input.dispatchMouseEvent", { type: "mousePressed", x: r.x, y: r.y, button: "left", clickCount: 1 });
  await call("Input.dispatchMouseEvent", { type: "mouseReleased", x: r.x, y: r.y, button: "left", clickCount: 1 });
};
// CPU time per process (renderer = the page + its media decoders, GPU = compositing / hardware decode) from the browser target
const procCpu = async () => {
  const b = new WebSocket((await (await fetch(`http://127.0.0.1:${port}/json/version`)).json()).webSocketDebuggerUrl);
  await new Promise((r) => b.addEventListener("open", r));
  const r = await new Promise((res) => { b.onmessage = (e) => res(JSON.parse(e.data)); b.send(JSON.stringify({ id: 1, method: "SystemInfo.getProcessInfo" })); });
  b.close();
  const out = {}; for (const p of r.result?.processInfo || []) if (p.type === "renderer" || p.type === "GPU") out[p.type] = (out[p.type] || 0) + p.cpuTime;
  return out;
};
// preview videos: read on demand (no rAF); per element so a video that unmounts mid-run doesn't skew the deltas
const vidSnap = `(() => { const m = window.__benchVq || (window.__benchVq = new WeakMap()); const vs = [...document.querySelectorAll("video")];
  let dec = 0, drop = 0; for (const v of vs) { const q = v.getVideoPlaybackQuality(), o = m.get(v); if (o) { dec += q.totalVideoFrames - o[0]; drop += q.droppedVideoFrames - o[1]; } m.set(v, [q.totalVideoFrames, q.droppedVideoFrames]); }
  return { n: vs.length, playing: vs.filter((v) => !v.paused && v.readyState >= 2).length, dec, drop }; })()`;
const curTab = await ev(`document.querySelector("button.tab.active")?.textContent.trim()`);
// the frame budget from the display's real refresh: sample rAF for half a second before the run (a 240 Hz monitor = 4.2 ms)
step = "the refresh sample (requestAnimationFrame)";
const hz = await ev(`new Promise((r) => { let n = 0; const t0 = performance.now(); const f = (t) => { n++; if (t - t0 < 500) requestAnimationFrame(f); else r(Math.round(n * 1000 / (t - t0))); }; requestAnimationFrame(f); })`);
const budgetHz = profile === "typical" ? 60 : hz;
const budget = 1000 / budgetHz;
if (profile === "typical") await call("Emulation.setCPUThrottlingRate", { rate: 4 });

async function run() {
  if (scen === "idle") { await sleep(4000); return; }
  if (scen.startsWith("plhover")) {
    const items = await ev(`[...document.querySelectorAll(".pl-item")].map((e) => { const b = e.getBoundingClientRect(); return { x: b.x + b.width / 2, y: b.y + b.height / 2 }; }).filter((p) => p.x > 0 && p.x < innerWidth)`);
    if (!items?.length) throw new Error("no playlist items on screen");
    const y = items[0].y, x0 = Math.max(2, items[0].x - 40), x1 = Math.min(items.at(-1).x + 40, (await ev("innerWidth")) - 2);
    const ms = scen === "plhover-slow" ? 3000 : 900; // a fast flick vs a slow read along the row
    for (let pass = 0; pass < 2; pass++) for (let t = 0; t <= ms; t += 7) { const k = t / ms, x = pass ? x1 - (x1 - x0) * k : x0 + (x1 - x0) * k; await move(Math.round(x), Math.round(y)); await sleep(7); }
    await move(2, 2); await sleep(600);
    return;
  }
  if (scen === "libscroll") {
    // wheel down the Library grid and back up with the pointer over the cards (hover previews start and stop as cards
    // pass under it); notched wheel steps like a mouse, so the app's smooth scroll glides between them
    if (curTab !== "Library") { await leftClickTab("Library"); await sleep(900); }
    const g = await ev(`(() => { const e = document.querySelector(".lib-scroll"); if (!e) return null; const b = e.getBoundingClientRect(); return { x: b.x + b.width / 2, y: b.y + b.height / 2, top: e.scrollTop }; })()`);
    if (!g) throw new Error("no library grid");
    // on the wall clock, a notch every 90 ms, each sent without waiting for the page to take the one before: a hand turns
    // the wheel at its own pace however slow the page is, and the browser queues and coalesces what the page hasn't taken
    // yet (their deltas add up). Waiting for each notch's ack let a page slowed by --profile typical stretch the 48 notches
    // over twice the time, so its glide never got fast and the run timed another scroll than a user's.
    const t0 = Date.now(), sent = [];
    for (const [k, dir] of [1, -1].entries()) for (let i = 0; i < 24; i++) {
      await sleep(t0 + (k * 24 + i) * 90 - Date.now());
      sent.push(call("Input.dispatchMouseEvent", { type: "mouseWheel", x: Math.round(g.x), y: Math.round(g.y), deltaX: 0, deltaY: dir * 100 }));
    }
    await Promise.all(sent);
    await sleep(800);
    // the glide (~1.6 s from a notch) at rest before the scroll position goes back: its frames count in frameMs
    const top = `document.querySelector(".lib-scroll")?.scrollTop`;
    for (let i = 0, last = await ev(top), calm = 0; i < 40 && calm < 3; i++) { await sleep(100); const t = await ev(top); calm = t === last ? calm + 1 : 0; last = t; }
    await ev(`console.timeStamp("bench:glide-end")`); // frameTimes' end, in the trace's own clock
    await move(2, 2);
    await ev(`(() => { const e = document.querySelector(".lib-scroll"); if (e) e.scrollTop = ${g.top}; })()`);
    await sleep(400);
    return;
  }
  if (scen === "tabs") { for (const t of ["Browse", "Settings", "Library", "Browse", "Library"]) { await leftClickTab(t); await sleep(900); } return; }
  if (scen === "sidebar") {
    if (curTab !== "Library") { await leftClickTab("Library"); await sleep(900); }
    const cards = await ev(`[...document.querySelectorAll(".lib-scroll .thumb-wrap")].map((e) => { const b = e.getBoundingClientRect(); return { x: b.x + b.width / 2, y: b.y + b.height / 2 }; }).filter((p) => p.y > 80 && p.y < innerHeight - 160).slice(0, 3)`);
    if (!cards?.length) throw new Error("no library cards");
    for (const c of cards) { await rightClick(Math.round(c.x), Math.round(c.y)); await sleep(900); }   // open, then switch twice
    await key("Escape", "Escape", 27); await sleep(900);                                               // close
    return;
  }
  if (scen === "browse") { await browseRun(); return; }
  if (scen === "play") { await playRun(); return; }
  throw new Error("unknown scenario " + scen);
}

// "play" (the agent window only: it changes what plays): the playlist bar's Play pressed with a real click, timed per step
// on one wall clock: the press → the page's click handler → the POST /playlist/play sent → its reply → the button's
// starting state on screen → the player's `transition.scheduled` (B created), B's `source.ready` (its first frame), the
// effect's `transition.started` (B on screen: the player's event log through the window's own socket) → the page's
// `wallpaper-changed` → the bar's ring on the new item (the frame it shows in). Each run starts from `--from`: `single` (a
// wallpaper not in the playlist applied, the default), `playlist` (the playlist playing, moved on by one) or `cold` (that
// wallpaper applied, then the player quit: the Play starts it again; adds the backend's spawn, the new player's
// `player.started` and its restored wallpaper's first frame). `startingOff`: the button's "Starting" ending. --runs N (5),
// --order shuffle|sequential (the bar's own when not given). Main-thread time between the marks comes from the trace
// (`play:*` time stamps).
const playOut = [];
async function playRun() {
  if (port === 9222 || process.argv.includes("--owner")) throw new Error("play changes what plays: the agent window only");
  const opt = (k, d) => { const i = args.indexOf(k); return i >= 0 ? args[i + 1] : d; };
  const runs = Number(opt("--runs", 5)), from = opt("--from", "single"), order = opt("--order", null);
  const root = new URL("..", import.meta.url).pathname;
  const S = process.env.LIASCAPE_AGENT_DIR || `${process.env.XDG_CACHE_HOME || process.env.HOME + "/.cache"}/liascape-agent-window`;
  const player = process.env.LIASCAPE_AGENT_PLAYER_BIN || `${root}src/player/target/release/liascape-player`;
  // the window's own player (its socket in the window's private runtime dir), never the user's: an inherited
  // LIASCAPE_PLAYER_SOCKET would win over the runtime dir (`--from cold` quits the player it names)
  const ctlEnv = { ...process.env, XDG_RUNTIME_DIR: `${S}/rt` }; delete ctlEnv.LIASCAPE_PLAYER_SOCKET;
  const ctl = (verb, a) => { const r = spawnSync(player, ["ctl", "--timeout-ms", "3000", verb, ...(a ? [JSON.stringify(a)] : [])],
    { env: ctlEnv, encoding: "utf8" }); try { return JSON.parse(r.stdout); } catch { return null; } };
  const api = (p, body) => ev(`(async () => { const t = sessionStorage.getItem("liascape_token"); const q = new URLSearchParams(location.search);
    const base = q.get("api") ? "http://127.0.0.1:" + q.get("api") : ""; const r = await fetch(base + ${JSON.stringify(p)}, { method: ${JSON.stringify(body === undefined ? "GET" : "POST")},
    headers: { "Content-Type": "application/json", "X-Liascape-Token": t }, body: ${body === undefined ? "undefined" : JSON.stringify(JSON.stringify(body))} });
    try { return await r.json(); } catch { return null; } })()`);
  // a setup step that didn't take makes the sample measure something else: stop the run instead
  const must = async (p, body) => { const r = await ev(`(async () => { const t = sessionStorage.getItem("liascape_token"); const q = new URLSearchParams(location.search);
    const base = q.get("api") ? "http://127.0.0.1:" + q.get("api") : ""; const r = await fetch(base + ${JSON.stringify(p)}, { method: "POST",
    headers: { "Content-Type": "application/json", "X-Liascape-Token": t }, body: ${JSON.stringify(JSON.stringify(body))} }); return r.status; })()`);
    if (!(r >= 200 && r < 300)) throw new Error(`setup ${p} answered ${r}`); };
  const bar = await api("/playlist/state");
  if (!bar?.videoPaths?.length) throw new Error("the playlist is empty");
  if (order) {
    // the page reads the bar's settings when it loads (store readBackend): saved, then the page loaded again
    bar.settings = { ...bar.settings, order: order === "shuffle" ? 1 : 0 };
    await api("/playlist/state", bar);
    await call("Page.reload");
    for (let i = 0; i < 200 && !(await ev(`!!document.querySelector(".play-btn:not([disabled])") && !!document.querySelector(".pl-item")`)); i++) await sleep(100);
    await sleep(3000);
  }
  const lib = Object.values((await api("/library")) ?? {}); // an array, or an object keyed by index
  const byPath = new Map(lib.map((i) => [i.videoPath, i]));
  const inBar = new Set(bar.videoPaths);
  const outside = lib.find((i) => !inBar.has(i.videoPath) && !i.isScene && !i.downloadIncomplete)?.videoPath;
  // the page's marks: the press, the click handler, the button's state, the bar's ring, each with the frame that shows it
  await ev(`(() => { if (window.__pb) return; const pb = window.__pb = {}; const btn = () => document.querySelector(".play-btn");
    // the frame that shows a change: the next frame's callback, which runs only once the frame that rendered it was
    // produced (a callback in the same frame runs before its style, layout and paint)
    const frame = (k) => requestAnimationFrame(() => requestAnimationFrame((t) => { pb[k + "Frame"] = t; }));
    document.addEventListener("pointerdown", (e) => { if (e.target.closest?.(".play-btn")) { pb.down = e.timeStamp; console.timeStamp("play:down"); } }, true);
    document.addEventListener("click", (e) => { if (e.target.closest?.(".play-btn")) pb.click = performance.now(); }, true);
    new MutationObserver(() => { const k = document.querySelector(".pl-item.playing")?.dataset.key ?? null;
      if (k !== pb.key) { pb.key = k; pb.ring = performance.now(); console.timeStamp("play:ring"); frame("ring"); }
      const s = !!btn()?.matches(".starting"); if (s !== pb.starting) { pb.starting = s; pb[s ? "startOn" : "startOff"] = performance.now(); if (s) frame("startOn"); } })
      .observe(document.body, { subtree: true, attributes: true, attributeFilter: ["class"] }); })()`);
  const origin = await ev("performance.timeOrigin");
  const wall = (t) => (t == null ? null : origin + t);
  const btnAt = await ev(`(() => { const b = document.querySelector(".play-btn")?.getBoundingClientRect(); return b && { x: b.x + b.width / 2, y: b.y + b.height / 2 }; })()`);
  if (!btnAt) throw new Error("no Play button");
  for (let r = 0; r < runs; r++) {
    // the state the press starts from
    if (from === "single") { if (!outside) throw new Error("no video outside the playlist to start from"); await must("/apply", { path: outside }); await sleep(2500); }
    else if (from === "playlist") { await must("/playlist/play", { paths: bar.videoPaths, settings: bar.settings }); await sleep(2500); await must("/next", {}); await sleep(2500); }
    else if (from === "cold") { // a wallpaper outside the playlist showing, then the player quit: the Play starts it again,
      // which brings that wallpaper back first (--restore), then switches to the playlist (else the restored program would
      // only resume what it showed: no switch to time). No answer to quit is fine when the player is already down; one
      // still answering is not cold.
      if (outside) { await must("/apply", { path: outside }); await sleep(2500); }
      if (!ctl("quit") && ctl("state")) throw new Error("setup: the player is up and didn't answer quit"); await sleep(1500); }
    await ev(`(() => { const pb = window.__pb; for (const k of Object.keys(pb)) if (k !== "key" && k !== "starting") delete pb[k];
      pb.key = document.querySelector(".pl-item.playing")?.dataset.key ?? null; performance.clearResourceTimings(); })()`);
    const ring0 = await ev(`window.__pb.key`);
    const t0 = Date.now();
    await move(btnAt.x, btnAt.y);
    await call("Input.dispatchMouseEvent", { type: "mousePressed", x: btnAt.x, y: btnAt.y, button: "left", clickCount: 1 });
    await call("Input.dispatchMouseEvent", { type: "mouseReleased", x: btnAt.x, y: btnAt.y, button: "left", clickCount: 1 });
    // done: the ring moved (a switch), or 15 s (none came)
    for (let i = 0; i < 300 && (await ev(`window.__pb.ring == null || window.__pb.ringFrame == null`)); i++) await sleep(50);
    await sleep(300);
    await ev(`console.timeStamp("play:end")`); // this run's measured span ends: the next run's setup moves the ring too
    const pb = await ev(`(() => { const e = performance.getEntriesByType("resource").filter((x) => /\\/playlist\\/play(\\?|$)/.test(x.name)).at(-1);
      return { ...window.__pb, postStart: e?.startTime, postEnd: e?.responseEnd }; })()`);
    const logs = ctl("logs", { kind_prefix: "transition.", limit: 200 })?.events ?? [];
    const srcs = ctl("logs", { kind_prefix: "source.ready", limit: 200 })?.events ?? [];
    const tw = (e) => Date.parse(e.t_wall);
    const sched = logs.find((e) => e.kind === "transition.scheduled" && tw(e) >= t0);
    const started = sched && logs.find((e) => e.kind === "transition.started" && e.corr === sched.corr);
    const bItem = sched ? byPath.get(sched.path) : null;
    const ready = sched && srcs.find((e) => e.id === sched.to && tw(e) >= tw(sched));
    const rel = (t) => (t == null ? null : Math.round(t - t0));
    // the backend's stall breaker (a player that didn't answer within 300 ms: requests fail fast, a Play waits it out) since
    // the run's setup began: its adapter log's local-time stamps
    const day = new Date(t0); const at = (hms) => { const [h, m, s] = hms.split(":"); const d = new Date(day); d.setHours(+h, +m, 0, 0); return d.getTime() + Math.round(+s * 1000); };
    // and a cold run's restart: the backend's spawn (`started …`), the new player's `player.started` (its socket answers
    // from then) and its restored wallpaper's first frame (a `source.ready` before B's)
    let breaker = 0, spawned = null; try { for (const l of fs.readFileSync(`${S}/home/.cache/liascape/liascape-player-adapter.log`, "utf8").split("\n")) {
      const m = /^\[liascape-player (\d+:\d+:[\d.]+)\] (no reply to|started `)/.exec(l); if (!m || at(m[1]) < t0 - 6000 || at(m[1]) > Date.now()) continue;
      if (m[2] === "no reply to") breaker++; else if (at(m[1]) >= t0 - 50 && spawned == null) spawned = at(m[1]); } } catch { /* no log */ }
    const pStarted = from === "cold" ? ctl("logs", { kind_prefix: "player.started", limit: 20 })?.events?.find((e) => tw(e) >= t0) : null;
    const restored = from === "cold" ? srcs.find((e) => tw(e) >= t0 && (!sched || e.id !== sched.to)) : null;
    playOut.push({ run: r, from, switched: pb.key !== ring0, down: rel(wall(pb.down)), click: rel(wall(pb.click)), postSent: rel(wall(pb.postStart)),
      postReply: rel(wall(pb.postEnd)), startingShown: rel(wall(pb.startOnFrame)), scheduled: sched ? rel(tw(sched)) : null,
      bReady: ready ? rel(tw(ready)) : null, started: started ? rel(tw(started)) : null, ring: rel(wall(pb.ring)), ringShown: rel(wall(pb.ringFrame)),
      startingOff: rel(wall(pb.startOff)), items: bar.videoPaths.length, bKind: bItem ? (bItem.isScene ? "scene" : /\.(png|jpe?g|webp|bmp)$/i.test(bItem.videoPath) ? "image" : "video") : null, bRes: bItem?.resolution ?? null, breaker,
      ...(from === "cold" ? { spawned: rel(spawned), playerStarted: pStarted ? rel(tw(pStarted)) : null, restoredReady: restored ? rel(tw(restored)) : null } : {}) });
  }
}

// "browse": the Workshop's first page, the next page (wheeled to the end of the grid), a search, and back to the unsearched
// list, each timed from the input to its list and to every picture of the cards on screen (the still, and the gif where "Not
// hovered" shows it; an error counts as in). The card pictures' requests (/still /anim /img: their time in the browser's
// queue for a media connection vs the backend's answer) and every list read (/browse/many: the Workshop's page, the search and
// the time to its line of the stream) from the Network domain. Typing in the search box is harmless input.
// The Workshop shows alone for the run, by its row in Browse's Sources section: browsePrep opens the filter column and the
// section before the recording starts, so the first step holds only the click, and keeps what it found; browseRestore puts the
// ticks, the section and the column back after the recording. A docked column stays open through the run.
const J = JSON.stringify;
const COL = `document.querySelector(".wf-col:not(.closing)")`, BR_TOGGLE = `document.querySelector('[data-wf-toggle][data-wf-page="browse"]')`;
const SRC_HEAD = `document.querySelector('.wf-col:not(.closing) [data-wf-head="sources"]')`;
const srcRow = (name) => `document.querySelector(${J(`.wf-col:not(.closing) [data-wf-source=${J(name)}]`)})`;
const ticks = () => ev(`(() => { const g = (k) => JSON.parse(localStorage.getItem("liascape." + k) ?? "null"); return { on: g("browseOn") ?? [], only: g("browseOnly") }; })()`);
const inPage = async (expr, ms = 3000) => { for (const end = Date.now() + ms; Date.now() < end; await sleep(50)) if (await ev(`!!(${expr})`)) return true; return false; };
// Browse's filter column and its Sources section opened; how they were
async function openSources() {
  const open = await ev(`!!${COL}`);
  if (!open) { await ev(`${BR_TOGGLE}?.click()`); await inPage(SRC_HEAD); await sleep(400); }
  const folded = await ev(`${SRC_HEAD}?.getAttribute("aria-expanded") === "false"`);
  if (folded) { await ev(`${SRC_HEAD}.click()`); await sleep(400); }
  return { open, folded };
}
let brWas = null;
async function browsePrep() {
  if (curTab !== "Browse") { await leftClickTab("Browse"); await sleep(900); }
  brWas = { ...(await ticks()), ...(await openSources()) };
  brWas.ws = await ev(`(async () => { const t = sessionStorage.getItem("liascape_token"), a = new URLSearchParams(location.search).get("api");
    const r = await fetch((a ? "http://127.0.0.1:" + a : "") + "/sources", { headers: t ? { "X-Liascape-Token": t } : {} });
    const w = r.ok ? (await r.json()).find((x) => x.supportsTagFilter) : null; return w ? { index: w.index, name: w.name } : null; })()`);
  if (!brWas.ws || !(await ev(`!!${srcRow(brWas.ws.name)}`))) throw new Error("the Workshop has no row in Browse's Sources (switched off in Settings?)");
  // a list of the Workshop's own (a creator's, a scene's presets, a Yours set): its row's click would drop it, and nothing
  // here could bring it back
  if (await ev(`!!document.querySelector(".wf-col:not(.closing) [data-wf-source][data-wf-off]")`)) throw new Error("Browse shows one of the Workshop's own lists: leave it first");
  if (curTab !== "Browse") { await leftClickTab(curTab); await sleep(900); }
}
async function browseRestore() {
  if (!brWas) return;
  if ((await ev(`document.querySelector("button.tab.active")?.textContent.trim()`)) !== "Browse") { await leftClickTab("Browse"); await sleep(600); }
  await openSources();
  const set = (l) => (l ? J([...l].sort()) : null);
  const back = async () => { const now = await ticks(); return set(now.on) === set(brWas.on) && set(now.only) === set(brWas.only); };
  if (!(await back())) {
    // the Workshop's name again: the ticks its first click kept aside
    await ev(`${srcRow(brWas.ws?.name ?? "")}?.querySelector(".wf-sname")?.click()`); await sleep(300);
    // one source had been shown alone by its name, with other ticks kept aside: those ticks, then its name
    if (brWas.only && !(await back())) {
      for (const on of [true, false]) for (const n of await ev(`[...document.querySelectorAll(".wf-col:not(.closing) [data-wf-source]")].map((e) => e.dataset.wfSource)`)) {
        if (brWas.only.includes(n) !== on) continue;
        await ev(`(() => { const c = ${srcRow(n)}?.querySelector("input[type=checkbox]"); if (c && c.checked !== ${on}) c.click(); })()`); await sleep(100);
      }
      await ev(`${srcRow(brWas.on[0])}?.querySelector(".wf-sname")?.click()`); await sleep(300);
    }
    if (!(await back())) console.error(`browse: the ticked sources are not as they were: ${J(await ticks())}, were ${J({ on: brWas.on, only: brWas.only })}`);
  }
  if (brWas.folded) { await ev(`${SRC_HEAD}?.click()`); await sleep(400); }
  if (!brWas.open) { await ev(`${COL}?.querySelector("[data-wf-close]")?.click()`); await sleep(500); }
}
// A list read is timed by the Workshop's own line of the NDJSON stream, not the response's headers (sent before any source
// answered) nor its end (the slowest source's): Network.dataReceived says when each byte came, streamResourceContent gives the
// bytes while the stream is still open. r.chunks: [when, bytes] in order; r.head: what came before streaming was on; r.tail: since.
const net = new Map(), pics = [], lists = new Map(), listReads = [], listEnds = [];
const readDone = (r, at, status, ok, error) => { r.read = true; listReads.push({ page: r.page, query: r.query, ms: Math.round((at - r.t) * 1000), status: status ?? null, ok, ...(error ? { error } : {}) }); };
function readLine(r) {
  if (r.read || !r.head) return;
  const buf = Buffer.concat([r.head, ...r.tail]);
  for (let a = 0, nl; (nl = buf.indexOf(10, a)) >= 0; a = nl + 1) {
    let l = null; try { l = JSON.parse(buf.toString("utf8", a, nl)); } catch { continue; }
    if (l?.source !== brWas.ws.index) continue;
    let n = 0; const c = r.chunks.find((x) => (n += x[1]) > nl) ?? r.chunks.at(-1);
    // a line can still be a refusal (Steam's cooldown: status 429): only one with items is a list
    if (c) readDone(r, c[0], l.items ? r.status : l.status, !!l.items, l.error);
    return;
  }
}
async function readEnd(id, r, p, finished) {
  await r.stream;
  // over before streaming was on: the whole body, its bytes timed the same way
  if (!r.read && !r.head && finished) { const b = (await call("Network.getResponseBody", { requestId: id })).result; if (b) { r.head = Buffer.from(b.body, b.base64Encoded ? "base64" : "utf8"); readLine(r); } }
  if (!r.read) readDone(r, p.timestamp, r.status, false); // aborted, refused whole, or no line of the Workshop's
  lists.delete(id);
}
async function browseRun() {
  await call("Network.enable");
  ws.addEventListener("message", (e) => {
    const m = JSON.parse(e.data), p = m.params;
    // the list reads (/browse/many on the API origin) that ask the Workshop: each one's page, search and time to its line
    if (m.method === "Network.requestWillBeSent" && /\/browse\/many(\?|$)/.test(p.request.url) && p.request.method === "POST") {
      let b = {}; try { b = JSON.parse(p.request.postData || "{}"); } catch { /* no body */ }
      const ask = b.asks?.find((x) => x.source === brWas.ws.index);
      if (ask) lists.set(p.requestId, { page: ask.page, query: b.query ?? "", t: p.timestamp, chunks: [], head: null, tail: [], read: false });
    } else if (lists.has(p?.requestId)) {
      const r = lists.get(p.requestId);
      if (m.method === "Network.responseReceived") {
        r.status = p.response.status;
        r.stream = call("Network.streamResourceContent", { requestId: p.requestId }).then((x) => { if (x.result) { r.head = Buffer.from(x.result.bufferedData ?? "", "base64"); readLine(r); } });
      } else if (m.method === "Network.dataReceived") {
        r.chunks.push([p.timestamp, p.dataLength]);
        if (p.data) { r.tail.push(Buffer.from(p.data, "base64")); readLine(r); }
      } else if (m.method === "Network.loadingFinished" || m.method === "Network.loadingFailed") listEnds.push(readEnd(p.requestId, r, p, m.method === "Network.loadingFinished"));
    }
    if (m.method === "Network.requestWillBeSent" && /\/(still|anim|img|clip|media)\?/.test(p.request.url)) net.set(p.requestId, { kind: /\/(still|anim|img|clip|media)\?/.exec(p.request.url)[1], t: p.timestamp, type: p.type,
      u: /[?&]u=([^&]+)/.exec(p.request.url)?.[1]?.slice(-40), prio: p.request.initialPriority });
    else if (m.method === "Network.responseReceived" && net.has(p.requestId)) { const t = p.response.timing; const r = net.get(p.requestId); r.queue = t ? (t.requestTime - r.t) * 1000 + t.sendStart : null; }
    else if ((m.method === "Network.loadingFinished" || m.method === "Network.loadingFailed") && net.has(p.requestId)) {
      const r = net.get(p.requestId); net.delete(p.requestId);
      pics.push({ kind: r.kind, type: r.type, u: r.u, prio: r.prio, t: r.t, ms: (p.timestamp - r.t) * 1000, queue: r.queue, ok: m.method === "Network.loadingFinished" });
    }
  });
  const cards = `document.querySelectorAll(".br-scroll .card").length`;
  // every card on screen has its pictures in: its still (the first .thumb) asked and complete (an <img> with no src yet, a
  // card the near-band watch hasn't reached, reads complete: the src change wakes the check), and its gif's where one is
  // mounted.
  // Watched in the page, not polled: an IntersectionObserver keeps the cards on screen (no forced layout, unlike reading
  // every card's box) and a check runs on each picture's load / error and each change to the grid, so the wait costs the
  // page next to nothing and one evaluation per step (a 50 ms poll of every card's box was ~0.7 s of the run's main thread).
  const shownWait = (ms) => `new Promise((res) => {
    let sc = null, io = null, mo = null, vis = new Set(), seen = new WeakSet(), done = false;
    const check = () => { if (done) return; const on = [...vis].filter((c) => c.isConnected && !c.classList.contains("skel-card"));
      if (on.length && on.every((c) => [...c.querySelectorAll("img.thumb")].every((i) => i.getAttribute("src") && i.complete))) finish(on.length); };
    const watch = () => { for (const c of sc.querySelectorAll(".card")) if (!seen.has(c)) { seen.add(c); io.observe(c); } };
    const unbind = () => { io?.disconnect(); mo?.disconnect(); sc?.removeEventListener("load", check, true); sc?.removeEventListener("error", check, true); };
    const bind = () => { unbind(); vis = new Set(); seen = new WeakSet(); sc = document.querySelector(".br-scroll"); if (!sc) return;
      io = new IntersectionObserver((es) => { for (const e of es) e.isIntersecting ? vis.add(e.target) : vis.delete(e.target); check(); }, { root: sc });
      mo = new MutationObserver(() => { watch(); check(); }); mo.observe(sc, { childList: true, subtree: true, attributes: true, attributeFilter: ["class", "src"] });
      sc.addEventListener("load", check, true); sc.addEventListener("error", check, true); watch(); };
    const again = setInterval(() => { if (document.querySelector(".br-scroll") !== sc) bind(); }, 200); // a remounted grid
    const timer = setTimeout(() => finish(null), ${ms});
    function finish(v) { done = true; clearInterval(again); clearTimeout(timer); unbind(); res(v); }
    bind();
  })`;
  const until = async (expr, ms = 60000) => { const t0 = Date.now(); while (Date.now() - t0 < ms) { const v = typeof expr === "function" ? await expr() : await ev(expr); if (v) return { v, ms: Date.now() - t0 }; await sleep(50); } return { v: null, ms: null }; };
  // both times from the input: the next page's own act waits for its cards
  const step = async (act, listExpr) => { const t0 = Date.now(); await act(); const l = await until(listExpr); const listMs = l.v ? Date.now() - t0 : null;
    const v = await ev(shownWait(60000)); return { listMs, picturesMs: v == null ? null : Date.now() - t0, onScreen: v }; };
  const search = (q) => ev(`(() => { const i = document.querySelector("input.search"); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(i, ${JSON.stringify(q)}); i.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  const out = {};
  // the first page is its own answer: Refresh keeps the list it shows (a run before this one's) until the reply lands
  const read0 = listReads.length;
  const asked = async (ms) => { for (const end = Date.now() + ms; Date.now() < end; await sleep(20)) if ([...lists.values(), ...listReads.slice(read0)].some((r) => r.page === 1)) return true; return false; };
  out.first = await step(async () => {
    await leftClickTab("Browse"); await sleep(300);
    await ev(BS.only(J(brWas.ws.name)));
    // it showed alone already, or its list is one kept from the last minutes: nothing asked, so Refresh asks
    if (await asked(300)) return;
    await ev(`document.querySelector('.topbar [aria-label="Refresh"]')?.click()`);
    if (!(await asked(2000))) throw new Error("the Workshop alone asked for no page (a Yours set or the Hidden view on?)");
  }, async () => listReads.slice(read0).some((r) => r.page === 1 && r.ok) && (await ev(`${cards} > 0`)));
  const n0 = await ev(cards);
  // the scroll's frames (scrollFrameMs): from the first wheel of the next page's scroll to the last frame its glide moved,
  // marked beside the step (each moved sample stamps the trace) so the step's own times don't wait for it
  const top = `document.querySelector(".br-scroll")?.scrollTop`;
  const glideEnd = async () => { for (let i = 0, last = await ev(top), calm = 0; i < 60 && calm < 3; i++) { await sleep(100); const t = await ev(top);
    if (t !== last) await ev(`console.timeStamp("bench:scroll-moved")`); calm = t === last ? calm + 1 : 0; last = t; } };
  let glide;
  out.next = await step(async () => {
    const g = await ev(`(() => { const b = document.querySelector(".br-scroll").getBoundingClientRect(); return { x: b.x + b.width / 2, y: b.y + b.height / 2 }; })()`);
    await ev(`console.timeStamp("bench:scroll-start")`);
    for (let i = 0; i < 400 && (await ev(cards)) <= n0; i++) { await call("Input.dispatchMouseEvent", { type: "mouseWheel", x: Math.round(g.x), y: Math.round(g.y), deltaX: 0, deltaY: 400 }); await sleep(40); }
    await ev(`console.timeStamp("bench:scroll-moved")`); // the wheels' own end, when no glide outlives them
    glide = glideEnd();
  }, `${cards} > ${n0}`);
  await glide;
  // a new list: a first card, and another than before (an emptied grid while it loads is no list)
  const firstKey = `document.querySelector(".br-scroll .card:not(.skel-card)")?.dataset.key`;
  const newList = (prev) => `(() => { const k = ${firstKey}; return !!k && k !== ${JSON.stringify(prev)}; })()`;
  const first = await ev(firstKey);
  out.search = await step(() => search(searchWords), newList(first));
  const searched = await ev(firstKey);
  out.back = await step(() => search(""), newList(searched));
  await Promise.all(listEnds);
  await call("Network.disable");
  const med = (a, p = 0.5) => { const s = a.filter((x) => x != null).sort((x, y) => x - y); return s.length ? Math.round(s[Math.min(s.length - 1, Math.floor(p * s.length))]) : null; };
  out.requests = Object.fromEntries(["still", "anim", "img", "clip", "media"].map((k) => { const r = pics.filter((x) => x.kind === k && x.ok);
    return [k, { n: r.length, medMs: med(r.map((x) => x.ms)), p90Ms: med(r.map((x) => x.ms), 0.9), queueMedMs: med(r.map((x) => x.queue)) }]; }));
  out.lists = listReads;
  browseOut = out;
  fs.writeFileSync(`${label}.requests.json`, JSON.stringify({ steps: out, pics }));
}
let browseOut;
if (scen === "browse") {
  try { await browsePrep(); } catch (e) {
    console.error(`browse: ${e.message}`);
    await browseRestore(); if (curTab) await leftClickTab(curTab);
    if (profile === "typical") await call("Emulation.setCPUThrottlingRate", { rate: 1 });
    process.exit(1);
  }
}

step = "starting the trace";
await call("Profiler.enable"); await call("Profiler.setSamplingInterval", { interval: 200 });
await call("Tracing.start", { categories: "devtools.timeline,disabled-by-default-devtools.timeline,disabled-by-default-devtools.timeline.frame,cc,benchmark", transferMode: "ReportEvents" });
await call("Profiler.start"); await sleep(200);
const cpu0 = await procCpu(); await ev(vidSnap);
const t0 = Date.now(); let err = null;
step = `the ${scen} scenario`;
try { await run(); } catch (e) { err = e.message; }
step = "stopping the profile";
const wall = (Date.now() - t0) / 1000;
const cpu1 = await procCpu(), vid = await ev(vidSnap);
const cpuPct = Object.fromEntries(Object.keys(cpu1).map((k) => [k, Math.round(100 * (cpu1[k] - (cpu0[k] || 0)) / wall)]));
const prof = (await call("Profiler.stop")).result.profile;
if (profile === "typical") await call("Emulation.setCPUThrottlingRate", { rate: 1 }); // never leave the owner's window slowed
step = "the trace's end"; await call("Tracing.end"); await finished;
if (scen === "browse") { step = "putting Browse's Sources back"; await browseRestore(); }
step = "writing the results";
if (curTab && scen !== "idle") { const now = await ev(`document.querySelector("button.tab.active")?.textContent.trim()`); if (now !== curTab) await leftClickTab(curTab); }
// the trace in slices: a busy run's events (Browse's pictures and gifs) pass the longest string JSON.stringify can make
const tfd = fs.openSync(`${label}.trace.json`, "w"); fs.writeSync(tfd, '{"traceEvents":[');
for (let i = 0; i < events.length; i += 20000) fs.writeSync(tfd, (i ? "," : "") + events.slice(i, i + 20000).map((e) => JSON.stringify(e)).join(","));
fs.writeSync(tfd, "]}"); fs.closeSync(tfd); fs.writeFileSync(`${label}.cpuprofile`, JSON.stringify(prof));

// Chromium's own frame reports (its args' name changed across versions: an unknown one would read as "no frames")
const report = (e) => e.args?.frame_reporter || e.args?.chrome_frame_reporter;
const pr = events.filter((e) => e.name === "PipelineReporter" && e.ph === "b" && report(e));
const states = {}; for (const e of pr) { const s = (report(e).state || "?").replace("STATE_", ""); states[s] = (states[s] || 0) + 1; }
// "libscroll": the time between two frames on screen that carry a new page state (PRESENTED_ALL: the scroll is the page's own,
// hooks/useSmoothScroll.ts, so a compositor-only frame shows no step of it), from the first wheel to the run's
// "bench:glide-end" mark (set once the glide has come to rest, before the scroll position goes back).
// missed = the display's frames (one budget each) that came and went in between. Chromium's DROPPED counts every
// BeginFrame instead, which the agent window's compositor sends at twice its refresh.
// "browse": the same from its "bench:scroll-start" mark to its last "bench:scroll-moved" one (scrollFrameMs).
const stampTs = (m) => events.filter((e) => e.name === "TimeStamp" && e.args?.data?.message === m).map((e) => e.ts);
const frameTimes = (from, to) => {
  if (from == null || to == null || !(to > from)) return undefined;
  const open = new Map(), at = [];
  for (const e of events.filter((x) => x.name === "PipelineReporter").sort((a, b) => a.ts - b.ts)) {
    const k = `${e.pid}:${e.id2?.local ?? e.id}`;
    if (e.ph === "b") open.set(k, report(e)?.state);
    else if (e.ph === "e" && open.get(k) === "STATE_PRESENTED_ALL") at.push(e.ts);
  }
  const on = at.filter((t) => t >= from && t <= to).sort((a, b) => a - b), dt = on.slice(1).map((t, i) => (t - on[i]) / 1000).sort((a, b) => a - b);
  const q = (f) => dt.length ? +dt[Math.min(dt.length - 1, Math.floor(f * dt.length))].toFixed(1) : null;
  return { n: dt.length, med: q(0.5), p95: q(0.95), p99: q(0.99), max: q(1), missed: dt.reduce((a, d) => a + Math.max(0, Math.round(d / budget) - 1), 0) };
};
const byTid = new Map(); for (const e of events) if (e.name === "UpdateLayoutTree" || e.name === "FunctionCall") byTid.set(`${e.pid}:${e.tid}`, (byTid.get(`${e.pid}:${e.tid}`) || 0) + 1);
const main = [...byTid.entries()].sort((a, b) => b[1] - a[1])[0]?.[0];
const mainEv = events.filter((e) => `${e.pid}:${e.tid}` === main && e.ph === "X" && e.dur);
const cat = { script: ["FunctionCall", "EvaluateScript", "TimerFire", "FireAnimationFrame", "EventDispatch", "RunMicrotasks"], style: ["UpdateLayoutTree"],
  layout: ["Layout"], prepaint: ["PrePaint"], paint: ["Paint"], commit: ["Commit", "Layerize"], intersect: ["IntersectionObserverController::computeIntersections"], gc: ["MinorGC", "MajorGC"] };
const ms = {}; for (const [k, n] of Object.entries(cat)) ms[k] = Math.round(mainEv.filter((e) => n.includes(e.name)).reduce((a, e) => a + e.dur, 0) / 1000);
// the bench's own evaluations (Runtime.evaluate runs as EvaluateScript), counted in "script" too: what they cost the page
ms.benchEval = Math.round(mainEv.filter((e) => e.name === "EvaluateScript").reduce((a, e) => a + e.dur, 0) / 1000);
const tasks = mainEv.filter((e) => e.name === "RunTask").map((e) => e.dur / 1000).sort((a, b) => b - a);
const lay = mainEv.filter((e) => e.name === "Layout");
const self = new Map(); const dts = prof.timeDeltas || []; const byNode = new Map(prof.nodes.map((n) => [n.id, n])); const cnt = new Map();
(prof.samples || []).forEach((s, i) => cnt.set(s, (cnt.get(s) || 0) + (dts[i] || 0)));
for (const [nid, us] of cnt) { const f = byNode.get(nid).callFrame; if (["(idle)", "(program)", "(root)", "(garbage collector)"].includes(f.functionName)) continue;
  const k = `${f.functionName || "(anon)"} ${(f.url || "").split("/").slice(-2).join("/").split("?")[0]}:${f.lineNumber + 1}`; self.set(k, (self.get(k) || 0) + us / 1000); }
// "play": the main thread's tasks from each press to its ring (the trace's `play:*` time stamps), and the medians per step
let playRes;
if (scen === "play") {
  const stamps = (m) => events.filter((e) => e.name === "TimeStamp" && e.args?.data?.message === m).map((e) => e.ts).sort((a, b) => a - b);
  const downs = stamps("play:down"), rings = stamps("play:ring"), ends = stamps("play:end");
  // each press's own ring (before its run's end mark: a run that switched nothing has none), each task cut to that interval
  const busy = downs.map((d) => { const end = ends.find((x) => x > d) ?? Infinity; const r = rings.find((x) => x > d && x < end); if (r == null) return null;
    const t = mainEv.filter((e) => e.name === "RunTask" && e.ts + e.dur > d && e.ts < r).map((e) => Math.min(e.ts + e.dur, r) - Math.max(e.ts, d));
    return { ms: Math.round(t.reduce((a, x) => a + x, 0) / 1000), longest: t.length ? +(Math.max(...t) / 1000).toFixed(1) : 0 }; });
  playOut.forEach((p, i) => { p.mainBusy = busy[i]?.ms ?? null; p.longestTask = busy[i]?.longest ?? null; });
  const med = (k) => { const v = playOut.filter((p) => p.switched).map((p) => p[k]).filter((x) => x != null).sort((a, b) => a - b); return v.length ? v[Math.floor(v.length / 2)] : null; };
  playRes = { runs: playOut, median: Object.fromEntries(["click", "postSent", "postReply", "startingShown", "spawned", "playerStarted", "restoredReady", "scheduled", "bReady", "started", "ring", "ringShown", "startingOff", "mainBusy", "longestTask"].map((k) => [k, med(k)])) };
}
console.log(JSON.stringify({ scen, err, ...(browseOut ? { browse: browseOut } : {}), ...(playRes ? { play: playRes } : {}), wallS: +wall.toFixed(1), frames: states, frameMs: scen === "libscroll" ? frameTimes(Math.min(...events.filter((e) => e.name === "EventDispatch" && /^(mouse)?wheel$/.test(e.args?.data?.type || "")).map((e) => e.ts)), stampTs("bench:glide-end")[0]) : undefined,
  scrollFrameMs: scen === "browse" ? frameTimes(stampTs("bench:scroll-start")[0], stampTs("bench:scroll-moved").at(-1)) : undefined, mainThreadMs: ms, tasks: tasks.length, profile, displayHz: hz, budgetHz, budgetMs: +budget.toFixed(2), overBudget: tasks.filter((d) => d > budget).length, over2Frames: tasks.filter((d) => d > 2 * budget).length, over16ms: tasks.filter((d) => d > 16).length,
  over50ms: tasks.filter((d) => d > 50).length, worstMs: tasks.slice(0, 5).map((d) => +d.toFixed(1)), layouts: lay.length,
  layoutAvgMs: lay.length ? +(lay.reduce((a, e) => a + e.dur, 0) / lay.length / 1000).toFixed(2) : 0,
  videos: { ...vid, decPerS: Math.round(vid.dec / wall) }, cpuPct }));
console.log("JS self (ms):"); for (const [k, v] of [...self.entries()].sort((a, b) => b[1] - a[1]).slice(0, 12)) console.log(`  ${v.toFixed(1).padStart(7)}  ${k}`);
process.exit(0);
