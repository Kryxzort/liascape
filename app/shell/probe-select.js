// Box (marquee) selection probe — `LIASCAPE_MATRIX_SCREEN=1920x1080 scripts/test-ui-matrix.sh --probe probe-select.js` (the
// matrix's hermetic stack; the 1080p screen is for the look:shot cells). A drag on the empty space of the Library / Browse grid
// draws a box and selects the cards it touches (app/ui/src/hooks/useMarquee.ts). Real input: webContents.sendInputEvent mouse
// drags, Ctrl / Shift clicks and keys. Every cell runs on both grids (<g> = lib | br); Browse is the Workshop source with the
// page's POST /browse, /detail and /download stubbed (no network: a "download" is only recorded in window.__dl).
//   <g>:box           a box selects exactly the cards it touches, lit live mid-drag; then a bulk action takes exactly those
//                     (Library: a selected card's playlist toggle adds them all to the playlist; Browse: "Download N")
//   <g>:ctrlClick     after a box, Ctrl+click adds a card, Ctrl+click on a boxed card removes it
//   <g>:shift         after a box drawn bottom-right → top-left, Shift+click ranges from the box's first card in reading order
//   <g>:ctrlDrag      Ctrl+drag adds the box to the selection; a plain drag afterwards replaces it
//   <g>:escape        Escape mid-drag restores the selection from before the drag (and the sidebar stays); the release after
//                     it changes nothing
//   <g>:autoscroll    held at the bottom edge the container scrolls and the box grows with it: the selection is exactly the
//                     cards under the box afterwards (cards that were off screen at the start included); the top edge scrolls up
//   <g>:tiny          a 2 px drag is a click: no box, the selection clears (the empty-space click)
//   <g>:fromCard      a drag that starts on a card draws no box, selects nothing and drags no picture off (no native drag)
//   <g>:plainClick    a plain click: Library — applies the card, the sidebar stays closed, and an open one moves to the card;
//                     Browse — opens the sidebar on the card (and moves an open one to it), downloads nothing
//   <g>:modClick      Ctrl+click and Shift+click only select: the sidebar stays closed, an open one stays where it is, nothing applies
//   <g>:rightClickSel three cards Ctrl-selected, a right-click on one opens its sidebar and keeps all three selected (the Library's
//                     sidebar says it applies to 3); a right-click on an unselected card moves the sidebar, the three stay
//   look:glow         the box: rounded corners, a translucent accent fill, the small glow; none under no-glow; still
//                     translucent under bg-live; the fill strengthens as it catches more cards
//   look:motion[:off] motion on: the box fades in and out (per-frame samples pass through in-between opacities); "Smooth window
//                     animations" off: the same short fade in and out (opacity only), never a pop
//   text:selBar       Browse's selection toolbar in place: a third card Ctrl-clicked rolls "2 selected" and "Download 2" to 3
//                     (components/EaseNumber.tsx; motion off a cross-fade, nothing moves), the words around them stay. Shots select-text-selbar-{on,off}.png
//   look:shot         1920×1080 screenshots of a box mid-drag: <LIASCAPE_OUT>/select-{lib,br}-middrag.png
//   lib:selWords      the Library's line counts the selection ("2 selected: 2 videos") until it is emptied or the Library is left;
//                     Hide's own words, which empty it, stay their 5 s and the count doesn't come back after them
//   lib:dialogKeys    Ctrl+A with Playlist settings open selects no card behind it; closed, it selects them all
//   lib:pressHover    a press beside a card dragged onto it hovers no card until it is released, with or without a box
//   perf:drag         a sweep over ~170 cards: no layout forced from script, the selection set at most once a frame, only the
//                     cards whose selection flipped re-render (React's commit hook counts components that ran), and the status
//                     line's words at most once a selection change
// Exit 1 on any FAIL. LIASCAPE_ONLY = a regex over the cell names.
const { app, BrowserWindow } = require("electron");
const { cellGate } = require("./thermal-gate"); // each cell waits while the system SSD is hot (test-ui-matrix.sh). Guard: scripts/test-lock-thermal.sh
const MO = require("./motion-off"); // SwapText / EaseNumber frames (SWAP_SAMPLE, judgeSwap)
const fs = require("fs");
const path = require("path");

const E = process.env;
const U = E.LIASCAPE_URL;
const { withToken, authHeaders } = require("./api-auth"); // the backend's API token (.claude/rules/backend/api.md § Security)
const K = JSON.parse(E.LIASCAPE_CLIPS);
const OUT = E.LIASCAPE_OUT;
const ONLY = require("./cell-filter")(E); // --only, and on a parallel stack its share of the cells (cell-filter.js)
const BS = require("./browse-source"); // Browse's sources: the /browse/many shim over this probe's /browse stub, only(name)
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const J = JSON.stringify;
app.setPath("userData", path.join(OUT, "electron-user-data"));

const LIB_N = 166;      // library items the probe adds (copies of a clip): ~170 cards with the stack's own four
const BR_N = 72;        // fake Workshop items
// perf:drag budgets (counts, refresh- and GPU-independent)
const FORCED_MAX = 0;           // layouts forced from script over the whole drag
const RENDERS_PER_COMMIT = 4;   // per selection change: the view itself and the status line (measured 1–2)
const RENDERS_PER_FLIP = 12;    // a card whose `selected` flipped: the card, its thumb, toggle and icons (measured ~11) — one
                                // untouched card re-rendering per commit already breaks the budget
const LINE_RENDERS_OVER = 3;    // the status line's words beyond one render per selection change (the line it replaces, the end)

async function http(method, p, body) {
  const r = await fetch(U + p, { method, headers: authHeaders({ "Content-Type": "application/json" }), body: body === undefined ? undefined : J(body) });
  let json = null; try { json = await r.json(); } catch { /* empty */ }
  return { status: r.status, json };
}
const post = (p, b = {}) => http("POST", p, b);
async function setSettings(patch) { const s0 = (await http("GET", "/settings")).json; await post("/settings", { ...s0, ...patch }); }

// fake Workshop thumbnails in the stack's cache dir (/media serves only the app's own dirs)
const THUMBS = [];
function makeThumbs() {
  const d = path.join(E.XDG_CACHE_HOME || path.join(OUT, ".cache"), "liascape", "sel-thumbs"); fs.mkdirSync(d, { recursive: true });
  ["0x4c4f9a", "0x1f6f8b", "0x8b3a62", "0x2e7d4f", "0x9a6b2f", "0x5a2e8b"].forEach((c, i) => {
    const f = path.join(d, `t${i}.jpg`);
    require("child_process").execFileSync("ffmpeg", ["-nostdin", "-loglevel", "error", "-y", "-f", "lavfi", "-i", `gradients=size=480x270:c0=${c}:c1=0x101018:seed=${i + 1}`,
      "-frames:v", "1", f], { timeout: 30000 });
    THUMBS.push(f);
  });
}

// React's DevTools hook (as probe-layout.js): counts the components that ran per commit, and the commits
const RC_HOOK = `(() => {
  const C = new Set([0, 1, 11, 14, 15]); const cur = new WeakSet(); window.__rc = { rendered: 0, mounted: 0, commits: 0 }; window.__rcWho = {};
  const who = (f) => { let h = f.child; while (h && typeof h.type !== "string") h = h.child;
    const k = h ? h.type + "." + String(h.memoizedProps?.className ?? "").split(" ")[0] : "?"; window.__rcWho[k] = (window.__rcWho[k] ?? 0) + 1; };
  window.__REACT_DEVTOOLS_GLOBAL_HOOK__ = { supportsFiber: true, renderers: new Map(), inject() { return 1; },
    onCommitFiberUnmount() {}, onPostCommitFiberRoot() {}, checkDCE() {}, onScheduleFiberRoot() {},
    onCommitFiberRoot(_id, root) {
      window.__rc.commits++;
      const st = [root.current];
      while (st.length) {
        const f = st.pop();
        if (f.sibling) st.push(f.sibling);
        if (cur.has(f)) continue;
        cur.add(f); if (f.alternate) cur.delete(f.alternate);
        if (C.has(f.tag)) { if (!f.alternate) window.__rc.mounted++; else if (f.flags & 1) { window.__rc.rendered++; who(f); } }
        if (f.child) st.push(f.child);
      }
    } };
})();`;
// the Workshop source's network, stubbed before the page's scripts run
const stub = () => `(() => { window.__dl = []; const items = ${J(Array.from({ length: BR_N }, (_, i) => ({
  title: `ws-${String(i).padStart(2, "0")}`, thumbnailUrl: THUMBS[i % THUMBS.length], animatedThumbnailUrl: null,
  pageUrl: `https://steamcommunity.com/sharedfiles/filedetails/?id=${920000 + i}`, resolution: "1920 x 1080", isScene: i % 4 === 0,
  workshopId: String(920000 + i), addedAt: null, description: "fake", authorName: "probe", fileSizeBytes: 1000, subscriptions: i, favorites: i,
  views: i, tags: ["Anime"] })))};
  const f = window.fetch; window.fetch = (u, o) => { const p = String(u).replace(/^https?:\\/\\/[^/]+/, "").split("?")[0];
    const ok = (b) => Promise.resolve(new Response(JSON.stringify(b), { status: 200, headers: { "Content-Type": "application/json" } }));
    const m = (o?.method || "GET") === "POST";
    if (p === "/browse" && m) { const b = JSON.parse(o.body); return ok(b.page > 1 ? [] : items); }
    if (p === "/detail" && m) { const b = JSON.parse(o.body); return ok({ title: b.result.title, previewUrl: b.result.thumbnailUrl, downloadUrl: "" }); }
    if (p === "/download" && m) { const b = JSON.parse(o.body); window.__dl.push(b.result.pageUrl); return ok({ skipped: true }); }
    // signed in: the Workshop downloads as a signed-in user gets them
    // (components/subscribeMode.ts actionBlocked), and these cells test the selection, not Steam
    if (p === "/steam/status") return ok({ signedIn: true, rejected: false, accountName: "probe", daysLeft: 200, mode: "subscribe", usable: true });
    return f(u, o); }; })();`;

let win;
const js = (code) => win.webContents.executeJavaScript(code);
const send = (e) => win.webContents.sendInputEvent(e);
const PAGE = `window.__ms = {
  sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
  byText(sel, text) { return [...document.querySelectorAll(sel)].find((e) => e.textContent.trim() === text); },
  sc() { return document.querySelector(".scroll"); },
  cards() { return [...this.sc().querySelectorAll(":scope > .grid > .card:not(.skel-card)")]; },
  // the cards (id = data-morph-id, client rect) and the grid's column count
  geo() { const sc = this.sc(), b = sc.getBoundingClientRect();
    return { cols: +getComputedStyle(sc).getPropertyValue("--cols") || 1, top: sc.scrollTop, sc: { x: b.x, y: b.y, w: sc.clientWidth, h: sc.clientHeight, b: b.y + sc.clientHeight },
      cards: this.cards().map((c) => { const r = c.getBoundingClientRect(); return { id: c.firstElementChild.dataset.morphId, x: r.x, y: r.y, r: r.right, b: r.bottom }; }) }; },
  sel() { return this.cards().filter((c) => c.classList.contains("selected")).map((c) => c.firstElementChild.dataset.morphId); },
  // watch for a box overlay appearing (cleared per call)
  watch() { window.__mqSeen = false; this.mo?.disconnect(); this.mo = new MutationObserver((l) => { for (const r of l) for (const n of r.addedNodes) if (n.classList?.contains("marquee-clip")) window.__mqSeen = true; });
    this.mo.observe(document.body, { childList: true }); },
  box() { const b = document.querySelector(".marquee"); if (!b) return null; const r = b.getBoundingClientRect(), cs = getComputedStyle(b);
    return { w: r.width, h: r.height, op: +cs.opacity, radius: parseFloat(cs.borderTopLeftRadius), bs: cs.boxShadow, bg: cs.backgroundColor, fill: +getComputedStyle(b, "::before").opacity }; },
}; true`;
const page = (code) => js(`(async () => { const m = window.__ms; ${code} })()`);

async function tab(name) { await page(`m.byText(".tab", ${J(name)}).click();`); await sleep(900); }
async function shot(name) { const img = await win.webContents.capturePage(); const f = path.join(OUT, `${name}.png`); fs.writeFileSync(f, img.toPNG()); return f; }
async function resize(w, h) {
  win.setContentSize(w, h);
  for (let i = 0; i < 30; i++) { const [cw, ch] = await js(`[innerWidth, innerHeight]`); if (cw === w && ch === h) break; await sleep(50); }
  await sleep(600);
}
async function setMotion(on, back) {
  await tab("Settings");
  await page(`const find = () => [...document.querySelectorAll(".srow")].find((r) => r.querySelector(".slabel")?.textContent.includes("Smooth window animations"));
    for (let w = 0; w < 8000 && !find(); w += 100) await m.sleep(100);
    const row = find(); if (!row) throw new Error("no Smooth window animations row");
    const cb = row.querySelector("input[type=checkbox]"); if (cb.checked !== ${on}) cb.click(); await m.sleep(500);`);
  await back();
}

const geo = () => page(`return m.geo();`);
const sel = () => page(`return m.sel();`);
const mid = (c) => ({ x: Math.round((c.x + c.r) / 2), y: Math.round((c.y + c.b) / 2) });
// the gap between card i and the next one in its row (the grid's own empty space)
const gap = (g, i) => ({ x: Math.round((g.cards[i].r + g.cards[i + 1].x) / 2), y: Math.round((g.cards[i].y + g.cards[i].b) / 2) });
const mods = (o) => [...(o.ctrl ? ["control"] : []), ...(o.shift ? ["shift"] : [])];
async function press(at, o = {}) {
  const button = o.right ? "right" : "left";
  send({ type: "mouseMove", x: at.x, y: at.y, modifiers: mods(o) }); await sleep(40);
  send({ type: "mouseDown", x: at.x, y: at.y, button, clickCount: 1, modifiers: mods(o) }); await sleep(60);
  send({ type: "mouseUp", x: at.x, y: at.y, button, clickCount: 1, modifiers: mods(o) }); await sleep(500);
}
// a held drag: down at a, `steps` moves to b (one per ~frame); `held` runs before the release (if `up`)
async function drag(a, b, o = {}) {
  const md = mods(o), steps = o.steps ?? 12;
  send({ type: "mouseMove", x: a.x, y: a.y, modifiers: md }); await sleep(60);
  send({ type: "mouseDown", x: a.x, y: a.y, button: "left", clickCount: 1, modifiers: md }); await sleep(40);
  for (let s = 1; s <= steps; s++) {
    send({ type: "mouseMove", x: Math.round(a.x + (b.x - a.x) * s / steps), y: Math.round(a.y + (b.y - a.y) * s / steps), button: "left", modifiers: [...md, "leftButtonDown"] });
    await sleep(17);
  }
  await sleep(o.hold ?? 120);
  const r = o.held ? await o.held() : undefined;
  if (o.up !== false) { send({ type: "mouseUp", x: b.x, y: b.y, button: "left", clickCount: 1, modifiers: md }); await sleep(o.after ?? 350); }
  return r;
}
const up = async (b) => { send({ type: "mouseUp", x: b.x, y: b.y, button: "left", clickCount: 1 }); await sleep(350); };
async function key(k) { send({ type: "keyDown", keyCode: k }); await sleep(40); send({ type: "keyUp", keyCode: k }); await sleep(250); }
// nothing selected, no sidebar, scrolled to the top, the pointer parked off the grid
async function reset() {
  send({ type: "mouseMove", x: 3, y: 3 });
  await key("Escape"); await sleep(400);
  if ((await sel()).length) await key("Escape");
  await page(`m.sc().scrollTop = 0;`); await sleep(500);
}
const same = (a, b) => a.length === b.length && [...a].sort().join("\n") === [...b].sort().join("\n");
const fmt = (ids, g) => `[${ids.map((id) => g.cards.findIndex((c) => c.id === id)).join(",")}]`;
// the cards a client-space box touches, from fresh rects
const touched = (g, l, t, r, b) => g.cards.filter((c) => c.x < r && c.r > l && c.y < b && c.b > t).map((c) => c.id);

// the box over card 1..2 of row 0 and row 1: down in the gap after card 0, released over card cols+2 — 4 cards
function box4(g) {
  return { a: gap(g, 0), b: mid(g.cards[g.cols + 2]), want: [1, 2, g.cols + 1, g.cols + 2].map((i) => g.cards[i].id) };
}

// a card's centre, scrolled into view first: opening the docked sidebar re-fits the grid's columns and keepCardInView
// (hooks/gridKeys.ts) holds the card under the pointer — which can scroll row 0 above the container. A press there lands on
// the top bar and does nothing, so the point must hit the card itself.
async function cardAt(id, g) {
  const p = await page(`const c = m.cards().find((x) => x.firstElementChild.dataset.morphId === ${J(id)}); if (!c) return null;
    c.scrollIntoView({ block: "nearest" }); await m.sleep(400);
    const r = c.getBoundingClientRect(), x = Math.round((r.left + r.right) / 2), y = Math.round((r.top + r.bottom) / 2);
    return { x, y, hit: c.contains(document.elementFromPoint(x, y)) };`);
  if (!p?.hit) throw new Error(`card ${fmt([id], g)} can't be clicked (${J(p)}): the click would prove nothing`);
  return p;
}
// the item the open sidebar shows (its path / page URL), null when closed; its "applies to N selected" note. Only a sidebar on
// screen: the Library stays mounted behind Browse (App.tsx, <Activity>), with the sidebar a lib: cell left open in it.
const SIDE = `[...document.querySelectorAll(".side-panel:not(.closing)")].find((p) => p.checkVisibility())`;
const sideId = () => js(`${SIDE}?.dataset.sideId ?? null`);
const sideNote = () => js(`${SIDE}?.querySelector(".side-sub")?.textContent ?? ""`);
const current = async () => (await http("GET", "/current")).json?.path ?? null;
async function waitCurrent(want, ms = 6000) {
  let cur = null;
  for (let t = 0; t < ms && (cur = await current()) !== want; t += 150) await sleep(150);
  return cur;
}

function gridCells(cell, G) {
  const n = G.key;
  const item = (id) => id.slice(n.length + 1); // a card's id → the item's path (lib-) / page URL (br-)
  const lib = n === "lib";
  const short = (x) => (x ? path.basename(x) : String(x));
  cell(`${n}:plainClick`, async () => {
    const v = [];
    await G.enter(); await reset(); await js(`window.__dl = []`);
    let g = await geo();
    const a = g.cards[1].id, b = g.cards[2].id, c = g.cards[3].id;
    await press(await cardAt(a, g));
    await sleep(300);
    let side = await sideId();
    if (lib) {
      if (side) v.push(`a plain click on card 1 opened the sidebar (on ${short(side)}): it only applies`);
      const cur = await waitCurrent(item(a));
      if (cur !== item(a)) v.push(`a plain click on card 1 didn't apply it (/current ${short(cur)})`);
    } else if (side !== item(a)) v.push(`a plain click on card 1: the sidebar shows ${side}, want card 1's ${item(a)}`);
    // the sidebar already open on another card (a right-click): a plain click on a third card
    await press(await cardAt(b, g), { right: true });
    if ((await sideId()) !== item(b)) return [...v, `a right-click on card 2 didn't open its sidebar (${await sideId()}) — proved nothing`];
    g = await geo();
    await press(await cardAt(c, g));
    await sleep(300);
    side = await sideId();
    if (lib) {
      if (side !== item(c)) v.push(`with the sidebar open on card 2, a plain click on card 3: the sidebar shows ${short(side)}, want card 3's (it follows the click)`);
      const cur = await waitCurrent(item(c));
      if (cur !== item(c)) v.push(`with the sidebar open, a plain click on card 3 didn't apply it (/current ${short(cur)})`);
    } else if (side !== item(c)) v.push(`with the sidebar open on card 2, a plain click on card 3: the sidebar shows ${side}, want card 3's`);
    if ((await sel()).length) v.push(`a plain click left ${(await sel()).length} cards selected`);
    if (!lib && (await js(`window.__dl.length`))) v.push(`a plain click downloaded ${J(await js(`window.__dl`))}`);
    return v;
  });
  cell(`${n}:modClick`, async () => {
    const v = [];
    await G.enter(); await reset();
    const cur0 = lib ? await current() : null;
    let g = await geo();
    const ids = [1, 2, 3].map((i) => g.cards[i].id);
    await press(await cardAt(ids[0], g), { ctrl: true });
    if (!same(await sel(), [ids[0]])) v.push(`Ctrl+click on card 1 selected ${fmt(await sel(), g)}, want [1]`);
    if (await sideId()) v.push(`Ctrl+click on card 1 opened the sidebar (on ${short(await sideId())}): it only selects`);
    await press(await cardAt(ids[2], g), { shift: true });
    if (!same(await sel(), ids)) v.push(`Shift+click on card 3 after card 1 selected ${fmt(await sel(), g)}, want [1,2,3]`);
    if (await sideId()) v.push(`Shift+click on card 3 opened the sidebar (on ${short(await sideId())}): it only selects`);
    // with the sidebar open on another card (a right-click), Ctrl / Shift leave it there
    const z = g.cards[g.cols + 1].id;
    await press(await cardAt(z, g), { right: true });
    if ((await sideId()) !== item(z)) return [...v, `a right-click on card ${g.cols + 1} didn't open its sidebar — proved nothing`];
    g = await geo();
    const w = g.cards[5].id, w2 = g.cards[6].id;
    await press(await cardAt(w, g), { ctrl: true });
    if ((await sideId()) !== item(z)) v.push(`with the sidebar open, Ctrl+click on card 5 moved it to ${short(await sideId())}`);
    await press(await cardAt(w2, g), { shift: true });
    if ((await sideId()) !== item(z)) v.push(`with the sidebar open, Shift+click on card 6 moved it to ${short(await sideId())}`);
    if (!(await sel()).includes(w2)) v.push(`with the sidebar open, Shift+click on card 6 didn't select it (${fmt(await sel(), g)})`);
    if (lib) { await sleep(500); const cur = await current(); if (cur !== cur0) v.push(`a Ctrl / Shift click applied something (/current ${short(cur0)} → ${short(cur)})`); }
    return v;
  });
  cell(`${n}:rightClickSel`, async () => {
    const v = [];
    await G.enter(); await reset();
    const cur0 = lib ? await current() : null;
    let g = await geo();
    const ids = [1, 2, 3].map((i) => g.cards[i].id);
    for (const id of ids) await press(await cardAt(id, g), { ctrl: true });
    if (!same(await sel(), ids)) return [`Ctrl+clicks on cards 1–3 selected ${fmt(await sel(), g)} — proved nothing`];
    if (await sideId()) v.push(`the Ctrl+clicks opened the sidebar (on ${short(await sideId())}): the right-click must be what opens it`);
    await press(await cardAt(ids[1], g), { right: true });
    if ((await sideId()) !== item(ids[1])) v.push(`a right-click on the selected card 2: the sidebar shows ${short(await sideId())}, want card 2`);
    g = await geo(); // the docked sidebar re-fitted the columns
    if (!same(await sel(), ids)) v.push(`after the right-click ${fmt(await sel(), g)} selected, want all three [1,2,3]`);
    if (lib && !/applies to 3 selected/.test(await sideNote())) v.push(`the sidebar's head doesn't say it applies to the 3 selected ("${await sideNote()}")`);
    const o = g.cards.find((x) => !ids.includes(x.id) && x.y > g.sc.y && x.b < g.sc.b).id;
    await press(await cardAt(o, g), { right: true });
    if ((await sideId()) !== item(o)) v.push(`a right-click on an unselected card: the sidebar shows ${short(await sideId())}, want that card`);
    if (!same(await sel(), ids)) v.push(`a right-click on an unselected card changed the selection to ${fmt(await sel(), g)}`);
    if (lib) { await sleep(500); const cur = await current(); if (cur !== cur0) v.push(`a right-click applied something (/current ${short(cur0)} → ${short(cur)})`); }
    return v;
  });
  cell(`${n}:box`, async () => {
    const v = [];
    await G.enter(); await reset();
    const g = await geo();
    const { a, b, want } = box4(g);
    const live = await drag(a, b, { held: () => page(`return { sel: m.sel(), box: m.box() };`) });
    if (!same(live.sel, want)) v.push(`mid-drag the lit cards are ${fmt(live.sel, g)}, want ${fmt(want, g)} (the box over cards 1, 2, ${g.cols + 1}, ${g.cols + 2})`);
    if (!live.box || live.box.w < 20 || live.box.h < 20) v.push(`no box drawn mid-drag (${J(live.box)})`);
    await sleep(300);
    const after = await sel();
    if (!same(after, want)) v.push(`after the release the selection is ${fmt(after, g)}, want ${fmt(want, g)}`);
    if (await page(`return !!document.querySelector(".marquee-clip");`)) v.push("the box is still on screen after the release");
    if (v.length) return v;
    v.push(...await G.bulk(g, want));
    return v;
  });
  cell(`${n}:ctrlClick`, async () => {
    const v = [];
    await G.enter(); await reset();
    const g = await geo();
    const { a, b, want } = box4(g);
    await drag(a, b);
    if (!same(await sel(), want)) return [`the box selected ${fmt(await sel(), g)}, want ${fmt(want, g)}`];
    const extra = g.cards[2 * g.cols + 4].id, drop = g.cards[2].id;
    const at = (id) => cardAt(id, g);
    await press(await at(extra), { ctrl: true });
    const s1 = await sel(), w1 = [...want, extra];
    if (!same(s1, w1)) v.push(`Ctrl+click on card ${2 * g.cols + 4} after the box: ${fmt(s1, g)}, want ${fmt(w1, g)}`);
    await press(await at(drop), { ctrl: true });
    const s2 = await sel(), w2 = w1.filter((x) => x !== drop);
    if (!same(s2, w2)) v.push(`Ctrl+click on the boxed card 2: ${fmt(s2, g)}, want ${fmt(w2, g)}`);
    return v;
  });
  cell(`${n}:shift`, async () => {
    const v = [];
    await G.enter(); await reset();
    const g = await geo(), c = g.cols;
    // bottom-right → top-left: from the gap after card c+3 (row 1) to over card 1 (row 0); its first card in reading order is 1
    const a = gap(g, c + 3), b = mid(g.cards[1]);
    await drag(a, b);
    const boxed = [1, 2, 3, c + 1, c + 2, c + 3].map((i) => g.cards[i].id);
    const s0 = await sel();
    if (!same(s0, boxed)) return [`the box selected ${fmt(s0, g)}, want ${fmt(boxed, g)}`];
    const to = g.cards[3 * c].id;
    await press(mid((await geo()).cards.find((x) => x.id === to)), { shift: true });
    const s1 = await sel(), want = g.cards.slice(1, 3 * c + 1).map((x) => x.id);
    if (!same(s1, want)) v.push(`Shift+click on card ${3 * c} after the box: ${fmt(s1, g)}, want the range 1…${3 * c} (from the box's first card)`);
    return v;
  });
  cell(`${n}:ctrlDrag`, async () => {
    const v = [];
    await G.enter(); await reset();
    let g = await geo();
    const x = g.cards[3 * g.cols + 5].id;
    await press(mid(g.cards[3 * g.cols + 5]), { ctrl: true });
    await page(`m.sc().scrollTop = 0;`); await sleep(500);
    g = await geo(); // scrolled back to the top
    const { a, b, want } = box4(g);
    await drag(a, b, { ctrl: true });
    const s1 = await sel();
    if (!same(s1, [x, ...want])) v.push(`Ctrl+drag: ${fmt(s1, g)}, want the earlier card plus the box ${fmt([x, ...want], g)}`);
    // a plain drag replaces: the box over cards 2·cols+1, 2·cols+2
    const a2 = gap(g, 2 * g.cols), b2 = mid(g.cards[2 * g.cols + 2]);
    await drag(a2, b2);
    const s2 = await sel(), w2 = [2 * g.cols + 1, 2 * g.cols + 2].map((i) => g.cards[i].id);
    if (!same(s2, w2)) v.push(`a plain drag after it: ${fmt(s2, g)}, want only its box ${fmt(w2, g)}`);
    return v;
  });
  cell(`${n}:escape`, async () => {
    const v = [];
    await G.enter(); await reset();
    let g = await geo();
    const x = g.cards[3 * g.cols + 5].id;
    await press(mid(g.cards[3 * g.cols + 5]), { ctrl: true });
    await press(await cardAt(x, g), { right: true }); // the sidebar on it (a Ctrl+click only selects)
    if (!(await sideId())) return ["no sidebar after the right-click — proved nothing"];
    await page(`m.sc().scrollTop = 0;`); await sleep(500);
    g = await geo(); // the docked sidebar re-fitted the columns
    const { a, b, want } = box4(g);
    const r = await drag(a, b, { up: false, held: async () => {
      const live = await sel();
      await key("Escape");
      return { live, after: await sel(), box: await page(`return !!document.querySelector(".marquee:not(.out)");`), side: await sideId() };
    } });
    await up(b);
    const end = await sel();
    if (!same(r.live, want)) v.push(`mid-drag (a plain drag replaces) ${fmt(r.live, g)}, want ${fmt(want, g)} — proved nothing`);
    if (!same(r.after, [x])) v.push(`after Escape: ${fmt(r.after, g)}, want the selection before the drag ${fmt([x], g)}`);
    if (r.box) v.push("the box stayed after Escape");
    if (!r.side) v.push("Escape during the drag closed the item sidebar (it belongs to the box)");
    if (!same(end, [x])) v.push(`after the release: ${fmt(end, g)}, want ${fmt([x], g)} (the release must not clear it)`);
    return v;
  });
  cell(`${n}:autoscroll`, async () => {
    const v = [];
    await G.enter(); await reset();
    const g = await geo();
    const a = gap(g, 0), visible = g.cards.filter((c) => c.b <= g.sc.b).length;
    const b = { x: mid(g.cards[g.cols + 2]).x, y: Math.round(g.sc.b - 8) };
    await drag(a, b, { hold: 1500, up: false });
    const r = await page(`return { top: m.sc().scrollTop };`);
    await up(b);
    const g2 = await geo(), s = await sel();
    // the box in client space now: from the start point (moved up by the scroll) to the release point
    const want = touched(g2, Math.min(a.x, b.x), a.y - g2.top, Math.max(a.x, b.x), b.y);
    if (r.top < 150) v.push(`held at the bottom edge for 1.5 s the container scrolled only ${r.top.toFixed(0)} px — proved nothing`);
    const deep = s.filter((id) => g.cards.findIndex((c) => c.id === id) >= visible).length;
    if (!deep) v.push(`no card below the first screen (${visible} cards) got selected`);
    if (!same(s, want)) v.push(`the selection ${fmt(s, g2)} isn't the cards under the box ${fmt(want, g2)}`);
    // the top edge: back up
    const a2 = gap(g2, g2.cards.findIndex((c) => c.y > g2.sc.y + g2.sc.h / 2)), b2 = { x: a2.x + 30, y: Math.round(g2.sc.y + 6) };
    const top0 = g2.top;
    await drag(a2, b2, { hold: 700, up: false });
    const top1 = await page(`return m.sc().scrollTop;`);
    await up(b2);
    if (!(top1 < top0 - 100)) v.push(`held at the top edge the container went ${top0.toFixed(0)} → ${top1.toFixed(0)} (want it to scroll up)`);
    return v;
  });
  cell(`${n}:tiny`, async () => {
    const v = [];
    await G.enter(); await reset();
    const g = await geo();
    const { a, b, want } = box4(g);
    await drag(a, b);
    if (!same(await sel(), want)) return [`the box selected ${fmt(await sel(), g)} — proved nothing`];
    await page(`m.watch();`);
    const t = gap(g, 2 * g.cols + 1);
    await drag(t, { x: t.x + 2, y: t.y + 1 }, { steps: 2 });
    if (await js(`window.__mqSeen`)) v.push("a 2 px drag drew a box");
    const s = await sel();
    if (s.length) v.push(`a 2 px drag on the empty space left ${fmt(s, g)} selected (it's a click: clears)`);
    return v;
  });
  cell(`${n}:fromCard`, async () => {
    const v = [];
    await G.enter(); await reset();
    const g = await geo();
    await page(`m.watch();`);
    // a native drag of the card's picture (the browser's own for an <img>) runs under its own loop: the pointer stream goes to
    // it, nothing in the app takes its drop, and in the matrix it never ends, eating every later cell's input
    await js(`window.__dg = []; if (!window.__dgOn) { window.__dgOn = 1; addEventListener("dragstart", (e) => window.__dg.push(e.target.tagName + "." + String(e.target.className)), true); } true`);
    const a = mid(g.cards[g.cols + 1]), b = mid(g.cards[2 * g.cols + 3]);
    await drag(a, b, { steps: 14 });
    await sleep(300);
    const dg = await js(`window.__dg`);
    if (dg.length) v.push(`a drag starting on a card started the browser's own drag of ${J(dg)} (a picture dragged off as an image)`);
    if (await js(`window.__mqSeen`)) v.push("a drag starting on a card drew a box");
    const s = await sel();
    if (s.length) v.push(`a drag starting on a card selected ${fmt(s, g)}`);
    return v;
  });
}

app.whenReady().then(async () => {
  win = new BrowserWindow({ show: true, useContentSize: true, width: 1400, height: 900, webPreferences: { backgroundThrottling: false } });
  const results = [];
  const queue = [];
  const { listing } = require("./cell-list");
  const cell = (name, fn) => { if (!listing(name)) queue.push([name, fn]); };
  const run = async (name, fn) => {
    if (ONLY && !ONLY.test(name)) return;
    await cellGate();
    let v;
    try { v = await fn(); } catch (e) { v = [`ERROR ${e.message}`]; }
    results.push({ name, v });
    console.log(`${v.length ? "FAIL" : "PASS"}  ${name}`);
    for (const x of v) console.log(`        - ${x}`);
  };
  try {
    makeThumbs();
    await setSettings({ morphs: true, glows: true, liveWallpaperBehindAllTabs: false, autoAddWeWallpapersToLibrary: false, previewNotHovered: ["image", "gif", "video"] });
    const srcs = (await http("GET", "/sources")).json;
    const wsName = srcs.find((s) => s.supportsTagFilter)?.name;
    if (!wsName) throw new Error("no Workshop source (supportsTagFilter) in /sources");
    // the library: ~170 cards
    const dir = path.join(OUT, "sel-lib"); fs.mkdirSync(dir, { recursive: true });
    let n = 0;
    for (let i = 0; i < LIB_N; i += 8) {
      const got = await Promise.all(Array.from({ length: Math.min(8, LIB_N - i) }, async (_, j) => {
        const f = path.join(dir, `s${i + j}.mp4`); fs.copyFileSync(K[K.length - 1], f);
        return (await post("/library/import", { path: f, title: `sel ${String(i + j).padStart(3, "0")}` })).json?.videoPath;
      }));
      n += got.filter(Boolean).length;
    }
    if (n < LIB_N) throw new Error(`imported ${n} of ${LIB_N}`);
    await post("/playlist/state", { videoPaths: [], settings: null, name: null });
    await win.loadURL(withToken(U + "/")); // a page first: the debugger's Page domain needs a renderer
    const d = win.webContents.debugger; d.attach("1.3"); await d.sendCommand("Page.enable");
    await d.sendCommand("Page.addScriptToEvaluateOnNewDocument", { source: BS.SHIM + RC_HOOK + stub() });
    await win.loadURL(withToken(U + "/"));
    for (let i = 0; i < 150; i++) { if (await js(`document.querySelectorAll('.tab').length`) >= 3) break; await sleep(100); }
    await js(PAGE); await sleep(800);

    // (the Library's grid stays in the document, hidden, while another tab shows: App.tsx)
    const LIB = { key: "lib", async enter() { if (!(await js(`!!document.querySelector(".lib-scroll")?.offsetParent`))) await tab("Library"); },
      // a selected card's playlist toggle adds the whole selection
      async bulk(g, want) {
        const at = await page(`const t = m.cards().find((c) => c.firstElementChild.dataset.morphId === ${J(want[0])}).querySelector(".pl-toggle").getBoundingClientRect();
          return { x: Math.round(t.x + t.width / 2), y: Math.round(t.y + t.height / 2) };`);
        await press(at);
        const paths = want.map((id) => id.slice(4));
        let pl = [];
        for (let i = 0; i < 30 && !same(pl, paths); i++) { await sleep(100); pl = (await http("GET", "/playlist/state")).json?.videoPaths ?? []; }
        return same(pl, paths) ? [] : [`the playlist toggle on a boxed card: the playlist holds ${pl.length} (${pl.filter((p) => !paths.includes(p)).length} not boxed), want exactly the ${paths.length} boxed`];
      } };
    const BR = { key: "br", async enter() {
        if (await js(`!!document.querySelector(".scroll:not(.lib-scroll) .card.lib")`)) return;
        await tab("Browse"); await page(`await ${BS.only(J(wsName))};`);
        for (let i = 0; i < 60 && (await js(`document.querySelectorAll(".scroll:not(.lib-scroll) .card.lib:not(.skel-card)").length`)) < BR_N; i++) await sleep(100);
        await sleep(500);
      },
      // the selection toolbar's Download N: the (stubbed) /download gets exactly the boxed cards
      async bulk(g, want) {
        await js(`window.__dl = []`);
        // (its number counts to a jump's end: components/EaseNumber.tsx)
        const lbl = await page(`const b = [...document.querySelectorAll(".sel-toolbar button")].find((x) => x.textContent.startsWith("Download")); if (!b) return null;
          for (let w = 0; w < 1500 && b.textContent !== "Download ${want.length}"; w += 50) await m.sleep(50);
          b.click(); return b.textContent;`);
        await sleep(800);
        const got = await js(`window.__dl`), urls = want.map((id) => id.slice(3));
        if (lbl !== `Download ${want.length}`) return [`the selection toolbar says "${lbl}", want "Download ${want.length}"`];
        return same(got, urls) ? [] : [`Download ${want.length} asked for ${got.length} (${got.filter((u) => !urls.includes(u)).length} not boxed), want exactly the boxed`];
      } };
    gridCells(cell, LIB);
    gridCells(cell, BR);

    cell("look:glow", async () => {
      const v = [];
      await LIB.enter(); await reset();
      const g = await geo();
      const r = await drag(gap(g, 0), mid(g.cards[1]), { up: false, held: () => page(`const one = m.box(); return one;`) });
      // grow it over ~3 rows × 4 cards: the fill strengthens
      const b2 = mid(g.cards[2 * g.cols + 4]);
      send({ type: "mouseMove", x: b2.x, y: b2.y, button: "left", modifiers: ["leftButtonDown"] }); await sleep(400);
      const big = await page(`return m.box();`);
      const ng = await page(`const root = document.documentElement; root.classList.add("no-glow"); await m.sleep(60); const b = m.box(); root.classList.remove("no-glow");
        root.classList.add("bg-live"); await m.sleep(60); const l = m.box(); root.classList.remove("bg-live"); return { ng: b, live: l };`);
      await up(b2);
      if (!r || !big) return ["no box mid-drag — proved nothing"];
      // rgb(r, g, b) / rgba(r, g, b, a) / color(srgb r g b / a)
      const alpha = (c) => { const m = /\/\s*([\d.]+)\s*\)$/.exec(c) ?? /rgba\([^)]*,\s*([\d.]+)\s*\)$/.exec(c); return m ? +m[1] : 1; };
      if (!(r.radius >= 4)) v.push(`the box's corners aren't rounded (${r.radius} px)`);
      if (!(alpha(r.bg) > 0 && alpha(r.bg) < 0.3)) v.push(`the box's fill isn't a translucent accent (${r.bg})`);
      if (!/12px/.test(r.bs)) v.push(`glows on: no glow around the box (${r.bs})`);
      if (/12px/.test(ng.ng?.bs ?? "")) v.push(`no-glow: the box still glows (${ng.ng?.bs})`);
      if (!(alpha(ng.live?.bg ?? "") < 0.3) || !(ng.live?.op > 0.9)) v.push(`bg-live: the box isn't a visible translucent wash (${J(ng.live)})`);
      if (!(big.fill > r.fill + 0.3)) v.push(`the fill didn't strengthen with the cards caught (1 card: ${r.fill}, ${2 * 4 + 4}+: ${big.fill})`);
      return v;
    });
    // per-frame opacity of the box from the press to after the release
    const motionRun = async () => {
      await LIB.enter(); await reset();
      const g = await geo();
      await js(`window.__mf = []; (() => { const t0 = performance.now(); const f = () => { const b = document.querySelector(".marquee");
        window.__mf.push([Math.round(performance.now() - t0), b ? +getComputedStyle(b).opacity : null]); if (performance.now() - t0 < 2500) requestAnimationFrame(f); }; requestAnimationFrame(f); })()`);
      const a = gap(g, 0), b = mid(g.cards[g.cols + 2]);
      await drag(a, b, { after: 900 });
      return { s: await js(`window.__mf`) };
    };
    cell("look:motion", async () => {
      const v = [];
      const { s } = await motionRun();
      const shown = s.filter((x) => x[1] != null);
      if (!shown.length) return ["no box in any frame — proved nothing"];
      const iIn = s.findIndex((x) => x[1] != null), iOut = s.findLastIndex((x) => x[1] != null);
      const fadeIn = s.slice(iIn, iIn + 8).filter((x) => x[1] > 0.02 && x[1] < 0.98);
      const fadeOut = s.slice(Math.max(0, iOut - 12), iOut + 1).filter((x) => x[1] > 0.02 && x[1] < 0.98);
      if (!fadeIn.length) v.push(`motion on: the box popped in (first frames ${J(s.slice(iIn, iIn + 4))})`);
      if (!fadeOut.length) v.push(`motion on: the box popped out (last frames ${J(s.slice(Math.max(0, iOut - 4), iOut + 2))})`);
      return v;
    });
    cell("look:motion:off", async () => {
      const v = [];
      await setMotion(false, () => LIB.enter());
      try {
        const { s } = await motionRun();
        const shown = s.filter((x) => x[1] != null);
        if (!shown.length) return ["no box in any frame — proved nothing"];
        // the same fade in and out as with motion on (opacity only; the box itself follows the pointer), never a pop
        const iIn = s.findIndex((x) => x[1] != null), iOut = s.findLastIndex((x) => x[1] != null);
        const fadeIn = s.slice(iIn, iIn + 8).filter((x) => x[1] > 0.02 && x[1] < 0.98);
        const fadeOut = s.slice(Math.max(0, iOut - 12), iOut + 1).filter((x) => x[1] > 0.02 && x[1] < 0.98);
        if (!fadeIn.length) v.push(`motion off: the box popped in (first frames ${J(s.slice(iIn, iIn + 4))})`);
        if (!fadeOut.length) v.push(`motion off: the box popped out (last frames ${J(s.slice(Math.max(0, iOut - 4), iOut + 2))})`);
      } finally { await setMotion(true, () => LIB.enter()); }
      return v;
    });
    cell("text:selBar", async () => {
      const v = [];
      const num = (fr) => (fr ?? []).map((x) => (x[1] == null ? x : [x[0], String(x[1]).replace(/\D+/g, ""), ...x.slice(2)]));
      try {
        for (const motion of [true, false]) {
          const m = motion ? "on" : "off";
          await setMotion(motion, () => BR.enter());
          if ((await js(`document.documentElement.classList.contains("no-motion")`)) === motion) return [...v, ":root.no-motion doesn't follow the setting — proved nothing"];
          await reset();
          const g = await geo();
          for (const i of [1, 2]) await press(await cardAt(g.cards[i].id, g), { ctrl: true });
          const at = await cardAt(g.cards[3].id, g);
          const frs = [".sel-toolbar [data-sel-n]", ".sel-toolbar .btn.accent"].map((s) => js(MO.SWAP_SAMPLE(s, 1300, { inner: true })));
          await sleep(120);
          const pressed = press(at, { ctrl: true });
          await sleep(210); await shot(`select-text-selbar-${m}`); await pressed;
          const [n, b] = await Promise.all(frs);
          const said = (f) => f.map((x) => x[1]).filter((x, i, a) => x !== a[i - 1]);
          console.log(`        ${m}: ${said(n).join(" > ")} | ${said(b).join(" > ")}`);
          for (const [what, f, a, z] of [["the count", n, "2 selected", "3 selected"], ["the button", b, "Download 2", "Download 3"]]) {
            if (J(said(f)) !== J([a, z])) v.push(`motion ${m}: ${what} read ${J(said(f))}, want ${J([a, z])}`);
            v.push(...MO.judgeSwap(`motion ${m}: ${what}`, num(f), "2", "3", { motion, morph: false }));
          }
        }
      } finally { await setMotion(true, () => LIB.enter()); }
      return v;
    });
    cell("look:shot", async () => {
      const v = [];
      await resize(1920, 1080);
      for (const G of [LIB, BR]) {
        await G.enter(); await reset();
        const g = await geo();
        await drag(gap(g, 0), mid(g.cards[2 * g.cols + 3]), { up: false, hold: 450, held: async () => console.log(`        shot: ${await shot(`select-${G.key}-middrag`)}`) });
        await up(mid(g.cards[2 * g.cols + 3]));
      }
      await resize(1400, 900);
      return v;
    });
    // The selection's words on the Library's line (views/Library.tsx) go with the selection, and only they do: a message said as
    // the selection empties (Hide, from the sidebar) stays
    cell("lib:selWords", async () => {
      const v = [];
      await LIB.enter(); await reset();
      const line = () => js(`(() => { const s = document.querySelector(".playlist-bar-head .status"); return s?.getClientRects().length ? s.querySelector(".st-layer:not(.out)")?.textContent ?? null : null; })()`);
      // the line at rest: the imports' background work done, an earlier cell's message gone
      for (let idle = 0, t0 = Date.now(); idle < 5 && Date.now() - t0 < 90000; await sleep(200))
        idle = await js(`!document.querySelector(".libops, .status :is([data-st=op], [data-st=status])")`) ? idle + 1 : 0;
      const base = await line(), WANT = "2 selected: 2 videos";
      const pick = async () => { const g = await geo(); for (const i of [1, 2]) await press(await cardAt(g.cards[i].id, g), { ctrl: true }); return line(); };
      let got = await pick();
      if (got !== WANT) return [`two cards selected: the line says ${J(got)}, want ${J(WANT)} — proved nothing`];
      await key("Escape"); await sleep(400);
      if ((got = await line()) !== base) v.push(`the selection emptied: the line says ${J(got)}, want ${J(base)}`);
      if ((got = await pick()) !== WANT) v.push(`selected again: ${J(got)}`);
      await tab("Browse"); await tab("Library");
      if ((await sel()).length) v.push("the selection outlived a tab switch");
      if ((got = await line()) !== base) v.push(`the Library left with a selection: back on it the line says ${J(got)}, want ${J(base)}`);
      // Hide the two from the sidebar: the selection empties, its words don't take Hide's with them
      if ((got = await pick()) !== WANT) v.push(`selected a third time: ${J(got)}`);
      const g = await geo(); await press(await cardAt(g.cards[1].id, g), { right: true });
      const t0 = Date.now();
      if (!(await js(`(() => { const b = ${SIDE}?.querySelector("[data-side-hide=hide]"); b?.click(); return !!b; })()`))) return [...v, "no Hide in the sidebar — proved nothing"];
      try {
        await sleep(1200); // the cards leaving, the sidebar closing, the cross-fade
        got = await line();
        if ((await sel()).length) v.push("Hide left the cards selected — proved nothing");
        if (got !== "Hidden: 2 wallpapers. Undo brings them back.") v.push(`after Hide the line says ${J(got)}`);
        await sleep(Math.max(0, 6500 - (Date.now() - t0)));
        const end = await line();
        if (end !== base) v.push(`after Hide's 5 s the line says ${J(end)}, want ${J(base)}`);
        console.log(`        base ${J(base)} | after Hide ${J(got)} | then ${J(end)}`);
      } finally { await post("/library/undo"); await sleep(600); }
      return v;
    });
    cell("lib:dialogKeys", async () => {
      const v = [];
      await LIB.enter(); await reset();
      const all = async () => { send({ type: "keyDown", keyCode: "A", modifiers: ["control"] }); send({ type: "keyUp", keyCode: "A", modifiers: ["control"] }); await sleep(400); return sel(); };
      const click = (s) => js(`(() => { const b = document.querySelector(${J(s)}); b?.focus(); b?.click(); return !!b; })()`);
      if (!(await click('.playlist-bar-head [title="Playlist settings"]'))) return ["no Playlist settings button"];
      await sleep(500);
      if (!(await js(`!!document.querySelector(".pl-modal")`))) return ["Playlist settings never opened — proved nothing"];
      const n = (await all()).length; if (n) v.push(`Ctrl+A in the dialog selected ${n} cards behind it`);
      await click(".pl-modal .modal-actions .btn"); await sleep(1200);
      const got = await all(), cards = (await geo()).cards.map((c) => c.id);
      if (!cards.length || !same(got, cards)) v.push(`closed, Ctrl+A selects ${got.length} of the grid's ${cards.length} cards`);
      await reset();
      return v;
    });
    // A press beside a card, dragged onto it: the card takes no hover while the button is held (components/cardHover.ts), short of
    // a box and with one drawn, and takes it at the release
    cell("lib:pressHover", async () => {
      const v = [];
      await LIB.enter(); await reset();
      const g = await geo(), c = g.cards[0], y = mid(c).y, l = Math.ceil(c.x);
      const hov = () => js(`[...document.querySelectorAll(".lib-scroll .card[data-hover]")].map((e) => [...document.querySelectorAll(".lib-scroll .card")].indexOf(e)).join()`);
      const move = async (x, held) => { send({ type: "mouseMove", x, y, ...(held ? { button: "left", modifiers: ["leftButtonDown"] } : {}) }); await sleep(120); };
      await move(l + 2); if ((await hov()) !== "0") return [`the pointer 2 px into card 0 hovers [${await hov()}] — proved nothing`];
      for (const [what, dx] of [["a press short of a box", 1], ["a box", 60]]) {
        await move(l - 2); if (await hov()) return [`2 px beside card 0 still hovers [${await hov()}] — proved nothing`];
        await js(`window.__hv = 0; window.__hmo = new MutationObserver((l) => { window.__hv += l.length; }); window.__hmo.observe(document.querySelector(".lib-scroll > .grid"), { attributes: true, attributeFilter: ["data-hover"], subtree: true }); true`);
        send({ type: "mouseDown", x: l - 2, y, button: "left", clickCount: 1 }); await sleep(40);
        await move(l + 1, true); if (dx > 1) await move(l + dx, true);
        const n = await js(`window.__hmo.disconnect(), window.__hv`), box = await js(`!!document.querySelector(".marquee:not(.out)")`);
        if (box !== dx > 1) v.push(`${what}: box ${box}`);
        if (n) v.push(`${what}: a card's hover changed ${n} times while the button was held`);
        send({ type: "mouseUp", x: l + dx, y, button: "left", clickCount: 1 }); await sleep(350);
        if ((await hov()) !== "0") v.push(`${what}: released on card 0, the hovered card is [${await hov()}]`);
      }
      return v;
    });
    // A sweep across the Library grid under a trace: the drag grows and shrinks the box over ~4 rows. Forced layouts (a Layout
    // inside a JS call outside a rAF / ResizeObserver callback), React commits and rendered components, the cards whose
    // `selected` flipped (a class MutationObserver), the frames the drag spanned.
    cell("perf:drag", async () => {
      const v = [];
      await LIB.enter(); await reset();
      // the import's own work (frame sizes, clips) re-renders cards and the line as it lands: over first, only the drag is counted
      const t0 = Date.now(); let idle = 0;
      while (idle < 5 && Date.now() - t0 < 90000) { idle = await js(`!document.querySelector(".libops, .status [data-st=op]")`) ? idle + 1 : 0; await sleep(200); }
      if (idle < 5) return ["the library's background work was still running after 90 s — proved nothing"];
      const g = await geo();
      if (g.cards.length < 150) return [`only ${g.cards.length} cards — proved nothing`];
      const a = gap(g, 0), b = mid(g.cards[3 * g.cols + Math.min(5, g.cols - 1)]), c = mid(g.cards[g.cols + 1]);
      send({ type: "mouseMove", x: a.x, y: a.y }); await sleep(300);
      await js(`window.__fl = 0; window.__sc = 0; window.__fr = 0; window.__mo?.disconnect(); window.__mo = new MutationObserver((l) => { const was = window.__fl; for (const r of l)
        if ((r.oldValue ?? "").includes(" selected") !== r.target.classList.contains("selected")) window.__fl++;
        if (window.__fl !== was) window.__sc++; });
        window.__mo.observe(document.querySelector(".lib-scroll > .grid"), { attributes: true, attributeFilter: ["class"], attributeOldValue: true, subtree: true }); true`);
      const dbg = win.webContents.debugger;
      const evs = [];
      const onMsg = (_e, method, params) => { if (method === "Tracing.dataCollected") evs.push(...params.value); };
      dbg.on("message", onMsg);
      const rc0 = await js(`(window.__rcWho = {}, { ...window.__rc })`);
      await dbg.sendCommand("Tracing.start", { traceConfig: { includedCategories: ["toplevel", "blink", "devtools.timeline", "disabled-by-default-devtools.timeline", "disabled-by-default-devtools.timeline.stack", "v8.execute"] }, transferMode: "ReportEvents" });
      const frames0 = await js(`window.__fr0 = 0; (() => { let on = true; window.__frStop = () => { on = false; }; const f = () => { if (!on) return; window.__fr0++; requestAnimationFrame(f); }; requestAnimationFrame(f); })(); 0`);
      await drag(a, b, { steps: 30, up: false, hold: 50 });
      for (let s = 1; s <= 20; s++) { send({ type: "mouseMove", x: Math.round(b.x + (c.x - b.x) * s / 20), y: Math.round(b.y + (c.y - b.y) * s / 20), button: "left", modifiers: ["leftButtonDown"] }); await sleep(17); }
      await up(c);
      const frames = (await js(`window.__frStop(); window.__fr0`)) - frames0;
      const rc1 = await js(`({ ...window.__rc, line: window.__rcWho["span.st-layer"] ?? 0, who: Object.entries(window.__rcWho).sort((a, b) => b[1] - a[1]).slice(0, 6).map(([k, n]) => k + "×" + n).join(", ") })`);
      const done = new Promise((res) => { const h = (_e, m2) => { if (m2 === "Tracing.tracingComplete") { dbg.removeListener("message", h); res(); } }; dbg.on("message", h); });
      await dbg.sendCommand("Tracing.end"); await done; dbg.removeListener("message", onMsg);
      const [flips, changes] = await js(`window.__mo.disconnect(), [window.__fl, window.__sc]`);
      const names = {}; for (const e of evs) if (e.name === "thread_name") names[`${e.pid}:${e.tid}`] = e.args.name;
      const runs = {}; for (const e of evs) { const k = `${e.pid}:${e.tid}`; if (names[k] === "CrRendererMain" && e.name === "RunTask" && e.dur) runs[k] = (runs[k] ?? 0) + e.dur; }
      const main = Object.entries(runs).sort((x, y) => y[1] - x[1])[0]?.[0];
      const on = evs.filter((e) => `${e.pid}:${e.tid}` === main && e.ph === "X");
      const JSN = new Set(["FunctionCall", "EventDispatch", "TimerFire", "RunMicrotasks", "v8.callFunction", "EvaluateScript"]);
      const inside = (e, spans) => spans.some((j) => e.ts >= j.ts && e.ts < j.ts + j.dur);
      const jsSpans = on.filter((e) => JSN.has(e.name));
      const frameCbs = on.filter((e) => e.name === "FireAnimationFrame" || e.name === "LocalFrameView::NotifyResizeObservers");
      const forced = on.filter((e) => e.name === "Layout" && inside(e, jsSpans) && !inside(e, frameCbs));
      const forcedBy = forced.map((e) => { const f = e.args?.beginData?.stackTrace?.[0]; return f ? `${f.functionName || "?"}@${String(f.url).split("/").pop()}:${f.lineNumber}:${f.columnNumber}` : "?"; }).join(", ");
      const commits = rc1.commits - rc0.commits, rendered = rc1.rendered - rc0.rendered;
      console.log(`        drag: ${frames} frames, ${commits} commits, ${flips} card flips in ${changes} selection changes, ${rc1.line} status line renders, ${rendered} components rendered (${(rendered / Math.max(1, frames)).toFixed(1)} per frame) — most: ${rc1.who}; ${forced.length} forced layouts${forced.length ? ` (${forcedBy})` : ""}`);
      if (flips < 10) v.push(`only ${flips} cards flipped selection — proved nothing`);
      if (forced.length > FORCED_MAX) v.push(`${forced.length} layouts forced from script (≤ ${FORCED_MAX}): ${forcedBy}`);
      if (commits > frames) v.push(`${commits} React commits over ${frames} frames (the selection is set at most once a frame)`);
      if (rc1.line > changes + LINE_RENDERS_OVER) v.push(`the status line's words rendered ${rc1.line} times over ${changes} selection changes (≤ one each + ${LINE_RENDERS_OVER}: old counts must not pile up fading)`);
      const budget = RENDERS_PER_COMMIT * commits + RENDERS_PER_FLIP * flips;
      if (rendered > budget) v.push(`${rendered} components rendered (≤ ${budget} = ${RENDERS_PER_COMMIT}/commit + ${RENDERS_PER_FLIP}/flipped card: untouched cards must not) — most: ${rc1.who}`);
      return v;
    });

    for (const [name, fn] of queue) await run(name, fn);
  } catch (e) {
    results.push({ name: "setup", v: [e.message] });
    console.log(`ERROR setup: ${e.message}`);
  }
  const fail = results.filter((r) => r.v.length).length;
  console.log(`SELECT pass=${results.length - fail} fail=${fail}`);
  fs.writeFileSync(path.join(OUT, "select.json"), JSON.stringify(results, null, 1));
  app.exit(fail ? 1 : 0);
});
